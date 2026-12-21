//! 成品 SOP 的工作表预览、识别和版式预填：读出网格、合并区、文字和形状，供工程师指认版式。

use std::collections::BTreeMap;

use sop_model::{
    CalloutStyle, Layout, Orientation, Paper, PreviewCell, PreviewShape, RecognizedSheet, Rect,
    ReferenceSheetClassification, ShapeKind, SheetField, SheetGrid, SheetMap, SheetPreview,
    StepCapacity, TableMap, TextFormats,
};

use crate::cellref::{self, CellRef};
use crate::error::{Result, WriteError};
use crate::grid::Marker;
use crate::inspect::{self, ShapeView};
use crate::sheet::SheetXml;
use crate::template::{CALLOUT_PREFIX, SourceBook, Template};
use crate::xml::{self, Element};

const EMU_PER_PX: i64 = 9525;
const EMU_PER_PT: f64 = 12_700.0;
/// 图片至少占画面这个比例才预填为放图区域；更小的（如页脚标志）留在母版里。
const SLOT_MIN_SHARE: f64 = 0.02;

/// `<col>`：列号从 1 起，宽度是字符数。
struct ColSpec {
    min: u32,
    max: u32,
    width: Option<f64>,
    hidden: bool,
}

/// 工作表里决定网格的设置，以及合并区和页面设置。
struct Setup {
    default_col_width: Option<f64>,
    base_col_width: f64,
    /// 磅。
    default_row_height: f64,
    cols: Vec<ColSpec>,
    /// 行号（从 1 起）到（行高磅数，是否隐藏）。
    rows: BTreeMap<u32, (Option<f64>, bool)>,
    merges: Vec<String>,
    paper: Option<Paper>,
    orientation: Orientation,
}

impl Setup {
    fn read(text: &str) -> Result<Self> {
        let mut s = Self {
            default_col_width: None,
            base_col_width: 8.0,
            default_row_height: 15.0,
            cols: Vec::new(),
            rows: BTreeMap::new(),
            merges: Vec::new(),
            paper: None,
            orientation: Orientation::Portrait,
        };
        let root = xml::root(text)?;
        for el in xml::children(text, root.inner.clone().unwrap_or(0..0))? {
            let inner = el.inner.clone().unwrap_or(0..0);
            match el.local() {
                "sheetFormatPr" => {
                    s.default_col_width = num(&el, "defaultColWidth");
                    if let Some(v) = num(&el, "baseColWidth") {
                        s.base_col_width = v;
                    }
                    if let Some(v) = num(&el, "defaultRowHeight") {
                        s.default_row_height = v;
                    }
                }
                "cols" => {
                    for c in xml::children(text, inner)? {
                        if c.local() != "col" {
                            continue;
                        }
                        if let (Some(min), Some(max)) = (int(&c, "min"), int(&c, "max")) {
                            s.cols.push(ColSpec {
                                min,
                                max,
                                width: num(&c, "width"),
                                hidden: flag(&c, "hidden"),
                            });
                        }
                    }
                }
                "sheetData" => {
                    let mut next = 1;
                    for r in xml::children(text, inner)? {
                        if r.local() != "row" {
                            continue;
                        }
                        let at = int(&r, "r").unwrap_or(next);
                        next = at + 1;
                        s.rows.insert(at, (num(&r, "ht"), flag(&r, "hidden")));
                    }
                }
                "mergeCells" => {
                    for m in xml::children(text, inner)? {
                        if let Some(r) = m.attr("ref")
                            && cellref::parse_range(&r).is_ok()
                        {
                            s.merges.push(r);
                        }
                    }
                }
                "pageSetup" => {
                    s.paper = match el.attr("paperSize").as_deref() {
                        Some("8") => Some(Paper::A3),
                        Some("9") => Some(Paper::A4),
                        _ => None,
                    };
                    if el.attr("orientation").as_deref() == Some("landscape") {
                        s.orientation = Orientation::Landscape;
                    }
                }
                _ => {}
            }
        }
        Ok(s)
    }

