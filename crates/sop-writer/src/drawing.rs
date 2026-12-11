//! DrawingML 绘图部件：按形状名查找、删除、改色和追加锚点。

use std::ops::Range;

use sop_model::{Callout, CalloutStyle, Panel, Point, Rect};

use crate::error::{Result, WriteError};
use crate::grid::Marker;
use crate::xml::{self, Element};

const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const ANCHORS: [&str; 3] = ["twoCellAnchor", "oneCellAnchor", "absoluteAnchor"];

/// 一个锚点及其中第一个形状的标识。
#[derive(Debug, Clone)]
pub struct AnchorInfo {
    pub span: Range<usize>,
    pub name: String,
    pub id: u32,
    /// 锚点内引用的关系 ID（图片等）。
    pub embeds: Vec<String>,
}

/// 可编辑的绘图部件。
#[derive(Debug, Clone)]
pub struct Drawing {
    text: String,
    xdr: String,
    a: String,
    r: String,
}

impl Drawing {
    pub fn parse(text: &str) -> Result<Self> {
        let mut d = Self {
            text: text.to_owned(),
            xdr: String::new(),
            a: String::new(),
            r: String::new(),
        };
        let root = xml::root(text)?;
        if root.local() != "wsDr" {
            return Err(WriteError::Template("绘图部件的根元素不是 wsDr".into()));
        }
        d.xdr = root.prefix().to_owned();
        d.a = d.ensure_ns("a", NS_A)?;
        d.r = d.ensure_ns("r", NS_R)?;
        Ok(d)
    }

    /// 返回给定命名空间的前缀（带冒号）；根元素未声明时补上声明。
    fn ensure_ns(&mut self, preferred: &str, uri: &str) -> Result<String> {
        let root = xml::root(&self.text)?;
        for (k, v) in &root.attrs {
            if v == uri
                && let Some(p) = k.strip_prefix("xmlns:")
            {
                return Ok(format!("{p}:"));
            }
        }
        let mut name = preferred.to_owned();
        let mut n = 1;
        while root
            .attrs
            .iter()
            .any(|(k, _)| *k == format!("xmlns:{name}"))
        {
            name = format!("{preferred}{n}");
            n += 1;
        }
        let tag_end = root.start_tag.end;
        let insert_at = tag_end.saturating_sub(
            if self.text.get(..tag_end).is_some_and(|t| t.ends_with("/>")) {
                2
            } else {
                1
            },
        );
        self.text
            .insert_str(insert_at, &format!(" xmlns:{name}=\"{uri}\""));
        Ok(format!("{name}:"))
    }

    pub fn to_xml(&self) -> &str {
        &self.text
    }

    pub fn into_xml(self) -> String {
        self.text
    }

    fn root_inner(&self) -> Result<Range<usize>> {
        let root = xml::root(&self.text)?;
        Ok(root.inner.unwrap_or(root.span.end..root.span.end))
    }

    fn anchor_elements(&self) -> Result<Vec<Element>> {
        Ok(xml::children(&self.text, self.root_inner()?)?
            .into_iter()
            .filter(|e| ANCHORS.contains(&e.local()))
            .collect())
    }

    pub fn anchors(&self) -> Result<Vec<AnchorInfo>> {
        let mut out = Vec::new();
        for el in self.anchor_elements()? {
            let range = el.inner.clone().unwrap_or(0..0);
            let all = xml::descendants(&self.text, range)?;
            let pr = all.iter().find(|e| e.local() == "cNvPr");
            let name = pr.and_then(|e| e.attr("name")).unwrap_or_default();
            let id = pr
                .and_then(|e| e.attr("id"))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let embeds = all
                .iter()
                .flat_map(|e| e.attrs.iter())
                .filter(|(k, _)| {
                    k.strip_prefix(self.r.as_str())
                        .is_some_and(|l| matches!(l, "embed" | "link" | "id"))
                })
                .map(|(_, v)| v.clone())
                .collect();
            out.push(AnchorInfo {
                span: el.span,
                name,
                id,
                embeds,
            });
        }
        Ok(out)
    }

    /// 删除满足条件的锚点及其前导空白。
    pub fn remove_where(
        &mut self,
        mut pred: impl FnMut(&AnchorInfo) -> bool,
    ) -> Result<Vec<AnchorInfo>> {
        let anchors = self.anchors()?;
        let mut removed = Vec::new();
        for a in anchors.into_iter().rev() {
            if !pred(&a) {
                continue;
            }
            let head = self.text.get(..a.span.start).unwrap_or("");
            let start = head.trim_end().len();
            self.text.replace_range(start..a.span.end, "");
            removed.push(a);
        }
        removed.reverse();
        Ok(removed)
    }

