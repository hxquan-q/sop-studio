//! 只读查看工作簿：单元格文字、样式和绘图形状。供测试与诊断使用。

use std::ops::Range;

use sop_model::ShapeKind;

use crate::cellref::CellRef;
use crate::error::Result;
use crate::grid::Marker;
use crate::sheet::SheetXml;
use crate::template::SourceBook;
use crate::xml::{self, Element};

/// 打开的工作簿。
pub struct BookView {
    book: SourceBook,
}

impl BookView {
    pub fn open(bytes: &[u8]) -> Result<Self> {
        Ok(Self {
            book: SourceBook::open(bytes)?,
        })
    }

    pub fn sheet_names(&self) -> Vec<String> {
        self.book.sheets().iter().map(|s| s.name.clone()).collect()
    }

    pub fn hidden(&self, name: &str) -> Option<bool> {
        self.book
            .sheets()
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.hidden)
    }

    pub fn sheet(&self, name: &str) -> Result<SheetView> {
        let xml = self.book.sheet_xml(name)?;
        let shapes = match self.book.drawing_xml(name)? {
            Some(d) => read_shapes(&d)?,
            None => Vec::new(),
        };
        Ok(SheetView {
            xml,
            shared: self.book.shared_strings().to_vec(),
            shapes,
        })
    }
}

/// 一张工作表。
pub struct SheetView {
    xml: SheetXml,
    shared: Vec<String>,
    shapes: Vec<ShapeView>,
}

impl SheetView {
    pub fn text(&self, cell: &str) -> Result<Option<String>> {
        self.xml.cell_text(CellRef::parse(cell)?, &self.shared)
    }

    pub fn style(&self, cell: &str) -> Result<Option<u32>> {
        Ok(self.xml.style(CellRef::parse(cell)?))
    }

    pub fn shapes(&self) -> &[ShapeView] {
        &self.shapes
    }

    pub fn shape(&self, name: &str) -> Option<&ShapeView> {
        self.shapes.iter().find(|s| s.name == name)
    }
}

/// 绘图里的一个形状。
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeView {
    pub name: String,
    pub id: u32,
    pub kind: ShapeKind,
    pub from: Option<Marker>,
    pub to: Option<Marker>,
    pub off: Option<(i64, i64)>,
    pub ext: Option<(i64, i64)>,
    /// 预设几何名，如 `wedgeRoundRectCallout`。
    pub preset: Option<String>,
    /// 形状调整值（如标注的 `adj1`、`adj2`）。
    pub adj: Vec<(String, i64)>,
    pub fill: Option<String>,
    /// 线条的纯色，RRGGBB。
    pub line: Option<String>,
    /// 线宽，EMU。
    pub line_width: Option<i64>,
    /// 文字，段落之间用 `\n` 连接。
    pub text: String,
    /// 第一段文字的字形。
    pub run: Option<RunStyle>,
}

/// 一段文字的字形。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunStyle {
    /// 字号，百分之一磅。
    pub size: Option<u32>,
    pub bold: bool,
    pub color: Option<String>,
    pub east_asian: Option<String>,
    pub latin: Option<String>,
}

pub(crate) fn read_shapes(text: &str) -> Result<Vec<ShapeView>> {
    let root = xml::root(text)?;
    let Some(inner) = root.inner else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for anchor in xml::children(text, inner)? {
        if !matches!(
            anchor.local(),
            "twoCellAnchor" | "oneCellAnchor" | "absoluteAnchor"
        ) {
            continue;
        }
        let Some(range) = anchor.inner.clone() else {
            continue;
        };
        let parts = xml::children(text, range)?;
        let from = match parts.iter().find(|e| e.local() == "from") {
            Some(e) => Some(marker(text, e)?),
            None => None,
        };
        let to = match parts.iter().find(|e| e.local() == "to") {
            Some(e) => Some(marker(text, e)?),
            None => None,
        };
        let Some(shape) = parts
            .iter()
            .find(|e| matches!(e.local(), "sp" | "pic" | "cxnSp" | "grpSp" | "graphicFrame"))
        else {
            continue;
        };
        out.push(read_shape(text, shape, from, to)?);
    }
    Ok(out)
}