    /// 第 `col` 列（从 0 起）的像素宽。
    fn col_px(&self, col: u32, mdw: u32) -> i64 {
        let n = col + 1;
        match self.cols.iter().find(|c| (c.min..=c.max).contains(&n)) {
            Some(c) if c.hidden => 0,
            Some(ColSpec { width: Some(w), .. }) => width_px(*w, mdw),
            _ => self.default_col_px(mdw),
        }
    }

    fn default_col_px(&self, mdw: u32) -> i64 {
        if let Some(w) = self.default_col_width {
            return width_px(w, mdw);
        }
        // 没给默认列宽时，Excel 按基准字符数加 5 像素边距，再向上取到 8 的倍数。
        let px = (self.base_col_width * f64::from(mdw)).trunc() as i64 + 5;
        match px % 8 {
            0 => px,
            rem => px + 8 - rem,
        }
    }

    /// 第 `row` 行（从 1 起）的高度，EMU。
    fn row_emu(&self, row: u32) -> i64 {
        match self.rows.get(&row) {
            Some((_, true)) => 0,
            Some((Some(ht), false)) => (ht * EMU_PER_PT).round() as i64,
            _ => (self.default_row_height * EMU_PER_PT).round() as i64,
        }
    }

    /// 各列左边界，EMU，共 `cols + 1` 个。
    fn col_starts(&self, mdw: u32, cols: u32) -> Vec<i64> {
        let mut out = vec![0];
        let mut acc = 0;
        for c in 0..cols {
            acc += self.col_px(c, mdw) * EMU_PER_PX;
            out.push(acc);
        }
        out
    }

    /// 各行上边界，EMU，共 `rows + 1` 个。
    fn row_starts(&self, rows: u32) -> Vec<i64> {
        let mut out = vec![0];
        let mut acc = 0;
        for r in 1..=rows {
            acc += self.row_emu(r);
            out.push(acc);
        }
        out
    }
}

/// 列宽字符数换成像素，按 Excel 的算法 `trunc(((256w + trunc(128/mdw)) / 256) × mdw)`。
fn width_px(width: f64, mdw: u32) -> i64 {
    let mdw = f64::from(mdw);
    (((256.0 * width + (128.0 / mdw).trunc()) / 256.0) * mdw).trunc() as i64
}

fn num(e: &Element, key: &str) -> Option<f64> {
    e.attr(key).and_then(|v| v.trim().parse().ok())
}

fn int(e: &Element, key: &str) -> Option<u32> {
    e.attr(key).and_then(|v| v.trim().parse().ok())
}

fn flag(e: &Element, key: &str) -> bool {
    e.attr(key).is_some_and(|v| v == "1" || v == "true")
}

/// 按样式表第一个字体估默认字体的数字宽度，像素。
fn font_digit_width(styles: &[u8]) -> u32 {
    let text = String::from_utf8_lossy(styles);
    let (size, name) = first_font(&text).unwrap_or((11.0, String::new()));
    let half = (size * 96.0 / 72.0).round() / 2.0;
    // 中文字体的数字是半角，量出来是半个字高向上取整；西文字体的数字略窄，向下取整。
    let width = if is_cjk_font(&name) {
        half.ceil()
    } else {
        half.floor()
    };
    (width as u32).max(1)
}

fn first_font(text: &str) -> Option<(f64, String)> {
    let root = xml::root(text).ok()?;
    let fonts = xml::child(text, root.inner?, "fonts").ok()??;
    let font = xml::child(text, fonts.inner?, "font").ok()??;
    let inner = font.inner?;
    let size = xml::child(text, inner.clone(), "sz")
        .ok()?
        .and_then(|e| num(&e, "val"))
        .unwrap_or(11.0);
    let name = xml::child(text, inner, "name")
        .ok()?
        .and_then(|e| e.attr("val"))
        .unwrap_or_default();
    Some((size, name))
}

fn is_cjk_font(name: &str) -> bool {
    !name.is_ascii()
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "simsun" | "nsimsun" | "simhei" | "dengxian" | "microsoft yahei" | "fangsong" | "kaiti"
        )
}

