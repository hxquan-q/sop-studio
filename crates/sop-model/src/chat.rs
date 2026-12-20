use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{FieldRef, MaterialLine, Page, Source};

/// 对话里的固定上限。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ChatLimits {
    /// 子 Agent 同时运行上限的最小可调值。
    pub sub_agents_min: u32,
    /// 子 Agent 同时运行上限的最大可调值。
    pub sub_agents_max: u32,
    /// 子 Agent 同时运行上限的默认值。
    pub sub_agents_default: u32,
    /// 空转判定时限的最小秒数。
    #[ts(as = "Option<u32>", optional)]
    pub stall_timeout_min: u32,
    /// 空转判定时限的最大秒数。
    #[ts(as = "Option<u32>", optional)]
    pub stall_timeout_max: u32,
    /// 空转判定时限的默认秒数。
    #[ts(as = "Option<u32>", optional)]
    pub stall_timeout_default: u32,
    /// 主 Agent 空闲回收时限的最小秒数。
    #[ts(as = "Option<u32>", optional)]
    pub idle_timeout_min: u32,
    /// 主 Agent 空闲回收时限的最大秒数。
    #[ts(as = "Option<u32>", optional)]
    pub idle_timeout_max: u32,
    /// 主 Agent 空闲回收时限的默认秒数。
    #[ts(as = "Option<u32>", optional)]
    pub idle_timeout_default: u32,
    /// 连续重复调用上限的最小值。
    #[ts(as = "Option<u32>", optional)]
    pub repeat_limit_min: u32,
    /// 连续重复调用上限的最大值。
    #[ts(as = "Option<u32>", optional)]
    pub repeat_limit_max: u32,
    /// 连续重复调用上限的默认值。
    #[ts(as = "Option<u32>", optional)]
    pub repeat_limit_default: u32,
}

pub const CHAT_LIMITS: ChatLimits = ChatLimits {
    sub_agents_min: 1,
    sub_agents_max: 8,
    sub_agents_default: 3,
    stall_timeout_min: 60,
    stall_timeout_max: 1800,
    stall_timeout_default: 300,
    idle_timeout_min: 60,
    idle_timeout_max: 3600,
    idle_timeout_default: 600,
    repeat_limit_min: 2,
    repeat_limit_max: 20,
    repeat_limit_default: 4,
};

/// 模型服务的接口协议。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ApiFormat {
    #[default]
    Openai,
    Anthropic,
}

/// 推理模型的思考强度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ReasoningEffort {
    Low,
    Medium,
    High,
}

/// 模型服务请求附带的自定义 HTTP 头。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HttpHeader {
    pub name: String,
    pub value: String,
}

fn default_true() -> bool {
    true
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// 一次对话。建了项目后归到那个项目下。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// 输入框当前选中的模式。
    pub mode: ChatMode,
    /// 输入框当前选中的模型。
    pub model: ModelRef,
    /// RFC 3339 时间。
    pub created_at: String,
    /// RFC 3339 时间。
    pub updated_at: String,
    /// 已归档的对话不出现在默认列表里；运行中的对话不能归档。
    #[serde(default, skip_serializing_if = "is_false")]
    #[ts(as = "Option<bool>", optional)]
    pub archived: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ChatMode {
    /// 派活：直接写草稿。
    Dispatch,
    /// 计划：先列计划，确认后再做。
    Plan,
    /// 问答：只查不写。
    Ask,
}

/// 某个模型服务下的一个模型。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModelRef {
    pub provider_id: String,
    pub model: String,
}

/// 一轮：从工程师发出消息到 Agent 停下。
/// `expectWorkbook` 让整本编制在工程师答复后继续要求交付当前修订。
/// `workbookTaskIds` 跟踪回答后续办的生成任务，取消后随账本失效。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Turn {
    pub id: String,
    pub conversation_id: String,
    /// 对话内从 1 起的轮次，界面写作“第 N 轮”。
    pub seq: u32,
    pub mode: ChatMode,
    pub model: ModelRef,
    /// RFC 3339 时间。
    pub started_at: String,
    /// RFC 3339 时间；运行中为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// 运行中为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<TurnOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_workbook: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workbook_task_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum TurnOutcome {
    Completed,
    /// 工程师停止；已写入的草稿保留。
    Stopped,
    Failed {
        message: String,
    },
}

/// 工程师发出的一条消息，派活和插话都用它。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct UserMessage {
    pub text: String,
    /// 用 @ 引用的对象，按出现顺序。
    pub mentions: Vec<Reference>,
    /// 发出消息时所在的页面，工程师可以去掉。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<Reference>,
    pub attachments: Vec<Attachment>,
}

