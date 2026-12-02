use std::path::Path;

/// 存储层的错误。服务端按 NotFound→404、Conflict→409、Invalid→400 回给前端。
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("数据库出错：{0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("读写 {path} 失败：{source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("JSON 有误：{0}")]
    Json(#[from] serde_json::Error),
    #[error("复审读不了这个文件：{0}")]
    Audit(#[from] sop_audit::AuditError),
    #[error("生成工作簿失败：{0}")]
    Write(#[from] sop_writer::WriteError),
    #[error("找不到{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Invalid(String),
    #[error("文件与记录不符：{0}")]
    Integrity(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// 给文件错误带上路径。
pub(crate) fn io_at(path: &Path) -> impl FnOnce(std::io::Error) -> StoreError + '_ {
    move |source| StoreError::Io {
        path: path.display().to_string(),
        source,
    }
}