/// 用形状的绝对位置（`xfrm/off`）和左上锚点反推数字宽度：Excel 存盘时两者按同一套列宽算出。
/// 没有可用的形状，或哪个宽度都对不上（每个形状差一像素以上）时用字体估计值。
fn calibrate(setup: &Setup, shapes: &[ShapeView], estimate: u32) -> u32 {
    let samples: Vec<(u32, i64, i64)> = shapes
        .iter()
        .filter_map(|s| {
            let from = s.from?;
            let (x, _) = s.off?;
            Some((from.col, from.col_off, x))
        })
        .collect();
    let Some(max_col) = samples.iter().map(|s| s.0).max() else {
        return estimate;
    };
    let error = |mdw: u32| -> i64 {
        let starts = setup.col_starts(mdw, max_col + 1);
        samples
            .iter()
            .map(|(col, off, x)| {
                let start = starts.get(*col as usize).copied().unwrap_or(0);
                (start + off - x).abs()
            })
            .sum()
    };
    let mut best = (error(estimate), estimate);
    for mdw in 4..=16 {
        let e = error(mdw);
        if e < best.0 {
            best = (e, mdw);
        }
    }
    if best.0 <= samples.len() as i64 * EMU_PER_PX {
        best.1
    } else {
        estimate
    }
}

/// 绝对坐标落在哪一格（从 0 起），超出时夹到最后一格。
fn cell_at(starts: &[i64], v: i64) -> Option<u32> {
    let last = starts.len().checked_sub(2)?;
    let i = starts
        .partition_point(|s| *s <= v)
        .saturating_sub(1)
        .min(last);
    u32::try_from(i).ok()
}

fn shape_rect(s: &ShapeView, cols: &[i64], rows: &[i64]) -> Option<Rect> {
    let at = |m: &Marker| -> Option<(i64, i64)> {
        Some((
            cols.get(m.col as usize)? + m.col_off,
            rows.get(m.row as usize)? + m.row_off,
        ))
    };
    let (x0, y0, x1, y1) = match (s.from, s.to) {
        (Some(f), Some(t)) => {
            let (x0, y0) = at(&f)?;
            let (x1, y1) = at(&t)?;
            (x0, y0, x1, y1)
        }
        (Some(f), None) => {
            let (x0, y0) = at(&f)?;
            let (cx, cy) = s.ext?;
            (x0, y0, x0 + cx, y0 + cy)
        }
        (None, _) => {
            let (x, y) = s.off?;
            let (cx, cy) = s.ext?;
            (x, y, x + cx, y + cy)
        }
    };
    Some(Rect {
        x: i32::try_from(x0).ok()?,
        y: i32::try_from(y0).ok()?,
        cx: i32::try_from((x1 - x0).max(0)).ok()?,
        cy: i32::try_from((y1 - y0).max(0)).ok()?,
    })
}

/// 矩形覆盖的单元格区域；右下角正好压在格线上时不算下一格。
fn rect_range(rect: &Rect, cols: &[i64], rows: &[i64]) -> Option<String> {
    let (x0, y0) = (i64::from(rect.x), i64::from(rect.y));
    let x1 = (x0 + i64::from(rect.cx) - 1).max(x0);
    let y1 = (y0 + i64::from(rect.cy) - 1).max(y0);
    let start = CellRef {
        row: cell_at(rows, y0)? + 1,
        col: cell_at(cols, x0)?,
    };
    let end = CellRef {
        row: cell_at(rows, y1)? + 1,
        col: cell_at(cols, x1)?,
    };
    Some(format!("{start}:{end}"))
}

fn drawing_shapes(book: &SourceBook, sheet: &str) -> Result<Vec<ShapeView>> {
    match book.drawing_xml(sheet)? {
        Some(d) => inspect::read_shapes(&d),
        None => Ok(Vec::new()),
    }
}

