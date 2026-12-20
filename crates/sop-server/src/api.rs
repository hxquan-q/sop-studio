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

/// 改对话的标题、模式、模型，或把未归属的对话归到项目。没给的项不变。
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
    pub proxy_url: Option<String>,
}
