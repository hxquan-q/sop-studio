//! 从 XLSX 字节读出工作表的单元格、行高列宽、合并区和绘图形状。
//!
//! 关系文件按本地名解析，目标路径同时支持相对写法（`../drawings/drawing1.xml`）
//! 和包内绝对写法（`/xl/worksheets/sheet1.xml`）。

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};

use crate::cellref::{CellRef, parse_range};
use crate::dom::Element;
use crate::error::{AuditError, Result};
use crate::print_area::PrintArea;

pub mod flow;

const RECEIPT_UNPACKED_BYTES: u64 = 32 * 1024 * 1024;
const RECEIPT_PARTS: usize = 2048;
const RECEIPT_SHEETS: usize = 128;
const RECEIPT_PICTURES: usize = 512;

/// 一个已解压的工作簿。
#[derive(Debug, Clone)]
pub struct Workbook {
    parts: BTreeMap<String, Vec<u8>>,
    sheets: Vec<SheetEntry>,
    shared: Vec<RichText>,
    styles: Vec<StepStyle>,
}

#[derive(Debug, Clone, Default)]
struct RichText {
    text: String,
    line_fonts: BTreeMap<usize, f64>,
}

#[derive(Debug, Clone)]
struct SheetEntry {
    name: String,
    hidden: bool,
    path: String,
    print_area: Option<PrintArea>,
    print_area_declared: bool,
}

#[derive(Debug, Clone)]
struct Rel {
    id: String,
    kind: String,
    target: String,
}

/// 一张工作表里复审和差异计算用得到的内容。
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub name: String,
    pub hidden: bool,
    /// 非空单元格的显示文字，换行统一为 `\n`。
    pub cells: BTreeMap<CellRef, String>,
    /// 有 `ht` 的行，单位磅。
    pub row_heights: BTreeMap<u32, f64>,
    default_row_height: f64,
    default_col_width: Option<f64>,
    base_col_width: f64,
    text_styles: BTreeMap<CellRef, StepStyle>,
    hidden_rows: BTreeSet<u32>,
    hidden_columns: Vec<std::ops::RangeInclusive<u32>>,
    formula_cells: BTreeSet<CellRef>,
    formula_ranges: Vec<(CellRef, CellRef)>,
    print_area: Option<PrintArea>,
    print_area_declared: bool,
    /// 登记了宽度的列，相邻同宽的合成一段；写法不同而宽度相同的文件读出来一样。
    pub columns: Vec<ColumnWidth>,
    /// 合并区，按文字排序。
    pub merges: Vec<String>,
    pub shapes: Vec<Shape>,
}

#[derive(Debug, Clone, PartialEq)]
struct StepStyle {
    font_pt: f64,
    line_fonts: BTreeMap<usize, f64>,
    wrap: bool,
    indent: u32,
    rotation: u32,
}

impl Default for StepStyle {
    fn default() -> Self {
        Self {
            font_pt: 11.0,
            line_fonts: BTreeMap::new(),
            wrap: false,
            indent: 0,
            rotation: 0,
        }
    }
}

/// `<col>` 登记的列宽。
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnWidth {
    pub min: u32,
    pub max: u32,
    pub width: Option<f64>,
}

/// DrawingML 单元格锚点，列和行从 0 起。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marker {
    pub col: u32,
    pub col_off: i64,
    pub row: u32,
    pub row_off: i64,
}

/// 形状的定位方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    TwoCell { from: Marker, to: Marker },
    OneCell { from: Marker, cx: i64, cy: i64 },
    Absolute { x: i64, y: i64, cx: i64, cy: i64 },
}

/// 绘图层上的一个形状。
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub name: String,
    pub id: Option<String>,
    /// `cNvPr` 标了隐藏，例如 Excel 给表单控件另存的兼容形状。
    pub hidden: bool,
    pub anchor: Anchor,
    pub kind: ShapeKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ShapeKind {
    /// 图片；`media` 是确实存在且非空的包内图片部件路径。
    Pic { media: Option<String> },
    /// 自选图形。
    Sp {
        preset: Option<String>,
        /// `spPr` 下直接的纯色填充。
        fill: Option<String>,
        /// 内部有没有着色：`spPr` 写了不填充为否，写了纯色、渐变、图案或图片填充为是；
        /// 没写时按 `style` 的 fillRef，序号 0 为否；两处都没有为空。
        filled: Option<bool>,
        adj1: Option<i64>,
        adj2: Option<i64>,
        /// 每段一行，段内换行也写成 `\n`。
        text: String,
    },
    /// 组合、图表等，只记位置和名称。
    Other,
}

/// 以 EMU 表示的矩形。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub x: i64,
    pub y: i64,
    pub cx: i64,
    pub cy: i64,
}

/// 旧式绘图（VML）里的表单勾选框，锚点左上角的列、行从 0 起。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormCheckbox {
    pub col: u32,
    pub row: u32,
    pub checked: bool,
    pub text: String,
}

pub struct ReceiptPicture<'a> {
    pub sheet: &'a str,
    pub name: String,
    pub media_part: String,
    pub bytes: &'a [u8],
    pub from_cell: Option<String>,
    pub to_cell: Option<String>,
}

impl Workbook {
    /// 解压并读出工作表目录和共享字符串。
    pub fn open(bytes: &[u8]) -> Result<Self> {
        Self::open_with_limit(bytes, None, false)
    }

