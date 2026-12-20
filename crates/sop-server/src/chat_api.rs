//! 对话接口：对话的新建、列表、改名和事件流；发消息、传附件、停止、继续、停子 Agent、回答提问、
//! 确认计划、取消账本任务；按轮看改动和整轮撤回，按页确认或撤回草稿；模型服务设置和测试连接。
//!
//! 没启用对话运行时，要用运行时的接口回 503，看对话、看改动和处理草稿照常。

use std::collections::VecDeque;
use std::fs;
use std::path::{Path as FsPath, PathBuf};
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures_util::Stream;
use serde::Deserialize;
use sop_agent::{AgentError, ProviderDraft, SettingsUpdate, fetch_model_ids, test_connection};
use sop_model::{
    ActivityStage, Actor, AnswerChoice, Attachment, CHAT_LIMITS, ChatEvent, ChatSettings,
    ConnectionTest, Conversation, DraftWorkbookPreview, EventBody, JobState, PageWrite, Revision,
    SubAgentState, TaskState, Turn, TurnOutcome, UserMessage,
};
use sop_store::{ConversationUpdate, Store, StoreError, TaskChange};

use crate::api::{
    AgentCapabilities, AnswerRequest, ByRequest, ChatSettingsPatch, CleanupReport, CleanupRequest,
    ConversationOverview, ConversationPatch, ConversationSearchHit, ConversationView,
    DiagnosticsReport, DiscoveredModels, ModelUsageEntry, NewConversation, SendRequest,
    StorageOverview, StorageSegment, UsageSummary,
};
use crate::error::ApiError;
use crate::imports::{bad_form, write_field};
use crate::mcp::random_hex;
use crate::routes::{ApiResult, AppState, SOURCE_LIMIT, with_store};
use crate::runtime::{DEFAULT_TITLE, Record};

/// 事件流没有新事件时隔这么久再查，与 Agent 回复片段的攒批间隔一致。
const POLL: Duration = Duration::from_millis(60);
/// 确认计划后交给主 Agent 的话。
const APPROVED_TEXT: &str = "计划已确认，开始执行。";
/// 允许清理的存储分区。
const CLEANABLE_SEGMENTS: [&str; 2] = ["solidcraft_cache", "agent_tmp"];

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/chat/settings", get(settings).patch(update_settings))
        .route("/chat/capabilities", get(capabilities))
        .route("/chat/providers", post(save_provider))
        .route("/chat/providers/{pid}", delete(remove_provider))
        .route("/chat/providers/{pid}/test", post(test_provider))
        .route("/chat/providers/{pid}/models", get(fetch_provider_models))
        .route("/conversations", get(conversations).post(create))
        .route("/conversations/overview", get(conversations_overview))
        .route("/conversations/search", get(search_conversations))
        .route(
            "/conversations/{cid}",
            get(conversation).patch(update).delete(remove_conversation),
        )
        .route("/conversations/{cid}/events", get(events))
        .route("/conversations/{cid}/messages", post(send))
        .route(
            "/conversations/{cid}/attachments",
            post(attach).layer(DefaultBodyLimit::max(SOURCE_LIMIT)),
        )
        .route("/conversations/{cid}/stop", post(stop))
        .route("/conversations/{cid}/resume", post(resume))
        .route("/conversations/{cid}/sub-agents/{aid}/stop", post(stop_sub))
        .route("/conversations/{cid}/questions/{qid}/answer", post(answer))
        .route(
            "/conversations/{cid}/questions/{qid}/cad-preview",
            get(crate::viewer::cad_preview),
        )
        .route("/conversations/{cid}/plan/approve", post(approve_plan))
        .route("/conversations/{cid}/tasks/{tid}/cancel", post(cancel_task))
        .route("/turns/{tid}/writes", get(turn_writes))
        .route("/turns/{tid}/revert", post(revert_turn))
        .route("/system/storage", get(system_storage))
        .route("/system/storage/clean", post(clean_storage))
        .route("/system/diagnostics", get(system_diagnostics))
        .route("/system/usage", get(system_usage))
        .route("/projects/{id}/revisions/{n}/drafts", get(revision_drafts))
        .route(
            "/projects/{id}/revisions/{n}/drafts/confirm",
            post(confirm_revision_drafts),
        )
        .route("/projects/{id}/pages/{page}/drafts", get(page_drafts))
        .route(
            "/projects/{id}/pages/{page}/drafts/confirm",
            post(confirm_drafts),
        )
        .route(
            "/projects/{id}/pages/{page}/drafts/revert",
            post(revert_drafts),
        )
}

/// 设置页填错的地方报 400；其余按 Agent 错误的一般规则。
fn settings_error(e: AgentError) -> ApiError {
    match e {
        AgentError::Config(message) => ApiError::bad_request(message),
        e => ApiError::from(e),
    }
}

async fn settings(State(state): State<AppState>) -> ApiResult<Json<ChatSettings>> {
    Ok(Json(state.chat()?.settings().view()))
}

