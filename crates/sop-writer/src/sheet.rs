//! 工作表 XML：只解析 `sheetData` 的行和单元格，其余部分原样保留。

use crate::cellref::CellRef;
use crate::error::{Result, WriteError};
use crate::xml::{self, Element};

#[derive(Debug, Clone)]
struct Cell {
    col: u32,
    raw: String,
}

#[derive(Debug, Clone)]
struct Row {
    r: u32,
    /// 开始标签，不含 `>` 或 `/>`。
    open: String,
    cells: Vec<Cell>,
    /// 单元格之后的其他子元素（如 extLst），原样保留。
    extra: String,
}

/// 可编辑的工作表。
#[derive(Debug, Clone)]
pub struct SheetXml {
    before: String,
    after: String,
    prefix: String,
    rows: Vec<Row>,
}

impl SheetXml {
    pub fn parse(text: &str) -> Result<Self> {
        let root = xml::root(text)?;
        let inner = root
            .inner
            .clone()
            .ok_or_else(|| WriteError::Template("工作表是空的".into()))?;
        let data = xml::child(text, inner, "sheetData")?
            .ok_or_else(|| WriteError::Template("工作表缺少 sheetData".into()))?;
        let prefix = data.prefix().to_owned();
        let (before, after, rows) = match data.inner.clone() {
            Some(r) => (
                text.get(..r.start).unwrap_or("").to_owned(),
                text.get(r.end..).unwrap_or("").to_owned(),
                parse_rows(text, r)?,
            ),
            None => (
                format!(
                    "{}<{prefix}sheetData>",
                    text.get(..data.span.start).unwrap_or("")
                ),
                format!(
                    "</{prefix}sheetData>{}",
                    text.get(data.span.end..).unwrap_or("")
                ),
                Vec::new(),
            ),
        };
        Ok(Self {
            before,
            after,
            prefix,
            rows,
        })
    }

    pub fn to_xml(&self) -> String {
        let p = &self.prefix;
        let mut s = self.before.clone();
        for row in &self.rows {
            if row.cells.is_empty() && row.extra.is_empty() {
                s.push_str(&row.open);
                s.push_str("/>");
            } else {
                s.push_str(&row.open);
                s.push('>');
                for c in &row.cells {
                    s.push_str(&c.raw);
                }
                s.push_str(&row.extra);
                s.push_str(&format!("</{p}row>"));
            }
        }
        s.push_str(&self.after);
        s
    }

    /// 单元格原文。
    pub fn cell(&self, at: CellRef) -> Option<&str> {
        self.rows
            .iter()
            .find(|r| r.r == at.row)
            .and_then(|r| r.cells.iter().find(|c| c.col == at.col))
            .map(|c| c.raw.as_str())
    }

    /// 单元格的样式序号。
    pub fn style(&self, at: CellRef) -> Option<u32> {
        let raw = self.cell(at)?;
        cell_attr(raw, "s").and_then(|s| s.parse().ok())
    }

    /// 单元格是否有值（不论类型）。
    pub fn has_value(&self, at: CellRef) -> bool {
        self.cell(at).is_some_and(|raw| {
            xml::root(raw)
                .ok()
                .and_then(|e| e.inner)
                .is_some_and(|r| !r.is_empty())
        })
    }

    /// 读出单元格显示的文字；`shared` 是共享字符串表（已解出的文字）。
    pub fn cell_text(&self, at: CellRef, shared: &[String]) -> Result<Option<String>> {
        let Some(raw) = self.cell(at) else {
            return Ok(None);
        };
        let c = xml::root(raw)?;
        let Some(inner) = c.inner.clone() else {
            return Ok(None);
        };
        match c.attr("t").as_deref() {
            Some("inlineStr") => match xml::child(raw, inner, "is")? {
                Some(is) => Ok(Some(xml::rich_text(raw, is.inner.unwrap_or(0..0))?)),
                None => Ok(None),
            },
            Some("s") => {
                let v = value_of(raw, inner)?;
                let idx: usize = v
                    .trim()
                    .parse()
                    .map_err(|_| WriteError::Xml(format!("{at} 的共享字符串序号无效")))?;
                Ok(shared.get(idx).cloned())
            }
            _ => {
                let v = value_of(raw, inner)?;
                Ok(if v.is_empty() { None } else { Some(v) })
            }
        }
    }

    /// 用原文替换或插入单元格，保持行列有序。
    pub fn set_raw(&mut self, at: CellRef, raw: String) {
        let p = self.prefix.clone();
        let idx = match self.rows.binary_search_by_key(&at.row, |r| r.r) {
            Ok(i) => i,
            Err(i) => {
                self.rows.insert(
                    i,
                    Row {
                        r: at.row,
                        open: format!("<{p}row r=\"{}\"", at.row),
                        cells: Vec::new(),
                        extra: String::new(),
                    },
                );
                i
            }
        };
        if let Some(row) = self.rows.get_mut(idx) {
            match row.cells.binary_search_by_key(&at.col, |c| c.col) {
                Ok(i) => {
                    if let Some(c) = row.cells.get_mut(i) {
                        c.raw = raw;
                    }
                }
                Err(i) => row.cells.insert(i, Cell { col: at.col, raw }),
            }
        }
    }

