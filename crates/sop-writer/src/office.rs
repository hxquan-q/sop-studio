//! 内存中的 Word 与 Excel 编解码。
//!
//! `read_docx` 只读包内的主文档 XML，不解析外部关系；解压、XML 深度、输出行数和
//! 文本量都有上限。`write_docx` 和 `write_xlsx` 只写基础 OOXML，不带外链与宏。

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};

use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::events::{BytesRef, BytesStart, Event};
use rust_xlsxwriter::{Color, Format, FormatAlign, FormatBorder, Workbook, XlsxError};
use zip::ZipArchive;

use crate::error::{Result, WriteError};
use crate::package::Package;
use crate::xml;

/// Excel 单元格。
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Text(String),
    Number(f64),
    Boolean(bool),
    Empty,
}

/// 一张工作表，`rows` 按行保存单元格，空单元格也保留在原来的行列位置。
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub name: String,
    pub rows: Vec<Vec<Cell>>,
}

const MAX_PART_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 4096;
const MAX_ENTRY_NAME_LEN: usize = 512;
const MAX_XML_DEPTH: usize = 128;
const MAX_XML_NODES: usize = 500_000;

const MAX_DOCX_READ_ROWS: usize = 200_000;
const MAX_DOCX_READ_COLS: usize = 256;
const MAX_DOCX_READ_CELLS: usize = 1_000_000;
const MAX_DOCX_READ_TEXT_BYTES: usize = 8 * 1024 * 1024;

const MAX_DOCX_WRITE_ROWS: usize = 100_000;
const MAX_DOCX_WRITE_COLS: usize = 63;
const MAX_DOCX_WRITE_CELLS: usize = 500_000;
const MAX_DOCX_WRITE_TEXT_BYTES: usize = 8 * 1024 * 1024;
const MAX_PARAGRAPH_UTF16: usize = 32_767;

const MAX_SHEETS: usize = 255;
const MAX_EXCEL_ROWS: usize = 1_048_576;
const MAX_EXCEL_COLS: usize = 16_384;
const MAX_XLSX_CELLS: usize = 2_000_000;
const MAX_XLSX_TEXT_BYTES: usize = 16 * 1024 * 1024;
const MAX_XLSX_CELL_UTF16: usize = 32_767;

const DOCX_MAIN_CT: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const DRAFT_MARK: &str = "【草稿】";

const DOCX_CONTENT_TYPES: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
    "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">",
    "<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>",
    "<Default Extension=\"xml\" ContentType=\"application/xml\"/>",
    "<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>",
    "<Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>",
    "<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>",
    "</Types>"
);

const DOCX_ROOT_RELS: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
    "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>",
    "<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>",
    "</Relationships>"
);

const DOCX_DOCUMENT_RELS: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
    "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
    "</Relationships>"
);

const DOCX_STYLES: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
    "<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
    "<w:docDefaults>",
    "<w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:eastAsia=\"宋体\" w:cs=\"Times New Roman\"/>",
    "<w:sz w:val=\"21\"/><w:szCs w:val=\"21\"/><w:lang w:val=\"en-US\" w:eastAsia=\"zh-CN\"/></w:rPr></w:rPrDefault>",
    "<w:pPrDefault><w:pPr><w:spacing w:after=\"120\" w:line=\"360\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault>",
    "</w:docDefaults>",
    "<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/>",
    "<w:pPr><w:spacing w:after=\"120\" w:line=\"360\" w:lineRule=\"auto\"/></w:pPr>",
    "<w:rPr><w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:eastAsia=\"宋体\" w:cs=\"Times New Roman\"/><w:sz w:val=\"21\"/><w:szCs w:val=\"21\"/></w:rPr></w:style>",
    "<w:style w:type=\"paragraph\" w:styleId=\"Title\"><w:name w:val=\"Title\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/>",
    "<w:pPr><w:jc w:val=\"center\"/><w:spacing w:before=\"240\" w:after=\"240\"/></w:pPr>",
    "<w:rPr><w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:eastAsia=\"黑体\" w:cs=\"Times New Roman\"/><w:b/><w:sz w:val=\"36\"/><w:szCs w:val=\"36\"/></w:rPr></w:style>",
    "<w:style w:type=\"paragraph\" w:styleId=\"DraftMark\"><w:name w:val=\"DraftMark\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/>",
    "<w:pPr><w:jc w:val=\"right\"/><w:spacing w:after=\"60\"/></w:pPr>",
    "<w:rPr><w:b/><w:color w:val=\"C00000\"/><w:sz w:val=\"21\"/><w:szCs w:val=\"21\"/></w:rPr></w:style>",
    "</w:styles>"
);