async fn update_settings(
    State(state): State<AppState>,
    Json(patch): Json<ChatSettingsPatch>,
) -> ApiResult<Json<ChatSettings>> {
    let chat = state.chat()?;
    let mut settings = chat.settings();
    let update = SettingsUpdate {
        default_model: patch.default_model,
        sub_agent_model: if patch.clear_sub_agent_model {
            Some(None)
        } else {
            patch.sub_agent_model.map(Some)
        },
        sub_agents: patch.sub_agents,
        default_mode: patch.default_mode,
        custom_instructions: patch.custom_instructions,
        stall_timeout_secs: patch.stall_timeout_secs,
        idle_timeout_secs: patch.idle_timeout_secs,
        repeat_limit: patch.repeat_limit,
        proxy_url: patch.proxy_url,
    };
    settings.update(update).map_err(settings_error)?;
    Ok(Json(settings.view()))
}

/// 内置 Agent 可用的工具和技能，不依赖对话运行时。
async fn capabilities() -> ApiResult<Json<AgentCapabilities>> {
    Ok(Json(crate::mcp::capabilities()))
}

/// 数据目录的占用概况。
async fn storage_overview(state: &AppState) -> ApiResult<StorageOverview> {
    let (store_root, bound) = storage_context(state).await?;
    let chat_root = state.chat.as_ref().map(|chat| chat.root().to_path_buf());
    tokio::task::spawn_blocking(move || scan_storage(&store_root, chat_root.as_deref(), &bound))
        .await
        .map_err(|e| ApiError::internal(format!("请求处理中断：{e}")))
}

async fn storage_context(state: &AppState) -> ApiResult<(PathBuf, Vec<PathBuf>)> {
    let (root, projects) =
        with_store(state, |s| Ok((s.root().to_path_buf(), s.projects()?))).await?;
    let bound = projects
        .into_iter()
        .filter_map(|project| project.folder)
        .map(PathBuf::from)
        .collect();
    Ok((root, bound))
}

async fn system_storage(State(state): State<AppState>) -> ApiResult<Json<StorageOverview>> {
    Ok(Json(storage_overview(&state).await?))
}

/// 清理出图缓存和 Agent 临时文件；项目、修订、公司库和附件不动。
async fn clean_storage(
    State(state): State<AppState>,
    Json(request): Json<CleanupRequest>,
) -> ApiResult<Json<CleanupReport>> {
    let (store_root, bound) = storage_context(&state).await?;
    let chat_root = state.chat.as_ref().map(|chat| chat.root().to_path_buf());
    let targets = request.targets;
    let (freed_bytes, removed_files) = tokio::task::spawn_blocking(move || {
        clean_storage_targets(&store_root, chat_root.as_deref(), &bound, &targets)
    })
    .await
    .map_err(|e| ApiError::internal(format!("请求处理中断：{e}")))??;
    let overview = storage_overview(&state).await?;
    Ok(Json(CleanupReport {
        freed_bytes,
        removed_files,
        overview,
    }))
}

/// 全部对话的用量与活动统计。
async fn system_usage(State(state): State<AppState>) -> ApiResult<Json<UsageSummary>> {
    let usage = with_store(&state, |s| s.usage_summary()).await?;
    Ok(Json(UsageSummary {
        conversations: usage.conversations,
        archived_conversations: usage.archived_conversations,
        turns: usage.turns,
        completed_turns: usage.completed_turns,
        failed_turns: usage.failed_turns,
        stopped_turns: usage.stopped_turns,
        tool_calls: usage.tool_calls,
        sub_agents: usage.sub_agents,
        page_writes: usage.page_writes,
        by_model: usage
            .by_model
            .into_iter()
            .map(|entry| ModelUsageEntry {
                provider_id: entry.provider_id,
                model: entry.model,
                turns: entry.turns,
                completed_turns: entry.completed_turns,
                failed_turns: entry.failed_turns,
            })
            .collect(),
    }))
}

/// 可导出的诊断概况：只含版本、计数和占用，不含密钥、请求头或代理凭据。
async fn system_diagnostics(State(state): State<AppState>) -> ApiResult<Json<DiagnosticsReport>> {
    let storage = storage_overview(&state).await?;
    let (project_count, conversation_count) = with_store(&state, |s| {
        Ok((s.projects()?.len(), s.conversations()?.len()))
    })
    .await?;
    let (
        provider_count,
        enabled_provider_count,
        model_count,
        proxy_configured,
        sub_agents,
        stall_timeout_secs,
        idle_timeout_secs,
        repeat_limit,
    ) = match &state.chat {
        Some(chat) => {
            let settings = chat.settings();
            let view = settings.view();
            (
                view.providers.len(),
                view.providers
                    .iter()
                    .filter(|provider| provider.enabled)
                    .count(),
                view.providers
                    .iter()
                    .map(|provider| provider.models.len())
                    .sum::<usize>(),
                settings.proxy_url().is_some(),
                settings.sub_agents(),
                settings
                    .stall_timeout_secs()
                    .unwrap_or(CHAT_LIMITS.stall_timeout_default),
                settings
                    .idle_timeout_secs()
                    .unwrap_or(CHAT_LIMITS.idle_timeout_default),
                settings
                    .repeat_limit()
                    .unwrap_or(CHAT_LIMITS.repeat_limit_default),
            )
        }
        None => (
            0,
            0,
            0,
            false,
            CHAT_LIMITS.sub_agents_default,
            CHAT_LIMITS.stall_timeout_default,
            CHAT_LIMITS.idle_timeout_default,
            CHAT_LIMITS.repeat_limit_default,
        ),
    };
    let generated_at = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default();
    Ok(Json(DiagnosticsReport {
        generated_at,
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        chat_enabled: state.chat.is_some(),
        solidcraft_enabled: state.solidcraft.is_some(),
        provider_count,
        enabled_provider_count,
        model_count,
        project_count,
        conversation_count,
        storage,
        proxy_configured,
        sub_agents,
        stall_timeout_secs,
        idle_timeout_secs,
        repeat_limit,
    }))
}

