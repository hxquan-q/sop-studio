use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{Actor, FieldRef};

/// 工程师钉在工序页上的一条评论和它的评论串。Agent 只能回复，解决和重新打开只归工程师。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Comment {
    pub id: String,
    pub project_id: String,
    pub page_id: String,
    pub target: CommentTarget,
    /// RFC 3339 时间。
    pub created_at: String,
    /// 钉评论时这一页的版本号。
    pub page_version: u64,
    /// 由评论串里最后一次解决或重新打开推出。
    pub state: CommentState,
    /// 按时间先后，只增不改；第一条是工程师钉评论时写的话。
    pub thread: Vec<CommentEntry>,
}

/// 评论钉在哪里：整页、某一格（含配图和标注），或版式的第几个图位（从 0 起）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum CommentTarget {
    Page,
    Field { field: FieldRef },
    Slot { slot: u32 },
}

/// 评论是否已解决。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CommentState {
    Open,
    Resolved,
}

/// 评论串里的一条。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct CommentEntry {
    pub actor: Actor,
    /// Agent 回复所在的对话轮次。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    /// RFC 3339 时间。
    pub at: String,
    pub body: CommentBody,
}

/// 评论串条目的内容：一段话（`pages` 是回复里说明改过的草稿页，可为空），
/// 或工程师标为已解决、重新打开。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum CommentBody {
    Note { text: String, pages: Vec<String> },
    Resolved,
    Reopened,
}

/// 工程师钉一条评论。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NewComment {
    pub page_id: String,
    pub target: CommentTarget,
    pub text: String,
    /// 工程师姓名。
    pub by: String,
}

/// 工程师回复一条评论。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CommentReply {
    pub text: String,
    /// 工程师姓名。
    pub by: String,
}