    pub fn set_text(&mut self, at: CellRef, style: Option<u32>, text: &str) {
        let p = self.prefix.clone();
        let raw = format!(
            "<{p}c r=\"{at}\"{} t=\"inlineStr\"><{p}is><{p}t xml:space=\"preserve\">{}</{p}t></{p}is></{p}c>",
            style_attr(style),
            xml::escape_text(text)
        );
        self.set_raw(at, raw);
    }

    pub fn set_number(&mut self, at: CellRef, style: Option<u32>, value: f64) {
        let p = self.prefix.clone();
        let raw = format!(
            "<{p}c r=\"{at}\"{} t=\"n\"><{p}v>{value}</{p}v></{p}c>",
            style_attr(style)
        );
        self.set_raw(at, raw);
    }

    /// 清空值，保留样式。原本没有这个单元格且无样式时不新增。
    pub fn clear(&mut self, at: CellRef, style: Option<u32>) {
        if style.is_none() && self.cell(at).is_none() {
            return;
        }
        let p = self.prefix.clone();
        let raw = format!("<{p}c r=\"{at}\"{}/>", style_attr(style));
        self.set_raw(at, raw);
    }

    /// 把共享字符串单元格改成内联字符串。`shared_raw` 是每个 `si` 的内容原文。
    pub fn inline_shared(&mut self, shared_raw: &[String]) -> Result<()> {
        for row in &mut self.rows {
            for cell in &mut row.cells {
                let c = xml::root(&cell.raw)?;
                if c.attr("t").as_deref() != Some("s") {
                    continue;
                }
                let inner = c.inner.clone().unwrap_or(0..0);
                let v = value_of(&cell.raw, inner)?;
                let idx: usize = v
                    .trim()
                    .parse()
                    .map_err(|_| WriteError::Xml("共享字符串序号无效".into()))?;
                let si = shared_raw
                    .get(idx)
                    .ok_or_else(|| WriteError::Xml(format!("共享字符串 {idx} 不存在")))?;
                let mut attrs: Vec<(String, String)> = c
                    .attrs
                    .iter()
                    .filter(|(k, _)| xml::local(k) != "t")
                    .cloned()
                    .collect();
                attrs.push(("t".into(), "inlineStr".into()));
                let p = c.prefix();
                cell.raw = format!(
                    "{}<{p}is>{si}</{p}is></{p}c>",
                    xml::start_tag(&c.name, &attrs, false)
                );
            }
        }
        Ok(())
    }

    /// 所有单元格地址及原文。
    pub fn cells(&self) -> impl Iterator<Item = (CellRef, &str)> {
        self.rows.iter().flat_map(|r| {
            r.cells.iter().map(move |c| {
                (
                    CellRef {
                        row: r.r,
                        col: c.col,
                    },
                    c.raw.as_str(),
                )
            })
        })
    }
}

fn parse_rows(text: &str, range: std::ops::Range<usize>) -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    let mut last_r = 0u32;
    for el in xml::children(text, range)? {
        if el.local() != "row" {
            continue;
        }
        let r = match el.attr("r") {
            Some(v) => v
                .parse()
                .map_err(|_| WriteError::Xml(format!("行号 {v} 无效")))?,
            None => last_r + 1,
        };
        last_r = r;
        rows.push(Row {
            r,
            open: el.open(text).to_owned(),
            cells: Vec::new(),
            extra: String::new(),
        });
        let Some(inner) = el.inner.clone() else {
            continue;
        };
        let mut last_col: Option<u32> = None;
        let mut cells = Vec::new();
        let mut extra = String::new();
        for c in xml::children(text, inner)? {
            let raw = text.get(c.span.clone()).unwrap_or("").to_owned();
            if c.local() != "c" {
                extra.push_str(&raw);
                continue;
            }
            let col = match c.attr("r") {
                Some(v) => CellRef::parse(&v)?.col,
                None => last_col.map_or(0, |x| x + 1),
            };
            last_col = Some(col);
            cells.push(Cell { col, raw });
        }
        if let Some(row) = rows.last_mut() {
            row.cells = cells;
            row.extra = extra;
        }
    }
    Ok(rows)
}

fn style_attr(style: Option<u32>) -> String {
    style.map(|s| format!(" s=\"{s}\"")).unwrap_or_default()
}

fn cell_attr(raw: &str, name: &str) -> Option<String> {
    xml::root(raw).ok().and_then(|e: Element| e.attr(name))
}

fn value_of(raw: &str, inner: std::ops::Range<usize>) -> Result<String> {
    match xml::child(raw, inner, "v")? {
        Some(v) => Ok(xml::unescape(xml::inner_text(raw, &v))?.into_owned()),
        None => Ok(String::new()),
    }
}