fn scan_storage(
    store_root: &FsPath,
    chat_root: Option<&FsPath>,
    bound: &[PathBuf],
) -> StorageOverview {
    let mut segments = vec![
        StorageSegment {
            id: "database".into(),
            label: "数据库".into(),
            bytes: file_len(&store_root.join("studio.sqlite")),
            cleanable: false,
        },
        StorageSegment {
            id: "projects".into(),
            label: "项目".into(),
            bytes: tree_stats(&store_root.join("projects")).0,
            cleanable: false,
        },
        StorageSegment {
            id: "revisions".into(),
            label: "修订".into(),
            bytes: tree_stats(&store_root.join("revisions")).0,
            cleanable: false,
        },
        StorageSegment {
            id: "library".into(),
            label: "公司库".into(),
            bytes: tree_stats(&store_root.join("library")).0,
            cleanable: false,
        },
        StorageSegment {
            id: "solidcraft_cache".into(),
            label: "出图缓存".into(),
            bytes: tree_stats(&store_root.join("cache").join("solidcraft")).0,
            cleanable: true,
        },
    ];
    if let Some(chat_root) = chat_root {
        let conversations_dir = chat_root.join("conversations");
        let conversations_bytes = tree_stats(&conversations_dir).0;
        let mut agent_tmp = 0u64;
        let mut conversation_tmp = 0u64;
        for dir in agent_tmp_dirs(chat_root) {
            let bytes = tree_stats(&dir).0;
            agent_tmp = agent_tmp.saturating_add(bytes);
            if dir.starts_with(&conversations_dir) {
                conversation_tmp = conversation_tmp.saturating_add(bytes);
            }
        }
        for dir in orphan_sop_dirs(chat_root, bound) {
            agent_tmp = agent_tmp.saturating_add(tree_stats(&dir).0);
        }
        segments.extend([
            StorageSegment {
                id: "chat_attachments".into(),
                label: "对话附件".into(),
                bytes: tree_stats(&chat_root.join("attachments")).0,
                cleanable: false,
            },
            StorageSegment {
                id: "agent_profiles".into(),
                label: "Agent 档案".into(),
                bytes: conversations_bytes.saturating_sub(conversation_tmp),
                cleanable: false,
            },
            StorageSegment {
                id: "agent_tmp".into(),
                label: "Agent 临时文件".into(),
                bytes: agent_tmp,
                cleanable: true,
            },
        ]);
    }
    let total_bytes = segments
        .iter()
        .map(|segment| segment.bytes)
        .fold(0u64, u64::saturating_add);
    let cleanable_bytes = segments
        .iter()
        .filter(|segment| segment.cleanable)
        .map(|segment| segment.bytes)
        .fold(0u64, u64::saturating_add);
    StorageOverview {
        total_bytes,
        cleanable_bytes,
        store_dir: store_root.to_string_lossy().into_owned(),
        segments,
    }
}

fn clean_storage_targets(
    store_root: &FsPath,
    chat_root: Option<&FsPath>,
    bound: &[PathBuf],
    targets: &[String],
) -> Result<(u64, u64), ApiError> {
    for target in targets {
        if !CLEANABLE_SEGMENTS.contains(&target.as_str()) {
            return Err(ApiError::bad_request(format!("不能清理「{target}」")));
        }
    }
    let mut freed = 0u64;
    let mut removed = 0u64;
    for target in targets {
        match target.as_str() {
            "solidcraft_cache" => {
                let (bytes, files) = remove_tree(&store_root.join("cache").join("solidcraft"));
                freed = freed.saturating_add(bytes);
                removed = removed.saturating_add(files);
            }
            "agent_tmp" => {
                let Some(chat_root) = chat_root else { continue };
                for dir in agent_tmp_dirs(chat_root) {
                    let Ok(entries) = fs::read_dir(&dir) else {
                        continue;
                    };
                    for entry in entries.flatten() {
                        let (bytes, files) = remove_tree(&entry.path());
                        freed = freed.saturating_add(bytes);
                        removed = removed.saturating_add(files);
                    }
                }
                for dir in orphan_sop_dirs(chat_root, bound) {
                    let (bytes, files) = remove_tree(&dir);
                    freed = freed.saturating_add(bytes);
                    removed = removed.saturating_add(files);
                }
            }
            _ => {}
        }
    }
    Ok((freed, removed))
}

fn agent_tmp_dirs(chat_root: &FsPath) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    collect_tmp_dirs(&chat_root.join("agents"), &mut dirs);
    if let Ok(conversations) = fs::read_dir(chat_root.join("conversations")) {
        for conversation in conversations.flatten() {
            if !conversation.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            collect_tmp_dirs(&conversation.path().join("agents"), &mut dirs);
        }
    }
    dirs
}

