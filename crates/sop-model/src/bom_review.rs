use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::Quantity;

/// accentModel 多焦点装配图共享的标签前缀、颜色和中文色名。同一前缀使用同一种颜色。
pub const LABEL_GROUP_COLORS: &[(&str, &str, &str)] = &[
    ("1:", "#EAB308", "黄"),
    ("2:", "#DC2626", "红"),
    ("3:", "#16A34A", "绿"),
    ("4:", "#2563EB", "蓝"),
    ("5:", "#9333EA", "紫"),
    ("6:", "#E8590C", "橙"),
    ("7:", "#0891B2", "青"),
    ("8:", "#DB2777", "粉"),
];

/// 一行生产 BOM 与 STEP 实例对得上的程度。只有 matched 和 confirmed 能直接出图、当身份依据。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum BomMatchState {
    /// 图号（含版次）完全一致或命中受控别名，没有其他行争用；整机用量按件计时件数也相等。
    Matched,
    /// 工程师确认过，且 STEP 原件和 BOM 行都没变。
    Confirmed,
    /// 有候选但对不上，等工程师复核。
    NeedsReview,
    NotFound,
}

impl BomMatchState {
    /// 可以直接出图、指认和当身份依据。
    pub fn is_settled(self) -> bool {
        matches!(self, Self::Matched | Self::Confirmed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum BomDifferenceField {
    DrawingNo,
    Revision,
    Name,
    Specification,
    Count,
    /// 候选实例也是其他行的候选；model 写那些行。
    Contested,
}

/// 一项对不上的内容。为 null 表示那一边没有写。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BomDifference {
    pub field: BomDifferenceField,
    pub bom: Option<String>,
    pub model: Option<String>,
}

/// 同一个组件定义、同一条理由的候选实例。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BomCandidateGroup {
    pub component: String,
    pub count: u32,
    pub occurrences: Vec<String>,
    /// 可直接显示的候选理由。
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum BomReviewVerdict {
    Confirmed,
    /// 不是这个零件，不再作为这一行的候选。
    Rejected,
    /// 撤回这一行此前的全部裁定。
    Withdrawn,
}

/// 工程师的一次裁定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BomReviewDecision {
    pub verdict: BomReviewVerdict,
    pub occurrences: Vec<String>,
    pub by: String,
    pub at: String,
}

/// 提交裁定。两个摘要照抄复核表，原件或 BOM 行变了就拒绝；occurrences 取自该行当前候选，撤回时为空。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct BomReviewRequest {
    pub verdict: BomReviewVerdict,
    pub occurrences: Vec<String>,
    pub step_sha256: String,
    pub bom_evidence_sha256: String,
    pub by: String,
}

/// 存库的一行裁定，绑定 STEP 摘要和 BOM 行证据，证据变了就不再生效。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BomReview {
    pub bom_row: u32,
    pub bom_evidence_sha256: String,
    pub step_sha256: String,
    pub decisions: Vec<BomReviewDecision>,
}

impl BomReview {
    pub fn occurrences(&self, verdict: BomReviewVerdict) -> impl Iterator<Item = &str> {
        self.decisions
            .iter()
            .filter(move |decision| decision.verdict == verdict)
            .flat_map(|decision| &decision.occurrences)
            .map(String::as_str)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BomLineReview {
    pub bom_row: u32,
    pub part_no: String,
    pub name: String,
    pub drawing_no: Option<String>,
    pub specification: Option<String>,
    pub qty_product: Option<Quantity>,
    /// 提交裁定时照抄。
    pub bom_evidence_sha256: String,
    pub state: BomMatchState,
    /// matched 和 confirmed 时是认定的实例，needsReview 时是候选。上下级重复的只留最外层。
    pub candidates: Vec<BomCandidateGroup>,
    /// 全部候选的件数。
    pub count: u32,
    pub differences: Vec<BomDifference>,
    /// 现在有效的裁定。
    pub decisions: Vec<BomReviewDecision>,
    /// 以前的裁定因 STEP 原件或 BOM 行变化而失效。
    pub expired: bool,
}

impl BomLineReview {
    pub fn occurrences(&self) -> impl Iterator<Item = &str> {
        self.candidates
            .iter()
            .flat_map(|group| &group.occurrences)
            .map(String::as_str)
    }
}

/// 没有归到任何 BOM 行的组件定义，只供人参考。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UnassignedComponent {
    pub component: String,
    pub count: u32,
}

/// 生产 BOM 逐行的复核表。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BomReviewReport {
    /// 提交裁定时照抄。
    pub step_sha256: String,
    pub rows: Vec<BomLineReview>,
    pub unassigned: Vec<UnassignedComponent>,
}

/// 独立查看器只读选件，不带项目复核的裁定和写入凭据。
/// sequence 保留原始层级序号，无层级时为行序号。parent_sequence 是上级行的序号，顶层行为空。
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ViewerMaterial {
    pub bom_row: u32,
    pub part_no: String,
    pub drawing_no: Option<String>,
    pub name: String,
    pub specification: Option<String>,
    pub qty_product: Option<Quantity>,
    pub state: BomMatchState,
    pub candidates: Vec<BomCandidateGroup>,
    pub differences: Vec<BomDifference>,
    pub sequence: String,
    pub parent_sequence: Option<String>,
}