    /// 只供归档凭证使用，不能为读凭证无界解包历史文件。
    pub fn open_for_receipt(bytes: &[u8]) -> Result<Self> {
        Self::open_with_limit(bytes, Some(RECEIPT_UNPACKED_BYTES), false)
    }

    /// 只看单元格和绘图层时用：不解包 `xl/media/` 下的图片，图片形状的 `media` 为空。
    pub fn open_without_media(bytes: &[u8]) -> Result<Self> {
        Self::open_with_limit(bytes, None, true)
    }

    /// 只读工艺资料中的表格和绘图 XML，沿用凭证解包上限，不展开图片。
    pub fn open_reference(bytes: &[u8]) -> Result<Self> {
        let book = Self::open_with_limit(bytes, Some(RECEIPT_UNPACKED_BYTES), true)?;
        let mut names = BTreeSet::new();
        if book.sheets.len() > RECEIPT_SHEETS || book.sheets.iter().any(|s| !names.insert(&s.name))
        {
            return Err(AuditError::Xml("工作表过多或名称重复".into()));
        }
        Ok(book)
    }

    fn open_with_limit(bytes: &[u8], mut remaining: Option<u64>, skip_media: bool) -> Result<Self> {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
        if remaining.is_some() && archive.len() > RECEIPT_PARTS {
            return Err(AuditError::ReceiptLimit);
        }
        let mut parts = BTreeMap::new();
        for i in 0..archive.len() {
            let mut file = archive.by_index(i)?;
            if file.is_dir() {
                continue;
            }
            let name = file.name()?.trim_start_matches('/').to_owned();
            if skip_media && name.starts_with("xl/media/") {
                continue;
            }
            let mut buf = Vec::new();
            if let Some(left) = &mut remaining {
                let size = file.take(*left + 1).read_to_end(&mut buf)?;
                let size = u64::try_from(size).map_err(|_| AuditError::ReceiptLimit)?;
                *left = left.checked_sub(size).ok_or(AuditError::ReceiptLimit)?;
            } else {
                file.read_to_end(&mut buf)?;
            }
            if parts.insert(name, buf).is_some() && remaining.is_some() {
                return Err(AuditError::ReceiptLimit);
            }
        }
        let mut book = Self {
            parts,
            sheets: Vec::new(),
            shared: Vec::new(),
            styles: Vec::new(),
        };
        let book_path = book
            .rels("")?
            .into_iter()
            .find(|r| r.kind.ends_with("/officeDocument"))
            .map(|r| r.target)
            .ok_or_else(|| {
                AuditError::MissingPart("_rels/.rels 里的 officeDocument 关系".into())
            })?;
        let root = Element::parse(book.require(&book_path)?)?;
        let rels = book.rels(&book_path)?;
        let list = root
            .child("sheets")
            .ok_or_else(|| AuditError::MissingPart(format!("{book_path} 的 sheets")))?;
        for s in list.children_named("sheet") {
            let name = s
                .attr("name")
                .ok_or_else(|| AuditError::Xml("工作表缺少 name".into()))?;
            let rid = s
                .attr("id")
                .ok_or_else(|| AuditError::Xml(format!("工作表 {name} 缺少关系 ID")))?;
            let path = rels
                .iter()
                .find(|r| r.id == rid)
                .map(|r| r.target.clone())
                .ok_or_else(|| AuditError::MissingPart(format!("工作表 {name} 的关系 {rid}")))?;
            book.sheets.push(SheetEntry {
                name: name.to_owned(),
                hidden: matches!(s.attr("state"), Some("hidden" | "veryHidden")),
                path,
                print_area: None,
                print_area_declared: false,
            });
        }
        if let Some(names) = root.child("definedNames") {
            let mut seen = BTreeSet::new();
            for name in names.children_named("definedName") {
                if name.attr("name") != Some("_xlnm.Print_Area") {
                    continue;
                }
                let Some(index) = name
                    .attr("localSheetId")
                    .and_then(|v| v.parse::<usize>().ok())
                else {
                    continue;
                };
                if let Some(sheet) = book.sheets.get_mut(index) {
                    sheet.print_area_declared = true;
                    sheet.print_area = if seen.insert(index) {
                        PrintArea::parse(&sheet.name, &name.text())
                    } else {
                        None
                    };
                }
            }
        }
        if let Some(rel) = rels.iter().find(|r| r.kind.ends_with("/sharedStrings")) {
            let sst = Element::parse(book.require(&rel.target)?)?;
            book.shared = sst.children_named("si").map(rich_text).collect();
        }
        if let Some(rel) = rels.iter().find(|r| r.kind.ends_with("/styles")) {
            book.styles = read_step_styles(&Element::parse(book.require(&rel.target)?)?);
        }
        Ok(book)
    }

    /// 按工作簿顺序列出工作表名。
    pub fn sheet_names(&self) -> Vec<&str> {
        self.sheets.iter().map(|s| s.name.as_str()).collect()
    }