fn collect_tmp_dirs(agents: &FsPath, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(agents) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let tmp = entry.path().join("tmp");
        if fs::symlink_metadata(&tmp)
            .is_ok_and(|meta| meta.is_dir() && !meta.file_type().is_symlink())
        {
            out.push(tmp);
        }
    }
}

/// chat 根目录下没有被项目绑定的附件临时目录。
fn orphan_sop_dirs(chat_root: &FsPath, bound: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let Ok(entries) = fs::read_dir(chat_root) else {
        return dirs;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !entry.file_name().to_string_lossy().starts_with("SOP-")
            || !entry.file_type().is_ok_and(|kind| kind.is_dir())
        {
            continue;
        }
        if bound.iter().any(|folder| same_path(folder, &path)) {
            continue;
        }
        dirs.push(path);
    }
    dirs
}

fn same_path(a: &FsPath, b: &FsPath) -> bool {
    a == b
        || matches!(
            (fs::canonicalize(a), fs::canonicalize(b)),
            (Ok(left), Ok(right)) if left == right
        )
}

fn file_len(path: &FsPath) -> u64 {
    fs::symlink_metadata(path)
        .ok()
        .filter(|meta| meta.is_file())
        .map_or(0, |meta| meta.len())
}

fn tree_stats(path: &FsPath) -> (u64, u64) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return (0, 0);
    };
    if meta.file_type().is_symlink() {
        return (0, 0);
    }
    if meta.is_file() {
        return (meta.len(), 1);
    }
    if !meta.is_dir() {
        return (0, 0);
    }
    let mut bytes = 0u64;
    let mut files = 0u64;
    let Ok(entries) = fs::read_dir(path) else {
        return (0, 0);
    };
    for entry in entries.flatten() {
        let (b, f) = tree_stats(&entry.path());
        bytes = bytes.saturating_add(b);
        files = files.saturating_add(f);
    }
    (bytes, files)
}

fn remove_tree(path: &FsPath) -> (u64, u64) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return (0, 0);
    };
    if meta.file_type().is_symlink() {
        let _ = fs::remove_file(path);
        return (0, 0);
    }
    if meta.is_file() {
        let bytes = meta.len();
        return if fs::remove_file(path).is_ok() {
            (bytes, 1)
        } else {
            (0, 0)
        };
    }
    if !meta.is_dir() {
        return (0, 0);
    }
    let mut bytes = 0u64;
    let mut files = 0u64;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let (b, f) = remove_tree(&entry.path());
            bytes = bytes.saturating_add(b);
            files = files.saturating_add(f);
        }
    }
    let _ = fs::remove_dir(path);
    (bytes, files)
}

async fn save_provider(
    State(state): State<AppState>,
    Json(draft): Json<ProviderDraft>,
) -> ApiResult<Json<ChatSettings>> {
    let chat = state.chat()?;
    let mut settings = chat.settings();
    settings.save_provider(draft).map_err(settings_error)?;
    Ok(Json(settings.view()))
}

async fn remove_provider(
    State(state): State<AppState>,
    Path(pid): Path<String>,
) -> ApiResult<Json<ChatSettings>> {
    let chat = state.chat()?;
    let mut settings = chat.settings();
    settings.remove_provider(&pid).map_err(settings_error)?;
    Ok(Json(settings.view()))
}

/// 测一次已保存的模型服务，结果存进设置，在服务列表里显示。
async fn test_provider(
    State(state): State<AppState>,
    Path(pid): Path<String>,
) -> ApiResult<Json<ConnectionTest>> {
    let chat = state.chat()?;
    let (provider, proxy) = {
        let settings = chat.settings();
        let provider = settings
            .provider(&pid)
            .cloned()
            .ok_or_else(|| ApiError::not_found(format!("没有模型服务 {pid}")))?;
        (provider, settings.proxy_url().map(str::to_owned))
    };
    let result = test_connection(&provider, proxy.as_deref()).await;
    chat.settings()
        .record_test(&pid, result.clone())
        .map_err(settings_error)?;
    Ok(Json(result))
}

/// 拉取已保存的模型服务列出的模型编号。
async fn fetch_provider_models(
    State(state): State<AppState>,
    Path(pid): Path<String>,
) -> ApiResult<Json<DiscoveredModels>> {
    let chat = state.chat()?;
    let (provider, proxy) = {
        let settings = chat.settings();
        let provider = settings
            .provider(&pid)
            .cloned()
            .ok_or_else(|| ApiError::not_found(format!("没有模型服务 {pid}")))?;
        (provider, settings.proxy_url().map(str::to_owned))
    };
    let models = fetch_model_ids(&provider, proxy.as_deref())
        .await
        .map_err(ApiError::bad_request)?;
    Ok(Json(DiscoveredModels { models }))
}

