use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{FieldRef, HeaderField, HeaderFlag, Source, SourceKind};

/// 工作簿工序名称格中保留的草稿前缀。
pub const DRAFT_LABEL: &str = "【草稿·不得放行】";

/// 一页作业指导书，续页也是独立的一页。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Page {
    pub id: String,
    pub operation_id: String,
    /// 在整书中的工作表名。
    pub sheet_name: String,
    pub layout_id: String,
    pub header: PageHeader,
    pub materials: Vec<MaterialLine>,
    /// 工序标准，如《生产工艺要求》。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standard: Option<String>,
    /// 工序步骤，按顺序，不含行首编号。
    pub steps: Vec<String>,
    /// 互检项。
    pub mutual_check: Vec<String>,
    /// 自检项。
    pub self_check: Vec<String>,
    /// 注意事项。
    pub notes: Vec<String>,
    pub technical_requirements: Vec<String>,
    /// 工艺参数，如扭矩。
    pub parameters: Vec<Parameter>,
    /// 设备、工具与工装。
    pub tools: Vec<ToolLine>,
    /// 页面上的图。
    pub panels: Vec<Panel>,
    /// 指向图上位置的标注。
    pub callouts: Vec<Callout>,
    /// 本页是否用整机概览图代替局部装配图。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overview: Option<OverviewUse>,
    /// 本页是续页时的归属。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<Continuation>,
    /// 人工改写过的字段。
    pub overrides: Vec<FieldOverride>,
    pub document: DocumentInfo,
    pub signoff: Signoff,
    /// 页脚的版本记录，新版本在前。
    pub history: Vec<HistoryEntry>,
}

impl Page {
    /// 导入草稿的防护要求以最新工程师裁定为准；页眉默认值不算裁定。
    pub fn protection_decided(&self, flag: HeaderFlag) -> bool {
        let (field, value) = match flag {
            HeaderFlag::Hsf => (HeaderField::Hsf, self.header.hsf),
            HeaderFlag::Esd => (HeaderField::Esd, self.header.esd),
            HeaderFlag::KeyStation => return true,
        };
        self.overrides
            .iter()
            .rev()
            .find(|o| o.field == FieldRef::Header { field } && o.basis.kind == SourceKind::Engineer)
            .is_some_and(|o| match o.after.trim() {
                "勾选" | "true" => value,
                "未勾选" | "false" => !value,
                _ => false,
            })
    }
}

/// 页眉。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PageHeader {
    /// 产品名称及型号，按页面原样。
    pub product: String,
    pub operation_code: String,
    pub operation_name: String,
    /// 是否有有害物质管控要求。
    pub hsf: bool,
    /// 是否需要静电防护。
    pub esd: bool,
    pub key_station: bool,
}

/// 物料表的一行。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct MaterialLine {
    /// 页面上的序号。
    pub seq: u32,
    /// 物料编号；预制件复述时是对应工序号。
    pub part_no: String,
    pub name: String,
    pub role: MaterialRole,
    /// 本工序用量。
    pub qty_page: Quantity,
    /// 整机用量，同一物料分在多道工序时与本工序用量不同。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qty_product: Option<Quantity>,
    /// 对应的三维装配实例路径。
    pub occurrences: Vec<String>,
    pub sources: Vec<Source>,
}

/// 物料在本工序中的身份。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum MaterialRole {
    /// 本工序直接装入的零件。
    Direct,
    /// 前道预制工序做好的组件，在本工序整件装入。
    Restated { from_operation: String },
    /// 胶、清洁剂等耗材。
    Consumable,
    /// 有料号但没有三维实体的物料，如标签。
    NonGeometric,
}

/// 用量。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum Quantity {
    /// 按件计数。
    Count { value: u32 },
    /// 按计量单位，如胶 0.5 g。
    Measured { value: f64, unit: String },
    /// 适量。
    AsNeeded,
}

/// 工艺参数。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Parameter {
    /// 参数名，按页面原样，如“螺钉M3系列”。
    pub name: String,
    /// 值及公差，如“16.5±0.5”。
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    pub sources: Vec<Source>,
    /// 沿用自另一道工序时，记该工序号。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited_from: Option<String>,
}

/// 工具表的一行。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ToolLine {
    pub seq: u32,
    /// 按页面原样，含规格或工装图号。
    pub name: String,
    /// 母版写“若干”的工具记为适量。
    pub qty: Quantity,
    /// 对应公司库中的工具。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_id: Option<String>,
}

/// 页面上的一张图。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Panel {
    pub id: String,
    pub view_id: String,
    /// 图片文件，相对项目目录。
    pub image: String,
    /// 在工作表上的位置。
    pub rect: Rect,
}

impl Panel {
    pub const ARCHIVED_PNG_DIRECTORY: &str = "media/";
    pub const ARCHIVED_PNG_EXTENSION: &str = ".png";
    pub const ARCHIVED_PNG_DIGEST_LEN: usize = 16;

    /// Studio 按 SHA-256 前缀归档的配图。普通旧图片没有可核对的摘要。
    pub fn archived_image_digest(&self) -> Option<&str> {
        let prefix = self
            .image
            .strip_prefix(Self::ARCHIVED_PNG_DIRECTORY)?
            .strip_suffix(Self::ARCHIVED_PNG_EXTENSION)?;
        (prefix.len() == Self::ARCHIVED_PNG_DIGEST_LEN
            && prefix
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        .then_some(prefix)
    }
}

/// 标注框及其指针。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Callout {
    pub id: String,
    pub panel_id: String,
    pub text: String,
    /// 标注框在工作表上的位置。
    pub rect: Rect,
    /// 指针尖端在工作表上的位置。
    pub tip: Point,
    /// 指针指向的三维锚点。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_id: Option<String>,
}

/// 工作表上的矩形，单位 EMU（1 mm = 36000 EMU），原点在工作表左上角。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub cx: i32,
    pub cy: i32,
}

/// 工作表上的点，单位 EMU。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// 整机概览图的使用情况。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum OverviewUse {
    /// 这类页面本来就用概览图。
    Allowed,
    /// 本应有局部装配图，但还没有足够依据生成。
    MissingLocalView { reason: String },
}

/// 续页的归属。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Continuation {
    /// 主页的页面 ID。
    pub parent_page: String,
    /// 续页只放图，文字都在主页。
    pub image_only: bool,
    pub basis: Source,
}

/// 一次人工改写。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FieldOverride {
    pub field: FieldRef,
    pub before: String,
    pub after: String,
    pub basis: Source,
    /// 改写生效的修订号。
    pub revision: u32,
}

/// 页脚的文件信息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DocumentInfo {
    /// 文件号。
    pub number: String,
    /// 模板号。
    pub template_no: String,
    /// 本页页码。
    pub page: u32,
    /// 本工序的总页数。
    pub pages: u32,
}

/// 页脚的签核栏，填写人名。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Signoff {
    /// 拟制。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drafter: Option<String>,
    /// 初审。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    /// 复审。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rechecker: Option<String>,
    /// 批准。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approver: Option<String>,
}

/// 版本记录的一行。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HistoryEntry {
    pub version: String,
    pub description: String,
    /// 日期，按页面原样。
    pub date: String,
}
