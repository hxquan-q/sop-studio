//! 写出 XLSX 时的错误。提示用中文，直接面向导入资料的工程师。

use thiserror::Error;

use crate::cellref::CellRef;

/// sop-writer 的统一错误。
#[derive(Debug, Error)]
pub enum WriteError {
    #[error("读写 XLSX 压缩包失败：{0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("XML 内容无法解析：{0}")]
    Xml(String),
    #[error("读写文件失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("工作簿缺少部件 {0}")]
    MissingPart(String),
    #[error("模板不符合要求：{0}")]
    Template(String),
    #[error("单元格引用无效：{0}")]
    CellRef(String),
    #[error("{table}第 {seq} 行超出模板容量 {capacity} 行")]
    TableOverflow {
        table: &'static str,
        seq: u32,
        capacity: u32,
    },
    #[error("页面数据无法写入：{0}")]
    InvalidPage(String),
    #[error("工序页 {page_id} 的 {cell} 文本超过 Excel 单元格 {limit} 字符上限")]
    CellTextTooLong {
        page_id: String,
        cell: CellRef,
        limit: usize,
    },
    #[error("读取图片 {path} 失败：{source}")]
    Media {
        path: String,
        source: std::io::Error,
    },
}

pub type Result<T> = std::result::Result<T, WriteError>;

impl From<quick_xml::Error> for WriteError {
    fn from(e: quick_xml::Error) -> Self {
        Self::Xml(e.to_string())
    }
}

impl From<quick_xml::events::attributes::AttrError> for WriteError {
    fn from(e: quick_xml::events::attributes::AttrError) -> Self {
        Self::Xml(e.to_string())
    }
}

impl From<quick_xml::escape::EscapeError> for WriteError {
    fn from(e: quick_xml::escape::EscapeError) -> Self {
        Self::Xml(e.to_string())
    }
}

impl From<rust_xlsxwriter::XlsxError> for WriteError {
    fn from(e: rust_xlsxwriter::XlsxError) -> Self {
        Self::Template(format!("内置母版生成失败：{e}"))
    }
}

impl From<std::string::FromUtf8Error> for WriteError {
    fn from(e: std::string::FromUtf8Error) -> Self {
        Self::Xml(e.to_string())
    }
}
