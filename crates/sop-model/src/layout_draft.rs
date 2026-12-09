use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{HeaderFlag, Layout, Orientation, Paper, Rect, SheetGrid, SheetKind, StoredFile};

/// 绘图形状的种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ShapeKind {
    Picture,
    Shape,
    Group,
    Other,
}

/// 有文字的单元格。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PreviewCell {
    pub cell: String,
    pub text: String,
}

/// 工作表绘图里的一个形状。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct PreviewShape {
    /// 绘图里的形状编号（`cNvPr` 的 `id`）。
    pub id: u32,
    pub name: String,
    pub kind: ShapeKind,
    /// 在工作表上的位置，EMU；读不出锚点时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<Rect>,
    /// 覆盖的单元格区域，如 `P9:AD36`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
    /// 纯色填充，RRGGBB。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    pub text: String,
}

/// 按 Studio 读到的样子交给界面画出的一张工作表。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct SheetPreview {
    pub sheet: String,
    /// 工作簿登记的打印区域，如 `A1:AD47`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub print_area: Option<String>,
    /// 页面设置里的纸张；不是 A3、A4 时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper: Option<Paper>,
    pub orientation: Orientation,
    /// 画出的范围：从 A1 到打印区域的右下角；没有打印区域时到用到的最右下角。
    pub area: String,
    /// `area` 内的列宽和行高。
    pub grid: SheetGrid,
    /// 合并区，如 `B3:D3`。
    pub merges: Vec<String>,
    pub cells: Vec<PreviewCell>,
    pub shapes: Vec<PreviewShape>,
}

/// 草稿里指认的一个勾选框。写入公司库时按标志和取值命名，再登记到版式。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DraftCheckbox {
    /// 原件里这个勾选框的形状编号。
    pub shape_id: u32,
    pub flag: HeaderFlag,
    pub value: bool,
    /// 选中时的填充色，RRGGBB。
    pub checked_fill: String,
    /// 未选中时的填充色，RRGGBB。
    pub unchecked_fill: String,
}

/// 草稿写入公司库的记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DraftCommit {
    pub layout_id: String,
    /// 写入的工程师。
    pub by: String,
    pub at: String,
}

/// 从一份成品 SOP 新建版式的草稿。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct LayoutDraft {
    pub id: String,
    /// 原件的文件名。
    pub file_name: String,
    /// 原件，按内容存在公司库目录下，路径相对公司库根目录。
    pub source: StoredFile,
    /// 原件里的全部工作表。
    pub sheets: Vec<String>,
    /// 作为版式来源的工作表。
    pub sheet: String,
    /// 正在编的版式。勾选框在 `checkboxes` 里指认，写入时再登记；母版文件写入时确定。
    pub layout: Layout,
    pub checkboxes: Vec<DraftCheckbox>,
    /// 这张工作表对得上的已有版式编号。
    pub matches: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
    /// 已写入公司库时的记录；写入后草稿不能再改。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub committed: Option<DraftCommit>,
}

/// 保存版式草稿。换了工作表时按新表重新预填；网格总由原件和数字宽度重算。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LayoutDraftUpdate {
    pub sheet: String,
    pub layout: Layout,
    pub checkboxes: Vec<DraftCheckbox>,
}

/// 版式草稿里的一处问题。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct LayoutIssue {
    /// 出问题的单元格或区域，如 `D4`、`P9:AD36`；不对应位置时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    pub message: String,
}

/// 版式草稿的检查结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct LayoutCheck {
    pub issues: Vec<LayoutIssue>,
    /// 母版里要删掉的形状编号：压到放图区域、又不是勾选框的图片和形状。
    pub removed: Vec<u32>,
    /// 抽出的空白母版；有问题时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<SheetPreview>,
}

/// 工作簿里的一张工作表像不像成品 SOP。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct RecognizedSheet {
    pub name: String,
    /// 有图片也有合并区，按作业指导书处理。
    pub sop: bool,
    /// 打印区域和字段格对得上的已有版式编号。
    pub matches: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classification: Option<ReferenceSheetClassification>,
}

/// 参考工作表在原件中的明确声明，不是项目工序的确认或分配。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "basis",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum ReferenceSheetClassification {
    /// 从原件当前工作表范围的 SOP_SheetRole 命名常量读出。
    Declared {
        sheet_kind: SheetKind,
    },
    /// 没有已知的明确声明；外观和页签名不能证明用途。
    NotDeclared,
    /// 声明重复、不是支持的常量或无法识读。
    InvalidDeclaration,
    UnreadableSheet,
}

/// 拖入的工作簿逐张工作表的识别结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct WorkbookRecognition {
    pub sheets: Vec<RecognizedSheet>,
}

/// 换母版时可指认为勾选框的形状。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ShapeChoice {
    pub id: u32,
    pub name: String,
    /// 左上角所在的单元格。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    pub solid_fill: bool,
}

/// 换母版前核对已有版式登记的勾选框。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TemplateShapes {
    /// 版式登记的勾选框形状名。
    pub required: Vec<String>,
    /// 原件里没有找到、或找到不止一个、或没有纯色填充的勾选框。
    pub missing: Vec<String>,
    pub candidates: Vec<ShapeChoice>,
}

/// 把原件里的一个形状当作版式登记的某个勾选框。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ShapeMapping {
    pub id: u32,
    /// 版式登记的勾选框形状名。
    pub target: String,
}

/// 用草稿的原件给已有版式换母版。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TemplateReplace {
    pub layout_id: String,
    pub mapping: Vec<ShapeMapping>,
}
