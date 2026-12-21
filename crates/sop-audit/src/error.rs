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
    #[error("工序页 {page} 的版式没有可写的物料行（第 {seq} 项无法复审）")]
    NoMaterialSlots { page: String, seq: u32 },
    #[error("工序页 {page} 的版式不能容纳第 {step} 步，请调整步骤区版式")]
    NoStepSpace { page: String, step: usize },
    #[error("当前项目还没有工序页，请先导入资料或建立工序页，再回收 Excel。")]
    ExcelReturnNoProjectPages,
    #[error("没有收到工作簿内容。请重新选择本项目实际保存好的 .xlsx 文件，再上传。")]
    ExcelReturnEmpty,
    #[error(
        "这是旧版 .xls 工作簿。请在 Excel 中另存为普通 .xlsx，保留工序工作表名称，再上传；不要仅改扩展名。"
    )]
    ExcelReturnLegacyXls,
    #[error(
        "这是设置了打开保护的 Office 工作簿，Studio 不处理密码或加密工作簿。请用你获准打开的工作簿，按组织规则另存为可回收的普通 .xlsx，并保留工序工作表名称。"
    )]
    ExcelReturnPasswordProtected,
    #[error(
        "无法读取这份文件为普通 .xlsx。请从当前项目选取能在 Excel 打开的原工作簿，保留工序工作表名称，重新另存为 .xlsx 后上传。"
    )]
    ExcelReturnUnreadable,
    #[error(
        "没有找到与当前项目匹配的工序工作表。请从当前项目下载工作簿编辑，保留工作表名称，再上传。"
    )]
    ExcelReturnNoMatchingSheets,
    #[error(
        "返稿工作表 {sheet} 的{location}含有乱码替换字符（U+FFFD），请核对原文，修正后再上传。"
    )]
    ExcelReturnInvalidText { sheet: String, location: String },
}

impl AuditError {
    pub fn excel_return_code(&self) -> Option<&'static str> {
        match self {
            Self::ExcelReturnNoProjectPages => Some("excelReturnNoProjectPages"),
            Self::ExcelReturnEmpty => Some("excelReturnEmpty"),
            Self::ExcelReturnLegacyXls => Some("excelReturnLegacyXls"),
            Self::ExcelReturnPasswordProtected => Some("excelReturnPasswordProtected"),
            Self::ExcelReturnUnreadable => Some("excelReturnUnreadable"),
            Self::ExcelReturnNoMatchingSheets => Some("excelReturnNoMatchingSheets"),
            Self::ExcelReturnInvalidText { .. } => Some("excelReturnInvalidText"),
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