/// 同次导出的只读模型与装配清单。实体数只核对显示文件完整性，不作生产用量。
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ViewerAssembly {
    pub model: String,
    pub body_count: usize,
    pub rows: Vec<ViewerMaterial>,
}

/// 桌面查看器的装配视图，出图前须在项目中重新核对。
/// version 为格式版本，title 为局部图标题，engine_revision 为 SolidCraft 的 40 位提交标识。
/// step_sha256 和 bom_sha256 取自原件，没加载 BOM 时后者为空。
/// placement_index_sha256 是全部实例路径、组件定义名和名称链的摘要，用于核对不同内核的默认命名。
/// transform_sha256 绑定每个放置的父组件、组件定义和局部变换，逐层确定全部安装位置。
/// camera 记录眼位、目标和屏幕上方向，scale 为正交视口高度或透视竖直视场角（度）。
/// viewport 按宽、高记录像素数，focus 按 BOM 行列出选中的安装位置。
/// display 保存桌面查看器的显示设置。出图只接收明选的焦点和参照，重新计算可见性和标注。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ViewerSnapshot {
    pub version: u32,
    pub title: String,
    pub step_sha256: String,
    pub bom_sha256: Option<String>,
    pub engine_revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub placement_index_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub transform_sha256: Option<String>,
    pub camera: crate::Camera,
    pub viewport: [u32; 2],
    pub focus: Vec<ViewerFocus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub display: Option<ViewerDisplay>,
}

impl ViewerSnapshot {
    /// 增加可缺省的显示字段不改变已有快照的格式版本。
    pub const VERSION: u32 = 1;
    /// 单份快照允许的最大 JSON 字节数。
    pub const MAX_BYTES: u64 = 16 << 20;
}

/// row 为生产 BOM 行号，未加载 BOM 时仅为查看器的临时索引。part_no 为该行料号。
/// state 为选件时的匹配状态，复核以项目为准。occurrences 只含本次选中的实例。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ViewerFocus {
    pub row: u32,
    pub part_no: String,
    pub state: crate::BomMatchState,
    pub occurrences: Vec<ViewerPlacement>,
}

/// id 为以 / 分隔的完整数字路径，跨引擎版本可能变化。
/// path 为从最外层到所选实例的完整名称链，用于在项目中重定位。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ViewerPlacement {
    pub id: String,
    pub path: Vec<String>,
}

/// Parts 仅显示选件，Assembly 以整机为背景，Detail 带入手选的参照件。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ViewerScope {
    Parts,
    Assembly,
    Detail,
}

/// 隔离选件时，其余实例的显示方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ViewerOthers {
    Hidden,
    Transparent,
    Wireframe,
}

/// 查看器的剖切平面，使用装配世界坐标。
/// origin 是平面上的一点，单位为毫米。单位法向 normal 指向被剖去的一侧。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ViewerSectionPlane {
    pub origin: [f64; 3],
    pub normal: [f64; 3],
}

/// 标注气泡相对自动排版位置的偏移，单位为逻辑像素。
/// 汇总标注按 BOM 行号记，单件标注按安装位置或独立实体的名称记。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub enum ViewerLabelOffset {
    /// 生产 BOM 行的汇总标注。
    Row { row: u32, offset: [f32; 2] },
    /// 具有完整装配路径的单件标注。
    Placement {
        placement: ViewerPlacement,
        offset: [f32; 2],
    },
    /// 没有装配层级的单体标注。
    Body { name: String, offset: [f32; 2] },
}

/// references 是背景件，hidden 是暂时隐藏的遮挡件，opacity 为背景不透明度百分比。
/// locator 表示整机定位小窗。style 的 0、1、2、3 分别表示带边着色、着色、线框、含隐藏边着色。
/// auto_colors 和 summaries 是分色和汇总标注的默认开关。rows 记录逐行覆盖，notes 记录单件标注。
/// sections 记录启用的剖切平面。extra_selection 记录清单外加入组合的装配实例。
/// explode_factor 从 0（原始装配）到 1（完全拆解）。white_model 将未单独着色的零件显示为无棱边白模。
/// label_offsets 和 inset_offset 记录标注和定位小窗相对默认位置的手动偏移，单位为逻辑像素。
/// 旧视图缺省的显示设置按未启用处理，重新保存时省略默认值。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ViewerDisplay {
    pub scope: ViewerScope,
    pub references: Vec<ViewerPlacement>,
    pub hidden: Vec<ViewerPlacement>,
    pub opacity: u8,
    pub locator: bool,
    pub others: ViewerOthers,
    pub style: u8,
    pub auto_colors: bool,
    pub summaries: bool,
    pub rows: Vec<ViewerRowStyle>,
    pub notes: Vec<ViewerNote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<ViewerSectionPlane>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_selection: Vec<ViewerPlacement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub explode_factor: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub label_offsets: Vec<ViewerLabelOffset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub inset_offset: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub white_model: bool,
}