    /// 形状 `spPr/solidFill/srgbClr` 元素。
    fn fill_element(&self, shape: &str) -> Result<Option<Element>> {
        let Some(anchor) = self
            .anchor_elements()?
            .into_iter()
            .find(|el| first_name(&self.text, el).as_deref() == Some(shape))
        else {
            return Ok(None);
        };
        let mut cur = anchor;
        for step in [None, Some("spPr"), Some("solidFill"), Some("srgbClr")] {
            let Some(inner) = cur.inner.clone() else {
                return Ok(None);
            };
            let next = xml::children(&self.text, inner)?
                .into_iter()
                .find(|c| match step {
                    None => matches!(c.local(), "sp" | "pic" | "cxnSp"),
                    Some(name) => c.local() == name,
                });
            match next {
                Some(n) => cur = n,
                None => return Ok(None),
            }
        }
        Ok(Some(cur))
    }

    /// 形状的纯色填充（十六进制 RGB）。
    pub fn shape_fill(&self, shape: &str) -> Result<Option<String>> {
        Ok(self.fill_element(shape)?.and_then(|e| e.attr("val")))
    }

    /// 锚点左上角所在的单元格坐标（如 `J6`）。
    pub fn anchor_cell(&self, anchor: &AnchorInfo) -> Option<String> {
        let slice = self.text.get(anchor.span.clone())?;
        let from_start = slice.find(":from>")?;
        let from_body = &slice[from_start + 6..];
        let from_end = from_body.find(":from>")?;
        let from = &from_body[..from_end];
        let col = extract_tag_u32(from, "col")?;
        let row = extract_tag_u32(from, "row")?;
        Some(format!("{}{}", col_letters(col), row + 1))
    }

    /// 锚点内是否含 `solidFill` 纯色填充。
    pub fn anchor_has_solid_fill(&self, anchor: &AnchorInfo) -> bool {
        self.text
            .get(anchor.span.clone())
            .is_some_and(|s| s.contains("solidFill") && s.contains("srgbClr"))
    }

    /// 按形状 ID 重命名锚点内第一个 `cNvPr` 的 `name` 属性。
    pub fn rename_anchor_by_id(&mut self, id: u32, new_name: &str) -> Result<bool> {
        let target_id = id.to_string();
        for anchor in self.anchor_elements()? {
            let Some(inner) = anchor.inner.clone() else {
                continue;
            };
            let mut stack = vec![inner];
            while let Some(range) = stack.pop() {
                for child in xml::children(&self.text, range)? {
                    if child.local() == "cNvPr"
                        && child.attr("id").as_deref() == Some(target_id.as_str())
                    {
                        let attrs: Vec<(String, String)> = child
                            .attrs
                            .iter()
                            .map(|(k, v)| {
                                if xml::local(k) == "name" {
                                    (k.clone(), new_name.to_owned())
                                } else {
                                    (k.clone(), v.clone())
                                }
                            })
                            .collect();
                        let empty = child.inner.is_none();
                        self.text.replace_range(
                            child.start_tag,
                            &xml::start_tag(&child.name, &attrs, empty),
                        );
                        return Ok(true);
                    }
                    if let Some(sub) = child.inner {
                        stack.push(sub);
                    }
                }
            }
        }
        Ok(false)
    }

    /// 改形状的纯色填充；形状不存在或没有纯色填充时报错。
    pub fn set_fill(&mut self, shape: &str, color: &str) -> Result<()> {
        let el = self
            .fill_element(shape)?
            .ok_or_else(|| WriteError::Template(format!("形状 {shape} 没有可改的纯色填充")))?;
        let attrs: Vec<(String, String)> = el
            .attrs
            .iter()
            .map(|(k, v)| {
                if xml::local(k) == "val" {
                    (k.clone(), color.to_owned())
                } else {
                    (k.clone(), v.clone())
                }
            })
            .collect();
        let empty = el.inner.is_none();
        self.text
            .replace_range(el.start_tag, &xml::start_tag(&el.name, &attrs, empty));
        Ok(())
    }