/// 读取 DOCX 正文：段落各占一行一列，表格按行按列展开。
///
/// 只接受 Word 主文档内容类型；拒绝 DTD、未知实体、目录穿越、重复部件、
/// 外部主文档关系和超出解压限额的包。
pub fn read_docx(bytes: &[u8]) -> Result<Vec<Vec<String>>> {
    if bytes.is_empty() {
        return Err(WriteError::Xml("DOCX 内容为空".into()));
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    validate_entries(&mut archive)?;
    let mut budget = 0u64;

    let content_types_data = read_part(&mut archive, "[Content_Types].xml", &mut budget)?;
    let content_types = parse_content_types(&content_types_data)?;

    let root_rels_data = read_part(&mut archive, "_rels/.rels", &mut budget)?;
    let root_rels = parse_relationships(decode_xml(&root_rels_data, "_rels/.rels")?)?;
    let main_rel = root_rels
        .iter()
        .find(|r| r.rel_type.ends_with("/officeDocument"))
        .ok_or_else(|| WriteError::Template("DOCX 缺少 officeDocument 关系".into()))?;
    if main_rel.external {
        return Err(WriteError::Template(
            "DOCX 主文档关系不能指向外部资源".into(),
        ));
    }
    let main_part = resolve_part_target("", &main_rel.target)?;
    let content_type = content_types
        .by_part
        .get(&main_part)
        .map(String::as_str)
        .or_else(|| {
            let ext = main_part
                .rsplit_once('.')
                .map(|(_, e)| e.to_ascii_lowercase())?;
            content_types.defaults.get(&ext).map(String::as_str)
        });
    let Some(content_type) = content_type else {
        return Err(WriteError::Template(format!(
            "DOCX 没有声明主文档 {main_part} 的内容类型"
        )));
    };
    if content_type != DOCX_MAIN_CT {
        return Err(WriteError::Template(format!(
            "不是 Word 文档：主文档 {main_part} 的内容类型为 {content_type}"
        )));
    }

    let document_data = read_part(&mut archive, &main_part, &mut budget)?;
    let document_xml = decode_xml(&document_data, &main_part)?;
    let document = parse_xml_tree(document_xml, "document")?;
    extract_docx_rows(&document)
}

/// 写出带草稿标记的原生 DOCX：标题、段落和表格都可继续在 Word 中编辑。
pub fn write_docx(
    title: &str,
    paragraphs: &[String],
    tables: &[Vec<Vec<String>>],
) -> Result<Vec<u8>> {
    validate_docx_input(title, paragraphs, tables)?;
    let document_xml = build_document_xml(title, paragraphs, tables);
    let core_xml = format!(
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
            "<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" ",
            "xmlns:dc=\"http://purl.org/dc/elements/1.1/\">",
            "<dc:title>{}</dc:title><dc:creator>草稿</dc:creator><dc:description>草稿，尚未签署</dc:description>",
            "</cp:coreProperties>"
        ),
        xml::escape_text(title)
    );
    let mut package = Package::new();
    package.set(
        "[Content_Types].xml",
        DOCX_CONTENT_TYPES.as_bytes().to_vec(),
    );
    package.set("_rels/.rels", DOCX_ROOT_RELS.as_bytes().to_vec());
    package.set("docProps/core.xml", core_xml.into_bytes());
    package.set("word/document.xml", document_xml.into_bytes());
    package.set(
        "word/_rels/document.xml.rels",
        DOCX_DOCUMENT_RELS.as_bytes().to_vec(),
    );
    package.set("word/styles.xml", DOCX_STYLES.as_bytes().to_vec());
    package.to_bytes()
}

/// 写出 XLSX：每个 `Sheet` 一张工作表，首行加粗着色，列宽按内容估算，
/// 页眉页脚带草稿标记。文本始终按字符串写出，前导等号不会变成公式。
pub fn write_xlsx(sheets: &[Sheet]) -> Result<Vec<u8>> {
    validate_sheets(sheets)?;
    let header_format = Format::new()
        .set_bold()
        .set_font_name("等线")
        .set_font_size(11)
        .set_font_color(Color::RGB(0x1F2937))
        .set_background_color(Color::RGB(0xD9E2F3))
        .set_border(FormatBorder::Thin)
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter);

    let mut workbook = Workbook::new();
    for sheet in sheets {
        let worksheet = workbook.add_worksheet();
        worksheet
            .set_name(sheet.name.clone())
            .map_err(|e| WriteError::InvalidPage(format!("工作表名无效：{e}")))?;
        worksheet.set_header(format!("&C{DRAFT_MARK}"));
        worksheet.set_footer("&C第 &P 页 / 共 &N 页");

        let max_cols = sheet.rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut widths = vec![0usize; max_cols];
        for (row_index, row) in sheet.rows.iter().enumerate() {
            let is_header = row_index == 0;
            let row_num = row_index as u32;
            for (col_index, cell) in row.iter().enumerate() {
                let col_num = col_index as u16;
                if let Some(slot) = widths.get_mut(col_index) {
                    let w = cell_display_width(cell);
                    if w > *slot {
                        *slot = w;
                    }
                }
                match cell {
                    Cell::Empty => {
                        if is_header {
                            worksheet
                                .write_blank(row_num, col_num, &header_format)
                                .map_err(xlsx_error)?;
                        }
                    }
                    Cell::Text(text) => {
                        if text.is_empty() {
                            if is_header {
                                worksheet
                                    .write_blank(row_num, col_num, &header_format)
                                    .map_err(xlsx_error)?;
                            }
                        } else if is_header {
                            worksheet
                                .write_string_with_format(
                                    row_num,
                                    col_num,
                                    text.clone(),
                                    &header_format,
                                )
                                .map_err(xlsx_error)?;
                        } else {
                            worksheet
                                .write_string(row_num, col_num, text.clone())
                                .map_err(xlsx_error)?;
                        }
                    }
                    Cell::Number(number) => {
                        if is_header {
                            worksheet
                                .write_number_with_format(row_num, col_num, *number, &header_format)
                                .map_err(xlsx_error)?;
                        } else {
                            worksheet
                                .write_number(row_num, col_num, *number)
                                .map_err(xlsx_error)?;
                        }
                    }
                    Cell::Boolean(value) => {
                        if is_header {
                            worksheet
                                .write_boolean_with_format(row_num, col_num, *value, &header_format)
                                .map_err(xlsx_error)?;
                        } else {
                            worksheet
                                .write_boolean(row_num, col_num, *value)
                                .map_err(xlsx_error)?;
                        }
                    }
                }
            }
        }
        for (col_index, display_width) in widths.iter().enumerate() {
            if *display_width == 0 {
                continue;
            }
            let width = (*display_width as f64 + 2.0).clamp(8.0, 60.0);
            worksheet
                .set_column_width(col_index as u16, width)
                .map_err(xlsx_error)?;
        }
        if !sheet.rows.is_empty() && max_cols > 0 {
            worksheet.set_row_height(0, 22.0).map_err(xlsx_error)?;
        }
    }
    workbook
        .save_to_buffer()
        .map_err(|e| WriteError::InvalidPage(format!("生成 XLSX 失败：{e}")))
}

