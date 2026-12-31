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
    Around, MarkRequest, Marked, MarkedFigure, MarkedPart, MarkedRow, RINGED_PARTS, Surroundings,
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
            // sc/v1 的 warnings 没有分类。已补缝与空文本属性跳过不造成缺件，其他诊断不能掩盖缺件。
            if !informational_note(&note) {
                return Err(RenderError::Invalid(format!("实体清单需要复核，{note}")));
            }
            eprintln!("SolidCraft 导入注记，{note}");
        }
        Ok(self.leaves)
    }
}

fn informational_note(note: &str) -> bool {
    let Some((feature, mut rest)) = note
        .strip_prefix("feature ")
        .and_then(|s| s.split_once(": "))
    else {
        return false;
    };
    if !is_canonical_u64(feature) {
        return false;
    }
    if is_smlib_needs_repair_note(rest) {
        return true;
    }
    loop {
        let Some(after) = consume_informational_detail(rest) else {
            return false;
        };
        if after.is_empty() {
            return true;
        }
        let Some(next) = after.strip_prefix("; ") else {
            return false;
        };
        rest = next;
    }
}

fn is_canonical_u64(text: &str) -> bool {
    text.parse::<u64>()
        .is_ok_and(|value| value.to_string() == text)
}

fn is_canonical_positive(text: &str, min: usize) -> bool {
    text.parse::<usize>()
        .is_ok_and(|value| value >= min && value.to_string() == text)
}

fn is_positive_finite(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(['+', '-'])
        && text.bytes().all(|b| !b.is_ascii_whitespace())
        && text.parse::<f64>().is_ok_and(|v| v.is_finite() && v > 0.0)
}

fn is_finite_coord(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|b| !b.is_ascii_whitespace())
        && text.parse::<f64>().is_ok_and(f64::is_finite)
}

fn consume_point3(rest: &str) -> Option<&str> {
    let inner = rest.strip_prefix('(')?;
    let (coords, tail) = inner.split_once(')')?;
    let mut parts = coords.split(", ");
    let x = parts.next()?;
    let y = parts.next()?;
    let z = parts.next()?;
    (parts.next().is_none() && is_finite_coord(x) && is_finite_coord(y) && is_finite_coord(z))
        .then_some(tail)
}

fn consume_solid_label(rest: &str) -> Option<&str> {
    let after = rest.strip_prefix("solid ")?;
    if let Some(digits) = after.strip_prefix('#') {
        let (id, tail) = digits.split_once(": ")?;
        is_canonical_u64(id).then_some(tail)
    } else {
        let quoted = after.strip_prefix('\'')?;
        let (name, tail) = quoted.split_once("': ")?;
        (!name.contains(['\n', '\r', '\''])).then_some(tail)
    }
}

fn is_smlib_test_entry(entry: &str) -> bool {
    const REBUILD_FACES: &str = "its edges lie too far off their faces: in the program that made the file, rebuild the faces there so that they meet, then export it again";
    if entry == REBUILD_FACES {
        return true;
    }
    let Some(after_sm) = entry.strip_prefix("Sm") else {
        return false;
    };
    let Some((module, rest)) = after_sm.split_once("::Test #") else {
        return false;
    };
    if module.is_empty() || !module.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return false;
    }
    let Some((num, desc)) = rest.split_once(' ') else {
        return false;
    };
    is_canonical_u64(num)
        && !desc.is_empty()
        && !desc.contains(['\n', '\r'])
        && !desc.contains("(+")
}

fn is_smlib_needs_repair_note(rest: &str) -> bool {
    // SMLib 建模检查失败仅影响后续布尔建模修改，实体与全部面均已完整导入且可精确渲染。
    let rest = match rest.strip_suffix(')').and_then(|s| s.rsplit_once(" (×")) {
        Some((body, repeat)) if is_canonical_positive(repeat, 2) => body,
        _ => rest,
    };
    let Some(after_label) = consume_solid_label(rest) else {
        return false;
    };
    let Some(after_prefix) = after_label
        .strip_prefix("needs repair before it can be modelled: SMLib's check fails it: ")
    else {
        return false;
    };
    let Some((count_str, after_count)) = after_prefix.split_once(' ') else {
        return false;
    };
    if !is_canonical_positive(count_str, 1) {
        return false;
    }
    let Some(tests) = after_count
        .strip_prefix("failed tests: ")
        .or_else(|| after_count.strip_prefix("failed test: "))
    else {
        return false;
    };
    let mut segments = tests.split("; ");
    let Some(first) = segments.next() else {
        return false;
    };
    is_smlib_test_entry(first) && segments.all(is_smlib_test_entry)
}

