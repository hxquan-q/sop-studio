//! 复审时的错误。提示用中文，直接面向上传文件的工程师。

use thiserror::Error;

/// sop-audit 的统一错误。
#[derive(Debug, Error)]
pub enum AuditError {
    #[error("超出修订凭证的工作簿读取范围")]
    ReceiptLimit,
    #[error("读取 XLSX 压缩包失败：{0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("XML 内容无法解析：{0}")]
    Xml(String),
    #[error("读取文件失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("工作簿缺少部件 {0}")]
    MissingPart(String),
    #[error("工作簿里没有工作表 {0}")]
    MissingSheet(String),
    #[error("单元格引用无效：{0}")]
    CellRef(String),
    #[error("公司库里没有版式 {0}")]
    MissingLayout(String),
    #[error("当前项目还没有工序页，请先导入资料或建立工序页，再回收 Excel。")]
    ExcelReturnNoProjectPages,
    #[error(
        "没有找到与当前项目匹配的工序工作表。请从当前项目下载工作簿编辑，保留工作表名称，再上传。"
    )]
    ExcelReturnNoMatchingSheets,
}

impl AuditError {
    pub fn excel_return_code(&self) -> Option<&'static str> {
        match self {
            Self::ExcelReturnNoProjectPages => Some("excelReturnNoProjectPages"),
            Self::ExcelReturnNoMatchingSheets => Some("excelReturnNoMatchingSheets"),
            _ => None,
        }
    }
}

pub type Result<T> = std::result::Result<T, AuditError>;

impl From<quick_xml::Error> for AuditError {
    fn from(e: quick_xml::Error) -> Self {
        Self::Xml(e.to_string())
    }
}

impl From<quick_xml::events::attributes::AttrError> for AuditError {
    fn from(e: quick_xml::events::attributes::AttrError) -> Self {
        Self::Xml(e.to_string())
    }
}

impl From<quick_xml::escape::EscapeError> for AuditError {
    fn from(e: quick_xml::escape::EscapeError) -> Self {
        Self::Xml(e.to_string())
    }
}

impl From<std::str::Utf8Error> for AuditError {
    fn from(e: std::str::Utf8Error) -> Self {
        Self::Xml(e.to_string())
    }
}