/// 读出一张工作表的预览。`digit_width` 给出时按它换算列宽，否则从形状位置反推；
/// `area` 是可选的画出范围（如工程师改过的打印区域），不合法时按工作簿登记的打印区域。
pub fn sheet_preview(
    book: &SourceBook,
    sheet: &str,
    digit_width: Option<u32>,
    area: Option<&str>,
) -> Result<SheetPreview> {
    let text = book.sheet_text(sheet)?;
    let setup = Setup::read(&text)?;
    let xml = SheetXml::parse(&text)?;
    let shared = book.shared_strings();
    let shapes = drawing_shapes(book, sheet)?;
    let print_area = book.print_area(sheet).map(str::to_owned);

    let chosen = area.and_then(|a| cellref::parse_range(a).ok()).or_else(|| {
        print_area
            .as_deref()
            .and_then(|a| cellref::parse_range(a).ok())
    });
    let end = match chosen {
        Some((_, end)) => end,
        None => used_end(&xml, shared, &setup, &shapes),
    };

    let mdw = match digit_width.filter(|w| *w > 0) {
        Some(w) => w,
        None => calibrate(&setup, &shapes, font_digit_width(book.styles_xml())),
    };
    let marker_cols = shapes
        .iter()
        .flat_map(|s| [s.from, s.to])
        .flatten()
        .map(|m| m.col + 2)
        .max()
        .unwrap_or(0);
    let marker_rows = shapes
        .iter()
        .flat_map(|s| [s.from, s.to])
        .flatten()
        .map(|m| m.row + 2)
        .max()
        .unwrap_or(0);
    let cols = setup.col_starts(mdw, (end.col + 1).max(marker_cols));
    let rows = setup.row_starts(end.row.max(marker_rows));
    let emu = |v: i64| i32::try_from(v).unwrap_or(i32::MAX);
    let grid = SheetGrid {
        max_digit_width_px: mdw,
        columns_emu: (0..=end.col)
            .map(|c| emu(setup.col_px(c, mdw) * EMU_PER_PX))
            .collect(),
        rows_emu: (1..=end.row).map(|r| emu(setup.row_emu(r))).collect(),
    };

    let mut cells = Vec::new();
    for (at, _) in xml.cells() {
        if at.row > end.row || at.col > end.col {
            continue;
        }
        if let Some(text) = xml.cell_text(at, shared)?
            && !text.trim().is_empty()
        {
            cells.push(PreviewCell {
                cell: at.to_string(),
                text,
            });
        }
    }
    let shapes = shapes
        .iter()
        .map(|s| {
            let rect = shape_rect(s, &cols, &rows);
            PreviewShape {
                id: s.id,
                name: s.name.clone(),
                kind: s.kind,
                range: rect.as_ref().and_then(|r| rect_range(r, &cols, &rows)),
                rect,
                fill: s.fill.clone(),
                text: s.text.clone(),
            }
        })
        .collect();

    Ok(SheetPreview {
        sheet: sheet.to_owned(),
        print_area,
        paper: setup.paper,
        orientation: setup.orientation,
        area: format!("A1:{end}"),
        grid,
        merges: setup.merges,
        cells,
        shapes,
    })
}

/// 没有打印区域时画到用到的最右下角：有文字的格、合并区和形状锚点。
fn used_end(xml: &SheetXml, shared: &[String], setup: &Setup, shapes: &[ShapeView]) -> CellRef {
    let mut end = CellRef { row: 1, col: 0 };
    let mut take = |c: CellRef| {
        end.row = end.row.max(c.row);
        end.col = end.col.max(c.col);
    };
    for (at, _) in xml.cells() {
        if xml
            .cell_text(at, shared)
            .ok()
            .flatten()
            .is_some_and(|t| !t.trim().is_empty())
        {
            take(at);
        }
    }
    for m in &setup.merges {
        if let Ok((_, b)) = cellref::parse_range(m) {
            take(b);
        }
    }
    for m in shapes.iter().flat_map(|s| [s.from, s.to]).flatten() {
        take(CellRef {
            row: m.row + 1,
            col: m.col,
        });
    }
    end
}

/// 逐张工作表判断像不像成品 SOP，并找出打印区域和字段格对得上的已有版式。
/// 读不了的表（如图表工作表）按不是作业指导书处理。
pub fn recognize(book: &SourceBook, layouts: &[Layout]) -> Result<Vec<RecognizedSheet>> {
    Ok(book
        .sheets()
        .iter()
        .map(|entry| {
            recognize_sheet(book, &entry.name, layouts).unwrap_or_else(|_| RecognizedSheet {
                name: entry.name.clone(),
                sop: false,
                matches: Vec::new(),
                classification: Some(ReferenceSheetClassification::UnreadableSheet),
            })
        })
        .collect())
}