/// row 为清单行号，label 为汇总标注开关，title 为空时按物料名称和图号生成。
/// color 为 RGB。fixed 时空颜色表示保留原色，否则表示等待自动分色。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ViewerRowStyle {
    pub row: u32,
    pub label: bool,
    pub title: Option<String>,
    pub color: Option<[u8; 3]>,
    pub fixed: bool,
}

/// 单件标注关联完整安装位置。无装配层级的单体文件按同版内核中的实体名称定位。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub enum ViewerNote {
    Placement {
        placement: ViewerPlacement,
        text: String,
    },
    Body {
        name: String,
        text: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v0.3.1 保存的视图，缺少 v0.4.0 新增的全部显示字段。
    const OLD: &str = r#"{
        "version": 1,
        "title": "old",
        "stepSha256": "aa",
        "bomSha256": null,
        "engineRevision": "bb",
        "camera": {"eye": [0.0, 0.0, 10.0], "target": [0.0, 0.0, 0.0], "up": [0.0, 1.0, 0.0], "projection": "orthographic", "scale": 10.0},
        "viewport": [800, 600],
        "focus": [],
        "display": {
            "scope": "parts",
            "references": [],
            "hidden": [],
            "opacity": 100,
            "locator": true,
            "others": "hidden",
            "style": 0,
            "autoColors": false,
            "summaries": true,
            "rows": [],
            "notes": []
        }
    }"#;

    #[test]
    fn a_view_saved_before_v040_still_loads_and_writes_the_same_keys()
    -> Result<(), Box<dyn std::error::Error>> {
        let view: ViewerSnapshot = serde_json::from_str(OLD)?;
        let display = view.display.as_ref().ok_or("缺少显示设置")?;
        assert!(display.sections.is_empty());
        assert!(display.extra_selection.is_empty());
        assert_eq!(display.explode_factor, None);
        assert!(display.label_offsets.is_empty());
        assert_eq!(display.inset_offset, None);
        assert!(!display.white_model);
        assert_eq!(
            serde_json::to_value(view)?,
            serde_json::from_str::<serde_json::Value>(OLD)?
        );
        Ok(())
    }

    #[test]
    fn missing_display_and_unknown_display_fields_are_distinct() -> serde_json::Result<()> {
        let mut old = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(OLD)?;
        old["display"]["section"] = serde_json::json!([]);
        assert!(serde_json::from_value::<ViewerSnapshot>(old.clone().into()).is_err());
        old.remove("display");
        let view = serde_json::from_value::<ViewerSnapshot>(old.clone().into())?;
        assert_eq!(view.display, None);
        assert_eq!(serde_json::to_value(view)?, serde_json::Value::Object(old));
        Ok(())
    }

    #[test]
    fn the_new_fields_round_trip_when_set() -> Result<(), Box<dyn std::error::Error>> {
        let mut view: ViewerSnapshot = serde_json::from_str(OLD)?;
        view.placement_index_sha256 = Some("a".repeat(64));
        view.transform_sha256 = Some("b".repeat(64));
        let display = view.display.as_mut().ok_or("缺少显示设置")?;
        display.sections.push(ViewerSectionPlane {
            origin: [1.0, 2.0, 3.0],
            normal: [0.0, 0.0, 1.0],
        });
        display.extra_selection.push(ViewerPlacement {
            id: "1/2".into(),
            path: vec!["a".into(), "b".into()],
        });
        display.explode_factor = Some(0.5);
        display.label_offsets.push(ViewerLabelOffset::Row {
            row: 3,
            offset: [12.0, -4.0],
        });
        display.label_offsets.push(ViewerLabelOffset::Body {
            name: "Lid".into(),
            offset: [1.0, 2.0],
        });
        display.inset_offset = Some([-30.0, 12.0]);
        display.white_model = true;
        display.label_offsets.push(ViewerLabelOffset::Placement {
            placement: display.extra_selection[0].clone(),
            offset: [2.5, 4.0],
        });
        let value = serde_json::to_value(&view)?;
        let back: ViewerSnapshot = serde_json::from_value(value.clone())?;
        assert_eq!(back, view);
        assert_eq!(
            value["display"]["sections"][0]["origin"],
            serde_json::json!([1.0, 2.0, 3.0])
        );
        assert_eq!(value["display"]["labelOffsets"][0]["kind"], "row");
        assert_eq!(value["display"]["labelOffsets"][2]["kind"], "placement");
        assert_eq!(
            value["display"]["insetOffset"],
            serde_json::json!([-30.0, 12.0])
        );
        assert_eq!(value["display"]["whiteModel"], true);
        assert_eq!(value["display"]["extraSelection"][0]["id"], "1/2");
        assert_eq!(value["display"]["explodeFactor"], 0.5);
        Ok(())
    }
}