fn xlsx_error(error: XlsxError) -> WriteError {
    WriteError::InvalidPage(format!("写入 XLSX 失败：{error}"))
}

fn validate_sheets(sheets: &[Sheet]) -> Result<()> {
    if sheets.is_empty() {
        return Err(WriteError::InvalidPage("至少需要一个工作表".into()));
    }
    if sheets.len() > MAX_SHEETS {
        return Err(WriteError::InvalidPage(format!(
            "工作表数量超过上限 {MAX_SHEETS}"
        )));
    }
    let mut names = BTreeSet::new();
    let mut cells = 0usize;
    let mut text_bytes = 0usize;
    for sheet in sheets {
        validate_sheet_name(&sheet.name)?;
        if !names.insert(sheet.name.to_lowercase()) {
            return Err(WriteError::InvalidPage(format!(
                "工作表名称重复：{}",
                sheet.name
            )));
        }
        if sheet.rows.len() > MAX_EXCEL_ROWS {
            return Err(WriteError::InvalidPage(format!(
                "工作表“{}”超过 Excel 最多 {MAX_EXCEL_ROWS} 行",
                sheet.name
            )));
        }
        for (row_index, row) in sheet.rows.iter().enumerate() {
            if row.len() > MAX_EXCEL_COLS {
                return Err(WriteError::InvalidPage(format!(
                    "工作表“{}”第 {} 行超过 Excel 最多 {MAX_EXCEL_COLS} 列",
                    sheet.name,
                    row_index + 1
                )));
            }
            cells = cells.saturating_add(row.len());
            if cells > MAX_XLSX_CELLS {
                return Err(WriteError::InvalidPage(format!(
                    "工作簿单元格超过上限 {MAX_XLSX_CELLS}"
                )));
            }
            for cell in row {
                match cell {
                    Cell::Text(text) => {
                        let units: usize = text.chars().map(char::len_utf16).sum();
                        if units > MAX_XLSX_CELL_UTF16 {
                            return Err(WriteError::InvalidPage(format!(
                                "工作表“{}”第 {} 行有单元格超过 Excel 单格 {MAX_XLSX_CELL_UTF16} 字符限制",
                                sheet.name,
                                row_index + 1
                            )));
                        }
                        text_bytes = text_bytes.saturating_add(text.len());
                        if text_bytes > MAX_XLSX_TEXT_BYTES {
                            return Err(WriteError::InvalidPage(format!(
                                "工作簿文本超过上限 {MAX_XLSX_TEXT_BYTES} 字节"
                            )));
                        }
                    }
                    Cell::Number(number) => {
                        if !number.is_finite() {
                            return Err(WriteError::InvalidPage(format!(
                                "工作表“{}”第 {} 行含非法数字 {number}",
                                sheet.name,
                                row_index + 1
                            )));
                        }
                    }
                    Cell::Boolean(_) | Cell::Empty => {}
                }
            }
        }
    }
    Ok(())
}

fn validate_sheet_name(name: &str) -> Result<()> {
    if name.is_empty() {
        return Err(WriteError::InvalidPage("工作表名称不能为空".into()));
    }
    if name.encode_utf16().count() > 31 {
        return Err(WriteError::InvalidPage(format!(
            "工作表名称“{name}”超过 31 个字符"
        )));
    }
    if name
        .chars()
        .any(|c| matches!(c, '*' | '?' | ':' | '[' | ']' | '\\' | '/' | '\0') || c.is_control())
    {
        return Err(WriteError::InvalidPage(format!(
            "工作表名称“{name}”包含非法字符"
        )));
    }
    if name.starts_with('\'') || name.ends_with('\'') {
        return Err(WriteError::InvalidPage(format!(
            "工作表名称“{name}”不能以单引号开头或结尾"
        )));
    }
    Ok(())
}

fn cell_display_width(cell: &Cell) -> usize {
    match cell {
        Cell::Text(text) => text
            .split(['\n', '\r'])
            .map(|line| {
                line.chars()
                    .map(|c| {
                        if c == '\t' {
                            4
                        } else if is_wide_char(c) {
                            2
                        } else {
                            1
                        }
                    })
                    .sum::<usize>()
            })
            .max()
            .unwrap_or(0),
        Cell::Number(number) => number.to_string().chars().count(),
        Cell::Boolean(value) => {
            if *value {
                4
            } else {
                5
            }
        }
        Cell::Empty => 0,
    }
}

fn is_wide_char(c: char) -> bool {
    matches!(
        c as u32,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x3FFFD
    )
}

