//! 写出 XLSX 时的错误。提示用中文，直接面向导入资料的工程师。

use thiserror::Error;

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
    #[error(
        "工序页 {page} 的{table}第 {seq} 行超出模板容量 {capacity} 行，请核对版式和表格内容后重新生成"
    )]
    TableOverflow {
        page: String,
        table: &'static str,
        seq: u32,
        capacity: u32,
    },
    #[error(
        "工序页 {page} 的单元格 {cell} 超出 Excel 限制（最多 {limit} {kind}），请拆分内容后重新生成"
    )]
    CellTextLimit {
        page: String,
        cell: String,
        limit: usize,
        kind: &'static str,
    },
    #[error("工序页 {page} 的版式不能容纳第 {step} 步，请调整步骤区版式")]
    NoStepSpace { page: String, step: usize },
    #[error("工序页 {page} 的{location}含有乱码替换字符（U+FFFD），请核对原文后重新生成")]
    InvalidText { page: String, location: String },
    #[error("页面数据无法写入：{0}")]
    InvalidPage(String),
    #[error("读取图片 {path} 失败：{source}")]
    Media {
        path: String,
        source: std::io::Error,
    },
}

pub type Result<T> = std::result::Result<T, WriteError>;

impl From<sop_model::PaginationError> for WriteError {
    fn from(err: sop_model::PaginationError) -> Self {
        match err {
            sop_model::PaginationError::NoMaterialSlots { page_id, seq } => Self::TableOverflow {
                page: page_id,
                table: "物料",
                seq,
                capacity: 0,
            },
            sop_model::PaginationError::NoStepSpace { page_id, step } => Self::NoStepSpace {
                page: page_id,
                step,
            },
        }
    }
}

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
