//! 内置的 A3 横版通用版式：公司库还没有版式时，新建项目用它。
//!
//! 母版在代码里画成一张工作表，再走与从成品 SOP 建版式相同的预览、检查和抽取，
//! 所以网格、打印区域和勾选框都以写出的文件为准。

use rust_xlsxwriter::{
    Color, Format, FormatAlign, FormatBorder, Shape, ShapeFormat, ShapeLine, ShapeSolidFill,
    Workbook, Worksheet,
};
use sop_model::{
    CellField, ColumnMap, DraftCheckbox, HeaderFlag, Layout, SheetField, TableColumn, TableMap,
};

use crate::cellref::{self, CellRef};
use crate::error::{Result, WriteError};
use crate::layout_check::{check_layout, register_checkboxes};
use crate::preview::{default_callout_style, default_formats, prefill_layout, sheet_preview};
use crate::template::{SourceBook, Template, extract_template_removing};

const ID: &str = "a3-landscape";
const NAME: &str = "通用 A3 横版";
const TEMPLATE_NO: &str = "A3-L-01";

/// 版面占 A..AD 列、1..39 行，也是打印区域。
const COLUMNS: u16 = 30;
const ROWS: u32 = 39;
const PANEL_SLOT: &str = "O4:AD26";
/// rust_xlsxwriter 按默认字体换算列宽，它的数字宽是 7 像素；预览要用同一个值，网格才对得上。
const DIGIT_WIDTH_PX: u32 = 7;
const FONT: &str = "宋体";
/// `pageSetup` 的纸张代号。
const PAPER_A3: u8 = 8;
const MARGIN_INCH: f64 = 0.4;

const TABLE_FIRST_ROW: u32 = 28;
const TABLE_ROWS: u32 = 12;
const HISTORY_ROWS: u32 = 4;

const CHECKED_FILL: &str = "000000";
const UNCHECKED_FILL: &str = "FFFFFF";
/// 勾选框边长，像素（12 磅）。
const CHECKBOX_PX: u32 = 16;
/// 勾选框在格内的偏移，像素：格宽 51、高 35，方块居中。
const CHECKBOX_OFFSET: (u32, u32) = (17, 9);
/// 勾选框所在的格；对应的标签在右边一格。
const CHECKBOXES: [(HeaderFlag, &str); 3] = [
    (HeaderFlag::Hsf, "W2"),
    (HeaderFlag::Esd, "Y2"),
    (HeaderFlag::KeyStation, "AA2"),
];

const TITLE: (&str, &str) = ("A1:F2", "作业指导书");

/// 静态文字：（单格或合并区，文字）。
const LABELS: [(&str, &str); 33] = [
    ("G1:H1", "产品"),
    ("Q1:R1", "工序号"),
    ("W1:X1", "文件编号"),
    ("G2:H2", "工序名称"),
    ("Q2:R2", "页码"),
    ("X2", "HSF"),
    ("Z2", "ESD"),
    ("AB2:AD2", "关键工位"),
    ("A3:B3", "工序标准"),
    ("A4:N4", "操作步骤"),
    ("A15:N15", "技术要求"),
    ("A20:G20", "自检"),
    ("H20:N20", "互检"),
    ("A24:G24", "工艺参数"),
    ("H24:N24", "注意事项"),
    ("A27", "序号"),
    ("B27:D27", "料号"),
    ("E27:H27", "名称"),
    ("I27", "数量"),
    ("J27", "序号"),
    ("K27:M27", "料号"),
    ("N27:Q27", "名称"),
    ("R27", "数量"),
    ("S27", "序号"),
    ("T27:X27", "工具"),
    ("Y27", "数量"),
    ("Z27", "版本"),
    ("AA27:AB27", "修订说明"),
    ("AC27:AD27", "日期"),
    ("Z32:AA33", "编制"),
    ("Z34:AA35", "审核"),
    ("Z36:AA37", "复核"),
    ("Z38:AA39", "批准"),
];

/// 单值字段：（字段，合并区，是否多行）。登记合并区的左上格。
const FIELDS: [(SheetField, &str, bool); 16] = [
    (SheetField::Product, "I1:P1", false),
    (SheetField::OperationCode, "S1:V1", false),
    (SheetField::DocumentNumber, "Y1:AD1", false),
    (SheetField::OperationName, "I2:P2", false),
    (SheetField::PageOf, "S2:V2", false),
    (SheetField::Standard, "C3:AD3", true),
    (SheetField::Steps, "A5:N14", true),
    (SheetField::TechnicalRequirements, "A16:N19", true),
    (SheetField::SelfCheck, "A21:G23", true),
    (SheetField::MutualCheck, "H21:N23", true),
    (SheetField::Parameters, "A25:G26", true),
    (SheetField::Notes, "H25:N26", true),
    (SheetField::Drafter, "AB32:AD33", false),
    (SheetField::Reviewer, "AB34:AD35", false),
    (SheetField::Rechecker, "AB36:AD37", false),
    (SheetField::Approver, "AB38:AD39", false),
];