fn recognize_sheet(book: &SourceBook, name: &str, layouts: &[Layout]) -> Result<RecognizedSheet> {
    let text = book.sheet_text(name)?;
    if xml::root(&text)?.local() != "worksheet" {
        return Err(WriteError::Template("部件不是工作表".into()));
    }
    let setup = Setup::read(&text)?;
    let pictures = drawing_shapes(book, name)?
        .iter()
        .filter(|s| s.kind == ShapeKind::Picture)
        .count();
    let xml = SheetXml::parse(&text)?;
    let area = book.print_area(name);
    let matches = layouts
        .iter()
        .filter(|l| fits(l, area, &xml, book.shared_strings()))
        .map(|l| l.id.clone())
        .collect();
    Ok(RecognizedSheet {
        name: name.to_owned(),
        sop: pictures > 0 && !setup.merges.is_empty(),
        matches,
        classification: Some(book.reference_classification(name)),
    })
}

/// 打印区域相同（工作表登记了的话），且版式登记的字段格至少一半有文字。
fn fits(layout: &Layout, area: Option<&str>, xml: &SheetXml, shared: &[String]) -> bool {
    if let Some(area) = area {
        let same = match (
            cellref::parse_range(area),
            cellref::parse_range(&layout.map.print_area),
        ) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
        if !same {
            return false;
        }
    }
    let fields = &layout.map.fields;
    let filled = fields
        .iter()
        .filter(|f| {
            CellRef::parse(&f.cell)
                .ok()
                .and_then(|c| xml.cell_text(c, shared).ok().flatten())
                .is_some_and(|t| !t.trim().is_empty())
        })
        .count();
    !fields.is_empty() && filled * 2 >= fields.len()
}

/// 新版式的写法默认值，工程师按原件改。
pub fn default_formats() -> TextFormats {
    TextFormats {
        item: "{n}、{text}".into(),
        parameter: "{name}：{value}{unit}".into(),
        standard: "{standard}".into(),
        template_no: "{templateNo}".into(),
        page_of: "第{page}页 共{pages}页".into(),
        restated_part_no: "【{fromOperation}】".into(),
        as_needed: "适量".into(),
    }
}

/// 原件里没有标注时的标注样式默认值。
pub fn default_callout_style() -> CalloutStyle {
    CalloutStyle {
        fill: "FFFF00".into(),
        line: "FF0000".into(),
        line_width: 12_700,
        text_color: "000000".into(),
        font_size: 900,
        bold: false,
        east_asian_font: "宋体".into(),
        latin_font: "Arial".into(),
    }
}

fn empty_table() -> TableMap {
    TableMap {
        first_row: 0,
        rows: 0,
        bottom_up: false,
        groups: Vec::new(),
    }
}

/// 按预览预填一个新版式：网格、打印区域、纸张方向、放图区域和标注样式取自原件；
/// 编号、名称、模板号、字段格、表格和勾选框留给工程师指认。
pub fn prefill_layout(
    book: &SourceBook,
    preview: &SheetPreview,
    formats: TextFormats,
    callout: CalloutStyle,
) -> Result<Layout> {
    let shapes = drawing_shapes(book, &preview.sheet)?;
    let callout_style = match shapes.iter().find(|s| is_callout(s)) {
        Some(s) => style_of(s, &callout),
        None => callout,
    };
    Ok(Layout {
        id: String::new(),
        name: String::new(),
        template_file: String::new(),
        template_no: String::new(),
        paper: preview.paper.unwrap_or(Paper::A4),
        orientation: preview.orientation,
        map: SheetMap {
            grid: preview.grid.clone(),
            print_area: preview
                .print_area
                .clone()
                .unwrap_or_else(|| preview.area.clone()),
            fields: Vec::new(),
            steps_capacity: None,
            materials: empty_table(),
            tools: empty_table(),
            history: empty_table(),
            checkboxes: Vec::new(),
            panel_slots: panel_slots(preview),
            formats,
            callout_style,
        },
    })
}

