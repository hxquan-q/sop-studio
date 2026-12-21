use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// 公司通用库：跨产品复用的版式、标准、工具、步骤用语、标准件与耗材。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CompanyLibrary {
    pub layouts: Vec<Layout>,
    pub standards: Vec<Standard>,
    pub tools: Vec<Tool>,
    pub step_phrases: Vec<StepPhrase>,
    pub standard_parts: Vec<StandardPart>,
    pub consumables: Vec<Consumable>,
}

/// 作业指导书版式，对应一份受控 XLSX 母版。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Layout {
    pub id: String,
    pub name: String,
    /// 母版文件，相对公司库根目录。
    pub template_file: String,
    /// 模板号，印在页脚。
    pub template_no: String,
    pub paper: Paper,
    pub orientation: Orientation,
    /// 受管内容在工作表上的位置与写法。
    pub map: SheetMap,
}

/// 母版工作表的受管区域。母版里其余内容（静态文字、样式、打印设置、固定插图）原样保留。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct SheetMap {
    pub grid: SheetGrid,
    /// 打印区域，如 `A1:AD47`。
    pub print_area: String,
    /// 单值字段所在的单元格。
    pub fields: Vec<CellField>,
    /// 母版步骤区的印刷容量；旧版式未登记时保留历史步骤格写法。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps_capacity: Option<StepCapacity>,
    pub materials: TableMap,
    pub tools: TableMap,
    /// 版本记录。
    pub history: TableMap,
    /// 页眉的勾选框形状。
    pub checkboxes: Vec<CheckboxMap>,
    /// 放图的区域，如 `P9:AD36`。
    pub panel_slots: Vec<String>,
    pub formats: TextFormats,
    pub callout_style: CalloutStyle,
}

/// 步骤文字在受控模板中的可印刷容量。行数包含自动折行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StepCapacity {
    /// 步骤格（含合并区域）的范围，用来核对返稿有无裁切。
    pub range: String,
    /// 每行可印刷的半角字宽单位；全角文字使用两单位。
    pub columns: u32,
    pub rows: u32,
}

/// 母版的行列尺寸，单位 EMU。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SheetGrid {
    /// 默认字体的数字宽度，像素；列宽字符数按它换算成 EMU。
    pub max_digit_width_px: u32,
    pub columns_emu: Vec<i32>,
    pub rows_emu: Vec<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CellField {
    pub field: SheetField,
    /// 单元格引用，如 `D4`。
    pub cell: String,
}

/// 写入单个单元格的页面字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SheetField {
    Product,
    OperationName,
    OperationCode,
    Standard,
    Steps,
    MutualCheck,
    SelfCheck,
    Notes,
    TechnicalRequirements,
    Parameters,
    DocumentNumber,
    Drafter,
    Reviewer,
    Rechecker,
    Approver,
    TemplateNo,
    PageOf,
}

/// 逐行填写的表格。序号列是母版静态内容，第 n 行内容写在第 n 个槽位。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TableMap {
    /// 每组的首行行号（从 1 起）。
    pub first_row: u32,
    /// 每组的行数。
    pub rows: u32,
    /// 自下而上编号时为真，即第 1 个槽位在 `first_row + rows - 1` 行。
    pub bottom_up: bool,
    /// 各组的列，前一组填满再用下一组。
    pub groups: Vec<Vec<ColumnMap>>,
}

impl TableMap {
    pub fn capacity(&self) -> u32 {
        self.rows.saturating_mul(self.groups.len() as u32)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ColumnMap {
    pub attr: TableColumn,
    /// 列字母，如 `Q`。
    pub column: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TableColumn {
    PartNo,
    Name,
    Qty,
    Version,
    Description,
    Date,
}

/// 页眉的勾选框：填充为选中色表示 `flag` 取 `value`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CheckboxMap {
    /// 形状名。
    pub shape: String,
    pub flag: HeaderFlag,
    pub value: bool,
    /// 选中时的填充色，RRGGBB。
    pub checked_fill: String,
    /// 未选中时的填充色，RRGGBB。
    pub unchecked_fill: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum HeaderFlag {
    Hsf,
    Esd,
    KeyStation,
}

/// 字段的文字写法，`{name}` 是占位。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TextFormats {
    /// 多条文字的每一条，如 `{n}、{text}`；各条之间换行。
    pub item: String,
    /// 一项工艺参数，如 `{name}：\n{value}{unit}`；各项之间换行。
    pub parameter: String,
    pub standard: String,
    pub template_no: String,
    pub page_of: String,
    /// 预制件复述行的料号栏，如 `【{fromOperation}】`。
    pub restated_part_no: String,
    /// 适量时数量栏的文字。
    pub as_needed: String,
}

/// 标注框的外观。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CalloutStyle {
    /// 填充色，RRGGBB。
    pub fill: String,
    pub line: String,
    /// 线宽，EMU。
    pub line_width: i32,
    pub text_color: String,
    /// 字号，百分之一磅。
    pub font_size: u32,
    pub bold: bool,
    /// 东亚字体。
    pub east_asian_font: String,
    pub latin_font: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Paper {
    A3,
    A4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Orientation {
    Landscape,
    Portrait,
}

/// 工序标准，如《生产工艺要求》。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Standard {
    pub id: String,
    /// 受控文件编号，没有编号的内部规范留空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub title: String,
}

/// 设备、工具或工装。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Tool {
    pub id: String,
    pub name: String,
    /// 规格或型号，如批头型号。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    /// 工装图号。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing_no: Option<String>,
}

/// 可复用的步骤用语，`{name}` 形式的占位由工序填入。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StepPhrase {
    pub id: String,
    pub text: String,
    /// `text` 中出现的占位名。
    pub params: Vec<String>,
}

/// 跨产品通用的标准件，如螺钉。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct StandardPart {
    pub part_no: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
}

/// 没有几何实体的耗材，如胶、清洁剂、标签。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Consumable {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_no: Option<String>,
    pub name: String,
    /// 计量单位，如 g、ml、张。
    pub unit: String,
}