/// 表格的一组：静态序号列和它的起始序号，以及各属性占的列（首列，末列）。登记首列。
struct Group {
    seq: Option<(&'static str, u32)>,
    columns: &'static [(TableColumn, &'static str, &'static str)],
}

const MATERIALS: [Group; 2] = [
    Group {
        seq: Some(("A", 1)),
        columns: &[
            (TableColumn::PartNo, "B", "D"),
            (TableColumn::Name, "E", "H"),
            (TableColumn::Qty, "I", "I"),
        ],
    },
    Group {
        seq: Some(("J", 13)),
        columns: &[
            (TableColumn::PartNo, "K", "M"),
            (TableColumn::Name, "N", "Q"),
            (TableColumn::Qty, "R", "R"),
        ],
    },
];
const TOOLS: [Group; 1] = [Group {
    seq: Some(("S", 1)),
    columns: &[(TableColumn::Name, "T", "X"), (TableColumn::Qty, "Y", "Y")],
}];
const HISTORY: [Group; 1] = [Group {
    seq: None,
    columns: &[
        (TableColumn::Version, "Z", "Z"),
        (TableColumn::Description, "AA", "AB"),
        (TableColumn::Date, "AC", "AD"),
    ],
}];

/// rust_xlsxwriter 的行列号，都从 0 起。
fn position(at: CellRef) -> Result<(u32, u16)> {
    let col = u16::try_from(at.col).map_err(|_| WriteError::CellRef(at.to_string()))?;
    Ok((at.row - 1, col))
}

/// 往单格或合并区写文字；`text` 为空时只留样式。
fn put(sheet: &mut Worksheet, range: &str, text: &str, format: &Format) -> Result<()> {
    let (first, last) = if range.contains(':') {
        cellref::parse_range(range)?
    } else {
        let at = CellRef::parse(range)?;
        (at, at)
    };
    let (row, col) = position(first)?;
    if first == last {
        sheet.write_with_format(row, col, text, format)?;
    } else {
        let (last_row, last_col) = position(last)?;
        sheet.merge_range(row, col, last_row, last_col, text, format)?;
    }
    Ok(())
}

/// 画出表格的空行和静态序号。
fn put_table(sheet: &mut Worksheet, groups: &[Group], rows: u32, format: &Format) -> Result<()> {
    for offset in 0..rows {
        let row = TABLE_FIRST_ROW + offset;
        for group in groups {
            if let Some((column, start)) = group.seq {
                let (r, c) = position(CellRef {
                    row,
                    col: cellref::col_index(column)?,
                })?;
                sheet.write_number_with_format(r, c, start + offset, format)?;
            }
            for (_, first, last) in group.columns {
                let range = if first == last {
                    format!("{first}{row}")
                } else {
                    format!("{first}{row}:{last}{row}")
                };
                put(sheet, &range, "", format)?;
            }
        }
    }
    Ok(())
}

/// 画出母版工作表，返回工作簿字节。
fn master(sheet_name: &str) -> Result<Vec<u8>> {
    let base = Format::new()
        .set_font_name(FONT)
        .set_font_size(10)
        .set_border(FormatBorder::Thin);
    let centered = base
        .clone()
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter);
    let label = centered.clone().set_bold();
    let title = label.clone().set_font_size(16);
    let block = base
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::Top)
        .set_text_wrap();

    let mut workbook = Workbook::new();
    let sheet = workbook.add_worksheet();
    sheet.set_name(sheet_name)?;
    sheet.set_column_range_width(0, COLUMNS - 1, 6.5)?;
    for row in 0..ROWS {
        sheet.set_row_height(row, if row < 2 { 26 } else { 20 })?;
    }
    sheet
        .set_paper_size(PAPER_A3)
        .set_landscape()
        .set_margins(
            MARGIN_INCH,
            MARGIN_INCH,
            MARGIN_INCH,
            MARGIN_INCH,
            -1.0,
            -1.0,
        )
        .set_print_fit_to_pages(1, 1)
        .set_print_area(0, 0, ROWS - 1, COLUMNS - 1)?;

    put(sheet, TITLE.0, TITLE.1, &title)?;
    for (range, text) in LABELS {
        put(sheet, range, text, &label)?;
    }
    for (_, range, multiline) in FIELDS {
        put(sheet, range, "", if multiline { &block } else { &centered })?;
    }
    put(sheet, PANEL_SLOT, "", &block)?;
    put_table(sheet, &MATERIALS, TABLE_ROWS, &centered)?;
    put_table(sheet, &TOOLS, TABLE_ROWS, &centered)?;
    put_table(sheet, &HISTORY, HISTORY_ROWS, &centered)?;

    let checkbox = Shape::textbox()
        .set_width(CHECKBOX_PX)
        .set_height(CHECKBOX_PX)
        .set_format(
            &ShapeFormat::new()
                .set_solid_fill(&ShapeSolidFill::new().set_color(UNCHECKED_FILL))
                .set_line(&ShapeLine::new().set_color(Color::Black)),
        );
    for (_, cell) in CHECKBOXES {
        put(sheet, cell, "", &centered)?;
        let (row, col) = position(CellRef::parse(cell)?)?;
        sheet.insert_shape_with_offset(
            row,
            col,
            &checkbox,
            CHECKBOX_OFFSET.0,
            CHECKBOX_OFFSET.1,
        )?;
    }
    Ok(workbook.save_to_buffer()?)
}

