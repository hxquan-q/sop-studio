//! 驱动 SolidCraft 按工序配方出图，并为焦点零件排布标注。
//!
//! 一个 [`Renderer`] 持有一个已打开模型的 SolidCraft 子进程。每次出图临时隔离、隐藏和着色
//! 相关零件，截图后在同一显示状态下用视线拾取确认标注落在可见表面上，最后恢复模型的显示。
//! 爆炸图在检查点之后解开刚性组、移开焦点件，剖视图临时剖切；出图后撤回并核对模型已复原。

mod camera;
mod overlay;
mod plan;
mod png;
mod renderer;
mod session;
mod sheet;

use std::io;

use serde::{Deserialize, Serialize};
use sop_model::{
    Callout, Explode, Finding, Rect, RenderStyle, SectionPlane, Side, View, ViewDirection,
    ViewPurpose,
};
use thiserror::Error;
use ts_rs::TS;

pub use camera::{projected_pixel, view_axes};
pub use renderer::bores::{BoreLayer, FastenerEnds, InterfaceProbe, ProbeNormal};
pub use renderer::marked::{
    Around, MarkRequest, Marked, MarkedFigure, MarkedPart, MarkedRow, Surroundings,
};
pub use renderer::scene::{FastenerShaft, PartCylinder, SceneBodies, ShaftAlignment, Tube};
pub use renderer::viewer::{Aimed, PickHit};
pub use renderer::{
    LABEL_GROUP_COLORS, Renderer, canonical_occurrence_path, group_assembly_targets,
};
pub use sheet::{compose_grid, crop_png, mark_axes_png, mark_axis_png, number_axes_png};
pub use sop_geometry::Xf3;

/// 所有桌面入口共用发行清单中的 SolidCraft 版本。哈希对应 Windows 发行件。
pub struct SolidCraftPin {
    pub version: &'static str,
    pub sha256: &'static str,
}

pub fn solidcraft_pin() -> Result<SolidCraftPin, RenderError> {
    use serde_json::Value;
    use std::sync::OnceLock;

    static SIDECARS: OnceLock<Result<Value, serde_json::Error>> = OnceLock::new();
    let entries = SIDECARS
        .get_or_init(|| serde_json::from_str(include_str!("../../../scripts/sidecars.json")))
        .as_ref()
        .map_err(|e| RenderError::Protocol(format!("无法读取引擎清单，{e}")))?;
    let pin = entries["x86_64-pc-windows-msvc"]
        .as_array()
        .and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry["name"] == "solidcraft-cli")
        })
        .ok_or_else(|| RenderError::Protocol("引擎清单中缺少 solidcraft-cli".into()))?;
    let version = pin["version"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| RenderError::Protocol("引擎清单缺少版本号".into()))?;
    let sha256 = pin["exe"]["sha256"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| RenderError::Protocol("引擎清单中的可执行文件摘要无效".into()))?;
    Ok(SolidCraftPin { version, sha256 })
}

/// 从指定路径启动时也使用与内置引擎相同的版本约束。
pub fn pinned_solidcraft(
    exe: impl Into<std::path::PathBuf>,
) -> Result<sop_ingest::SolidCraft, RenderError> {
    Ok(sop_ingest::SolidCraft::new(exe).requiring_version(solidcraft_pin()?.version))
}

/// CLI 和预览 GLB 共享的实体清单。调用方只读取所需的叶节点字段。
#[derive(Deserialize)]
pub struct NativeManifest<T> {
    version: String,
    units: String,
    warnings: Vec<String>,
    leaves: Vec<T>,
}

impl<T> NativeManifest<T> {
    pub fn checked_leaves(self) -> Result<Vec<T>, RenderError> {
        if self.version != "sc/v1" || self.units != "mm" {
            return Err(RenderError::Protocol("不支持的实体清单版本或单位".into()));
        }
        for note in self.warnings {
            // sc/v1 的 warnings 没有分类。已补缝是成功修复，其他诊断不能掩盖缺件。
            if !seam_repair(&note) {
                return Err(RenderError::Invalid(format!("实体清单需要复核，{note}")));
            }
            eprintln!("SolidCraft 已补齐曲面缝边，{note}");
        }
        Ok(self.leaves)
    }
}

fn seam_repair(note: &str) -> bool {
    let Some((feature, details)) = note
        .strip_prefix("feature ")
        .and_then(|s| s.split_once(": "))
    else {
        return false;
    };
    feature.parse::<u64>().is_ok() && details.split("; ").all(repaired_body)
}

fn repaired_body(detail: &str) -> bool {
    // 相同的 STEP 诊断可能合成一条并带次数。
    let detail = match detail.strip_suffix(')').and_then(|s| s.rsplit_once(" (×")) {
        Some((text, repeat))
            if repeat
                .parse::<usize>()
                .is_ok_and(|n| n > 1 && n.to_string() == repeat) =>
        {
            text
        }
        _ => detail,
    };
    let Some(body) = detail.strip_prefix("solid ") else {
        return false;
    };
    let Some((label, count)) = body
        .strip_suffix(" seam edges added to faces that wind around their surface")
        .and_then(|s| s.rsplit_once(": "))
    else {
        return false;
    };
    let numbered = label
        .strip_prefix('#')
        .is_some_and(|id| id.parse::<u64>().is_ok());
    let named = label
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .is_some_and(|s| !s.contains(['\n', '\r', '\'']));
    (numbered || named) && count.parse::<usize>().is_ok_and(|n| n > 0)
}