    /// 在最后一个锚点之后追加锚点。
    pub fn append(&mut self, anchor: &str) -> Result<()> {
        let root = xml::root(&self.text)?;
        if root.inner.is_none() {
            return Err(WriteError::Template("绘图部件是自闭合的 wsDr".into()));
        }
        let at = match self.anchor_elements()?.last() {
            Some(last) => last.span.end,
            None => root.start_tag.end,
        };
        self.text.insert_str(at, &format!("\n\n    {anchor}"));
        Ok(())
    }

    /// 已用的最大形状 ID。
    pub fn max_id(&self) -> Result<u32> {
        Ok(xml::elements(&self.text, "cNvPr")?
            .iter()
            .filter_map(|e| e.attr("id"))
            .filter_map(|v| v.parse::<u32>().ok())
            .max()
            .unwrap_or(1))
    }

    fn marker_xml(&self, tag: &str, m: &Marker) -> String {
        let x = &self.xdr;
        format!(
            "<{x}{tag}><{x}col>{}</{x}col><{x}colOff>{}</{x}colOff><{x}row>{}</{x}row><{x}rowOff>{}</{x}rowOff></{x}{tag}>",
            m.col, m.col_off, m.row, m.row_off
        )
    }

    fn xfrm(&self, rect: &Rect) -> String {
        let a = &self.a;
        format!(
            "<{a}xfrm><{a}off x=\"{}\" y=\"{}\"/><{a}ext cx=\"{}\" cy=\"{}\"/></{a}xfrm>",
            rect.x, rect.y, rect.cx, rect.cy
        )
    }

    /// 图片锚点。
    pub fn pic_anchor(&self, span: (Marker, Marker), id: u32, panel: &Panel, rid: &str) -> String {
        let (x, a, r) = (&self.xdr, &self.a, &self.r);
        format!(
            "<{x}twoCellAnchor editAs=\"oneCell\">\n      {}{}\n      <{x}pic>\n        <{x}nvPicPr>\n          <{x}cNvPr id=\"{id}\" name=\"{}\"/>\n          <{x}cNvPicPr><{a}picLocks noChangeAspect=\"1\"/></{x}cNvPicPr>\n        </{x}nvPicPr>\n        <{x}blipFill>\n          <{a}blip {r}embed=\"{}\"/>\n          <{a}stretch><{a}fillRect/></{a}stretch>\n        </{x}blipFill>\n        <{x}spPr>\n          {}\n          <{a}prstGeom prst=\"rect\"><{a}avLst/></{a}prstGeom>\n        </{x}spPr>\n      </{x}pic>\n      <{x}clientData/>\n    </{x}twoCellAnchor>",
            self.marker_xml("from", &span.0),
            self.marker_xml("to", &span.1),
            xml::escape_attr(&panel.id),
            xml::escape_attr(rid),
            self.xfrm(&panel.rect),
        )
    }

    /// 标注锚点：圆角矩形标注，引线尖端指向 `tip`，文字按 `\n` 分行。
    pub fn callout_anchor(
        &self,
        span: (Marker, Marker),
        id: u32,
        callout: &Callout,
        style: &CalloutStyle,
    ) -> String {
        let (x, a) = (&self.xdr, &self.a);
        let (adj1, adj2) = callout_adjust(&callout.rect, &callout.tip);
        let lines: Vec<&str> = callout.text.split('\n').collect();
        // 框高够放两行字（行高按字号的 1.2 倍）时按框宽折行；单行高的框不折行，估宽偏窄时文字向两侧溢出。
        let line_height = i64::from(style.font_size) * 127 * 6 / 5;
        let wrap = if lines.len() > 1 || i64::from(callout.rect.cy) >= 2 * line_height {
            "square"
        } else {
            "none"
        };
        let bold = if style.bold { " b=\"1\"" } else { "" };
        let mut paras = String::new();
        for line in &lines {
            paras.push_str(&format!(
                "<{a}p><{a}pPr algn=\"ctr\"/><{a}r><{a}rPr lang=\"zh-CN\" sz=\"{}\"{bold}><{a}solidFill><{a}srgbClr val=\"{}\"/></{a}solidFill><{a}ea typeface=\"{}\"/><{a}latin typeface=\"{}\"/></{a}rPr><{a}t>{}</{a}t></{a}r></{a}p>",
                style.font_size,
                xml::escape_attr(&style.text_color),
                xml::escape_attr(&style.east_asian_font),
                xml::escape_attr(&style.latin_font),
                xml::escape_text(line),
            ));
        }
        format!(
            "<{x}twoCellAnchor>\n      {}{}\n      <{x}sp macro=\"\" textlink=\"\">\n        <{x}nvSpPr>\n          <{x}cNvPr id=\"{id}\" name=\"{}\"/>\n          <{x}cNvSpPr/>\n        </{x}nvSpPr>\n        <{x}spPr>\n          {}\n          <{a}prstGeom prst=\"wedgeRoundRectCallout\"><{a}avLst><{a}gd name=\"adj1\" fmla=\"val {adj1}\"/><{a}gd name=\"adj2\" fmla=\"val {adj2}\"/></{a}avLst></{a}prstGeom>\n          <{a}solidFill><{a}srgbClr val=\"{}\"/></{a}solidFill>\n          <{a}ln w=\"{}\"><{a}solidFill><{a}srgbClr val=\"{}\"/></{a}solidFill></{a}ln>\n        </{x}spPr><{x}txBody><{a}bodyPr lIns=\"6350\" tIns=\"3175\" rIns=\"6350\" bIns=\"3175\" vertOverflow=\"overflow\" horzOverflow=\"overflow\" wrap=\"{wrap}\" anchor=\"ctr\" anchorCtr=\"0\"/><{a}lstStyle/>{paras}</{x}txBody>\n      </{x}sp>\n      <{x}clientData/>\n    </{x}twoCellAnchor>",
            self.marker_xml("from", &span.0),
            self.marker_xml("to", &span.1),
            xml::escape_attr(&callout.id),
            self.xfrm(&callout.rect),
            xml::escape_attr(&style.fill),
            style.line_width,
            xml::escape_attr(&style.line),
        )
    }
}