impl Template {
    /// 在字段指认完成后，从实际母版合并区、行列和有效字体量出容量。
    pub fn step_capacity(&self, layout: &Layout) -> Result<Option<StepCapacity>> {
        let Some(field) = layout
            .map
            .fields
            .iter()
            .find(|f| f.field == SheetField::Steps)
        else {
            return Ok(None);
        };
        let at = CellRef::parse(&field.cell)?;
        let setup = Setup::read(&self.sheet.to_xml())?;
        let end = setup
            .merges
            .iter()
            .filter_map(|r| cellref::parse_range(r).ok())
            .find(|(first, _)| *first == at)
            .map_or(at, |(_, end)| end);
        let (first_printed, last_printed) = cellref::parse_range(&layout.map.print_area)?;
        if first_printed.col > at.col
            || first_printed.row > at.row
            || last_printed.col < end.col
            || last_printed.row < end.row
        {
            return Err(WriteError::Template(format!(
                "步骤区 {at}:{end} 未完整包含在打印范围内"
            )));
        }
        let digit = layout.map.grid.max_digit_width_px.max(1);
        let width = (at.col..=end.col)
            .map(|col| setup.col_px(col, digit))
            .sum::<i64>();
        let height = (at.row..=end.row)
            .map(|row| setup.row_emu(row))
            .sum::<i64>();
        let styles =
            std::str::from_utf8(&self.styles).map_err(|e| WriteError::Xml(e.to_string()))?;
        let root = xml::root(styles)?.inner.unwrap_or(0..0);
        let index = self.sheet.style(at).unwrap_or(0) as usize;
        let (_, cell_styles) = cell_xfs(styles)?;
        let font_id = cell_styles
            .get(index)
            .and_then(|xf| int(xf, "fontId"))
            .unwrap_or(0);
        let font = xml::child(styles, root, "fonts")?
            .and_then(|fonts| fonts.inner)
            .map(|r| xml::children(styles, r))
            .transpose()?
            .unwrap_or_default();
        let size = font
            .get(font_id as usize)
            .and_then(|font| font.inner.clone())
            .map(|r| xml::child(styles, r, "sz"))
            .transpose()?
            .flatten()
            .and_then(|size| num(&size, "val"))
            .filter(|n| *n > 0.0)
            .unwrap_or(11.0);
        let alignment = cell_styles
            .get(index)
            .map(|xf| xml::child(styles, xf.inner.clone().unwrap_or(0..0), "alignment"))
            .transpose()?
            .flatten();
        if alignment
            .as_ref()
            .and_then(|a| int(a, "textRotation"))
            .is_some_and(|n| n != 0)
        {
            return Err(WriteError::Template(format!(
                "步骤区 {at}:{end} 必须使用横排文字"
            )));
        }
        let indent = alignment
            .as_ref()
            .and_then(|a| int(a, "indent"))
            .unwrap_or(0);
        let width = (width as f64 - f64::from(indent) * 3.0 * f64::from(digit)) * EMU_PER_PX as f64;
        let capacity =
            StepCapacity::from_geometry(format!("{at}:{end}"), width, height as f64, size);
        if capacity.columns < 2 || capacity.rows == 0 {
            return Err(WriteError::Template(format!(
                "步骤区 {at}:{end} 的宽高不足以印出一行文字"
            )));
        }
        Ok(Some(capacity))
    }
}

fn cell_xfs(styles: &str) -> Result<(Element, Vec<Element>)> {
    let xfs = xml::child(styles, xml::root(styles)?.inner.unwrap_or(0..0), "cellXfs")?
        .ok_or_else(|| WriteError::Template("母版缺少单元格样式表".into()))?;
    let records = xml::children(styles, xfs.inner.clone().unwrap_or(0..0))?;
    Ok((xfs, records))
}