fn validate_docx_input(
    title: &str,
    paragraphs: &[String],
    tables: &[Vec<Vec<String>>],
) -> Result<()> {
    let mut rows = 2usize;
    let mut cells = 0usize;
    let mut text_bytes = 0usize;
    check_docx_text(title, "标题")?;
    text_bytes += title.len();
    for (index, paragraph) in paragraphs.iter().enumerate() {
        check_docx_text(paragraph, &format!("段落 {}", index + 1))?;
        text_bytes += paragraph.len();
    }
    rows += paragraphs.len();
    if rows > MAX_DOCX_WRITE_ROWS {
        return Err(WriteError::Xml(format!(
            "文档行数超过上限 {MAX_DOCX_WRITE_ROWS}"
        )));
    }
    for (table_index, table) in tables.iter().enumerate() {
        let cols = table.iter().map(Vec::len).max().unwrap_or(0);
        if cols == 0 {
            continue;
        }
        if cols > MAX_DOCX_WRITE_COLS {
            return Err(WriteError::Xml(format!(
                "第 {} 个表格有 {cols} 列，超过 Word 表格最多 {MAX_DOCX_WRITE_COLS} 列",
                table_index + 1
            )));
        }
        rows = rows.saturating_add(table.len());
        if rows > MAX_DOCX_WRITE_ROWS {
            return Err(WriteError::Xml(format!(
                "文档行数超过上限 {MAX_DOCX_WRITE_ROWS}"
            )));
        }
        cells = cells.saturating_add(table.len().saturating_mul(cols));
        if cells > MAX_DOCX_WRITE_CELLS {
            return Err(WriteError::Xml(format!(
                "文档表格单元格超过上限 {MAX_DOCX_WRITE_CELLS}"
            )));
        }
        for (row_index, row) in table.iter().enumerate() {
            for (col_index, cell) in row.iter().enumerate() {
                check_docx_text(
                    cell,
                    &format!(
                        "第 {} 个表格第 {} 行第 {} 列",
                        table_index + 1,
                        row_index + 1,
                        col_index + 1
                    ),
                )?;
                text_bytes = text_bytes.saturating_add(cell.len());
            }
        }
    }
    if text_bytes > MAX_DOCX_WRITE_TEXT_BYTES {
        return Err(WriteError::Xml(format!(
            "文档文本超过上限 {MAX_DOCX_WRITE_TEXT_BYTES} 字节"
        )));
    }
    Ok(())
}

fn check_docx_text(text: &str, what: &str) -> Result<()> {
    let mut units = 0usize;
    for ch in text.chars() {
        if !is_xml_char(ch) {
            return Err(WriteError::Xml(format!(
                "{what}包含 Word 无法表示的字符 U+{:04X}",
                ch as u32
            )));
        }
        units += ch.len_utf16();
        if units > MAX_PARAGRAPH_UTF16 {
            return Err(WriteError::Xml(format!(
                "{what}超过单段 {MAX_PARAGRAPH_UTF16} 字符限制"
            )));
        }
    }
    Ok(())
}

fn is_xml_char(c: char) -> bool {
    matches!(
        c,
        '\u{9}'
            | '\u{A}'
            | '\u{D}'
            | '\u{20}'..='\u{D7FF}'
            | '\u{E000}'..='\u{FFFD}'
            | '\u{10000}'..='\u{10FFFF}'
    )
}

fn build_document_xml(title: &str, paragraphs: &[String], tables: &[Vec<Vec<String>>]) -> String {
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    out.push_str(
        "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>",
    );
    out.push_str(
        "<w:p><w:pPr><w:pStyle w:val=\"DraftMark\"/></w:pPr><w:r><w:t>【草稿】</w:t></w:r></w:p>",
    );
    out.push_str("<w:p><w:pPr><w:pStyle w:val=\"Title\"/></w:pPr>");
    push_run(&mut out, title, "");
    out.push_str("</w:p>");
    for paragraph in paragraphs {
        if paragraph.is_empty() {
            out.push_str("<w:p/>");
        } else {
            out.push_str("<w:p>");
            push_run(&mut out, paragraph, "");
            out.push_str("</w:p>");
        }
    }
    for table in tables {
        let cols = table.iter().map(Vec::len).max().unwrap_or(0);
        if cols == 0 {
            continue;
        }
        let widths = table_column_widths(cols);
        out.push_str(
            "<w:tbl><w:tblPr><w:tblW w:w=\"5000\" w:type=\"pct\"/><w:jc w:val=\"center\"/><w:tblBorders>",
        );
        for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
            out.push_str(&format!(
                "<w:{side} w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"808080\"/>"
            ));
        }
        out.push_str("</w:tblBorders><w:tblLayout w:type=\"autofit\"/></w:tblPr><w:tblGrid>");
        for width in &widths {
            out.push_str(&format!("<w:gridCol w:w=\"{width}\"/>"));
        }
        out.push_str("</w:tblGrid>");
        for (row_index, row) in table.iter().enumerate() {
            let is_header = row_index == 0;
            if is_header {
                out.push_str("<w:tr><w:trPr><w:tblHeader/></w:trPr>");
            } else {
                out.push_str("<w:tr>");
            }
            for (col_index, width) in widths.iter().enumerate() {
                let text = row.get(col_index).map(String::as_str).unwrap_or("");
                out.push_str(&format!(
                    "<w:tc><w:tcPr><w:tcW w:w=\"{width}\" w:type=\"dxa\"/>"
                ));
                if is_header {
                    out.push_str("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"D9E2F3\"/>");
                }
                out.push_str("</w:tcPr>");
                if text.is_empty() {
                    out.push_str("<w:p/>");
                } else {
                    out.push_str("<w:p>");
                    if is_header {
                        push_run(&mut out, text, "<w:rPr><w:b/></w:rPr>");
                    } else {
                        push_run(&mut out, text, "");
                    }
                    out.push_str("</w:p>");
                }
                out.push_str("</w:tc>");
            }
            out.push_str("</w:tr>");
        }
        out.push_str("</w:tbl>");
    }
    out.push_str(concat!(
        "<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/>",
        "<w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" ",
        "w:header=\"851\" w:footer=\"992\" w:gutter=\"0\"/></w:sectPr>"
    ));
    out.push_str("</w:body></w:document>");
    out
}

