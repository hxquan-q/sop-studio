//! 读取 OOXML 部件用的最小 DOM。元素名和属性一律按本地名保存，命名空间前缀
//! 不同（如 `ns0:`、`xdr:`）的文件读出来相同。

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use crate::error::{AuditError, Result};

/// 子节点：元素或文字。
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
}

/// 一个元素。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Element {
    /// 本地名。
    pub name: String,
    /// 属性的本地名和值；命名空间声明已剔除。
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl Element {
    /// 解析一个 XML 部件，返回根元素。
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let text = std::str::from_utf8(bytes)?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut reader = Reader::from_str(text);
        let mut stack: Vec<Element> = Vec::new();
        let mut root = None;
        loop {
            match reader.read_event()? {
                Event::Start(e) => {
                    // 绘图组合和 DOM 析构均递归，拒绝异常深的输入。
                    if stack.len() >= 128 {
                        return Err(AuditError::Xml("XML 嵌套层数超过上限".into()));
                    }
                    stack.push(open(&e)?);
                }
                Event::Empty(e) => attach(&mut stack, &mut root, open(&e)?)?,
                Event::End(_) => {
                    let done = stack
                        .pop()
                        .ok_or_else(|| AuditError::Xml("结束标签没有对应的开始标签".into()))?;
                    attach(&mut stack, &mut root, done)?;
                }
                Event::Text(t) => push_text(&mut stack, &t.xml10_content()),
                Event::CData(t) => push_text(&mut stack, &t),
                Event::GeneralRef(r) => {
                    let resolved = match r.resolve_char_ref()? {
                        Some(c) => c.to_string(),
                        None => quick_xml::escape::resolve_predefined_entity(&r)
                            .ok_or_else(|| AuditError::Xml(format!("未知实体 &{};", &*r)))?
                            .to_owned(),
                    };
                    push_text(&mut stack, &resolved);
                }
                Event::Eof => break,
                Event::Decl(_) | Event::PI(_) | Event::Comment(_) | Event::DocType(_) => {}
            }
        }
        if !stack.is_empty() {
            return Err(AuditError::Xml("元素没有闭合".into()));
        }
        root.ok_or_else(|| AuditError::Xml("文档没有根元素".into()))
    }

    /// 按本地名取属性值。
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// 第一个同名子元素。
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children().find(|e| e.name == name)
    }

    /// 所有子元素。
    pub fn children(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    /// 同名子元素。
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> {
        self.children().filter(move |e| e.name == name)
    }

    /// 沿路径逐级取第一个同名子元素。
    pub fn path(&self, names: &[&str]) -> Option<&Element> {
        names.iter().try_fold(self, |e, n| e.child(n))
    }

    /// 直接文字子节点拼起来的内容。
    pub fn text(&self) -> String {
        self.children
            .iter()
            .filter_map(|n| match n {
                Node::Text(t) => Some(t.as_str()),
                Node::Element(_) => None,
            })
            .collect()
    }

    /// 深度优先找所有同名后代。
    pub fn descendants<'a>(&'a self, name: &str, out: &mut Vec<&'a Element>) {
        for c in self.children() {
            if c.name == name {
                out.push(c);
            }
            c.descendants(name, out);
        }
    }
}

fn open(e: &BytesStart<'_>) -> Result<Element> {
    let mut attrs = Vec::new();
    for a in e.attributes() {
        let a = a?;
        if a.key.as_namespace_binding().is_some() {
            continue;
        }
        let key = a.key.local_name().as_ref().to_owned();
        let value = a.normalized_value(XmlVersion::Implicit1_0)?.into_owned();
        attrs.push((key, value));
    }
    Ok(Element {
        name: e.local_name().as_ref().to_owned(),
        attrs,
        children: Vec::new(),
    })
}

fn attach(stack: &mut [Element], root: &mut Option<Element>, el: Element) -> Result<()> {
    match stack.last_mut() {
        Some(parent) => parent.children.push(Node::Element(el)),
        None if root.is_none() => *root = Some(el),
        None => return Err(AuditError::Xml("文档有多个根元素".into())),
    }
    Ok(())
}

fn push_text(stack: &mut [Element], text: &str) {
    let Some(parent) = stack.last_mut() else {
        return;
    };
    if let Some(Node::Text(last)) = parent.children.last_mut() {
        last.push_str(text);
    } else {
        parent.children.push(Node::Text(text.to_owned()));
    }
}
