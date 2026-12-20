//! 界面提交的请求体。字段与 `sop-model` 一样用 camelCase，并导出 TypeScript 类型。

use serde::{Deserialize, Serialize};
use sop_model::{
    AnswerChoice, ChatMode, Conversation, LedgerTask, ModelRef, SignRole, Turn, TurnOutcome,
    UserMessage,
};
use ts_rs::TS;

/// 确认一份需人工确认的修订：绑定文件摘要和确认人。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ConfirmRequest {
    pub sha256: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// 以某个角色署名一份修订。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SignRequest {
    pub sha256: String,
    pub name: String,
    pub role: SignRole,
}

/// 采纳或拒绝一条修改建议。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct DecisionRequest {
    pub by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// 从本机目录导入一个项目（project.json、pages/、media/、templates/、review.json）。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportRequest {
    pub dir: String,
    #[serde(default)]
    pub replace: bool,
}

/// 出错时的响应体。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ErrorBody {
    pub error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// 新建对话。没给的项用默认值：标题“新对话”、派活模式、设置里的默认模型。
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct NewConversation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ChatMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelRef>,
}

/// 改对话的标题、模式、模型，把未归属的对话归到项目，或归档、取消归档。没给的项不变。
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ConversationPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ChatMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
}

/// 对话全文搜索的一条命中。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ConversationSearchHit {
    pub conversation_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub archived: bool,
    pub updated_at: String,
    /// 命中位置：`title`、`user` 或 `assistant`。
    pub matched_in: String,
    /// 命中处前后的摘要，最多 120 字符。
    pub snippet: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_seq: Option<u64>,
}

/// 某个模型用过的轮次。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModelUsageEntry {
    pub provider_id: String,
    pub model: String,
    pub turns: u32,
    pub completed_turns: u32,
    pub failed_turns: u32,
}

/// 全部对话的用量与活动统计。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UsageSummary {
    pub conversations: u32,
    pub archived_conversations: u32,
    pub turns: u32,
    pub completed_turns: u32,
    pub failed_turns: u32,
    pub stopped_turns: u32,
    pub tool_calls: u32,
    pub sub_agents: u32,
    pub page_writes: u32,
    pub by_model: Vec<ModelUsageEntry>,
}

/// 一个对话的设置、各轮和任务账本。对话内容从事件流重放。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConversationView {
    pub conversation: Conversation,
    pub turns: Vec<Turn>,
    pub tasks: Vec<LedgerTask>,
}

/// 对话列表里的一项：对话本身和当前的运行与账本概况。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ConversationOverview {
    pub conversation: Conversation,
    pub running: bool,
    pub pending_questions: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_outcome: Option<TurnOutcome>,
    pub running_sub_agents: u32,
    pub tasks_total: u32,
    pub tasks_done: u32,
    pub tasks_active: u32,
    pub tasks_blocked: u32,
    pub tasks_awaiting_answer: u32,
    pub active_tasks: Vec<LedgerTask>,
}

/// 模型服务列出的模型编号。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiscoveredModels {
    pub models: Vec<String>,
}

/// 工程师发的消息。没有进行中的一轮时以它开始新的一轮；否则插进去，
/// `interrupt` 时先停下 Agent 正在答的一段。
/// `expectWorkbook` 要求交付归档工作簿，或明确提出待裁定问题。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SendRequest {
    pub message: UserMessage,
    pub mode: ChatMode,
    pub model: ModelRef,
    #[serde(default)]
    pub interrupt: bool,
    #[serde(default)]
    #[ts(optional)]
    pub expect_workbook: Option<bool>,
}

/// 回答 Agent 的提问。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AnswerRequest {
    pub answer: AnswerChoice,
}

/// 确认或撤回草稿的人。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ByRequest {
    pub by: String,
}

/// 改对话设置：新对话的默认模型、子 Agent 同时运行上限。没给的项不变。
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ChatSettingsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<ModelRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_agents: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_agent_model: Option<ModelRef>,
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub clear_sub_agent_model: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_mode: Option<ChatMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_instructions: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stall_timeout_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_timeout_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_url: Option<String>,
}

/// 存储占用的一段。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StorageSegment {
    pub id: String,
    pub label: String,
    pub bytes: u64,
    pub cleanable: bool,
}

/// 本机数据目录的占用概况。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StorageOverview {
    pub total_bytes: u64,
    pub cleanable_bytes: u64,
    pub store_dir: String,
    pub segments: Vec<StorageSegment>,
}

/// 要清理的缓存或临时目录。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CleanupRequest {
    pub targets: Vec<String>,
}

/// 清理结果和最新的存储概况。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CleanupReport {
    pub freed_bytes: u64,
    pub removed_files: u64,
    pub overview: StorageOverview,
}

/// 内置 Agent 的一个工具。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AgentToolSummary {
    pub name: String,
    pub access: String,
    pub description: String,
}

/// 内置技能。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AgentSkillSummary {
    pub name: String,
    pub title: String,
}

/// 内置 Agent 可用的工具和技能。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AgentCapabilities {
    pub tools: Vec<AgentToolSummary>,
    pub skills: Vec<AgentSkillSummary>,
}

/// 可导出的诊断概况，不含密钥、请求头和代理凭据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiagnosticsReport {
    pub generated_at: String,
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub chat_enabled: bool,
    pub solidcraft_enabled: bool,
    pub provider_count: usize,
    pub enabled_provider_count: usize,
    pub model_count: usize,
    pub project_count: usize,
    pub conversation_count: usize,
    pub storage: StorageOverview,
    pub proxy_configured: bool,
    pub sub_agents: u32,
    pub stall_timeout_secs: u32,
    pub idle_timeout_secs: u32,
    pub repeat_limit: u32,
}