/// 收下工程师放进对话的一份文件（表单字段 `file`），存到附件目录，回附件的编号、名称、
/// 类型和大小。内容不进上下文，Agent 拿编号交给工具。
async fn attach(
    State(state): State<AppState>,
    Path(cid): Path<String>,
    mut multipart: Multipart,
) -> ApiResult<Json<Attachment>> {
    let chat = state.chat()?;
    let id = cid.clone();
    with_store(&state, move |s| s.conversation(&id).map(drop)).await?;
    let mut field = multipart
        .next_field()
        .await
        .map_err(bad_form)?
        .ok_or_else(|| ApiError::bad_request("缺少附件"))?;
    if field.name() != Some("file") {
        return Err(ApiError::bad_request("附件要放在表单字段 file 里"));
    }
    let name = field
        .file_name()
        .and_then(attachment_name)
        .ok_or_else(|| ApiError::bad_request("附件没有可用的文件名"))?;
    let media_type = field
        .content_type()
        .unwrap_or("application/octet-stream")
        .to_owned();
    let id = random_hex(8).map_err(|e| ApiError::internal(format!("生成附件编号失败：{e}")))?;
    let dir = chat.attachments(&cid).join(&id);
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| ApiError::internal(format!("建附件目录失败：{e}")))?;
    let bytes = match write_field(&mut field, &dir.join(&name), "附件").await {
        Ok(bytes) => bytes,
        Err(e) => {
            // 没收完的附件不留在盘上，最大可达 1 GB。
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Err(e);
        }
    };
    Ok(Json(Attachment {
        id,
        name,
        media_type,
        bytes,
    }))
}