    /// 返回归档 DrawingML 直接内嵌的图片；不访问外部链接或用当前项目配方解释图片。
    pub fn receipt_pictures(&self) -> Result<Vec<ReceiptPicture<'_>>> {
        if self.sheets.len() > RECEIPT_SHEETS {
            return Err(AuditError::ReceiptLimit);
        }
        let mut pictures = Vec::new();
        let mut sheet_names = std::collections::BTreeSet::new();
        let mut used_parts = std::collections::BTreeSet::new();
        for sheet in &self.sheets {
            if !sheet_names.insert(&sheet.name) || !used_parts.insert(sheet.path.clone()) {
                return Err(AuditError::ReceiptLimit);
            }
            let xml = Element::parse(self.require(&sheet.path)?)?;
            for drawing in xml.children_named("drawing") {
                let rid = drawing.attr("id").ok_or(AuditError::ReceiptLimit)?;
                let rels = self.rels(&sheet.path)?;
                let mut found = rels.iter().filter(|r| r.id == rid);
                let part = found.next().ok_or(AuditError::ReceiptLimit)?;
                if found.next().is_some()
                    || !part.kind.ends_with("/drawing")
                    || !used_parts.insert(part.target.clone())
                {
                    return Err(AuditError::ReceiptLimit);
                }
                let root = Element::parse(self.require(&part.target)?)?;
                let mut rels = self.rels(&part.target)?;
                rels.retain(|rel| rel.kind.ends_with("/image"));
                let mut ids = std::collections::BTreeSet::new();
                if rels.iter().any(|rel| !ids.insert(&rel.id)) {
                    return Err(AuditError::ReceiptLimit);
                }
                for node in root.children() {
                    let Some(Shape {
                        name,
                        anchor,
                        kind: ShapeKind::Pic { media: Some(media) },
                        ..
                    }) = read_anchor(node, &rels)?
                    else {
                        continue;
                    };
                    if pictures.len() == RECEIPT_PICTURES || name.len() > 512 {
                        return Err(AuditError::ReceiptLimit);
                    }
                    let a1 = |m: Marker| {
                        (m.row < 1_048_576 && m.col < 16_384).then(|| {
                            CellRef {
                                row: m.row + 1,
                                col: m.col,
                            }
                            .to_string()
                        })
                    };
                    let (from_cell, to_cell) = match anchor {
                        Anchor::TwoCell { from, to } => (a1(from), a1(to)),
                        Anchor::OneCell { from, .. } => (a1(from), None),
                        Anchor::Absolute { .. } => (None, None),
                    };
                    pictures.push(ReceiptPicture {
                        sheet: &sheet.name,
                        name,
                        bytes: self.require(&media)?,
                        media_part: media,
                        from_cell,
                        to_cell,
                    });
                }
            }
        }
        Ok(pictures)
    }

    pub fn has_sheet(&self, name: &str) -> bool {
        self.sheets.iter().any(|s| s.name == name)
    }

    /// 包内部件的原始字节。
    pub fn part(&self, path: &str) -> Option<&[u8]> {
        self.parts
            .get(path.trim_start_matches('/'))
            .map(Vec::as_slice)
    }

    /// 只读单元格与合并区。工艺条款不依赖图片和绘图关系是否完整。
    pub fn table(&self, name: &str) -> Result<Sheet> {
        self.read_sheet(name, false)
    }

    /// 读出一张工作表。
    pub fn sheet(&self, name: &str) -> Result<Sheet> {
        self.read_sheet(name, true)
    }

    pub(crate) fn check_return_text(&self) -> Result<()> {
        for entry in &self.sheets {
            let invalid = |location| AuditError::ExcelReturnInvalidText {
                sheet: entry.name.clone(),
                location,
            };
            let sheet = self.table(&entry.name)?;
            if let Some((at, _)) = sheet
                .cells
                .iter()
                .find(|(_, text)| text.contains('\u{fffd}'))
            {
                return Err(invalid(format!("单元格 {at}")));
            }
            let root = Element::parse(self.require(&entry.path)?)?;
            if let Some(path) = self.sheet_drawing(&entry.name, &entry.path, &root)? {
                let drawing = Element::parse(self.require(&path)?)?;
                let mut bodies = Vec::new();
                drawing.descendants("txBody", &mut bodies);
                if bodies
                    .iter()
                    .any(|body| shape_text(body).contains('\u{fffd}'))
                {
                    return Err(invalid("绘图文字".into()));
                }
            }
        }
        Ok(())
    }

    fn sheet_drawing(&self, name: &str, path: &str, sheet: &Element) -> Result<Option<String>> {
        let Some(rid) = sheet
            .child("drawing")
            .and_then(|drawing| drawing.attr("id"))
        else {
            return Ok(None);
        };
        self.rels(path)?
            .into_iter()
            .find(|rel| rel.id == rid)
            .map(|rel| Some(rel.target))
            .ok_or_else(|| AuditError::MissingPart(format!("{name} 的绘图关系 {rid}")))
    }

    fn read_sheet(&self, name: &str, drawings: bool) -> Result<Sheet> {
        let entry = self
            .sheets
            .iter()
            .find(|s| s.name == name)
            .ok_or_else(|| AuditError::MissingSheet(name.to_owned()))?;
        let root = Element::parse(self.require(&entry.path)?)?;

        let mut cells = BTreeMap::new();
        let mut text_styles = BTreeMap::new();
        let defaults = root.child("sheetFormatPr");
        let metric = |name| {
            defaults
                .and_then(|node| node.attr(name))
                .and_then(|v| v.parse::<f64>().ok())
        };
        let mut row_heights = BTreeMap::new();
        let mut hidden_rows = BTreeSet::new();
        let mut formula_cells = BTreeSet::new();
        let mut formula_ranges = Vec::new();
        if let Some(data) = root.child("sheetData") {
            let mut next_row = 1;
            for row in data.children_named("row") {
                let r = match row.attr("r") {
                    Some(v) => parse_num::<u32>(v, "行号")?,
                    None => next_row,
                };
                next_row = r
                    .checked_add(1)
                    .ok_or_else(|| AuditError::Xml("行号超出范围".into()))?;
                let height = row
                    .attr("ht")
                    .map(|ht| parse_num::<f64>(ht, "行高"))
                    .transpose()?;
                if matches!(row.attr("hidden"), Some("1" | "true")) || height == Some(0.0) {
                    hidden_rows.insert(r);
                }
                if let Some(height) = height {
                    row_heights.insert(r, height);
                }
                let mut next_col = 0;
                for c in row.children_named("c") {
                    let at = match c.attr("r") {
                        Some(a) => CellRef::parse(a)?,
                        None => CellRef {
                            row: r,
                            col: next_col,
                        },
                    };
                    next_col = at.col + 1;
                    if let Some(formula) = c.child("f") {
                        formula_cells.insert(at);
                        // 数组公式只有首格含 f，其余格可能只有缓存值。保留矩形，不展开整列。
                        if let Some(range) = formula.attr("ref").filter(|s| s.contains(':')) {
                            formula_ranges.push(parse_range(range)?);
                        }
                    }
                    if let Some(text) = self.cell_text(c)? {
                        let style = c
                            .attr("s")
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(0);
                        let mut style = self.styles.get(style).cloned().unwrap_or_default();
                        style.line_fonts = text.line_fonts;
                        text_styles.insert(at, style);
                        cells.insert(at, text.text);
                    }
                }
            }
        }

        let mut columns = Vec::new();
        let mut hidden_columns = Vec::new();
        for cols in root.children_named("cols") {
            for c in cols.children_named("col") {
                let min = c.attr("min").map_or(Ok(0), |v| parse_num(v, "列号"))?;
                let max = c.attr("max").map_or(Ok(0), |v| parse_num(v, "列号"))?;
                let width = c.attr("width").map(|w| parse_num(w, "列宽")).transpose()?;
                if matches!(c.attr("hidden"), Some("1" | "true")) || width == Some(0.0) {
                    hidden_columns.push(min..=max);
                }
                if width.is_some() {
                    columns.push(ColumnWidth { min, max, width });
                }
            }
        }
        columns.sort_by_key(|c| c.min);
        let columns = columns
            .into_iter()
            .fold(Vec::new(), |mut runs: Vec<ColumnWidth>, c| {
                match runs.last_mut() {
                    Some(last) if last.max + 1 == c.min && last.width == c.width => {
                        last.max = c.max
                    }
                    _ => runs.push(c),
                }
                runs
            });

        let mut merges: Vec<String> = root
            .child("mergeCells")
            .map(|m| {
                m.children_named("mergeCell")
                    .filter_map(|c| c.attr("ref").map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        merges.sort();

        let shapes = if drawings && let Some(path) = self.sheet_drawing(name, &entry.path, &root)? {
            self.shapes(&path)?
        } else {
            Vec::new()
        };

        Ok(Sheet {
            name: entry.name.clone(),
            hidden: entry.hidden,
            cells,
            row_heights,
            default_row_height: metric("defaultRowHeight").unwrap_or(15.0),
            default_col_width: metric("defaultColWidth"),
            base_col_width: metric("baseColWidth").unwrap_or(8.0),
            text_styles,
            hidden_rows,
            hidden_columns,
            formula_cells,
            formula_ranges,
            print_area: entry.print_area.clone(),
            print_area_declared: entry.print_area_declared,
            columns,
            merges,
            shapes,
        })
    }

    /// 工作表旧式绘图里的表单勾选框。`x:Checked` 为 1 时算勾选，2（半选）和缺省都不算。
    pub fn form_checkboxes(&self, name: &str) -> Result<Vec<FormCheckbox>> {
        let entry = self
            .sheets
            .iter()
            .find(|s| s.name == name)
            .ok_or_else(|| AuditError::MissingSheet(name.to_owned()))?;
        let root = Element::parse(self.require(&entry.path)?)?;
        let Some(rid) = root.child("legacyDrawing").and_then(|d| d.attr("id")) else {
            return Ok(Vec::new());
        };
        let rels = self.rels(&entry.path)?;
        let vml = rels
            .iter()
            .find(|r| r.id == rid)
            .ok_or_else(|| AuditError::MissingPart(format!("{name} 的旧式绘图关系 {rid}")))?;
        let root = Element::parse(self.require(&vml.target)?)?;
        let mut shapes = Vec::new();
        root.descendants("shape", &mut shapes);
        let mut out = Vec::new();
        for shape in shapes {
            let Some(data) = shape
                .child("ClientData")
                .filter(|d| d.attr("ObjectType") == Some("Checkbox"))
            else {
                continue;
            };
            let anchor: Vec<u32> = data
                .child("Anchor")
                .map(Element::text)
                .unwrap_or_default()
                .split(',')
                .map(|v| parse_num(v, "勾选框锚点"))
                .collect::<Result<_>>()?;
            let [col, _, row, ..] = anchor[..] else {
                return Err(AuditError::Xml(format!("{name} 的勾选框锚点不完整")));
            };
            let mut text = String::new();
            if let Some(textbox) = shape.child("textbox") {
                deep_text(textbox, &mut text);
            }
            out.push(FormCheckbox {
                col,
                row,
                checked: data
                    .child("Checked")
                    .map(Element::text)
                    .as_deref()
                    .map(str::trim)
                    == Some("1"),
                text: text.trim().to_owned(),
            });
        }
        Ok(out)
    }

    fn require(&self, path: &str) -> Result<&[u8]> {
        self.part(path)
            .ok_or_else(|| AuditError::MissingPart(path.to_owned()))
    }

    fn rels(&self, source: &str) -> Result<Vec<Rel>> {
        let path = match source.rsplit_once('/') {
            Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
            None if source.is_empty() => "_rels/.rels".to_owned(),
            None => format!("_rels/{source}.rels"),
        };
        let Some(bytes) = self.part(&path) else {
            return Ok(Vec::new());
        };
        let root = Element::parse(bytes)?;
        Ok(root
            .children_named("Relationship")
            .filter(|r| r.attr("TargetMode") != Some("External"))
            .filter_map(|r| {
                Some(Rel {
                    id: r.attr("Id")?.to_owned(),
                    kind: r.attr("Type").unwrap_or_default().to_owned(),
                    target: resolve_target(source, r.attr("Target")?),
                })
            })
            .collect())
    }

    fn cell_text(&self, c: &Element) -> Result<Option<RichText>> {
        let value = || c.child("v").map(Element::text);
        let raw = match c.attr("t") {
            Some("s") => value()
                .map(|v| {
                    let idx: usize = parse_num(&v, "共享字符串序号")?;
                    self.shared
                        .get(idx)
                        .cloned()
                        .ok_or_else(|| AuditError::Xml(format!("共享字符串序号 {idx} 超出范围")))
                })
                .transpose()?
                .unwrap_or_default(),
            Some("inlineStr") => c.child("is").map(rich_text).unwrap_or_default(),
            // 逻辑值的 0/1 是包内写法，不是工作表上的数字。
            kind => {
                let text = match kind {
                    Some("b") => match value().as_deref().map(str::trim) {
                        None | Some("") => String::new(),
                        Some("1" | "true") => "TRUE".to_owned(),
                        Some("0" | "false") => "FALSE".to_owned(),
                        Some(_) => {
                            return Err(AuditError::Xml("工作表包含无效的逻辑值".to_owned()));
                        }
                    },
                    Some("str" | "e") => value().unwrap_or_default(),
                    _ => value().map(|v| number_text(&v)).unwrap_or_default(),
                };
                RichText {
                    text,
                    line_fonts: BTreeMap::new(),
                }
            }
        };
        let text = decode_escapes(&raw.text)
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        Ok((!text.trim().is_empty()).then_some(RichText { text, ..raw }))
    }

    fn shapes(&self, path: &str) -> Result<Vec<Shape>> {
        let root = Element::parse(self.require(path)?)?;
        let rels = self.rels(path)?;
        let mut anchors = Vec::new();
        flatten(&root, &mut anchors);
        let mut out = Vec::new();
        for a in anchors {
            if let Some(mut shape) = read_anchor(a, &rels)? {
                if let ShapeKind::Pic { media } = &mut shape.kind {
                    // 仅有绘图关系不代表 Excel 文件实际包含了这张图。
                    *media = media
                        .take()
                        .filter(|target| self.part(target).is_some_and(|bytes| !bytes.is_empty()));
                }
                out.push(shape);
            }
        }
        Ok(out)
    }
}

fn font_size(format: &Element) -> Option<f64> {
    format
        .child("sz")?
        .attr("val")?
        .parse::<f64>()
        .ok()
        .filter(|pt| pt.is_finite() && *pt > 0.0)
}

fn read_step_styles(root: &Element) -> Vec<StepStyle> {
    let fonts: Vec<_> = root
        .child("fonts")
        .into_iter()
        .flat_map(|node| node.children_named("font"))
        .map(|font| font_size(font).unwrap_or(11.0))
        .collect();
    let inherited: Vec<_> = root
        .child("cellStyleXfs")
        .into_iter()
        .flat_map(|node| node.children_named("xf"))
        .collect();
    root.child("cellXfs")
        .into_iter()
        .flat_map(|node| node.children_named("xf"))
        .map(|xf| {
            let base = xf
                .attr("xfId")
                .and_then(|i| i.parse::<usize>().ok())
                .and_then(|i| inherited.get(i))
                .copied();
            let index = |xf: &Element| xf.attr("fontId").and_then(|v| v.parse::<usize>().ok());
            let font = index(xf)
                .filter(|_| !matches!(xf.attr("applyFont"), Some("0" | "false")))
                .or_else(|| base.and_then(index))
                .unwrap_or(0);
            let align = xf
                .child("alignment")
                .filter(|_| !matches!(xf.attr("applyAlignment"), Some("0" | "false")))
                .or_else(|| base.and_then(|base| base.child("alignment")));
            let number = |name| {
                align
                    .and_then(|a| a.attr(name))
                    .and_then(|v| v.parse::<u32>().ok())
                    .unwrap_or(0)
            };
            StepStyle {
                font_pt: fonts.get(font).copied().unwrap_or(11.0),
                wrap: align.is_some_and(|a| matches!(a.attr("wrapText"), Some("1" | "true"))),
                indent: number("indent"),
                rotation: number("textRotation"),
                line_fonts: BTreeMap::new(),
            }
        })
        .collect()
}

impl Sheet {
    pub(crate) fn step_style_changed(&self, other: &Self, at: CellRef) -> bool {
        let default = StepStyle::default();
        self.text_styles.get(&at).unwrap_or(&default)
            != other.text_styles.get(&at).unwrap_or(&default)
    }

    pub(crate) fn steps_fit(
        &self,
        at: CellRef,
        end: CellRef,
        digit_width_px: u32,
        text: &str,
    ) -> bool {
        let default = StepStyle::default();
        let style = self.text_styles.get(&at).unwrap_or(&default);
        if style.rotation != 0 {
            return false;
        }
        let digit = f64::from(digit_width_px.max(1));
        let width_px =
            |width: f64| (((256.0 * width + (128.0 / digit).trunc()) / 256.0) * digit).trunc();
        let default_width = self.default_col_width.map_or_else(
            || (((self.base_col_width * digit).trunc() + 5.0) / 8.0).ceil() * 8.0,
            width_px,
        );
        let width: f64 = (at.col..=end.col)
            .filter(|col| !self.column_hidden(*col))
            .map(|i| {
                self.columns
                    .iter()
                    .find(|col| (col.min..=col.max).contains(&(i + 1)))
                    .and_then(|col| col.width)
                    .map_or(default_width, width_px)
            })
            .sum::<f64>()
            - f64::from(style.indent) * 3.0 * digit;
        let height: f64 = (at.row..=end.row)
            .filter(|row| !self.row_hidden(*row))
            .map(|row| {
                self.row_heights
                    .get(&row)
                    .copied()
                    .unwrap_or(self.default_row_height)
            })
            .sum();
        let (width, height) = (width * 9_525.0, height * 12_700.0);
        sop_model::StepCapacity::from_geometry(String::new(), width, height, style.font_pt)
            .fits_text(text, style.wrap)
            && (style.line_fonts.is_empty()
                || sop_model::StepCapacity::fits_with_line_sizes(
                    text,
                    style.wrap,
                    width,
                    height,
                    |line| {
                        style
                            .line_fonts
                            .get(&line)
                            .copied()
                            .unwrap_or(style.font_pt)
                            .max(style.font_pt)
                    },
                ))
    }

    pub fn row_hidden(&self, row: u32) -> bool {
        self.hidden_rows.contains(&row)
    }

    /// CellRef 的列从 0 起，XML 的 min、max 从 1 起。
    pub fn column_hidden(&self, col: u32) -> bool {
        self.hidden_columns
            .iter()
            .any(|range| range.contains(&(col + 1)))
    }

    pub fn has_formula(&self, at: CellRef) -> bool {
        self.formula_cells.contains(&at)
            || self.formula_ranges.iter().any(|(a, b)| {
                (a.row.min(b.row)..=a.row.max(b.row)).contains(&at.row)
                    && (a.col.min(b.col)..=a.col.max(b.col)).contains(&at.col)
            })
    }

    /// 扩到文件实际的合并区，只有所有行都隐藏才算整个内容区不可见。
    pub(crate) fn cell_rows_hidden(&self, at: CellRef) -> bool {
        (at.row..=self.cell_area_end(at).row).all(|row| self.row_hidden(row))
    }

    pub(crate) fn print_area_excludes(&self, at: CellRef) -> bool {
        self.print_area
            .as_ref()
            .is_some_and(|area| area.excludes(at, self.cell_area_end(at)))
    }

    pub(crate) fn print_area_clips(&self, start: CellRef, end: CellRef) -> bool {
        self.print_area_declared
            && !self
                .print_area
                .as_ref()
                .is_some_and(|area| area.includes(start, end))
    }

    pub(crate) fn cell_area_end(&self, at: CellRef) -> CellRef {
        self.merges
            .iter()
            .filter_map(|area| parse_range(area).ok())
            .find(|(start, end)| *start == at && end.row >= at.row && end.col >= at.col)
            .map_or(at, |(_, end)| end)
    }
}

impl Shape {
    /// 形状所占矩形；单元格锚点按版式网格换算。
    pub fn bounds(&self, grid: &Grid) -> Bounds {
        match self.anchor {
            Anchor::TwoCell { from, to } => {
                let (x, y) = grid.point(&from);
                let (x2, y2) = grid.point(&to);
                Bounds {
                    x,
                    y,
                    cx: x2 - x,
                    cy: y2 - y,
                }
            }
            Anchor::OneCell { from, cx, cy } => {
                let (x, y) = grid.point(&from);
                Bounds { x, y, cx, cy }
            }
            Anchor::Absolute { x, y, cx, cy } => Bounds { x, y, cx, cy },
        }
    }
}

/// 版式登记的列宽、行高累计边界，用来把单元格锚点换成 EMU。
#[derive(Debug, Clone)]
pub struct Grid {
    col_starts: Vec<i64>,
    row_starts: Vec<i64>,
}

impl Grid {
    pub fn new(grid: &sop_model::SheetGrid) -> Self {
        Self {
            col_starts: starts(&grid.columns_emu),
            row_starts: starts(&grid.rows_emu),
        }
    }

    /// 版式中已登记的单元格区域，含右下单元格。
    pub(crate) fn area(&self, range: &str) -> Option<(CellRef, Bounds)> {
        let (first, last) = crate::cellref::parse_range(range).ok()?;
        let x = *self.col_starts.get(first.col as usize)?;
        let y = *self.row_starts.get((first.row - 1) as usize)?;
        let x2 = *self.col_starts.get((last.col + 1) as usize)?;
        let y2 = *self.row_starts.get(last.row as usize)?;
        (x2 > x && y2 > y).then_some((
            first,
            Bounds {
                x,
                y,
                cx: x2 - x,
                cy: y2 - y,
            },
        ))
    }

    pub(crate) fn cells_covering(&self, bounds: &Bounds) -> Option<(CellRef, CellRef)> {
        let cell = |starts: &[i64], point: i64| {
            starts
                .partition_point(|start| *start <= point)
                .checked_sub(1)
                .filter(|i| *i + 1 < starts.len())
                .map(|i| i as u32)
        };
        if bounds.cx <= 0 || bounds.cy <= 0 {
            return None;
        }
        Some((
            CellRef {
                col: cell(&self.col_starts, bounds.x)?,
                row: cell(&self.row_starts, bounds.y)? + 1,
            },
            CellRef {
                col: cell(&self.col_starts, bounds.x.saturating_add(bounds.cx) - 1)?,
                row: cell(&self.row_starts, bounds.y.saturating_add(bounds.cy) - 1)? + 1,
            },
        ))
    }

    /// 锚点的绝对位置。超出网格的列、行按最后一条边界算。
    pub fn point(&self, m: &Marker) -> (i64, i64) {
        let at = |starts: &[i64], i: u32| {
            let i = usize::try_from(i).unwrap_or(usize::MAX);
            starts[i.min(starts.len() - 1)]
        };
        (
            at(&self.col_starts, m.col) + m.col_off,
            at(&self.row_starts, m.row) + m.row_off,
        )
    }
}

fn starts(sizes: &[i32]) -> Vec<i64> {
    let mut out = Vec::with_capacity(sizes.len() + 1);
    let mut acc = 0i64;
    out.push(acc);
    for s in sizes {
        acc += i64::from((*s).max(0));
        out.push(acc);
    }
    out
}

/// 关系目标换成包内路径。`source` 为空表示包级关系。
pub fn resolve_target(source: &str, target: &str) -> String {
    let joined = match target.strip_prefix('/') {
        Some(abs) => abs.to_owned(),
        None => match source.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{target}"),
            None => target.to_owned(),
        },
    };
    let mut out: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    out.join("/")
}

/// `si`、`is` 这类富文本：直接的 `t` 加各 `r/t`，跳过注音。
fn rich_text(el: &Element) -> RichText {
    let mut out = RichText::default();
    let mut line = 0;
    let mut after_cr = false;
    for c in el.children() {
        let (text, size) = match c.name.as_str() {
            "t" => (c, None),
            "r" => match c.child("t") {
                Some(t) => (t, c.child("rPr").and_then(font_size)),
                None => continue,
            },
            _ => continue,
        };
        let text = text.text();
        for ch in decode_escapes(&text).chars() {
            match ch {
                '\r' => line += 1,
                '\n' if !after_cr => line += 1,
                '\n' => (),
                _ => {
                    if let Some(size) = size {
                        let largest = out.line_fonts.entry(line).or_insert(size);
                        *largest = largest.max(size);
                    }
                }
            }
            after_cr = ch == '\r';
        }
        out.text.push_str(&text);
    }
    out
}

fn deep_text(el: &Element, out: &mut String) {
    for node in &el.children {
        match node {
            crate::dom::Node::Text(t) => out.push_str(t),
            crate::dom::Node::Element(e) => deep_text(e, out),
        }
    }
}

/// 数字单元格：整数写成不带小数点的形式，其余保留原文。
fn number_text(raw: &str) -> String {
    match raw.trim().parse::<f64>() {
        Ok(n) if n.is_finite() && n.fract() == 0.0 && n.abs() < 1e15 => format!("{}", n as i64),
        _ => raw.to_owned(),
    }
}

/// 解开 `_xHHHH_` 转义。
fn decode_escapes(s: &str) -> String {
    if !s.contains("_x") {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("_x") {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let decoded = tail
            .get(2..6)
            .filter(|_| tail.as_bytes().get(6) == Some(&b'_'))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .and_then(char::from_u32);
        match decoded {
            Some(ch) => {
                out.push(ch);
                rest = &tail[7..];
            }
            None => {
                out.push_str("_x");
                rest = &tail[2..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn parse_num<T: std::str::FromStr>(v: &str, what: &str) -> Result<T> {
    v.trim()
        .parse()
        .map_err(|_| AuditError::Xml(format!("{what}不是数字：{v}")))
}

/// 展开 `mc:AlternateContent`：有 `Choice` 取第一个，否则取 `Fallback`。
fn alternate(el: &Element) -> Option<&Element> {
    el.child("Choice").or_else(|| el.child("Fallback"))
}

fn flatten<'a>(root: &'a Element, out: &mut Vec<&'a Element>) {
    for c in root.children() {
        if c.name == "AlternateContent" {
            if let Some(branch) = alternate(c) {
                flatten(branch, out);
            }
        } else {
            out.push(c);
        }
    }
}

fn marker(el: Option<&Element>) -> Result<Marker> {
    let el = el.ok_or_else(|| AuditError::Xml("锚点缺少 from/to".into()))?;
    let num = |name: &str| -> Result<i64> {
        let text = el
            .child(name)
            .map(Element::text)
            .ok_or_else(|| AuditError::Xml(format!("锚点缺少 {name}")))?;
        parse_num(&text, "锚点")
    };
    let idx = |name: &str| -> Result<u32> {
        u32::try_from(num(name)?).map_err(|_| AuditError::Xml(format!("锚点 {name} 为负数")))
    };
    Ok(Marker {
        col: idx("col")?,
        col_off: num("colOff")?,
        row: idx("row")?,
        row_off: num("rowOff")?,
    })
}

fn size(el: Option<&Element>, x: &str, y: &str) -> Result<(i64, i64)> {
    let el = el.ok_or_else(|| AuditError::Xml("锚点缺少尺寸".into()))?;
    let get = |k: &str| parse_num::<i64>(el.attr(k).unwrap_or("0"), "锚点尺寸");
    Ok((get(x)?, get(y)?))
}

fn read_anchor(el: &Element, rels: &[Rel]) -> Result<Option<Shape>> {
    let anchor = match el.name.as_str() {
        "twoCellAnchor" => Anchor::TwoCell {
            from: marker(el.child("from"))?,
            to: marker(el.child("to"))?,
        },
        "oneCellAnchor" => {
            let (cx, cy) = size(el.child("ext"), "cx", "cy")?;
            Anchor::OneCell {
                from: marker(el.child("from"))?,
                cx,
                cy,
            }
        }
        "absoluteAnchor" => {
            let (x, y) = size(el.child("pos"), "x", "y")?;
            let (cx, cy) = size(el.child("ext"), "cx", "cy")?;
            Anchor::Absolute { x, y, cx, cy }
        }
        _ => return Ok(None),
    };
    let body = el.children().find(|c| {
        !matches!(
            c.name.as_str(),
            "from" | "to" | "ext" | "pos" | "clientData"
        )
    });
    let Some(mut body) = body else {
        return Ok(None);
    };
    if body.name == "AlternateContent" {
        match alternate(body).and_then(|b| b.children().next()) {
            Some(inner) => body = inner,
            None => return Ok(None),
        }
    }
    let nv = body
        .children()
        .find(|c| c.name.starts_with("nv"))
        .and_then(|nv| nv.child("cNvPr"));
    let name = nv
        .and_then(|n| n.attr("name"))
        .unwrap_or_default()
        .to_owned();
    let id = nv.and_then(|n| n.attr("id")).map(str::to_owned);
    let kind = match body.name.as_str() {
        "pic" => {
            let embed = body
                .path(&["blipFill", "blip"])
                .and_then(|b| b.attr("embed"));
            ShapeKind::Pic {
                media: embed.and_then(|rid| {
                    rels.iter()
                        .find(|r| r.id == rid && r.kind.rsplit('/').next() == Some("image"))
                        .map(|r| r.target.clone())
                }),
            }
        }
        "sp" => {
            let sp_pr = body.child("spPr");
            let geom = sp_pr.and_then(|s| s.child("prstGeom"));
            let adj = |key: &str| {
                geom.and_then(|g| g.child("avLst"))
                    .and_then(|av| {
                        av.children_named("gd")
                            .find(|gd| gd.attr("name") == Some(key))
                    })
                    .and_then(|gd| gd.attr("fmla"))
                    .and_then(|f| f.trim().strip_prefix("val"))
                    .and_then(|v| v.trim().parse::<i64>().ok())
            };
            ShapeKind::Sp {
                preset: geom.and_then(|g| g.attr("prst")).map(str::to_owned),
                fill: sp_pr
                    .and_then(|s| s.path(&["solidFill", "srgbClr"]))
                    .and_then(|c| c.attr("val"))
                    .map(str::to_owned),
                filled: sp_pr
                    .into_iter()
                    .flat_map(Element::children)
                    .find_map(|c| match c.name.as_str() {
                        "noFill" => Some(false),
                        "solidFill" | "gradFill" | "pattFill" | "blipFill" => Some(true),
                        _ => None,
                    })
                    .or_else(|| {
                        body.path(&["style", "fillRef"])
                            .and_then(|r| r.attr("idx"))
                            .map(|idx| idx.trim() != "0")
                    }),
                adj1: adj("adj1"),
                adj2: adj("adj2"),
                text: body.child("txBody").map(shape_text).unwrap_or_default(),
            }
        }
        _ => ShapeKind::Other,
    };
    Ok(Some(Shape {
        name,
        id,
        hidden: nv
            .and_then(|n| n.attr("hidden"))
            .is_some_and(|h| h == "1" || h == "true"),
        anchor,
        kind,
    }))
}

fn shape_text(body: &Element) -> String {
    let paragraphs: Vec<String> = body
        .children_named("p")
        .map(|p| {
            let mut line = String::new();
            for c in p.children() {
                match c.name.as_str() {
                    "r" | "fld" => {
                        if let Some(t) = c.child("t") {
                            line.push_str(&t.text());
                        }
                    }
                    "br" => line.push('\n'),
                    _ => {}
                }
            }
            line
        })
        .collect();
    paragraphs
        .join("\n")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}