/// 对话里可以引用的对象。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum Reference {
    Operation { operation_id: String },
    Part { part_no: String },
    Page { page_id: String },
}

/// 随消息发出的文件，如路线、BOM、STEP 或成品 SOP。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub media_type: String,
    pub bytes: u64,
}

/// 对话里发生的一件事。界面上的对话历史只由事件重放得到。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ChatEvent {
    pub conversation_id: String,
    /// 对话内从 1 起递增，事件流按它续接。
    pub seq: u64,
    /// 所属轮次；撤回整轮这类轮次之外的操作为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    pub actor: Actor,
    /// RFC 3339 时间。
    pub at: String,
    pub body: EventBody,
}

/// 事件的发出者。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum Actor {
    Engineer {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        name: Option<String>,
    },
    Agent {
        model: ModelRef,
    },
    SubAgent {
        agent_id: String,
    },
    /// 应用自己，如门禁、出图任务和无进展检测。
    Studio,
}

/// Studio 生成后归档的工作簿；不从 Agent 自述或工具结果文字推断。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct WorkbookArtifact {
    pub project_id: String,
    pub revision: u32,
    pub sha256: String,
}

/// 独立展示的局部视图或办公文档草稿。与挂到工序页的配图、已归档修订分开。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ArtifactKind {
    Part,
    Detail,
    Assembly,
    AssemblyPart,
    AssemblyPair,
    Prefab,
    Docx,
    Xlsx,
}

impl ArtifactKind {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            _ => "png",
        }
    }
}

/// 可从对话重放的独立产物。执行者、时间和轮次取所属的 ChatEvent。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StudioArtifact {
    pub project_id: String,
    pub kind: ArtifactKind,
    /// 展示名称，不能用作存储路径。
    pub title: String,
    /// 下载时核对实际字节；不使用模型提供的摘要。
    pub sha256: String,
    pub size: u64,
    /// 视图记录归档 STEP 摘要和实例。文档记录编制依据。
    pub sources: Vec<crate::Source>,
    /// 框选范围、遮挡或配色等须人工核对的发现。
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum EventBody {
    TurnStarted {
        message: UserMessage,
        mode: ChatMode,
        model: ModelRef,
    },
    /// 回复正文的一段；同一轮里相邻的段依次拼接。
    Reply {
        text: String,
    },
    /// 只用于兼容历史归档；不写入新对话或向界面重放其原文。
    Thought {
        text: String,
    },
    Activity {
        stage: ActivityStage,
    },
    ToolCall {
        call_id: String,
        /// 工具名。
        tool: String,
        /// 给人看的一句话，如“读取 A09”。
        title: String,
        /// JSON 文本。
        input: String,
    },
    ToolResult {
        call_id: String,
        outcome: ToolOutcome,
        /// 交给模型的精简文本。
        output: String,
        /// 这次调用写过的页面。
        pages: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        workbook: Option<WorkbookArtifact>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        render_job_id: Option<String>,
        /// 仅此出图拒绝发生前，确已存在且仍可回答的同轮 Studio 选件题。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        cad_question: Option<CadRenderQuestion>,
    },
    /// 长任务的进度，如出图。
    Job {
        job_id: String,
        title: String,
        done: u32,
        total: u32,
        state: JobState,
    },
    /// 账本里新增或变化的一项。
    Task {
        task: LedgerTask,
    },
    /// 计划模式下列出的计划，按执行顺序。
    Plan {
        task_ids: Vec<String>,
    },
    PlanApproved,
    Ask {
        question_id: String,
        prompt: String,
        /// 界面另给“其他”和“先跳过”。
        options: Vec<AskOption>,
        /// 这个问题要工程师裁定的导入待核项编号；工程师选了选项或另填答复后，
        /// 这几项算已处理，“先跳过”不算。
        #[serde(default)]
        findings: Vec<String>,
        /// 由 Studio 从当前归档生成；没有它的普通问答不构成 CAD 选件证据。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        cad_selection: Option<CadSelectionQuestion>,
    },
    Answer {
        question_id: String,
        answer: AnswerChoice,
    },
    /// 子 Agent 启动或状态变化。
    SubAgent {
        agent: SubAgentInfo,
    },
    /// 一格草稿写入或它的状态变化。
    Write {
        write: PageWrite,
    },
    /// Agent 要写的页在这期间被别人改过，没有覆盖。
    Conflict {
        page_id: String,
        by: Actor,
    },
    /// 运行中插入的消息。
    Steer {
        message: UserMessage,
    },
    /// 上下文已整理。
    Compacted,
    Stalled {
        /// 已经多久没有进展。
        idle_secs: u32,
        /// 同一调用的连续重复，如连续 4 次“读取 A09”。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        repeat: Option<RepeatedCall>,
    },
    Resumed,
    Error {
        /// 原始错误。
        message: String,
        /// 出错的模型服务名称。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        provider: Option<String>,
    },
    /// 整轮草稿被撤回。
    Reverted {
        turn_id: String,
        cells: u32,
    },
    TurnFinished {
        outcome: TurnOutcome,
        /// 本轮写过的页面。
        pages: Vec<String>,
        /// 本轮写过的格数。
        cells: u32,
    },
    /// 只有 Studio 写入并校验后才能产生下载入口。
    Artifact {
        artifact: StudioArtifact,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum ToolOutcome {
    Ok,
    /// 被模式或门禁挡下，原因写给工程师看。
    Blocked {
        reason: String,
        /// 只有服务器确证的公开原因会带类别；历史或其他拒绝不填。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        code: Option<ToolBlockCode>,
    },
    Failed {
        message: String,
    },
}

/// 出图受阻时可定位的同工程选件提问，不含文件路径或其他候选资料。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CadRenderQuestion {
    pub question_id: String,
    pub project_id: String,
    pub operation_id: String,
    pub page_id: String,
    pub material_seq: u32,
}

/// 服务器确定且可公开的工具阻塞类别；不带选件路径或对话目标。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ToolBlockCode {
    CadSelectionRequired,
    ManualImageReviewRequired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum JobState {
    Running,
    Completed,
    Cancelled,
    Failed { message: String },
}

/// 重启丢失了运行状态，但不代表已经落盘的工序图不存在。
pub const RENDER_RESTART_UNCONFIRMED: &str = "应用重启后无法确认出图结果，请先核对工序页再重试";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RepeatedCall {
    /// 被重复的调用标题。
    pub title: String,
    pub count: u32,
}

/// ACP 公开活动信号，不包含隐含推理、工具参数或提供商原文。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ActivityStage {
    ModelWorking,
    ToolPermissionDenied,
}