/// 保留已开启折行的原样式；否则只克隆步骤格的一份样式，其他格继续使用母版样式。
pub(crate) fn wrapped_step_style(
    styles: &[u8],
    index: Option<u32>,
) -> Result<Option<(Vec<u8>, u32)>> {
    let styles = std::str::from_utf8(styles).map_err(|e| WriteError::Xml(e.to_string()))?;
    let (xfs, records) = cell_xfs(styles)?;
    let xf = records
        .get(index.unwrap_or(0) as usize)
        .ok_or_else(|| WriteError::Template("步骤格使用无效样式".into()))?;
    let align = xml::child(styles, xf.inner.clone().unwrap_or(0..0), "alignment")?;
    if align
        .as_ref()
        .is_some_and(|a| flag(a, "wrapText") && !flag(a, "shrinkToFit"))
        && xf.attr("applyAlignment").as_deref() != Some("0")
    {
        return Ok(None);
    }
    let attributes = |element: &Element, remove: &[&str]| -> String {
        element
            .attrs
            .iter()
            .filter(|(key, _)| !remove.contains(&xml::local(key)))
            .map(|(key, value)| format!(" {key}=\"{}\"", xml::escape_attr(value)))
            .collect()
    };
    let prefix = xf.prefix();
    let align_attrs = align
        .as_ref()
        .map_or_else(String::new, |a| attributes(a, &["wrapText", "shrinkToFit"]));
    let alignment = format!("<{prefix}alignment{align_attrs} wrapText=\"1\"/>");
    let (before, after) = match (xf.inner.clone(), align) {
        (Some(r), Some(a)) => (&styles[r.start..a.span.start], &styles[a.span.end..r.end]),
        (Some(r), None) => ("", &styles[r]),
        (None, _) => ("", ""),
    };
    let duplicate = format!(
        "<{}{attrs} applyAlignment=\"1\">{before}{alignment}{after}</{}>",
        xf.name,
        xf.name,
        attrs = attributes(xf, &["applyAlignment"])
    );
    let count = records.len();
    let end = xfs
        .inner
        .as_ref()
        .ok_or_else(|| WriteError::Template("母版的单元格样式表为空".into()))?
        .end;
    let open = format!(
        "<{}{attrs} count=\"{}\">",
        xfs.name,
        count + 1,
        attrs = attributes(&xfs, &["count"])
    );
    let mut out = styles.to_owned();
    out.insert_str(end, &duplicate);
    out.replace_range(xfs.start_tag, &open);
    Ok(Some((out.into_bytes(), count as u32)))
}

fn is_callout(s: &ShapeView) -> bool {
    !s.text.trim().is_empty()
        && (s.name.starts_with(CALLOUT_PREFIX)
            || s.preset
                .as_deref()
                .is_some_and(|p| p.to_ascii_lowercase().contains("callout")))
}

fn style_of(s: &ShapeView, fallback: &CalloutStyle) -> CalloutStyle {
    let run = s.run.as_ref();
    CalloutStyle {
        fill: s.fill.clone().unwrap_or_else(|| fallback.fill.clone()),
        line: s.line.clone().unwrap_or_else(|| fallback.line.clone()),
        line_width: s
            .line_width
            .and_then(|w| i32::try_from(w).ok())
            .unwrap_or(fallback.line_width),
        text_color: run
            .and_then(|r| r.color.clone())
            .unwrap_or_else(|| fallback.text_color.clone()),
        font_size: run.and_then(|r| r.size).unwrap_or(fallback.font_size),
        bold: run.map_or(fallback.bold, |r| r.bold),
        east_asian_font: run
            .and_then(|r| r.east_asian.clone())
            .unwrap_or_else(|| fallback.east_asian_font.clone()),
        latin_font: run
            .and_then(|r| r.latin.clone())
            .unwrap_or_else(|| fallback.latin_font.clone()),
    }
}

/// 足够大的图片所在区域，去重。
fn panel_slots(preview: &SheetPreview) -> Vec<String> {
    let width: f64 = preview.grid.columns_emu.iter().map(|v| f64::from(*v)).sum();
    let height: f64 = preview.grid.rows_emu.iter().map(|v| f64::from(*v)).sum();
    let total = width * height;
    let mut slots: Vec<String> = Vec::new();
    for s in &preview.shapes {
        let (Some(rect), Some(range)) = (&s.rect, &s.range) else {
            continue;
        };
        let share = f64::from(rect.cx) * f64::from(rect.cy) / total;
        if s.kind == ShapeKind::Picture
            && total > 0.0
            && share >= SLOT_MIN_SHARE
            && !slots.contains(range)
        {
            slots.push(range.clone());
        }
    }
    slots
}
