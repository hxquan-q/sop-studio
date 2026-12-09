//! 用于已无法当作普通 XLSX 打开的 Excel 返稿，不读取或返回密码。

use std::io::Cursor;

use calamine::{Xls, XlsError, Xlsx, XlsxError, open_workbook_from_rs};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompoundExcelFormat {
    LegacyXls,
    PasswordProtected,
}

/// 仅探测复合文档。无明确 reader 证据则不知道文件格式，不从扩展名推断。
pub fn classify_compound_excel(bytes: &[u8]) -> Option<CompoundExcelFormat> {
    const COMPOUND_HEADER: &[u8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";
    if !bytes.starts_with(COMPOUND_HEADER) {
        return None;
    }
    if matches!(
        open_workbook_from_rs::<Xlsx<_>, _>(Cursor::new(bytes)),
        Err(XlsxError::Password)
    ) {
        return Some(CompoundExcelFormat::PasswordProtected);
    }
    match open_workbook_from_rs::<Xls<_>, _>(Cursor::new(bytes)) {
        Ok(_) => Some(CompoundExcelFormat::LegacyXls),
        Err(XlsError::Password) => Some(CompoundExcelFormat::PasswordProtected),
        Err(_) => None,
    }
}