fn table_column_widths(cols: usize) -> Vec<usize> {
    const CONTENT_WIDTH_TWIPS: usize = 11906 - 2 * 1440;
    let base = CONTENT_WIDTH_TWIPS / cols.max(1);
    let remainder = CONTENT_WIDTH_TWIPS % cols.max(1);
    let mut widths = vec![base; cols];
    if let Some(last) = widths.last_mut() {
        *last += remainder;
    }
    widths
}

fn push_run(out: &mut String, text: &str, rpr: &str) {
    if text.is_empty() {
        return;
    }
    out.push_str("<w:r>");
    out.push_str(rpr);
    let mut segment = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                flush_text_segment(out, &mut segment);
                out.push_str("<w:br/>");
            }
            '\n' => {
                flush_text_segment(out, &mut segment);
                out.push_str("<w:br/>");
            }
            '\t' => {
                flush_text_segment(out, &mut segment);
                out.push_str("<w:tab/>");
            }
            _ => segment.push(ch),
        }
    }
    flush_text_segment(out, &mut segment);
    out.push_str("</w:r>");
}

fn flush_text_segment(out: &mut String, segment: &mut String) {
    if segment.is_empty() {
        return;
    }
    out.push_str("<w:t xml:space=\"preserve\">");
    out.push_str(&xml::escape_text(segment));
    out.push_str("</w:t>");
    segment.clear();
}

fn validate_entries(archive: &mut ZipArchive<Cursor<&[u8]>>) -> Result<()> {
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(WriteError::Template(format!(
            "DOCX 部件数量超过上限 {MAX_ZIP_ENTRIES}"
        )));
    }
    let mut seen = BTreeSet::new();
    let mut total = 0u64;
    for index in 0..archive.len() {
        let file = archive.by_index(index)?;
        let name = file.name()?.into_owned();
        validate_entry_name(&name)?;
        if file.encrypted() {
            return Err(WriteError::Template(format!("DOCX 部件 {name} 已加密")));
        }
        let size = file.size();
        if size > MAX_PART_BYTES {
            return Err(WriteError::Template(format!(
                "DOCX 部件 {name} 解压后超过大小上限"
            )));
        }
        total = total.saturating_add(size);
        if total > MAX_TOTAL_BYTES {
            return Err(WriteError::Template(format!(
                "DOCX 解压总量超过上限 {MAX_TOTAL_BYTES} 字节"
            )));
        }
        if !seen.insert(name.clone()) {
            return Err(WriteError::Template(format!("DOCX 包含重复部件 {name}")));
        }
    }
    Ok(())
}

fn validate_entry_name(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > MAX_ENTRY_NAME_LEN {
        return Err(WriteError::Template("DOCX 部件名长度非法".into()));
    }
    if name.starts_with('/')
        || name
            .chars()
            .any(|c| matches!(c, '\\' | ':' | '\0') || c.is_control())
    {
        return Err(WriteError::Template(format!(
            "DOCX 部件名包含非法路径：{name}"
        )));
    }
    let trimmed = name.strip_suffix('/').unwrap_or(name);
    if trimmed.is_empty() {
        return Err(WriteError::Template(format!("DOCX 部件名非法：{name}")));
    }
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(WriteError::Template(format!(
                "DOCX 部件名不允许目录穿越：{name}"
            )));
        }
    }
    Ok(())
}

fn read_part(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    budget: &mut u64,
) -> Result<Vec<u8>> {
    let file = archive.by_name(name).map_err(|err| match err {
        zip::result::ZipError::FileNotFound => WriteError::MissingPart(name.to_owned()),
        other => WriteError::Zip(other),
    })?;
    if file.encrypted() {
        return Err(WriteError::Template(format!("DOCX 部件 {name} 已加密")));
    }
    if file.size() > MAX_PART_BYTES {
        return Err(WriteError::Template(format!(
            "DOCX 部件 {name} 解压后超过大小上限"
        )));
    }
    let mut data = Vec::new();
    file.take(MAX_PART_BYTES + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_PART_BYTES {
        return Err(WriteError::Template(format!(
            "DOCX 部件 {name} 解压后超过大小上限"
        )));
    }
    *budget = budget.saturating_add(data.len() as u64);
    if *budget > MAX_TOTAL_BYTES {
        return Err(WriteError::Template(format!(
            "DOCX 读取总量超过上限 {MAX_TOTAL_BYTES} 字节"
        )));
    }
    Ok(data)
}

fn decode_xml<'a>(data: &'a [u8], part: &str) -> Result<&'a str> {
    let data = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data);
    if data.starts_with(&[0xFF, 0xFE]) || data.starts_with(&[0xFE, 0xFF]) {
        return Err(WriteError::Xml(format!("{part} 不支持 UTF-16 编码")));
    }
    std::str::from_utf8(data)
        .map_err(|err| WriteError::Xml(format!("{part} 不是有效的 UTF-8：{err}")))
}

struct ContentTypes {
    defaults: BTreeMap<String, String>,
    by_part: BTreeMap<String, String>,
}