fn consume_repeat(rest: &str) -> Option<&str> {
    if let Some(after) = rest.strip_prefix(" (×") {
        let (repeat, tail) = after.split_once(')')?;
        is_canonical_positive(repeat, 2).then_some(tail)
    } else {
        Some(rest)
    }
}

fn consume_repaired_body_detail(after_label: &str) -> Option<&str> {
    if let Some(tail) = after_label.strip_prefix("solid turned outward: its shells faced inward") {
        return Some(tail);
    }
    if let Some(after_stated) = after_label.strip_prefix("the file states a tolerance of ") {
        let (stated, tail) = after_stated.split_once(" mm, but the part has ")?;
        if !is_positive_finite(stated) {
            return None;
        }
        let (what_and_size, after_colon) = tail.split_once(": read at ")?;
        if what_and_size.contains(['\n', '\r', ';']) || what_and_size.contains("(+") {
            return None;
        }
        let smallest = what_and_size.strip_suffix(" mm")?.rsplit_once(' ')?.1;
        if !is_positive_finite(smallest) {
            return None;
        }
        let (fine, rest) = after_colon.split_once(" mm")?;
        return is_positive_finite(fine).then_some(rest);
    }
    let (count, after_count) = after_label.split_once(' ')?;
    if !is_canonical_positive(count, 1) {
        return None;
    }
    for fixed in [
        "seam edges added to faces that wind around their surface",
        "spline faces kept to the piece of their surface between creases beyond them",
        "spline patches continued past their knot range to their faces' trims",
        "closed spline patches started elsewhere, off the face across their seam",
        "edges the file writes twice (two edges on the same vertices and one curve, each used by one face) made one",
        "edges split where they pass through a face's pole",
        "faces turned over: their loops disagree with their same_sense",
        "inner loops written the way their outer loop runs turned round",
    ] {
        if let Some(tail) = after_count.strip_prefix(fixed) {
            return Some(tail);
        }
    }
    if let Some(after) =
        after_count.strip_prefix("sides of spline surfaces that close to a point within ")
    {
        let (tol, tail) =
            after.split_once(" mm made exact poles (their control points made one)")?;
        return is_positive_finite(tol).then_some(tail);
    }
    if let Some(after) = after_count.strip_prefix(
        "control points of spline curves and surfaces whose polygon turned back on itself by less than ",
    ) {
        let (tol, tail) = after.split_once(" mm moved to take the turn out")?;
        return is_positive_finite(tol).then_some(tail);
    }
    if let Some(after) = after_count.strip_prefix("spline surfaces whose ends meet within ") {
        let (tol, tail) =
            after.split_once(" mm closed on themselves (their end control lines made one)")?;
        return is_positive_finite(tol).then_some(tail);
    }
    if let Some(after) = after_count.strip_prefix("edges lie off their faces' surfaces (up to ") {
        let (gap, tail) = after.split_once(" mm")?;
        if !is_positive_finite(gap) {
            return None;
        }
        let tail = if let Some(after_edge) = tail.strip_prefix(", the edge from ") {
            let after_a = consume_point3(after_edge)?;
            let after_to = after_a.strip_prefix(" to ")?;
            consume_point3(after_to)?
        } else {
            tail
        };
        return tail.strip_prefix("): their tolerances cover the gaps");
    }
    None
}

fn consume_informational_detail(rest: &str) -> Option<&str> {
    if let Some(after) = rest.strip_prefix("property `") {
        let (name, tail) = after.split_once('`')?;
        if name.contains(['\n', '\r']) {
            return None;
        }
        let tail = tail
            .strip_prefix(" has no text value; skipped")
            .or_else(|| tail.strip_prefix(" names no product; skipped"))?;
        return consume_repeat(tail);
    }
    if let Some(after_label) = consume_solid_label(rest) {
        let tail = consume_repaired_body_detail(after_label)?;
        return consume_repeat(tail);
    }
    None
}

