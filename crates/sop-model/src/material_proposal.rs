use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::Actor;

/// 物料关联提案。bom_row 为生产清单原件行号，step_sha256 为调查所用 STEP 摘要。
/// occurrences 列有实体的完整路径：未匹配件或仅本行命中的名称候选。空数组撤回该行现有草稿。reason 记录 Agent 的判断依据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct MaterialProposalDraft {
    pub step_sha256: String,
    pub bom_row: u32,
    pub occurrences: Vec<String>,
    pub reason: String,
}

/// 每个项目、生产清单行只保留当前草稿。id 每次重提都更新，旧选件随之失效。
/// bom_evidence_sha256 绑定解析行和已登记的原件摘要，step_sha256 已与归档核对。
/// occurrences 不表示用量，reason 不是工程师裁定。执行者、对话和提交时间由 Studio 记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MaterialProposal {
    pub id: String,
    pub project_id: String,
    pub bom_row: u32,
    pub bom_evidence_sha256: String,
    pub step_sha256: String,
    pub occurrences: Vec<String>,
    pub reason: String,
    pub actor: Actor,
    pub conversation_id: String,
    pub at: String,
}