fn parse_content_types(data: &[u8]) -> Result<ContentTypes> {
    let root = parse_xml_tree(decode_xml(data, "[Content_Types].xml")?, "Types")?;
    let mut defaults = BTreeMap::new();
    let mut by_part = BTreeMap::new();
    for node in root.children() {
        match node.name.as_str() {
            "Default" => {
                let extension = node
                    .attr("Extension")
                    .ok_or_else(|| WriteError::Xml("Content_Types 缺少 Extension".into()))?;
                let content_type = node
                    .attr("ContentType")
                    .ok_or_else(|| WriteError::Xml("Content_Types 缺少 ContentType".into()))?;
                defaults.insert(extension.to_ascii_lowercase(), content_type.to_owned());
            }
            "Override" => {
                let part_name = node
                    .attr("PartName")
                    .ok_or_else(|| WriteError::Xml("Content_Types 缺少 PartName".into()))?;
                let content_type = node
                    .attr("ContentType")
                    .ok_or_else(|| WriteError::Xml("Content_Types 缺少 ContentType".into()))?;
                let part = part_name.trim_start_matches('/');
                if part.is_empty() {
                    return Err(WriteError::Xml("Content_Types 的 PartName 为空".into()));
                }
                by_part.insert(part.to_owned(), content_type.to_owned());
            }
            _ => {}
        }
    }
    Ok(ContentTypes { defaults, by_part })
}

struct RelationshipInfo {
    rel_type: String,
    target: String,
    external: bool,
}

fn parse_relationships(xml_text: &str) -> Result<Vec<RelationshipInfo>> {
    let root = parse_xml_tree(xml_text, "Relationships")?;
    let mut out = Vec::new();
    for node in root.children() {
        if node.name != "Relationship" {
            continue;
        }
        let rel_type = node
            .attr("Type")
            .ok_or_else(|| WriteError::Xml("关系缺少 Type".into()))?
            .to_owned();
        let target = node
            .attr("Target")
            .ok_or_else(|| WriteError::Xml("关系缺少 Target".into()))?
            .to_owned();
        let external = node
            .attr("TargetMode")
            .is_some_and(|mode| mode.eq_ignore_ascii_case("External"));
        out.push(RelationshipInfo {
            rel_type,
            target,
            external,
        });
    }
    Ok(out)
}

fn resolve_part_target(source_part: &str, target: &str) -> Result<String> {
    if target.is_empty() || target.len() > MAX_ENTRY_NAME_LEN {
        return Err(WriteError::Template("关系目标为空或过长".into()));
    }
    if target.contains('\\')
        || target.contains(':')
        || target.contains('\0')
        || target.starts_with("//")
    {
        return Err(WriteError::Template(format!(
            "关系目标不是包内部件：{target}"
        )));
    }
    let mut stack: Vec<&str>;
    let rest;
    if let Some(abs) = target.strip_prefix('/') {
        stack = Vec::new();
        rest = abs;
    } else {
        stack = source_part
            .rsplit_once('/')
            .map(|(dir, _)| dir.split('/').filter(|s| !s.is_empty()).collect())
            .unwrap_or_default();
        rest = target;
    }
    for segment in rest.split('/') {
        match segment {
            "" | "." => {
                return Err(WriteError::Template(format!(
                    "关系目标包含非法路径：{target}"
                )));
            }
            ".." => {
                if stack.pop().is_none() {
                    return Err(WriteError::Template(format!(
                        "关系目标不允许目录穿越：{target}"
                    )));
                }
            }
            other => stack.push(other),
        }
    }
    if stack.is_empty() {
        return Err(WriteError::Template(format!("关系目标无效：{target}")));
    }
    Ok(stack.join("/"))
}

#[derive(Debug)]
struct Node {
    name: String,
    attrs: Vec<(String, String)>,
    content: Vec<Content>,
}

#[derive(Debug)]
enum Content {
    Node(Node),
    Text(String),
}

impl Node {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn children(&self) -> impl Iterator<Item = &Node> {
        self.content.iter().filter_map(|item| match item {
            Content::Node(node) => Some(node),
            Content::Text(_) => None,
        })
    }

    fn child(&self, name: &str) -> Option<&Node> {
        self.children().find(|node| node.name == name)
    }
}

fn local_name(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

fn parse_xml_tree(text: &str, expected_root: &str) -> Result<Node> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().check_end_names = true;
    let mut stack: Vec<Node> = Vec::new();
    let mut root: Option<Node> = None;
    let mut node_count = 0usize;

    loop {
        let event = reader
            .read_event()
            .map_err(|err| WriteError::Xml(format!("XML 解析失败：{err}")))?;
        match event {
            Event::Start(element) => {
                if stack.is_empty() && root.is_some() {
                    return Err(WriteError::Xml("XML 存在多个根元素".into()));
                }
                if stack.len() >= MAX_XML_DEPTH {
                    return Err(WriteError::Xml("XML 嵌套过深".into()));
                }
                node_count += 1;
                if node_count > MAX_XML_NODES {
                    return Err(WriteError::Xml("XML 元素数量过多".into()));
                }
                let node = make_node(&element)?;
                stack.push(node);
            }
            Event::Empty(element) => {
                node_count += 1;
                if node_count > MAX_XML_NODES {
                    return Err(WriteError::Xml("XML 元素数量过多".into()));
                }
                let node = make_node(&element)?;
                append_node(&mut stack, &mut root, node)?;
            }
            Event::End(_) => {
                let node = stack
                    .pop()
                    .ok_or_else(|| WriteError::Xml("XML 结束标签没有对应的开始标签".into()))?;
                append_node(&mut stack, &mut root, node)?;
            }
            Event::Text(text) => {
                let content = text.xml_content(XmlVersion::Implicit1_0);
                append_text(&mut stack, &content)?;
            }
            Event::CData(data) => {
                let content = data.as_ref();
                append_text(&mut stack, content)?;
            }
            Event::GeneralRef(reference) => {
                let decoded = decode_entity(&reference)?;
                append_text(&mut stack, &decoded)?;
            }
            Event::DocType(_) => {
                return Err(WriteError::Xml("DOCX 不允许 DTD".into()));
            }
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) => {}
            Event::Eof => break,
        }
    }
    if !stack.is_empty() {
        return Err(WriteError::Xml("XML 标签未闭合".into()));
    }
    let root = root.ok_or_else(|| WriteError::Xml("XML 缺少根元素".into()))?;
    if root.name != expected_root {
        return Err(WriteError::Xml(format!(
            "根元素为 {}，应为 {expected_root}",
            root.name
        )));
    }
    Ok(root)
}