fn read_shape(
    text: &str,
    shape: &Element,
    from: Option<Marker>,
    to: Option<Marker>,
) -> Result<ShapeView> {
    let inner = shape.inner.clone().unwrap_or(0..0);
    let pr = xml::elements_in(text, inner.clone(), "cNvPr")?;
    let pr = pr.first();
    let mut view = ShapeView {
        name: pr.and_then(|e| e.attr("name")).unwrap_or_default(),
        id: pr
            .and_then(|e| e.attr("id"))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        kind: match shape.local() {
            "pic" => ShapeKind::Picture,
            "sp" => ShapeKind::Shape,
            "grpSp" => ShapeKind::Group,
            _ => ShapeKind::Other,
        },
        from,
        to,
        off: None,
        ext: None,
        preset: None,
        adj: Vec::new(),
        fill: None,
        line: None,
        line_width: None,
        text: String::new(),
        run: None,
    };
    if let Some(sp_pr) = xml::child(text, inner.clone(), "spPr")? {
        let sp_inner = sp_pr.inner.clone().unwrap_or(0..0);
        if let Some(xfrm) = xml::child(text, sp_inner.clone(), "xfrm")? {
            let x_inner = xfrm.inner.clone().unwrap_or(0..0);
            view.off = pair(text, x_inner.clone(), "off", "x", "y")?;
            view.ext = pair(text, x_inner, "ext", "cx", "cy")?;
        }
        if let Some(geom) = xml::child(text, sp_inner.clone(), "prstGeom")? {
            view.preset = geom.attr("prst");
            if let Some(av) = xml::child(text, geom.inner.unwrap_or(0..0), "avLst")? {
                for gd in xml::children(text, av.inner.unwrap_or(0..0))? {
                    let value = gd
                        .attr("fmla")
                        .and_then(|f| f.strip_prefix("val ").and_then(|v| v.trim().parse().ok()));
                    if let (Some(name), Some(value)) = (gd.attr("name"), value) {
                        view.adj.push((name, value));
                    }
                }
            }
        }
        view.fill = solid_color(text, sp_inner.clone())?;
        if let Some(ln) = xml::child(text, sp_inner, "ln")? {
            view.line_width = ln.attr("w").and_then(|w| w.parse().ok());
            view.line = solid_color(text, ln.inner.unwrap_or(0..0))?;
        }
    }
    if let Some(body) = xml::child(text, inner, "txBody")? {
        let mut lines = Vec::new();
        for p in xml::children(text, body.inner.unwrap_or(0..0))? {
            if p.local() != "p" {
                continue;
            }
            let p_inner = p.inner.unwrap_or(0..0);
            if view.run.is_none()
                && let Some(r) = xml::child(text, p_inner.clone(), "r")?
                && let Some(r_pr) = xml::child(text, r.inner.unwrap_or(0..0), "rPr")?
            {
                view.run = Some(run_style(text, &r_pr)?);
            }
            lines.push(xml::rich_text(text, p_inner)?);
        }
        view.text = lines.join("\n");
    }
    Ok(view)
}

/// 区间内 `solidFill/srgbClr` 的颜色。
fn solid_color(text: &str, range: Range<usize>) -> Result<Option<String>> {
    let Some(fill) = xml::child(text, range, "solidFill")? else {
        return Ok(None);
    };
    Ok(xml::child(text, fill.inner.unwrap_or(0..0), "srgbClr")?.and_then(|c| c.attr("val")))
}

fn run_style(text: &str, r_pr: &Element) -> Result<RunStyle> {
    let inner = r_pr.inner.clone().unwrap_or(0..0);
    let typeface = |local: &str| -> Result<Option<String>> {
        Ok(xml::child(text, inner.clone(), local)?.and_then(|e| e.attr("typeface")))
    };
    Ok(RunStyle {
        size: r_pr.attr("sz").and_then(|v| v.parse().ok()),
        bold: r_pr.attr("b").is_some_and(|b| b == "1" || b == "true"),
        color: solid_color(text, inner.clone())?,
        east_asian: typeface("ea")?,
        latin: typeface("latin")?,
    })
}

fn marker(text: &str, e: &Element) -> Result<Marker> {
    let mut m = Marker {
        col: 0,
        col_off: 0,
        row: 0,
        row_off: 0,
    };
    for c in xml::children(text, e.inner.clone().unwrap_or(0..0))? {
        let v = xml::inner_text(text, &c).trim();
        match c.local() {
            "col" => m.col = v.parse().unwrap_or(0),
            "colOff" => m.col_off = v.parse().unwrap_or(0),
            "row" => m.row = v.parse().unwrap_or(0),
            "rowOff" => m.row_off = v.parse().unwrap_or(0),
            _ => {}
        }
    }
    Ok(m)
}

fn pair(
    text: &str,
    range: Range<usize>,
    local: &str,
    a: &str,
    b: &str,
) -> Result<Option<(i64, i64)>> {
    let Some(e) = xml::child(text, range, local)? else {
        return Ok(None);
    };
    let get = |k: &str| e.attr(k).and_then(|v| v.parse::<i64>().ok());
    Ok(get(a).zip(get(b)))
}
