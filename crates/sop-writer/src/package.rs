//! OPC 包：按部件名读写 ZIP，解析关系文件。

use std::io::{Read, Seek, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{Result, WriteError};
use crate::xml;

/// 内存中的 OPC 包，部件按读入或加入的顺序保存。
#[derive(Debug, Clone, Default)]
pub struct Package {
    parts: Vec<(String, Vec<u8>)>,
}

impl Package {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn read<R: Read + Seek>(reader: R) -> Result<Self> {
        let mut zip = ZipArchive::new(reader)?;
        let mut parts = Vec::with_capacity(zip.len());
        for i in 0..zip.len() {
            let mut file = zip.by_index(i)?;
            if file.is_dir() {
                continue;
            }
            let name = file.name()?.into_owned();
            let mut data = Vec::new();
            file.read_to_end(&mut data)?;
            parts.push((name, data));
        }
        Ok(Self { parts })
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        Self::read(std::io::Cursor::new(bytes))
    }

    /// 写出 ZIP。`[Content_Types].xml` 放在最前，时间戳固定，同样内容得到同样字节。
    pub fn write<W: Write + Seek>(&self, writer: W) -> Result<()> {
        let mut zip = ZipWriter::new(writer);
        let ct = "[Content_Types].xml";
        let ordered = self
            .parts
            .iter()
            .filter(|(n, _)| n == ct)
            .chain(self.parts.iter().filter(|(n, _)| n != ct));
        for (name, data) in ordered {
            let stored = name.starts_with("xl/media/");
            let options = SimpleFileOptions::default()
                .last_modified_time(zip::DateTime::DEFAULT)
                .compression_method(if stored {
                    CompressionMethod::Stored
                } else {
                    CompressionMethod::Deflated
                })
                .compression_level(if stored { None } else { Some(6) });
            zip.start_file(name.as_str(), options)?;
            zip.write_all(data)?;
        }
        zip.finish()?;
        Ok(())
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut cursor = std::io::Cursor::new(Vec::new());
        self.write(&mut cursor)?;
        Ok(cursor.into_inner())
    }

    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.parts
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, d)| d.as_slice())
    }

    /// 按 UTF-8 读出部件文本，缺部件时报错。
    pub fn text(&self, name: &str) -> Result<String> {
        let data = self
            .get(name)
            .ok_or_else(|| WriteError::MissingPart(name.to_owned()))?;
        Ok(String::from_utf8(strip_bom(data).to_vec())?)
    }

    pub fn set(&mut self, name: impl Into<String>, data: Vec<u8>) {
        let name = name.into();
        if let Some(slot) = self.parts.iter_mut().find(|(n, _)| *n == name) {
            slot.1 = data;
        } else {
            self.parts.push((name, data));
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.parts.retain(|(n, _)| n != name);
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().map(|(n, _)| n.as_str())
    }
}

fn strip_bom(data: &[u8]) -> &[u8] {
    data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data)
}

/// 关系文件里的一条关系。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relationship {
    pub id: String,
    pub rel_type: String,
    pub target: String,
    pub external: bool,
}

impl Relationship {
    /// 关系类型的末段，如 `worksheet`、`drawing`、`image`。
    pub fn kind(&self) -> &str {
        self.rel_type.rsplit('/').next().unwrap_or("")
    }
}

/// 解析 `.rels` 文本，不依赖命名空间前缀。
pub fn parse_rels(text: &str) -> Result<Vec<Relationship>> {
    let mut out = Vec::new();
    for el in xml::elements(text, "Relationship")? {
        out.push(Relationship {
            id: el.attr("Id").unwrap_or_default(),
            rel_type: el.attr("Type").unwrap_or_default(),
            target: el.attr("Target").unwrap_or_default(),
            external: el.attr("TargetMode").as_deref() == Some("External"),
        });
    }
    Ok(out)
}

/// 写出 `.rels` 文本。
pub fn write_rels(rels: &[Relationship]) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    for r in rels {
        s.push_str(&format!(
            "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"{}/>",
            xml::escape_attr(&r.id),
            xml::escape_attr(&r.rel_type),
            xml::escape_attr(&r.target),
            if r.external {
                " TargetMode=\"External\""
            } else {
                ""
            }
        ));
    }
    s.push_str("</Relationships>");
    s
}

/// 部件对应的关系文件路径：`xl/workbook.xml` → `xl/_rels/workbook.xml.rels`。
pub fn rels_path(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// 把关系目标解析成包内部件名，兼容 `/xl/...` 绝对路径与 `../` 相对路径。
pub fn resolve_target(source_part: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_owned();
    }
    let base = source_part.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let mut stack: Vec<&str> = base.split('/').filter(|s| !s.is_empty()).collect();
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            s => stack.push(s),
        }
    }
    stack.join("/")
}