fn make_node(element: &BytesStart<'_>) -> Result<Node> {
    let name = local_name(element.name().0).to_owned();
    let mut attrs = Vec::new();
    for attribute in element.attributes() {
        let attribute = attribute?;
        let key = local_name(attribute.key.0).to_owned();
        let value = attribute
            .normalized_value(XmlVersion::Implicit1_0)?
            .into_owned();
        if attrs.iter().any(|(existing, _)| *existing == key) {
            return Err(WriteError::Xml(format!("XML 属性重复：{key}")));
        }
        attrs.push((key, value));
    }
    Ok(Node {
        name,
        attrs,
        content: Vec::new(),
    })
}

fn append_node(stack: &mut [Node], root: &mut Option<Node>, node: Node) -> Result<()> {
    if let Some(parent) = stack.last_mut() {
        parent.content.push(Content::Node(node));
    } else if root.is_some() {
        return Err(WriteError::Xml("XML 存在多个根元素".into()));
    } else {
        *root = Some(node);
    }
    Ok(())
}

fn append_text(stack: &mut [Node], text: &str) -> Result<()> {
    let Some(parent) = stack.last_mut() else {
        if !text.trim().is_empty() {
            return Err(WriteError::Xml("根元素外存在文本".into()));
        }
        return Ok(());
    };
    if let Some(Content::Text(existing)) = parent.content.last_mut() {
        existing.push_str(text);
    } else {
        parent.content.push(Content::Text(text.to_owned()));
    }
    Ok(())
}

fn decode_entity(reference: &BytesRef<'_>) -> Result<String> {
    if let Some(ch) = reference.resolve_char_ref()? {
        if !is_xml_char(ch) {
            return Err(WriteError::Xml(format!(
                "XML 字符引用非法：U+{:04X}",
                ch as u32
            )));
        }
        return Ok(ch.to_string());
    }
    let name: &str = reference.as_ref();
    let value = match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        _ => {
            return Err(WriteError::Xml(format!("XML 使用了不支持的实体 &{name};")));
        }
    };
    Ok(value.to_owned())
}

struct OutputGuard {
    rows: usize,
    cells: usize,
    text_bytes: usize,
}

impl OutputGuard {
    fn new() -> Self {
        Self {
            rows: 0,
            cells: 0,
            text_bytes: 0,
        }
    }

    fn push_row(&mut self, out: &mut Vec<Vec<String>>, row: Vec<String>) -> Result<()> {
        if row.len() > MAX_DOCX_READ_COLS {
            return Err(WriteError::Xml(format!(
                "表格列数超过上限 {MAX_DOCX_READ_COLS}"
            )));
        }
        if self.rows >= MAX_DOCX_READ_ROWS {
            return Err(WriteError::Xml(format!(
                "DOCX 行数超过上限 {MAX_DOCX_READ_ROWS}"
            )));
        }
        self.cells = self.cells.saturating_add(row.len());
        if self.cells > MAX_DOCX_READ_CELLS {
            return Err(WriteError::Xml(format!(
                "DOCX 单元格超过上限 {MAX_DOCX_READ_CELLS}"
            )));
        }
        for cell in &row {
            self.text_bytes = self.text_bytes.saturating_add(cell.len());
            if self.text_bytes > MAX_DOCX_READ_TEXT_BYTES {
                return Err(WriteError::Xml(format!(
                    "DOCX 文本超过上限 {MAX_DOCX_READ_TEXT_BYTES} 字节"
                )));
            }
        }
        self.rows += 1;
        out.push(row);
        Ok(())
    }
}

fn extract_docx_rows(document: &Node) -> Result<Vec<Vec<String>>> {
    let body = document
        .child("body")
        .ok_or_else(|| WriteError::Template("Word 文档缺少正文".into()))?;
    let mut out = Vec::new();
    let mut guard = OutputGuard::new();
    collect_blocks(body, &mut out, &mut guard)?;
    Ok(out)
}