/// 对同一来料行指认出图焦点，不改变工序用量。选项顺序与 Answer 索引一致。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CadSelectionQuestion {
    pub project_id: String,
    pub operation_id: String,
    pub page_id: String,
    pub material_seq: u32,
    pub bom_row: u32,
    /// 提问时本页的分料件数。省略表示一件，包括早期单件选件问题。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub allocated_count: Option<u32>,
    /// 归档的解析行及原件摘要（已登记时）；历史项目不猜测 BOM 的归档角色。
    /// 若选件源自关联草稿，proposal_id 绑定其版本；重提后须重新指认。
    pub bom_evidence_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub proposal_id: Option<String>,
    pub step_sha256: String,
    pub occurrences: Vec<String>,
}

/// 提问卡的一个选项。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AskOption {
    pub label: String,
    pub sources: Vec<Source>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum AnswerChoice {
    /// 选了第几个选项，从 0 起。
    Choice {
        index: u32,
    },
    Other {
        text: String,
    },
    Skipped,
}

/// 任务账本的一项。账本是 Agent 自己的计划清单，完成由 Agent 标记，Studio 不核验。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct LedgerTask {
    pub id: String,
    pub conversation_id: String,
    pub title: String,
    /// 完成标准。
    pub done_when: String,
    /// 属于主流程的哪一步。
    pub step: FlowStep,
    /// 要先完成的任务，只作说明，开始时不检查。
    pub depends_on: Vec<String>,
    pub state: TaskState,
    /// 涉及的工序。
    pub operation_ids: Vec<String>,
    /// 正在等的长任务，账本借它显示进度。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
}

/// 主流程的一步。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FlowStep {
    /// 建项目并导入资料。
    Import,
    /// 请工程师裁定 BOM 待核项。
    BomMatch,
    /// 起草或返工这些工序。
    Draft,
    /// 生成修订。
    Generate,
    /// 复审最新修订。
    Review,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum TaskState {
    Todo,
    InProgress,
    /// 旧版的核验中，只为读旧数据保留，不再产生。
    Verifying,
    Done,
    /// 旧版的返工满上限卡住，只为读旧数据保留，不再产生。
    Blocked {
        reason: String,
    },
    Cancelled,
    AwaitingAnswer {
        question_id: String,
    },
}

