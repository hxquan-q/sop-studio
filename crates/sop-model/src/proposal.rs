use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{FieldRef, Source};

/// 对页面上一个字段的修改建议。Agent 和工程师都可以提出，只有人工采纳后才改配方。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Proposal {
    pub id: String,
    pub project_id: String,
    pub page_id: String,
    pub target: FieldRef,
    /// 提出时页面上的值。
    pub before: String,
    /// 建议改成的值。
    pub after: String,
    /// 为什么这样改。
    pub rationale: String,
    /// 支持这条建议的依据。
    pub sources: Vec<Source>,
    /// 提出者，如所用模型或工程师姓名。
    pub author: String,
    /// RFC 3339 时间。
    pub created_at: String,
    pub state: ProposalState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum ProposalState {
    Open,
    Accepted {
        by: String,
        at: String,
    },
    Rejected {
        by: String,
        at: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        reason: Option<String>,
    },
}