fn first_name(text: &str, anchor: &Element) -> Option<String> {
    let inner = anchor.inner.clone()?;
    xml::elements_in(text, inner, "cNvPr")
        .ok()?
        .first()
        .and_then(|e| e.attr("name"))
}

fn extract_tag_u32(xml_slice: &str, local: &str) -> Option<u32> {
    let open = format!(":{local}>");
    let start = xml_slice.find(&open).map(|i| i + open.len()).or_else(|| {
        let plain = format!("<{local}>");
        xml_slice.find(&plain).map(|i| i + plain.len())
    })?;
    let rest = &xml_slice[start..];
    let end = rest.find('<')?;
    rest[..end].trim().parse().ok()
}

fn col_letters(mut col: u32) -> String {
    let mut out = Vec::new();
    loop {
        out.push((b'A' + (col % 26) as u8) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    out.into_iter().rev().collect()
}

/// 由标注框和尖端位置算 `adj1`、`adj2`（以框中心为原点、框宽高的十万分比）。
pub fn callout_adjust(rect: &Rect, tip: &Point) -> (i64, i64) {
    let ratio = |p: i32, o: i32, size: i32| -> i64 {
        if size == 0 {
            return 0;
        }
        (((f64::from(p) - f64::from(o)) / f64::from(size) - 0.5) * 100_000.0).round() as i64
    };
    (ratio(tip.x, rect.x, rect.cx), ratio(tip.y, rect.y, rect.cy))
}

/// 由标注框和 `adj1`、`adj2` 反算尖端位置。
pub fn callout_tip(rect: &Rect, adj1: i64, adj2: i64) -> (f64, f64) {
    let at = |o: i32, size: i32, adj: i64| {
        f64::from(o) + f64::from(size) * (0.5 + adj as f64 / 100_000.0)
    };
    (at(rect.x, rect.cx, adj1), at(rect.y, rect.cy, adj2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchor_cell_fill_and_rename_by_id() -> Result<()> {
        let xml = r#"<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><xdr:twoCellAnchor><xdr:from><xdr:col>9</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>5</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:sp><xdr:nvSpPr><xdr:cNvPr id="4" name="AutoShape 2"/><xdr:cNvSpPr/></xdr:nvSpPr><xdr:spPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></xdr:spPr></xdr:sp><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>"#;
        let mut drawing = Drawing::parse(xml)?;
        let anchors = drawing.anchors()?;
        assert_eq!(anchors.len(), 1);
        assert_eq!(drawing.anchor_cell(&anchors[0]).as_deref(), Some("J6"));
        assert!(drawing.anchor_has_solid_fill(&anchors[0]));
        assert!(drawing.rename_anchor_by_id(4, "Chk_hsf_yes")?);
        assert!(!drawing.rename_anchor_by_id(99, "Chk_hsf_no")?);
        assert_eq!(
            drawing.shape_fill("Chk_hsf_yes")?.as_deref(),
            Some("FFFFFF")
        );
        Ok(())
    }
}