fn table(groups: &[Group], rows: u32) -> TableMap {
    TableMap {
        first_row: TABLE_FIRST_ROW,
        rows,
        bottom_up: false,
        groups: groups
            .iter()
            .map(|g| {
                g.columns
                    .iter()
                    .map(|(attr, first, _)| ColumnMap {
                        attr: *attr,
                        column: (*first).to_owned(),
                    })
                    .collect()
            })
            .collect(),
    }
}

/// 内置通用版式和它的母版文件字节，母版里那张表叫 `template_sheet`。
/// 版式的 `template_file` 留空，由调用方按存放位置填。
pub fn builtin_layout(template_sheet: &str) -> Result<(Layout, Vec<u8>)> {
    let book = SourceBook::open(&master(template_sheet)?)?;
    let preview = sheet_preview(&book, template_sheet, Some(DIGIT_WIDTH_PX), None)?;
    let mut layout = prefill_layout(&book, &preview, default_formats(), default_callout_style())?;
    layout.id = ID.to_owned();
    layout.name = NAME.to_owned();
    layout.template_no = TEMPLATE_NO.to_owned();
    layout.map.fields = FIELDS
        .iter()
        .map(|(field, range, _)| {
            Ok(CellField {
                field: *field,
                cell: cellref::parse_range(range)?.0.to_string(),
            })
        })
        .collect::<Result<_>>()?;
    layout.map.materials = table(&MATERIALS, TABLE_ROWS);
    layout.map.tools = table(&TOOLS, TABLE_ROWS);
    layout.map.history = table(&HISTORY, HISTORY_ROWS);
    layout.map.panel_slots = vec![PANEL_SLOT.to_owned()];

    let checkboxes = CHECKBOXES
        .iter()
        .map(|(flag, cell)| {
            let inside = format!("{cell}:{cell}");
            let shape = preview
                .shapes
                .iter()
                .find(|s| s.range.as_deref() == Some(inside.as_str()))
                .ok_or_else(|| {
                    WriteError::Template(format!("内置母版的 {cell} 格里没有勾选框形状"))
                })?;
            Ok(DraftCheckbox {
                shape_id: shape.id,
                flag: *flag,
                value: true,
                checked_fill: CHECKED_FILL.to_owned(),
                unchecked_fill: UNCHECKED_FILL.to_owned(),
            })
        })
        .collect::<Result<Vec<_>>>()?;

    let issues = check_layout(&layout, &checkboxes, &preview, &[]);
    if !issues.is_empty() {
        let issues: Vec<String> = issues
            .iter()
            .map(|i| match &i.at {
                Some(at) => format!("{at}：{}", i.message),
                None => i.message.clone(),
            })
            .collect();
        return Err(WriteError::Template(format!(
            "内置版式没有通过检查：{}",
            issues.join("；")
        )));
    }
    let (mut layout, mapping) = register_checkboxes(&layout, &checkboxes);
    let template = extract_template_removing(&book, template_sheet, &layout, &mapping, &[])?;
    layout.map.steps_capacity = template.step_capacity(&layout)?;
    let bytes = template.to_package(template_sheet, &layout)?.to_bytes()?;
    Template::open(&bytes)?;
    Ok((layout, bytes))
}