/// 附件的存盘名：只取最后一段，去掉 Windows 文件名不许用的字符和首尾的点、空格。
pub(crate) fn attachment_name(raw: &str) -> Option<String> {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let kept: String = last
        .chars()
        .filter(|&c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .collect();
    let name = kept.trim_matches(['.', ' ']);
    (!name.is_empty()).then(|| name.to_owned())
}

async fn conversations(State(state): State<AppState>) -> ApiResult<Json<Vec<Conversation>>> {
    Ok(Json(with_store(&state, |s| s.conversations()).await?))
}

async fn conversations_overview(
    State(state): State<AppState>,
) -> ApiResult<Json<Vec<ConversationOverview>>> {
    let rows = with_store(&state, |s| s.all_conversation_activities()).await?;
    Ok(Json(
        rows.into_iter()
            .map(|(conversation, activity)| {
                let mut last_outcome = activity.last_outcome;
                if let Some(outcome) = &mut last_outcome {
                    public_turn_outcome(outcome);
                }
                ConversationOverview {
                    conversation,
                    running: activity.running,
                    pending_questions: activity.pending_questions,
                    last_outcome,
                    running_sub_agents: activity.running_sub_agents,
                    tasks_total: activity.tasks_total,
                    tasks_done: activity.tasks_done,
                    tasks_active: activity.tasks_active,
                    tasks_blocked: activity.tasks_blocked,
                    tasks_awaiting_answer: activity.tasks_awaiting_answer,
                    active_tasks: activity.active_tasks,
                }
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
    limit: Option<usize>,
}

/// 按标题和消息内容搜索对话，返回最多 `limit` 条（默认 20，夹在 1 到 50 之间）。
async fn search_conversations(
    State(state): State<AppState>,
    Query(query): Query<SearchQuery>,
) -> ApiResult<Json<Vec<ConversationSearchHit>>> {
    let q = query.q.unwrap_or_default();
    let limit = query.limit.unwrap_or(20);
    let hits = with_store(&state, move |s| s.search_conversations(&q, limit)).await?;
    Ok(Json(
        hits.into_iter()
            .map(|hit| ConversationSearchHit {
                conversation_id: hit.conversation_id,
                title: hit.title,
                project_id: hit.project_id,
                archived: hit.archived,
                updated_at: hit.updated_at,
                matched_in: hit.matched_in,
                snippet: hit.snippet,
                event_seq: hit.event_seq,
            })
            .collect(),
    ))
}

/// 新建对话。没给模型时用设置里的默认模型，没有默认就用第一个配了密钥的服务的第一个模型；
/// 一个都没有时报未配置。
async fn create(
    State(state): State<AppState>,
    Json(new): Json<NewConversation>,
) -> ApiResult<Json<Conversation>> {
    let chat = state.chat()?;
    let model = match new.model {
        Some(model) => model,
        None => chat.settings().default_model().ok_or_else(|| {
            ApiError::from(AgentError::Config(
                "还没有配置模型服务，去设置里添加".into(),
            ))
        })?,
    };
    chat.settings().resolve(&model)?;
    let title = new.title.unwrap_or_else(|| DEFAULT_TITLE.to_owned());
    let mode = new.mode.unwrap_or_else(|| chat.settings().default_mode());
    let conversation = with_store(&state, move |s| {
        s.create_conversation(&title, new.project_id.as_deref(), mode, model)
    })
    .await?;
    Ok(Json(conversation))
}

async fn conversation(
    State(state): State<AppState>,
    Path(cid): Path<String>,
) -> ApiResult<Json<ConversationView>> {
    let view = with_store(&state, move |s| {
        Ok(ConversationView {
            conversation: s.conversation(&cid)?,
            turns: s
                .turns(&cid)?
                .into_iter()
                .map(|mut turn| {
                    if let Some(outcome) = &mut turn.outcome {
                        public_turn_outcome(outcome);
                    }
                    turn
                })
                .collect(),
            tasks: s.tasks(&cid)?,
        })
    })
    .await?;
    Ok(Json(view))
}

async fn update(
    State(state): State<AppState>,
    Path(cid): Path<String>,
    Json(patch): Json<ConversationPatch>,
) -> ApiResult<Json<Conversation>> {
    if let Some(model) = &patch.model {
        state.chat()?.settings().resolve(model)?;
    }
    let update = ConversationUpdate {
        title: patch.title,
        mode: patch.mode,
        model: patch.model,
        project_id: patch.project_id,
        archived: patch.archived,
    };
    Ok(Json(
        with_store(&state, move |s| s.update_conversation(&cid, update)).await?,
    ))
}

#[derive(Deserialize)]
struct After {
    after: Option<u64>,
}

/// 事件流：先补发序号在 `after` 之后的事件，再随写随推。断线重连时按 `Last-Event-ID` 续接。
async fn remove_conversation(
    State(state): State<AppState>,
    Path(cid): Path<String>,
) -> ApiResult<axum::http::StatusCode> {
    with_store(&state, move |s| s.delete_conversation(&cid)).await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

async fn events(
    State(state): State<AppState>,
    Path(cid): Path<String>,
    Query(query): Query<After>,
    headers: HeaderMap,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, axum::Error>>>> {
    let resumed = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok());
    let after = resumed.or(query.after).unwrap_or(0);
    let id = cid.clone();
    with_store(&state, move |s| s.conversation(&id)).await?;
    let feed = Feed {
        state,
        cid,
        after,
        queue: VecDeque::new(),
    };
    Ok(Sse::new(futures_util::stream::unfold(feed, Feed::next)).keep_alive(KeepAlive::default()))
}

struct Feed {
    state: AppState,
    cid: String,
    after: u64,
    queue: VecDeque<ChatEvent>,
}

impl Feed {
    async fn next(mut self) -> Option<(Result<Event, axum::Error>, Self)> {
        loop {
            if let Some(mut e) = self.queue.pop_front() {
                public_event(&mut e.body);
                let event = Event::default().id(e.seq.to_string()).json_data(&e);
                return Some((event, self));
            }
            let (cid, after) = (self.cid.clone(), self.after);
            // 读不出来时结束这条流，界面重连时会拿到原因。
            let events = with_store(&self.state, move |s| s.events(&cid, after))
                .await
                .ok()?;
            match events.last() {
                Some(last) => {
                    self.after = last.seq;
                    self.queue.extend(events);
                }
                None => tokio::time::sleep(POLL).await,
            }
        }
    }
}

/// 历史序号保持不变。只投影公开状态，不重写原归档，也不把私有流重发给 Web。
fn public_event(body: &mut EventBody) {
    match body {
        EventBody::Thought { .. } => {
            *body = EventBody::Activity {
                stage: ActivityStage::ModelWorking,
            }
        }
        EventBody::ToolCall {
            call_id,
            tool,
            title,
            input,
        } => {
            public_call_id(call_id);
            *tool = crate::mcp::public_tool(tool).into();
            *title = crate::mcp::title(tool).into();
            input.clear();
        }
        EventBody::ToolResult {
            call_id,
            outcome,
            output,
            cad_question,
            ..
        } => {
            public_call_id(call_id);
            *outcome = crate::mcp::public_outcome(outcome);
            if !matches!(
                outcome,
                sop_model::ToolOutcome::Blocked {
                    code: Some(sop_model::ToolBlockCode::CadSelectionRequired),
                    ..
                }
            ) {
                *cad_question = None;
            }
            output.clear();
        }
        EventBody::TurnFinished { outcome, .. } => public_turn_outcome(outcome),
        EventBody::Error { message, provider } => {
            *message = "模型服务未完成本轮，请检查模型配置或重试".into();
            *provider = None;
        }
        EventBody::SubAgent { agent } => {
            if let SubAgentState::Failed { message } = &mut agent.state {
                *message = "子 Agent 未完成任务".into();
            }
        }
        EventBody::Stalled {
            repeat: Some(repeat),
            ..
        } => repeat.title = "重复调用工具".into(),
        EventBody::Job {
            state: JobState::Failed { message },
            ..
        } => {
            *message = crate::renders::safe_job_failure(message).into();
        }
        _ => {}
    }
}

fn public_call_id(id: &mut String) {
    *id = format!("call-{}", sop_store::sha256_hex(id.as_bytes()));
}

fn public_turn_outcome(outcome: &mut TurnOutcome) {
    if let TurnOutcome::Failed { message } = outcome
        && message != "应用重启，本轮中断"
    {
        *message = "本轮未完成，请检查模型配置或重试".into();
    }
}

async fn send(
    State(state): State<AppState>,
    Path(cid): Path<String>,
    Json(request): Json<SendRequest>,
) -> ApiResult<Json<Turn>> {
    let turn = state.send_recorded(&cid, request, None).await?;
    Ok(Json(turn))
}

async fn stop(State(state): State<AppState>, Path(cid): Path<String>) -> ApiResult<Json<()>> {
    state.stop_turn(&cid).await?;
    Ok(Json(()))
}

async fn resume(State(state): State<AppState>, Path(cid): Path<String>) -> ApiResult<Json<()>> {
    state.resume_turn(&cid).await?;
    Ok(Json(()))
}

async fn stop_sub(
    State(state): State<AppState>,
    Path((cid, aid)): Path<(String, String)>,
) -> ApiResult<Json<()>> {
    state.stop_sub_agent(&cid, &aid).await?;
    Ok(Json(()))
}

/// 回答一个提问：把回答作为一条消息交给主 Agent。交得出去才记下回答、让等它的账本项接着做；
/// 交不出去（如正在停止这一轮）时什么也不记，可以再答。
async fn answer(
    State(state): State<AppState>,
    Path((cid, qid)): Path<(String, String)>,
    Json(request): Json<AnswerRequest>,
) -> ApiResult<Json<Turn>> {
    let (id, q, choice) = (cid.clone(), qid.clone(), request.answer.clone());
    let ((text, source_turn), conversation) = with_store(&state, move |s| {
        let text = answer_text(s, &id, &q, &choice)?;
        Ok((text, s.conversation(&id)?))
    })
    .await?;
    let id = cid.clone();
    let expect_workbook = source_turn.as_ref().and_then(|turn| turn.expect_workbook);
    let record: Record = Box::new(move |s| {
        record_answer(s, &id, &qid, request.answer)?;
        match source_turn {
            Some(turn) => s.workbook_tasks(&turn),
            None => Ok(Vec::new()),
        }
    });
    reply(&state, &cid, text, conversation, record, expect_workbook).await
}

/// 回答交给主 Agent 的话。问题不存在、已经答过或回答不成立时报错。
fn answer_text(
    s: &Store,
    cid: &str,
    qid: &str,
    answer: &AnswerChoice,
) -> sop_store::Result<(String, Option<Turn>)> {
    let events = s.events(cid, 0)?;
    let Some((prompt, options, cad_selection, actor, turn_id)) =
        events.iter().find_map(|e| match &e.body {
            EventBody::Ask {
                question_id,
                prompt,
                options,
                cad_selection,
                ..
            } if question_id == qid => Some((
                prompt,
                options,
                cad_selection.as_ref(),
                &e.actor,
                e.turn_id.as_deref(),
            )),
            _ => None,
        })
    else {
        return Err(StoreError::NotFound(format!("问题 {qid}")));
    };
    if events
        .iter()
        .any(|e| matches!(&e.body, EventBody::Answer { question_id, .. } if question_id == qid))
    {
        return Err(StoreError::Conflict(format!("问题 {qid} 已经回答过")));
    }
    if let Some(scope) = cad_selection {
        if *actor != Actor::Studio {
            return Err(StoreError::Conflict("不是 Studio 的工序选件问题".into()));
        }
        if !crate::mcp::cad_choice::is_latest(&events, qid, scope) {
            return Err(StoreError::Conflict(
                "该选件问题已替代，请回答最新的同一工序选件问题".into(),
            ));
        }
    }
    let said = match answer {
        AnswerChoice::Choice { index } => {
            if let Some(scope) = cad_selection {
                crate::mcp::cad_choice::validate_scope(s, cid, scope)?;
            }
            let option = usize::try_from(*index)
                .ok()
                .and_then(|i| options.get(i))
                .ok_or_else(|| {
                    StoreError::Invalid(format!(
                        "问题 {qid} 没有第 {} 个选项",
                        u64::from(*index) + 1
                    ))
                })?;
            format!("选「{}」", option.label)
        }
        AnswerChoice::Other { text } => {
            let text = text.trim();
            if text.is_empty() {
                return Err(StoreError::Invalid("请写下答复".into()));
            }
            format!("答复：{text}")
        }
        AnswerChoice::Skipped => "先跳过，先做不依赖它的事".to_owned(),
    };
    let source = turn_id.map(|id| s.turn(id)).transpose()?;
    Ok((format!("{}{said}", answer_prefix(qid, prompt)), source))
}

/// 回答问题时代工程师交给 Agent 的那句话的开头，含 Agent 自己写的问题原文。
pub(crate) fn answer_prefix(qid: &str, prompt: &str) -> String {
    format!("回答 {qid}「{prompt}」：")
}

/// 记下回答，让等它的账本项接着做。写之前再核对一遍，同时答两次时后到的报冲突。
fn record_answer(
    s: &mut Store,
    cid: &str,
    qid: &str,
    answer: AnswerChoice,
) -> sop_store::Result<()> {
    answer_text(s, cid, qid, &answer)?;
    let engineer = Actor::Engineer { name: None };
    s.append_event(
        cid,
        None,
        &engineer,
        EventBody::Answer {
            question_id: qid.to_owned(),
            answer,
        },
    )?;
    let waiting: Vec<String> = s
        .tasks(cid)?
        .into_iter()
        .filter(
            |t| matches!(&t.state, TaskState::AwaitingAnswer { question_id } if question_id == qid),
        )
        .map(|t| t.id)
        .collect();
    for task_id in waiting {
        s.update_task(cid, &task_id, None, &engineer, TaskChange::Resume)?;
    }
    Ok(())
}

/// 确认最近交来的计划，再让主 Agent 开始执行。交不出去时不记确认。
async fn approve_plan(
    State(state): State<AppState>,
    Path(cid): Path<String>,
) -> ApiResult<Json<Turn>> {
    let id = cid.clone();
    let conversation = with_store(&state, move |s| {
        plan_pending(s, &id)?;
        s.conversation(&id)
    })
    .await?;
    let id = cid.clone();
    let record: Record = Box::new(move |s| {
        plan_pending(s, &id)?;
        s.append_event(
            &id,
            None,
            &Actor::Engineer { name: None },
            EventBody::PlanApproved,
        )?;
        Ok(Vec::new())
    });
    reply(
        &state,
        &cid,
        APPROVED_TEXT.to_owned(),
        conversation,
        record,
        None,
    )
    .await
}

/// 最近交来的计划还没确认；没有待确认的计划时报冲突。
fn plan_pending(s: &Store, cid: &str) -> sop_store::Result<()> {
    let pending = s
        .events(cid, 0)?
        .iter()
        .rev()
        .find_map(|e| match e.body {
            EventBody::Plan { .. } => Some(true),
            EventBody::PlanApproved => Some(false),
            _ => None,
        })
        .unwrap_or(false);
    if pending {
        Ok(())
    } else {
        Err(StoreError::Conflict("没有待确认的计划".into()))
    }
}

/// 以对话当前的模式和模型交一条消息（进行中就插进去，否则开始新的一轮），交得出去才写下 `record`。
async fn reply(
    state: &AppState,
    cid: &str,
    text: String,
    conversation: Conversation,
    record: Record,
    expect_workbook: Option<bool>,
) -> ApiResult<Json<Turn>> {
    let message = UserMessage {
        text,
        mentions: Vec::new(),
        focus: None,
        attachments: Vec::new(),
    };
    let turn = state
        .send_recorded(
            cid,
            SendRequest {
                message,
                mode: conversation.mode,
                model: conversation.model,
                interrupt: false,
                expect_workbook,
            },
            Some(record),
        )
        .await?;
    Ok(Json(turn))
}

/// 工程师取消一项还没结束的任务。Agent 再碰这项时会被告知已取消。
async fn cancel_task(
    State(state): State<AppState>,
    Path((cid, tid)): Path<(String, String)>,
) -> ApiResult<Json<sop_model::LedgerTask>> {
    let task = with_store(&state, move |s| {
        s.update_task(
            &cid,
            &tid,
            None,
            &Actor::Engineer { name: None },
            TaskChange::Cancel,
        )
    })
    .await?;
    Ok(Json(task))
}

async fn turn_writes(
    State(state): State<AppState>,
    Path(tid): Path<String>,
) -> ApiResult<Json<Vec<PageWrite>>> {
    Ok(Json(
        with_store(&state, move |s| s.turn_writes(&tid)).await?,
    ))
}

async fn revert_turn(
    State(state): State<AppState>,
    Path(tid): Path<String>,
    Json(request): Json<ByRequest>,
) -> ApiResult<Json<Vec<PageWrite>>> {
    Ok(Json(
        with_store(&state, move |s| s.revert_turn(&tid, &request.by)).await?,
    ))
}

async fn page_drafts(
    State(state): State<AppState>,
    Path((id, page)): Path<(String, String)>,
) -> ApiResult<Json<Vec<PageWrite>>> {
    Ok(Json(
        with_store(&state, move |s| s.page_drafts(&id, &page)).await?,
    ))
}

#[derive(Deserialize)]
struct DraftRevisionQuery {
    sha256: String,
}

async fn revision_drafts(
    State(state): State<AppState>,
    Path((id, n)): Path<(String, u32)>,
    Query(request): Query<DraftRevisionQuery>,
) -> ApiResult<Json<DraftWorkbookPreview>> {
    let jobs = state.renders.clone();
    with_store(&state, move |s| {
        crate::renders::check_idle(&jobs, &id)?;
        s.revision_drafts(&id, n, &request.sha256)
    })
    .await
    .map(Json)
}

#[derive(Deserialize)]
struct ConfirmRevisionDrafts {
    by: String,
    sha256: String,
}

async fn confirm_revision_drafts(
    State(state): State<AppState>,
    Path((id, n)): Path<(String, u32)>,
    Json(request): Json<ConfirmRevisionDrafts>,
) -> ApiResult<Json<Revision>> {
    let jobs = state.renders.clone();
    with_store(&state, move |s| {
        crate::renders::check_idle(&jobs, &id)?;
        s.confirm_revision_drafts(&id, n, &request.sha256, &request.by)
    })
    .await
    .map(Json)
}

async fn confirm_drafts(
    State(state): State<AppState>,
    Path((id, page)): Path<(String, String)>,
    Json(request): Json<ByRequest>,
) -> ApiResult<Json<Vec<PageWrite>>> {
    Ok(Json(
        with_store(&state, move |s| {
            s.confirm_page_drafts(&id, &page, &request.by)
        })
        .await?,
    ))
}

async fn revert_drafts(
    State(state): State<AppState>,
    Path((id, page)): Path<(String, String)>,
    Json(request): Json<ByRequest>,
) -> ApiResult<Json<Vec<PageWrite>>> {
    Ok(Json(
        with_store(&state, move |s| {
            s.revert_page_drafts(&id, &page, &request.by)
        })
        .await?,
    ))
}