#[test]
fn only_completed_seam_repairs_are_informational() {
    assert!(seam_repair(
        "feature 6: solid #73: 1 seam edges added to faces that wind around their surface"
    ));
    assert!(seam_repair(
        "feature 7: solid 'Pin': 2 seam edges added to faces that wind around their surface"
    ));
    assert!(!seam_repair(
        "feature 6: solid #73: missing face: 1 seam edges added to faces that wind around their surface"
    ));
    assert!(!seam_repair("feature 7: solid #28: face missing"));
    let seam = "1 seam edges added to faces that wind around their surface";
    assert!(seam_repair(&format!(
        "feature 7: solid 'Pin': {seam} (×2); solid #28: {seam} (×13)"
    )));
    assert!(!seam_repair(&format!("feature 7: solid #28: {seam} (×0)")));
    assert!(!seam_repair("feature 7: solid 'Pin': face missing (×2)"));
    assert!(seam_repair(&format!(
        "feature 7: solid 'Pin': {seam}; solid #28: {seam}"
    )));
    assert!(!seam_repair(&format!(
        "feature 7: solid 'Pin': {seam}; solid #28: missing face"
    )));
    assert!(!seam_repair(&format!(
        "feature 7: solid #28: missing face; solid 'Pin': {seam}"
    )));
}

/// 需要突出显示并加标注的装配实例。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct FocusTarget {
    /// 装配实例路径，如 `2/6`。
    pub occurrence: String,
    /// 标注文字；不填时用零件名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// 一张工序图的出图要求。
#[derive(Debug, Clone)]
pub struct ViewRequest {
    /// 视图编号，同时是面板编号。
    pub view_id: String,
    /// 标注编号前缀；调用方可带上 STEP 摘要以隔离不同模型。
    pub callout_prefix: String,
    pub purpose: ViewPurpose,
    pub style: Option<RenderStyle>,
    pub direction: Option<ViewDirection>,
    pub focus: Vec<FocusTarget>,
    /// 帮助定位、和焦点一起显示的装配实例路径。
    pub context: Vec<String>,
    /// 出图时隐藏的装配实例路径。
    pub hidden: Vec<String>,
    /// 只接受正面或背面；双面工序由调用方分两次出图。
    pub side: Side,
    pub intent: String,
    /// 面板在工作表上的位置，单位 EMU。
    pub rect: Rect,
    /// 出图前把焦点件临时移开。
    pub explode: Option<Explode>,
    /// 剖开后出图，锚点只取保留一侧的命中。
    pub section: Option<SectionPlane>,
    /// 观察方向：世界坐标（Z 轴朝上）中从相机指向目标的方向，按单位向量使用。给了就沿它看，
    /// roll 为 0，只配正面图。剖切时也保留该视线，不切换到备选视角。
    pub view_direction: Option<[f64; 3]>,
    /// 固定方向下的取景中心与距离；省略时按装配范围自动取景。
    pub framing: Option<sop_model::Framing>,
}

/// 一张图的构图指标，给没有读图能力的模型核对取景是否清楚。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderMetrics {
    /// 与所在行两端背景明显不同的像素占画面比例。
    pub content_share: f64,
    /// 焦点件可见部分约占画面的比例。
    pub focus_share: f64,
    /// 被视线拾取命中的焦点件数。
    pub visible_focus: usize,
    /// 焦点件总数。
    pub focus_count: usize,
}

/// 一个焦点件被其他可见实例挡住的提示。`blockers` 按挡在前面的射线数从多到少排列。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusOcclusion {
    pub focus: String,
    pub blockers: Vec<String>,
}

/// 出图结果：带配方的视图、图片、排好的标注和需要工程师核对的问题。
#[derive(Debug, Clone)]
pub struct RenderedView {
    pub view: View,
    pub png: Vec<u8>,
    pub callouts: Vec<Callout>,
    pub findings: Vec<Finding>,
    pub metrics: RenderMetrics,
    pub occlusions: Vec<FocusOcclusion>,
}

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("无法启动 SolidCraft：{0}")]
    Spawn(String),
    #[error("SolidCraft 执行 {name} 失败：{message}")]
    Command { name: String, message: String },
    #[error("SolidCraft 执行 {method} 超过 {seconds} 秒未响应")]
    Timeout { method: String, seconds: u64 },
    #[error("SolidCraft 进程已退出：{stderr}")]
    Exited { stderr: String },
    #[error("SolidCraft 返回了无法识别的内容：{0}")]
    Protocol(String),
    #[error("SolidCraft 截图失败：{0}")]
    Screenshot(&'static str),
    #[error("出图要求无效：{0}")]
    Invalid(String),
    #[error("图片处理失败：{0}")]
    Image(String),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("出图后无法恢复模型显示状态：{0}")]
    Restore(String),
    #[error("渲染会话已中断，需要重新打开模型")]
    Broken,
}