/// 一个子 Agent。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SubAgentInfo {
    pub id: String,
    /// 启动它的轮次。
    pub turn_id: String,
    /// 领到的账本项。
    pub task_id: String,
    pub scope: SubAgentScope,
    /// 交给它的工作说明。
    pub brief: String,
    pub state: SubAgentState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum SubAgentScope {
    /// 只写这些工序的页面。
    Draft { operation_ids: Vec<String> },
    /// 只读复核这些工序。
    Review { operation_ids: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum SubAgentState {
    Running,
    Completed {
        summary: String,
        pages: Vec<String>,
        cells: u32,
    },
    Stopped,
    Failed {
        message: String,
    },
}

/// Agent 对一格的写入。一律先存为草稿，工程师确认后才算数。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PageWrite {
    pub id: String,
    pub project_id: String,
    pub page_id: String,
    pub turn_id: String,
    pub actor: Actor,
    pub target: FieldRef,
    /// 写入前的值。
    pub before: String,
    /// 写入后的值。
    pub after: String,
    /// 为什么这样写。
    pub rationale: String,
    /// 依据；写数量或参数时不能为空。
    pub sources: Vec<Source>,
    /// 写入所依据的页面版本，与当前版本不一致时拒绝。
    pub base_version: u64,
    /// RFC 3339 时间。
    pub at: String,
    pub state: WriteState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum WriteState {
    Draft,
    Confirmed { by: String, at: String },
    Reverted { by: String, at: String },
}

/// 人工确认前，来自同一修订生成输入的草稿写入与各页完整物料表。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DraftWorkbookPreview {
    pub writes: Vec<PageWrite>,
    pub materials: Vec<DraftPageMaterials>,
}

/// 一张待确认页最终要使用的所有物料，按行排列；空表也明确返回。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DraftPageMaterials {
    pub page_id: String,
    pub rows: Vec<MaterialLine>,
}

/// 带版本号的页面。写入时带上读到的版本，别人先改过就会被拒绝。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct VersionedPage {
    pub page: Page,
    pub version: u64,
}

/// 写入时页面已被别人改过。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct PageConflict {
    pub page_id: String,
    /// 页面当前的版本。
    pub version: u64,
    /// 最后改这页的人。
    pub by: Actor,
    /// 最后一次改动所在的对话轮次。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_seq: Option<u32>,
}

/// 对话设置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ChatSettings {
    pub providers: Vec<ModelProvider>,
    /// 新对话默认用的模型。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<ModelRef>,
    /// 子 Agent 用的模型；不填时跟随本轮主模型。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_agent_model: Option<ModelRef>,
    /// 新对话的默认模式。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_mode: Option<ChatMode>,
    /// 工程师给主 Agent 和子 Agent 的长期指令。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_instructions: Option<String>,
    /// 空转判定的时限，单位秒。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stall_timeout_secs: Option<u32>,
    /// 主 Agent 空闲回收时限，单位秒。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_timeout_secs: Option<u32>,
    /// 连续相同工具调用空转的上限次数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_limit: Option<u32>,
    /// 模型服务连接用的代理地址。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_url: Option<String>,
    /// 子 Agent 同时运行上限。
    pub sub_agents: u32,
    pub limits: ChatLimits,
}

/// 兼容 OpenAI 或 Anthropic 接口的模型服务。密钥只存在本机服务端，这里只说明是否已保存。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ModelProvider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub key_set: bool,
    #[serde(default)]
    #[ts(as = "Option<ApiFormat>", optional)]
    pub api_format: ApiFormat,
    #[serde(default = "default_true")]
    #[ts(as = "Option<bool>", optional)]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<HttpHeader>>", optional)]
    pub headers: Vec<HttpHeader>,
    pub models: Vec<ModelSpec>,
    /// 最近一次测试连接的结果。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_test: Option<ConnectionTest>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ModelSpec {
    pub id: String,
    /// 上下文窗口，单位 token。
    pub context_window: u32,
    /// 单次最大输出，单位 token。
    pub max_output_tokens: u32,
    /// 能否读图。
    pub vision: bool,
    /// 是否推理模型。
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub reasoning: bool,
    /// 采样温度，0 到 2。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    /// 采样核概率，0 到 1。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    /// 推理模型的思考强度。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum ConnectionTest {
    Ok { latency_ms: u32, models: u32 },
    Failed { message: String },
}
