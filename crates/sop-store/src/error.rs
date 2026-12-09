use std::path::Path;

use sop_model::{Actor, PageConflict};

/// 存储层的错误。服务端按 NotFound→404、Conflict 和 PageConflict→409、Invalid→400 回给前端。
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
    #[error("{}", conflict_message(.0))]
    PageConflict(PageConflict),
    #[error("{0}")]
    Invalid(String),
    #[error("文件与记录不符：{0}")]
    Integrity(String),
    #[error("修订 {0} 的归档工作簿校验失败，请从备份恢复该修订的原件")]
    RevisionMismatch(u32),
    #[error("修订 {number} 的归档工作簿读不到，请从备份恢复该修订的原件")]
    RevisionUnavailable {
        number: u32,
        #[source]
        source: std::io::Error,
    },
}

pub type Result<T> = std::result::Result<T, StoreError>;

fn conflict_message(c: &PageConflict) -> String {
    let by = match &c.by {
        Actor::Engineer { name: Some(name) } => name.clone(),
        Actor::Engineer { name: None } => "工程师".to_string(),
        Actor::Agent { .. } => "Agent".to_string(),
        Actor::SubAgent { agent_id } => format!("子 Agent {agent_id}"),
        Actor::Studio => "Studio".to_string(),
    };
    let turn = c
        .turn_seq
        .map(|n| format!("（第 {n} 轮）"))
        .unwrap_or_default();
    format!("这页刚被{by}改过{turn}，重新读取后再改")
}

/// 给文件错误带上路径。
pub(crate) fn io_at(path: &Path) -> impl FnOnce(std::io::Error) -> StoreError + '_ {
    move |source| StoreError::Io {
        path: path.display().to_string(),
        source,
    }
}
