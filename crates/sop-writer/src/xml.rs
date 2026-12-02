//! 不依赖命名空间前缀的 XML 片段工具。元素位置都是字节偏移，便于原样保留未改动的部分。

use std::borrow::Cow;
use std::ops::Range;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::error::Result;

/// 一个元素：限定名、属性、在原文中的位置。
#[derive(Debug, Clone)]
pub struct Element {
    /// 带前缀的名字，如 `xdr:cNvPr`。
    pub name: String,
    pub attrs: Vec<(String, String)>,
    /// 整个元素（含起止标签）。
    pub span: Range<usize>,
    /// 开始标签。
    pub start_tag: Range<usize>,
    /// 内容区间；自闭合元素为 `None`。
    pub inner: Option<Range<usize>>,
}

impl Element {
    pub fn local(&self) -> &str {
        local(&self.name)
    }

    /// 前缀加冒号，如 `xdr:`；无前缀时为空串。
    pub fn prefix(&self) -> &str {
        match self.name.find(':') {
            Some(i) => self.name.get(..=i).unwrap_or(""),
            None => "",
        }
    }

    /// 按本地名取属性，不含命名空间声明。
    pub fn attr(&self, local_name: &str) -> Option<String> {
        self.attrs
            .iter()
            .find(|(k, _)| !is_ns_decl(k) && local(k) == local_name)
            .map(|(_, v)| v.clone())
    }

    /// 开始标签文本，不含结尾的 `>` 或 `/>`。
    pub fn open<'a>(&self, xml: &'a str) -> &'a str {
        let tag = xml.get(self.start_tag.clone()).unwrap_or("");
        let tag = tag.strip_suffix('>').unwrap_or(tag);
        let tag = tag.strip_suffix('/').unwrap_or(tag);
        tag.trim_end()
    }
}

pub fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

pub fn is_ns_decl(key: &str) -> bool {
    key == "xmlns" || key.starts_with("xmlns:")
}

fn attrs_of(e: &BytesStart<'_>) -> Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    for a in e.attributes() {
        let a = a?;
        out.push((
            a.key.0.to_owned(),
            a.normalized_value(quick_xml::XmlVersion::Implicit1_0)?
                .into_owned(),
        ));
    }
    Ok(out)
}

/// 逐个读出区间内的元素。`deep` 为假时只读直接子元素。
fn scan(xml: &str, range: Range<usize>, deep: bool) -> Result<Vec<Element>> {
    let base = range.start;
    let slice = xml.get(range).unwrap_or("");
    let mut reader = Reader::from_str(slice);
    let mut out = Vec::new();
    loop {
        let before = reader.buffer_position() as usize;
        match reader.read_event()? {
            Event::Start(e) => {
                let after = reader.buffer_position() as usize;
                let name = e.name().0.to_owned();
                let attrs = attrs_of(&e)?;
                if deep {
                    out.push(Element {
                        name,
                        attrs,
                        span: base + before..base + after,
                        start_tag: base + before..base + after,
                        inner: Some(base + after..base + after),
                    });
                } else {
                    let inner = reader.read_to_end(e.name())?;
                    let end = reader.buffer_position() as usize;
                    out.push(Element {
                        name,
                        attrs,
                        span: base + before..base + end,
                        start_tag: base + before..base + after,
                        inner: Some(base + inner.start as usize..base + inner.end as usize),
                    });
                }
            }
            Event::Empty(e) => {
                let after = reader.buffer_position() as usize;
                out.push(Element {
                    name: e.name().0.to_owned(),
                    attrs: attrs_of(&e)?,
                    span: base + before..base + after,
                    start_tag: base + before..base + after,
                    inner: None,
                });
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

/// 区间内的直接子元素。
pub fn children(xml: &str, range: Range<usize>) -> Result<Vec<Element>> {
    scan(xml, range, false)
}

/// 区间内第一个本地名匹配的直接子元素。
pub fn child(xml: &str, range: Range<usize>, local_name: &str) -> Result<Option<Element>> {
    Ok(children(xml, range)?
        .into_iter()
        .find(|e| e.local() == local_name))
}

/// 文档的根元素。
pub fn root(xml: &str) -> Result<Element> {
    children(xml, 0..xml.len())?
        .into_iter()
        .next()
        .ok_or_else(|| crate::error::WriteError::Xml("文档没有根元素".into()))
}

/// 区间内所有本地名匹配的元素（任意深度），只有开始标签位置可用。
pub fn elements_in(xml: &str, range: Range<usize>, local_name: &str) -> Result<Vec<Element>> {
    Ok(scan(xml, range, true)?
        .into_iter()
        .filter(|e| e.local() == local_name)
        .collect())
}

/// 区间内的全部元素（任意深度），只有开始标签位置可用。
pub fn descendants(xml: &str, range: Range<usize>) -> Result<Vec<Element>> {
    scan(xml, range, true)
}

/// 整个文档中所有本地名匹配的元素。
pub fn elements(xml: &str, local_name: &str) -> Result<Vec<Element>> {
    elements_in(xml, 0..xml.len(), local_name)
}

/// 读出 `si` 或 `is` 的文字：直接的 `t` 与各 `r` 下的 `t`，跳过注音。
pub fn rich_text(xml: &str, range: Range<usize>) -> Result<String> {
    let mut out = String::new();
    for c in children(xml, range)? {
        match c.local() {
            "t" => push_text(&mut out, xml, c.inner)?,
            "r" => {
                if let Some(inner) = c.inner
                    && let Some(t) = child(xml, inner, "t")?
                {
                    push_text(&mut out, xml, t.inner)?;
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

fn push_text(out: &mut String, xml: &str, inner: Option<Range<usize>>) -> Result<()> {
    if let Some(r) = inner {
        out.push_str(&unescape(xml.get(r).unwrap_or(""))?);
    }
    Ok(())
}

/// 元素内容的原文，自闭合时为空串。
pub fn inner_text<'a>(xml: &'a str, e: &Element) -> &'a str {
    e.inner.clone().and_then(|r| xml.get(r)).unwrap_or("")
}

pub fn unescape(raw: &str) -> Result<Cow<'_, str>> {
    Ok(quick_xml::escape::unescape(raw)?)
}

/// 文字内容转义（& < >）。
pub fn escape_text(s: &str) -> Cow<'_, str> {
    quick_xml::escape::partial_escape(s)
}

/// 属性值转义（含引号）。
pub fn escape_attr(s: &str) -> Cow<'_, str> {
    quick_xml::escape::escape(s)
}

/// 用给定属性重写开始标签。
pub fn start_tag(name: &str, attrs: &[(String, String)], empty: bool) -> String {
    let mut s = format!("<{name}");
    for (k, v) in attrs {
        s.push_str(&format!(" {k}=\"{}\"", escape_attr(v)));
    }
    s.push_str(if empty { "/>" } else { ">" });
    s
}