fn collect_blocks(
    container: &Node,
    out: &mut Vec<Vec<String>>,
    guard: &mut OutputGuard,
) -> Result<()> {
    for child in container.children() {
        match child.name.as_str() {
            "p" => {
                let text = paragraph_text(child)?;
                guard.push_row(out, vec![text])?;
            }
            "tbl" => {
                for row in table_rows(child)? {
                    guard.push_row(out, row)?;
                }
            }
            "sdt" => {
                if let Some(content) = child.child("sdtContent") {
                    collect_blocks(content, out, guard)?;
                }
            }
            "customXml" | "ins" | "moveTo" => collect_blocks(child, out, guard)?,
            "AlternateContent" => {
                if let Some(branch) = alternate_branch(child) {
                    collect_blocks(branch, out, guard)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn paragraph_text(paragraph: &Node) -> Result<String> {
    let mut out = String::new();
    collect_inline(paragraph, &mut out)?;
    Ok(out)
}

fn collect_inline(node: &Node, out: &mut String) -> Result<()> {
    for item in &node.content {
        let Content::Node(child) = item else {
            continue;
        };
        match child.name.as_str() {
            "pPr" | "rPr" | "del" | "moveFrom" | "instrText" | "delText" | "drawing" | "pict"
            | "object" | "txbxContent" | "footnoteReference" | "endnoteReference"
            | "commentReference" | "sym" | "ruby" => {}
            "t" => {
                for text in &child.content {
                    if let Content::Text(value) = text {
                        out.push_str(value);
                    }
                }
            }
            "tab" => out.push('\t'),
            "br" | "cr" => out.push('\n'),
            "noBreakHyphen" => out.push('\u{2011}'),
            "softHyphen" => out.push('\u{00AD}'),
            "AlternateContent" => {
                if let Some(branch) = alternate_branch(child) {
                    collect_inline(branch, out)?;
                }
            }
            _ => collect_inline(child, out)?,
        }
    }
    Ok(())
}

fn alternate_branch(node: &Node) -> Option<&Node> {
    node.children()
        .find(|child| child.name == "Choice")
        .or_else(|| node.children().find(|child| child.name == "Fallback"))
}

fn table_rows(table: &Node) -> Result<Vec<Vec<String>>> {
    let mut rows = Vec::new();
    collect_table_rows(table, &mut rows)?;
    let max_cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if max_cols > MAX_DOCX_READ_COLS {
        return Err(WriteError::Xml(format!(
            "表格列数超过上限 {MAX_DOCX_READ_COLS}"
        )));
    }
    for row in &mut rows {
        if row.len() < max_cols {
            row.resize(max_cols, String::new());
        }
    }
    Ok(rows)
}

fn collect_table_rows(container: &Node, rows: &mut Vec<Vec<String>>) -> Result<()> {
    for child in container.children() {
        match child.name.as_str() {
            "tr" => rows.push(table_row(child)?),
            "sdt" => {
                if let Some(content) = child.child("sdtContent") {
                    collect_table_rows(content, rows)?;
                }
            }
            "customXml" | "ins" | "moveTo" => collect_table_rows(child, rows)?,
            "AlternateContent" => {
                if let Some(branch) = alternate_branch(child) {
                    collect_table_rows(branch, rows)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn table_row(row: &Node) -> Result<Vec<String>> {
    let mut cells = Vec::new();
    if let Some(properties) = row.child("trPr")
        && let Some(before) = properties.child("gridBefore")
    {
        let count = parse_attr_usize(before, "val", "gridBefore")?;
        if count > MAX_DOCX_READ_COLS {
            return Err(WriteError::Xml("gridBefore 超过列数上限".into()));
        }
        for _ in 0..count {
            cells.push(String::new());
        }
    }
    let mut cell_nodes = Vec::new();
    collect_cell_nodes(row, &mut cell_nodes);
    for cell in cell_nodes {
        let (span, merged) = cell_properties(cell)?;
        if cells.len().saturating_add(span) > MAX_DOCX_READ_COLS {
            return Err(WriteError::Xml(format!(
                "表格列数超过上限 {MAX_DOCX_READ_COLS}"
            )));
        }
        let text = if merged {
            String::new()
        } else {
            cell_text(cell)?
        };
        cells.push(text);
        for _ in 1..span {
            cells.push(String::new());
        }
    }
    Ok(cells)
}

fn collect_cell_nodes<'a>(container: &'a Node, out: &mut Vec<&'a Node>) {
    for child in container.children() {
        match child.name.as_str() {
            "tc" => out.push(child),
            "sdt" => {
                if let Some(content) = child.child("sdtContent") {
                    collect_cell_nodes(content, out);
                }
            }
            "customXml" | "ins" | "moveTo" => collect_cell_nodes(child, out),
            "AlternateContent" => {
                if let Some(branch) = alternate_branch(child) {
                    collect_cell_nodes(branch, out);
                }
            }
            _ => {}
        }
    }
}

fn cell_properties(cell: &Node) -> Result<(usize, bool)> {
    let Some(properties) = cell.child("tcPr") else {
        return Ok((1, false));
    };
    let span = match properties.child("gridSpan") {
        Some(span) => {
            let value = parse_attr_usize(span, "val", "gridSpan")?;
            if value == 0 {
                return Err(WriteError::Xml("gridSpan 不能为 0".into()));
            }
            value
        }
        None => 1,
    };
    let merged = match properties.child("vMerge") {
        Some(vertical) => vertical.attr("val") != Some("restart"),
        None => false,
    };
    Ok((span, merged))
}

fn parse_attr_usize(node: &Node, attr: &str, what: &str) -> Result<usize> {
    let Some(value) = node.attr(attr) else {
        return Err(WriteError::Xml(format!("{what} 缺少 {attr}")));
    };
    value
        .parse::<usize>()
        .map_err(|_| WriteError::Xml(format!("{what} 的 {attr} 无法解析：{value}")))
}

fn cell_text(cell: &Node) -> Result<String> {
    let mut lines = Vec::new();
    collect_cell_blocks(cell, &mut lines)?;
    Ok(lines.join("\n"))
}

fn collect_cell_blocks(container: &Node, lines: &mut Vec<String>) -> Result<()> {
    for child in container.children() {
        match child.name.as_str() {
            "p" => lines.push(paragraph_text(child)?),
            "tbl" => {
                for row in table_rows(child)? {
                    lines.push(row.join("\t"));
                }
            }
            "sdt" => {
                if let Some(content) = child.child("sdtContent") {
                    collect_cell_blocks(content, lines)?;
                }
            }
            "customXml" | "ins" | "moveTo" => collect_cell_blocks(child, lines)?,
            "AlternateContent" => {
                if let Some(branch) = alternate_branch(child) {
                    collect_cell_blocks(branch, lines)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}