#[test]
fn only_completed_seam_repairs_are_informational() {
    assert!(informational_note(
        "feature 6: solid #73: 1 seam edges added to faces that wind around their surface"
    ));
    assert!(informational_note(
        "feature 7: solid 'Pin': 2 seam edges added to faces that wind around their surface"
    ));
    assert!(!informational_note(
        "feature 6: solid #73: missing face: 1 seam edges added to faces that wind around their surface"
    ));
    assert!(!informational_note("feature 7: solid #28: face missing"));
    let seam = "1 seam edges added to faces that wind around their surface";
    assert!(informational_note(&format!(
        "feature 7: solid 'Pin': {seam} (×2); solid #28: {seam} (×13)"
    )));
    assert!(!informational_note(&format!(
        "feature 7: solid #28: {seam} (×0)"
    )));
    assert!(!informational_note(
        "feature 7: solid 'Pin': face missing (×2)"
    ));
    assert!(informational_note(&format!(
        "feature 7: solid 'Pin': {seam}; solid #28: {seam}"
    )));
    assert!(!informational_note(&format!(
        "feature 7: solid 'Pin': {seam}; solid #28: missing face"
    )));
    assert!(!informational_note(&format!(
        "feature 7: solid #28: missing face; solid 'Pin': {seam}"
    )));
    assert!(informational_note(
        "feature 1215: property `AG` has no text value; skipped (×2)"
    ));
    assert!(informational_note(
        "feature 1215: property `AG` has no text value; skipped (×2); property `AREA` has no text value; skipped (×20); property `CAREA` has no text value; skipped (×14)"
    ));
    assert!(informational_note(
        "feature 12: property `NOTE` names no product; skipped"
    ));
    assert!(!informational_note(
        "feature 1215: property `AG` has no text value; skipped (×2); property `AREA` has no text value; skipped (×20); property `CAREA` has no text value; skipped (×14) (+43 more)"
    ));
    assert!(!informational_note(
        "feature 1215: property `AG` has no text value; skipped (+43 more)"
    ));
    assert!(!informational_note(
        "feature 1215: solid 'Lid': imported as surfaces: the outer shell is not closed"
    ));
    assert!(!informational_note(
        "feature +1: solid #73: 1 seam edges added to faces that wind around their surface"
    ));
    assert!(!informational_note(
        "feature 1: solid #+73: 1 seam edges added to faces that wind around their surface"
    ));
    assert!(!informational_note(
        "feature 1: solid #73: 01 seam edges added to faces that wind around their surface"
    ));
    assert!(informational_note(
        "feature 1215: solid #735152: 1 sides of spline surfaces that close to a point within 0.017654785482502433 mm made exact poles (their control points made one)"
    ));
    assert!(informational_note(
        "feature 1215: solid #735152: 2 control points of spline curves and surfaces whose polygon turned back on itself by less than 0.017654785482502433 mm moved to take the turn out"
    ));
    assert!(informational_note(
        "feature 1215: solid #735152: 2 spline faces kept to the piece of their surface between creases beyond them"
    ));
    assert!(informational_note(
        "feature 1215: solid #735152: 2 spline patches continued past their knot range to their faces' trims"
    ));
    assert!(informational_note(
        "feature 1215: solid #735152: 504 edges lie off their faces' surfaces (up to 2.096e-1 mm, the edge from (38.007, -178.757, 8.854) to (36.676, -179.557, 8.858)): their tolerances cover the gaps"
    ));
    assert!(informational_note(
        "feature 1215: solid #735152: the file states a tolerance of 0.0666880920426 mm, but the part has edges as short as 7.062e-2 mm: read at 1.765e-2 mm"
    ));
    assert!(informational_note(
        "feature 1215: solid 'Bracket': needs repair before it can be modelled: SMLib's check fails it: 2 failed tests: SmTrimmingTools::Test #3 Loop Orientation: bad orientation; SmBrep::Test #61 Valid: Bad Edge (×4)"
    ));
    assert!(informational_note(
        "feature 1215: solid 'Screw': needs repair before it can be modelled: SMLib's check fails it: 1 failed test: SmFace::Test #32 Face has Coincident Vertices (×33)"
    ));
    assert!(!informational_note(
        "feature 1215: solid 'Bracket': needs repair before it can be modelled: SMLib's check fails it: 1 failed test: SmFace::Test #32 Face has Coincident Vertices; solid #28: missing face"
    ));
    assert!(!informational_note(
        "feature 1215: solid 'Bracket': needs repair before it can be modelled: SMLib's check fails it: 1 failed test: SmFace::Test #32 (+2 more)"
    ));
    assert!(!informational_note(
        "feature 1215: solid 'Bracket': not imported: failed to read"
    ));
    assert!(!informational_note(
        "feature 1215: solid #735152: face #12 not imported: left out"
    ));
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
