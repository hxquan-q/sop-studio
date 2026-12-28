//! 对话、轮次、事件流、任务账本和 Agent 的草稿写入。
//!
//! 对话历史只由 events 表重放得到；Agent 对工序页的每次写入都先记成草稿，
//! 工程师确认或撤回后才定下来，有未确认的草稿时不能署名。

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Params, params};
use serde::de::DeserializeOwned;
use sop_model::{
    Actor, AnswerChoice, BomReviewVerdict, ChatEvent, ChatMode, Conversation, EventBody,
    FieldOverride, FieldRef, Finding, FlowStep, HeaderField, JobState, LedgerTask, MaterialAttr,
    MaterialLine, MaterialRole, ModelRef, Operation, OperationKind, Page, PageWrite, Quantity,
    RENDER_RESTART_UNCONFIRMED, Severity, Source, SourceKind, SubAgentInfo, SubAgentState,
    TaskState, TextSection, Turn, TurnOutcome, UserMessage, WriteState,
};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::author::{RecipeMaterial, build_materials, check_kind_change};
use crate::edit::{apply_value, editable_fields, field_value};
use crate::error::{Result, StoreError};
use crate::review::{mark_operation_confirmed, mark_operation_edited, required};
use crate::store::{
    Store, from_json, now, page_conflict, save_page, save_project, sql_int, to_json, uint,
};

/// 一个对话当前的运行与账本概况。
#[derive(Debug, Clone, PartialEq)]
pub struct ConversationActivity {
    pub running: bool,
    pub pending_questions: u32,
    pub last_outcome: Option<sop_model::TurnOutcome>,
    pub running_sub_agents: u32,
    pub tasks_total: u32,
    pub tasks_done: u32,
    pub tasks_active: u32,
    pub tasks_blocked: u32,
    pub tasks_awaiting_answer: u32,
    pub active_tasks: Vec<sop_model::LedgerTask>,
}

/// 账本里新增的一项。
#[derive(Debug, Clone)]
pub struct NewTask {
    pub title: String,
    pub done_when: String,
    pub step: FlowStep,
    pub depends_on: Vec<String>,
    pub operation_ids: Vec<String>,
}

/// 账本项的状态变化。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskChange {
    Start,
    /// 做完，直接记完成。
    Complete,
    /// 停下来等工程师回答。
    Await {
        question_id: String,
    },
    /// 拿到回答，接着做。
    Resume,
    Cancel,
}

/// Agent 对工序类别与分料的草稿设定。
#[derive(Debug, Clone)]
pub struct OperationDraft {
    pub kind: Option<OperationKind>,
    pub no_new_material: Option<bool>,
    pub materials: Option<Vec<RecipeMaterial>>,
    pub rationale: String,
    pub sources: Vec<Source>,
}

/// Agent 要写的一格。
#[derive(Debug, Clone)]
pub struct DraftCell {
    pub target: FieldRef,
    pub after: String,
    pub rationale: String,
    pub sources: Vec<Source>,
    /// 这格照工程师在本对话里对哪个问题的答复写；只用于 HSF 要求和静电防护要求，
    /// 写入时同时记为工程师裁定。
    pub answer: Option<String>,
}

/// 对话全文搜索的一条命中。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationMatch {
    pub conversation_id: String,
    pub title: String,
    pub project_id: Option<String>,
    pub archived: bool,
    pub updated_at: String,
    pub matched_in: String,
    pub snippet: String,
    pub event_seq: Option<u64>,
}

/// 某个模型用过的轮次。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreModelUsage {
    pub provider_id: String,
    pub model: String,
    pub turns: u32,
    pub completed_turns: u32,
    pub failed_turns: u32,
}

/// 全部对话的用量与活动统计。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreUsage {
    pub conversations: u32,
    pub archived_conversations: u32,
    pub turns: u32,
    pub completed_turns: u32,
    pub failed_turns: u32,
    pub stopped_turns: u32,
    pub tool_calls: u32,
    pub sub_agents: u32,
    pub page_writes: u32,
    pub by_model: Vec<StoreModelUsage>,
}

/// 对话设置的改动，没给的项不变。
#[derive(Debug, Clone, Default)]
pub struct ConversationUpdate {
    pub title: Option<String>,
    pub mode: Option<ChatMode>,
    pub model: Option<ModelRef>,
    /// 只能从未归属改成某个项目。
    pub project_id: Option<String>,
    pub archived: Option<bool>,
}

fn list<T: DeserializeOwned, P: Params>(db: &Connection, sql: &str, params: P) -> Result<Vec<T>> {
    let mut stmt = db.prepare(sql)?;
    let rows = stmt.query_map(params, |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(from_json(&row?)?);
    }
    Ok(out)
}

pub(crate) fn push_event(
    db: &Connection,
    cid: &str,
    turn_id: Option<&str>,
    actor: &Actor,
    body: EventBody,
) -> Result<ChatEvent> {
    let last: i64 = db.query_row(
        "SELECT COALESCE(MAX(seq), 0) FROM events WHERE conversation_id = ?1",
        [cid],
        |r| r.get(0),
    )?;
    let event = ChatEvent {
        conversation_id: cid.to_owned(),
        seq: uint(last)? + 1,
        turn_id: turn_id.map(str::to_owned),
        actor: actor.clone(),
        at: now()?,
        body,
    };
    db.execute(
        "INSERT INTO events (conversation_id, seq, turn_id, body) VALUES (?1, ?2, ?3, ?4)",
        params![cid, sql_int(event.seq)?, turn_id, to_json(&event)?],
    )?;
    Ok(event)
}

fn save_conversation(db: &Connection, conversation: &Conversation) -> Result<()> {
    db.execute(
        "UPDATE conversations SET project_id = ?2, body = ?3, updated_at = ?4 WHERE id = ?1",
        params![
            conversation.id,
            conversation.project_id,
            to_json(conversation)?,
            conversation.updated_at
        ],
    )?;
    Ok(())
}

fn last_turn(db: &Connection, cid: &str) -> Result<Option<Turn>> {
    let body: Option<String> = db
        .query_row(
            "SELECT body FROM turns WHERE conversation_id = ?1 ORDER BY seq DESC LIMIT 1",
            [cid],
            |r| r.get(0),
        )
        .optional()?;
    body.map(|b| from_json(&b)).transpose()
}

fn check_turn(db: &Connection, cid: &str, turn_id: Option<&str>) -> Result<()> {
    let Some(turn_id) = turn_id else {
        return Ok(());
    };
    let owner: Option<String> = db
        .query_row(
            "SELECT conversation_id FROM turns WHERE id = ?1",
            [turn_id],
            |r| r.get(0),
        )
        .optional()?;
    match owner {
        Some(o) if o == cid => Ok(()),
        Some(_) => Err(StoreError::Invalid(format!(
            "轮次 {turn_id} 不属于对话 {cid}"
        ))),
        None => Err(StoreError::NotFound(format!("轮次 {turn_id}"))),
    }
}

fn update_write(db: &Connection, write: &PageWrite) -> Result<()> {
    db.execute(
        "UPDATE page_writes SET state = ?3, body = ?4 WHERE project_id = ?1 AND id = ?2",
        params![
            write.project_id,
            write.id,
            state_key(&write.state),
            to_json(write)?
        ],
    )?;
    Ok(())
}

fn state_key(state: &WriteState) -> &'static str {
    match state {
        WriteState::Draft => "draft",
        WriteState::Confirmed { .. } => "confirmed",
        WriteState::Reverted { .. } => "reverted",
    }
}

/// 分料草稿新增的物料行只记本工序用量一格，改前为空；撤回时整行删掉。
/// 实例指认等其他物料格首次写入时改前也为空，但行本来就在。
fn adds_material_line(target: &FieldRef, before: &str) -> bool {
    matches!(
        target,
        FieldRef::Material {
            attr: MaterialAttr::QtyPage,
            ..
        }
    ) && before.is_empty()
}

/// 数量和工艺参数必须附出处才能写。
fn needs_source(target: &FieldRef) -> bool {
    matches!(
        target,
        FieldRef::Parameter { .. }
            | FieldRef::Material {
                attr: MaterialAttr::QtyPage | MaterialAttr::QtyProduct | MaterialAttr::Occurrences,
                ..
            }
    )
}

fn count_u32(n: usize) -> Result<u32> {
    u32::try_from(n).map_err(|_| StoreError::Invalid(format!("数量 {n} 超出范围")))
}

fn count_i64(n: i64) -> Result<u32> {
    u32::try_from(n).map_err(|_| StoreError::Invalid(format!("数量 {n} 超出范围")))
}

/// 搜索摘要的最大字符数。
const SNIPPET_CHARS: usize = 120;

fn chars_match(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

/// 不区分大小写、按字符查找 `needle` 在 `haystack` 里第一次出现的位置。
fn find_match(haystack: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window.iter().zip(needle).all(|(a, b)| chars_match(*a, *b)))
}

/// 把换行和连续空白折成单个空格。
fn collapse_whitespace(text: &str) -> Vec<char> {
    let mut out = Vec::new();
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            space = !out.is_empty();
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    out
}

fn clip_title(title: &str) -> String {
    let chars = collapse_whitespace(title);
    if chars.len() <= SNIPPET_CHARS {
        return chars.into_iter().collect();
    }
    let mut out: String = chars.into_iter().take(SNIPPET_CHARS - 1).collect();
    out.push('…');
    out
}

/// 命中处前后各留一段的摘要，按字符截断，不切坏 UTF-8 字符。
fn snippet_around(text: &str, needle: &[char]) -> Option<String> {
    let chars = collapse_whitespace(text);
    let pos = find_match(&chars, needle)?;
    let len = chars.len();
    let start = pos.saturating_sub(30);
    let prefix = start > 0;
    let mut end = (pos + needle.len() + 70).min(len);
    let mut suffix = end < len;
    let limit = SNIPPET_CHARS - usize::from(prefix) - usize::from(suffix);
    if end - start > limit {
        end = start + limit;
        suffix = end < len;
    }
    let mut out = String::new();
    if prefix {
        out.push('…');
    }
    out.extend(&chars[start..end]);
    if suffix {
        out.push('…');
    }
    Some(out)
}

/// 写过的格数，同一页同一格多次写入只算一格。
fn distinct_cells<'a>(writes: impl IntoIterator<Item = &'a PageWrite>) -> Result<u32> {
    let mut seen: Vec<(&str, &FieldRef)> = Vec::new();
    for w in writes {
        if !seen
            .iter()
            .any(|(page, target)| *page == w.page_id && **target == w.target)
        {
            seen.push((&w.page_id, &w.target));
        }
    }
    count_u32(seen.len())
}

fn refuse(task: &LedgerTask, change: &TaskChange) -> StoreError {
    let state = match &task.state {
        TaskState::Todo => "待做",
        TaskState::InProgress => "进行中",
        TaskState::Verifying => "核验中",
        TaskState::Done => "完成",
        TaskState::Blocked { .. } => "卡住",
        TaskState::Cancelled => "取消",
        TaskState::AwaitingAnswer { .. } => "等你回答",
    };
    let action = match change {
        TaskChange::Start => "开始",
        TaskChange::Complete => "标记完成",
        TaskChange::Await { .. } => "转为等回答",
        TaskChange::Resume => "继续",
        TaskChange::Cancel => "取消",
    };
    StoreError::Conflict(format!("任务 {} 当前为「{state}」，不能{action}", task.id))
}

pub(crate) fn no_answer(question_id: &str) -> StoreError {
    StoreError::Invalid(format!(
        "本对话里没有工程师对 {question_id} 的答复（跳过的不算）"
    ))
}

pub(crate) fn project_drafts(db: &Connection, id: &str) -> Result<Vec<PageWrite>> {
    list(
        db,
        "SELECT body FROM page_writes WHERE project_id = ?1 AND state = 'draft' ORDER BY rowid",
        [id],
    )
}

/// 每张有未确认草稿的页给一条阻断项，署名门禁用它挡住。
pub(crate) fn draft_findings(db: &Connection, id: &str) -> Result<Vec<Finding>> {
    let writes = project_drafts(db, id)?;
    let mut out: Vec<Finding> = Vec::new();
    for w in writes {
        if out
            .iter()
            .any(|f| f.page_id.as_deref() == Some(w.page_id.as_str()))
        {
            continue;
        }
        out.push(Finding {
            id: format!("agent-draft:{}", w.page_id),
            severity: Severity::Blocking,
            page_id: Some(w.page_id),
            target: w.target,
            message: "有 Agent 草稿未确认，确认后才能署名".into(),
            expected: None,
            actual: None,
            sources: Vec::new(),
        });
    }
    Ok(out)
}

/// 未确认的草稿改过物料表或作业步骤的页上，物料表里有、作业步骤里认不出的物料，
/// 每件一条阻断项。认得出指步骤写了它的料号，或写了它的物料描述里本页其他物料没有的一个词。
/// 预制件不查；工程师确认草稿后也不再查。
pub(crate) fn unnamed_materials(db: &Connection, id: &str, pages: &[Page]) -> Result<Vec<Finding>> {
    let writes = project_drafts(db, id)?;
    let mut out = Vec::new();
    for page in pages {
        let drafted = writes.iter().any(|w| {
            w.page_id == page.id
                && matches!(
                    w.target,
                    FieldRef::Material { .. }
                        | FieldRef::Text {
                            section: TextSection::Steps,
                            ..
                        }
                )
        });
        if !drafted || page.steps.iter().all(|s| s.trim().is_empty()) {
            continue;
        }
        let steps = plain(&page.steps.join("\n"));
        let own: Vec<_> = page
            .materials
            .iter()
            .filter(|m| !matches!(m.role, MaterialRole::Restated { .. }))
            .collect();
        let segments: Vec<Vec<String>> = own.iter().map(|m| name_segments(&m.name)).collect();
        for (i, m) in own.iter().enumerate() {
            let shared = |s: &String| {
                segments
                    .iter()
                    .enumerate()
                    .any(|(j, other)| j != i && other.contains(s))
            };
            let named = steps.contains(&plain(&m.part_no))
                || segments[i]
                    .iter()
                    .any(|s| !shared(s) && steps.contains(s.as_str()));
            if named {
                continue;
            }
            // 列出认得出的写法，免得照着描述的一部分改写后仍对不上。
            let accepted: Vec<String> = std::iter::once(m.part_no.clone())
                .chain(
                    m.name
                        .split(|c: char| c == '\\' || c.is_whitespace())
                        .filter(|w| {
                            let p = plain(w);
                            segments[i].contains(&p) && !shared(&p)
                        })
                        .map(str::to_owned),
                )
                .map(|w| format!("「{w}」"))
                .collect();
            out.push(Finding {
                id: format!("agent-steps:{}:{}", page.id, m.part_no),
                severity: Severity::Blocking,
                page_id: Some(page.id.clone()),
                target: FieldRef::Text {
                    section: TextSection::Steps,
                    index: None,
                },
                message: format!(
                    "物料表第{}行「{}」（{}）在作业步骤里没有写到，按当前物料表重写步骤；步骤里写出其中一项即可认出：{}",
                    m.seq,
                    m.name,
                    m.part_no,
                    accepted.join("、")
                ),
                expected: None,
                actual: None,
                sources: Vec::new(),
            });
        }
    }
    Ok(out)
}

/// 比对用：去掉空白和括号，统一大小写和乘号。
fn plain(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !c.is_whitespace() && !matches!(c, '(' | ')' | '（' | '）'))
        .map(|c| match c {
            '×' | '*' | '＊' => 'x',
            c => c,
        })
        .collect()
}

/// 物料描述按反斜杠和空白切成词，去掉环保标记「Ro」和纯数字，只留两个字以上的词。
fn name_segments(name: &str) -> Vec<String> {
    name.split(|c: char| c == '\\' || c.is_whitespace())
        .filter(|w| !w.eq_ignore_ascii_case("ro") && !w.eq_ignore_ascii_case("rohs"))
        .map(plain)
        .filter(|w| w.chars().count() >= 2 && w.chars().any(char::is_alphabetic))
        .collect()
}

impl Store {
    /// 把几步对话写入合成一步：`f` 出错时它做过的写入全部撤回。对话的写入方法用保存点，
    /// 可以在这里面调用；自开事务的其他写入方法不行。
    pub fn atomic<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.db.execute_batch("SAVEPOINT atomic")?;
        match f(self) {
            Ok(value) => {
                self.db.execute_batch("RELEASE atomic")?;
                Ok(value)
            }
            Err(e) => {
                self.db
                    .execute_batch("ROLLBACK TO atomic; RELEASE atomic")?;
                Err(e)
            }
        }
    }

    /// 新建对话。给了项目时对话直接归到那个项目。
    pub fn create_conversation(
        &self,
        title: &str,
        project_id: Option<&str>,
        mode: ChatMode,
        model: ModelRef,
    ) -> Result<Conversation> {
        let title = required(title, "对话标题")?;
        if let Some(p) = project_id {
            self.project(p)?;
        }
        let count: i64 = self
            .db
            .query_row("SELECT COUNT(*) FROM conversations", [], |r| r.get(0))?;
        let at = now()?;
        let conversation = Conversation {
            id: format!("c{}", count + 1),
            title,
            project_id: project_id.map(str::to_owned),
            mode,
            model,
            created_at: at.clone(),
            updated_at: at,
            archived: false,
        };
        self.db.execute(
            "INSERT INTO conversations (id, project_id, body, updated_at) VALUES (?1, ?2, ?3, ?4)",
            params![
                conversation.id,
                conversation.project_id,
                to_json(&conversation)?,
                conversation.updated_at
            ],
        )?;
        Ok(conversation)
    }

    /// 全部对话，最近有动静的在前。
    pub fn conversations(&self) -> Result<Vec<Conversation>> {
        list(
            &self.db,
            "SELECT body FROM conversations ORDER BY updated_at DESC, rowid DESC",
            [],
        )
    }

    /// 全部对话和各自的运行与账本概况，最近有动静的在前。
    pub fn all_conversation_activities(&self) -> Result<Vec<(Conversation, ConversationActivity)>> {
        let mut out = Vec::new();
        for conversation in self.conversations()? {
            let last_turn = last_turn(&self.db, &conversation.id)?;
            let running = last_turn.as_ref().is_some_and(|t| t.outcome.is_none());
            let last_outcome = last_turn.as_ref().and_then(|t| t.outcome.clone());
            let mut pending_questions = 0usize;
            let mut running_sub_agents = 0usize;
            if running && let Some(turn) = &last_turn {
                let events = self.events(&conversation.id, 0)?;
                let mut latest: HashMap<String, bool> = HashMap::new();
                for event in &events {
                    if event.turn_id.as_deref() != Some(turn.id.as_str()) {
                        continue;
                    }
                    match &event.body {
                        EventBody::Ask { question_id, .. } => {
                            let answered = events.iter().any(|later| {
                                later.seq > event.seq
                                    && matches!(
                                        &later.body,
                                        EventBody::Answer { question_id: q, .. } if q == question_id
                                    )
                            });
                            if !answered {
                                pending_questions += 1;
                            }
                        }
                        EventBody::SubAgent { agent } => {
                            latest.insert(agent.id.clone(), agent.state == SubAgentState::Running);
                        }
                        _ => {}
                    }
                }
                running_sub_agents = latest.values().filter(|running| **running).count();
            }
            let tasks = self.tasks(&conversation.id)?;
            let activity = ConversationActivity {
                running,
                pending_questions: count_u32(pending_questions)?,
                last_outcome,
                running_sub_agents: count_u32(running_sub_agents)?,
                tasks_total: count_u32(
                    tasks
                        .iter()
                        .filter(|t| !matches!(&t.state, TaskState::Cancelled))
                        .count(),
                )?,
                tasks_done: count_u32(
                    tasks
                        .iter()
                        .filter(|t| matches!(&t.state, TaskState::Done))
                        .count(),
                )?,
                tasks_active: count_u32(
                    tasks
                        .iter()
                        .filter(|t| {
                            matches!(
                                &t.state,
                                TaskState::Todo | TaskState::InProgress | TaskState::Verifying
                            )
                        })
                        .count(),
                )?,
                tasks_blocked: count_u32(
                    tasks
                        .iter()
                        .filter(|t| matches!(&t.state, TaskState::Blocked { .. }))
                        .count(),
                )?,
                tasks_awaiting_answer: count_u32(
                    tasks
                        .iter()
                        .filter(|t| matches!(&t.state, TaskState::AwaitingAnswer { .. }))
                        .count(),
                )?,
                active_tasks: tasks
                    .into_iter()
                    .filter(|t| !matches!(&t.state, TaskState::Done | TaskState::Cancelled))
                    .collect(),
            };
            out.push((conversation, activity));
        }
        Ok(out)
    }

    pub fn conversation(&self, id: &str) -> Result<Conversation> {
        let body: Option<String> = self
            .db
            .query_row("SELECT body FROM conversations WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        match body {
            Some(b) => from_json(&b),
            None => Err(StoreError::NotFound(format!("对话 {id}"))),
        }
    }

    /// 改标题、模式、模型，或把未归属的对话归到项目。已归属的不能改到别的项目。
    /// 运行中的对话不能归档，先停止再归档。
    pub fn update_conversation(
        &self,
        id: &str,
        update: ConversationUpdate,
    ) -> Result<Conversation> {
        let mut conversation = self.conversation(id)?;
        if let Some(archived) = update.archived {
            if archived && last_turn(&self.db, id)?.is_some_and(|t| t.outcome.is_none()) {
                return Err(StoreError::Conflict("对话正在运行，请先停止再归档".into()));
            }
            conversation.archived = archived;
        }
        if let Some(title) = update.title {
            conversation.title = required(&title, "对话标题")?;
        }
        if let Some(mode) = update.mode {
            conversation.mode = mode;
        }
        if let Some(model) = update.model {
            conversation.model = model;
        }
        if let Some(project_id) = update.project_id {
            match &conversation.project_id {
                Some(bound) if *bound == project_id => {}
                Some(bound) => {
                    return Err(StoreError::Conflict(format!(
                        "对话已归到项目 {bound}，不能改到 {project_id}"
                    )));
                }
                None => {
                    self.project(&project_id)?;
                    conversation.project_id = Some(project_id);
                }
            }
        }
        conversation.updated_at = now()?;
        save_conversation(&self.db, &conversation)?;
        Ok(conversation)
    }

    /// 按标题和对话消息内容搜索对话，最近有动静的在前。标题命中优先，每条对话至多一条命中。
    pub fn search_conversations(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<ConversationMatch>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let limit = limit.clamp(1, 50);
        let needle: Vec<char> = query.chars().collect();
        let mut hits = Vec::new();
        for conversation in self.conversations()? {
            if hits.len() >= limit {
                break;
            }
            let title_chars: Vec<char> = conversation.title.chars().collect();
            if find_match(&title_chars, &needle).is_some() {
                hits.push(ConversationMatch {
                    conversation_id: conversation.id.clone(),
                    title: conversation.title.clone(),
                    project_id: conversation.project_id.clone(),
                    archived: conversation.archived,
                    updated_at: conversation.updated_at.clone(),
                    matched_in: "title".into(),
                    snippet: clip_title(&conversation.title),
                    event_seq: None,
                });
                continue;
            }
            let events: Vec<ChatEvent> = list(
                &self.db,
                "SELECT body FROM events WHERE conversation_id = ?1 ORDER BY seq DESC",
                [&conversation.id],
            )?;
            for event in events {
                let (matched_in, text) = match &event.body {
                    EventBody::TurnStarted { message, .. } => ("user", message.text.as_str()),
                    EventBody::Steer { message } => ("user", message.text.as_str()),
                    EventBody::Reply { text } => ("assistant", text.as_str()),
                    _ => continue,
                };
                if let Some(snippet) = snippet_around(text, &needle) {
                    hits.push(ConversationMatch {
                        conversation_id: conversation.id.clone(),
                        title: conversation.title.clone(),
                        project_id: conversation.project_id.clone(),
                        archived: conversation.archived,
                        updated_at: conversation.updated_at.clone(),
                        matched_in: matched_in.into(),
                        snippet,
                        event_seq: Some(event.seq),
                    });
                    break;
                }
            }
        }
        Ok(hits)
    }

    /// 全部对话的用量与活动统计。子 Agent 按对话和编号去重，同一子 Agent 的状态更新只算一个。
    pub fn usage_summary(&self) -> Result<StoreUsage> {
        let conversations = self.conversations()?;
        let archived_conversations = conversations.iter().filter(|c| c.archived).count();
        let turns: Vec<Turn> = list(&self.db, "SELECT body FROM turns", [])?;
        let mut completed = 0usize;
        let mut failed = 0usize;
        let mut stopped = 0usize;
        let mut by_model: HashMap<(String, String), StoreModelUsage> = HashMap::new();
        for turn in &turns {
            let key = (turn.model.provider_id.clone(), turn.model.model.clone());
            let entry = by_model.entry(key).or_insert_with(|| StoreModelUsage {
                provider_id: turn.model.provider_id.clone(),
                model: turn.model.model.clone(),
                turns: 0,
                completed_turns: 0,
                failed_turns: 0,
            });
            entry.turns = entry.turns.saturating_add(1);
            match &turn.outcome {
                Some(TurnOutcome::Completed) => {
                    completed += 1;
                    entry.completed_turns = entry.completed_turns.saturating_add(1);
                }
                Some(TurnOutcome::Failed { .. }) => {
                    failed += 1;
                    entry.failed_turns = entry.failed_turns.saturating_add(1);
                }
                Some(TurnOutcome::Stopped) => stopped += 1,
                None => {}
            }
        }
        let tool_calls: i64 = self.db.query_row(
            "SELECT COUNT(*) FROM events WHERE json_extract(body, '$.body.kind') = 'toolCall'",
            [],
            |r| r.get(0),
        )?;
        let sub_agents: i64 = self.db.query_row(
            "SELECT COUNT(*) FROM (
                SELECT DISTINCT conversation_id, json_extract(body, '$.body.agent.id') AS agent_id
                FROM events
                WHERE json_extract(body, '$.body.kind') = 'subAgent'
                  AND json_extract(body, '$.body.agent.id') IS NOT NULL
            )",
            [],
            |r| r.get(0),
        )?;
        let page_writes: i64 = self
            .db
            .query_row("SELECT COUNT(*) FROM page_writes", [], |r| r.get(0))?;
        let mut by_model: Vec<StoreModelUsage> = by_model.into_values().collect();
        by_model.sort_by(|a, b| {
            b.turns
                .cmp(&a.turns)
                .then_with(|| a.provider_id.cmp(&b.provider_id))
                .then_with(|| a.model.cmp(&b.model))
        });
        Ok(StoreUsage {
            conversations: count_u32(conversations.len())?,
            archived_conversations: count_u32(archived_conversations)?,
            turns: count_u32(turns.len())?,
            completed_turns: count_u32(completed)?,
            failed_turns: count_u32(failed)?,
            stopped_turns: count_u32(stopped)?,
            tool_calls: count_i64(tool_calls)?,
            sub_agents: count_i64(sub_agents)?,
            page_writes: count_i64(page_writes)?,
            by_model,
        })
    }

    /// 删除对话及其事件、轮次与任务账本（保留已落库的页面写入追溯记录）。
    pub fn delete_conversation(&mut self, id: &str) -> Result<()> {
        self.conversation(id)?;
        let tx = self.db.transaction()?;
        if last_turn(&tx, id)?.is_some_and(|t| t.outcome.is_none()) {
            return Err(StoreError::Conflict("对话正在运行，请先停止再删除".into()));
        }
        // 确认和撤回草稿要找它所在的轮次；轮次删了，草稿就一直挡着署名。
        let pending: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM turns t JOIN page_writes w ON w.turn_id = t.id
             WHERE t.conversation_id = ?1 AND w.state = 'draft')",
            [id],
            |row| row.get(0),
        )?;
        if pending {
            return Err(StoreError::Conflict(
                "该对话还有待确认的草稿，请先确认或撤回草稿，再删除对话".into(),
            ));
        }
        tx.execute("DELETE FROM events WHERE conversation_id = ?1", [id])?;
        tx.execute("DELETE FROM turns WHERE conversation_id = ?1", [id])?;
        tx.execute("DELETE FROM ledger_tasks WHERE conversation_id = ?1", [id])?;
        tx.execute("DELETE FROM conversations WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// 开始新的一轮。上一轮没结束时拒绝，运行中只能插话或停止。
    pub fn start_turn(
        &mut self,
        cid: &str,
        message: UserMessage,
        mode: ChatMode,
        model: ModelRef,
    ) -> Result<Turn> {
        if message.text.trim().is_empty() && message.attachments.is_empty() {
            return Err(StoreError::Invalid("请写下要交给 Agent 的事".into()));
        }
        let mut conversation = self.conversation(cid)?;
        let last = last_turn(&self.db, cid)?;
        if let Some(t) = &last
            && t.outcome.is_none()
        {
            return Err(StoreError::Conflict(format!(
                "第 {} 轮还没结束，可以插话或先停止",
                t.seq
            )));
        }
        let seq = last.map_or(1, |t| t.seq + 1);
        let at = now()?;
        let turn = Turn {
            id: format!("{cid}-t{seq}"),
            conversation_id: cid.to_owned(),
            seq,
            mode,
            model: model.clone(),
            started_at: at.clone(),
            finished_at: None,
            outcome: None,
            expect_workbook: None,
            workbook_task_ids: None,
        };
        conversation.mode = mode;
        conversation.model = model.clone();
        conversation.updated_at = at;
        let tx = self.db.savepoint()?;
        tx.execute(
            "INSERT INTO turns (conversation_id, seq, id, body) VALUES (?1, ?2, ?3, ?4)",
            params![cid, seq, turn.id, to_json(&turn)?],
        )?;
        save_conversation(&tx, &conversation)?;
        push_event(
            &tx,
            cid,
            Some(&turn.id),
            &Actor::Engineer { name: None },
            EventBody::TurnStarted {
                message,
                mode,
                model,
            },
        )?;
        tx.commit()?;
        Ok(turn)
    }

    /// 结束一轮，汇总本轮写过的页和格数。已写的草稿保留。
    /// 在等待 ACP 停止确认之前，先禁止这一轮开始或发布新工作。
    pub fn request_turn_stop(&self, turn_id: &str) -> Result<()> {
        if self.turn(turn_id)?.outcome.is_none() {
            self.db.execute(
                "INSERT OR IGNORE INTO stopped_work (turn_id) VALUES (?1)",
                [turn_id],
            )?;
        }
        Ok(())
    }

    pub fn turn_stop_requested(&self, turn_id: &str) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM stopped_work WHERE turn_id = ?1)",
            [turn_id],
            |row| row.get(0),
        )?)
    }

    pub fn finish_turn(&mut self, turn_id: &str, outcome: TurnOutcome) -> Result<Turn> {
        let mut turn = self.turn(turn_id)?;
        if turn.outcome.is_some() {
            return Err(StoreError::Conflict(format!("第 {} 轮已经结束", turn.seq)));
        }
        let writes: Vec<PageWrite> = list(
            &self.db,
            "SELECT body FROM page_writes WHERE turn_id = ?1 ORDER BY rowid",
            [turn_id],
        )?;
        let mut pages: Vec<String> = Vec::new();
        for w in &writes {
            if !pages.contains(&w.page_id) {
                pages.push(w.page_id.clone());
            }
        }
        let cells = distinct_cells(&writes)?;
        turn.finished_at = Some(now()?);
        turn.outcome = Some(outcome.clone());
        let tx = self.db.savepoint()?;
        tx.execute(
            "UPDATE turns SET body = ?2 WHERE id = ?1",
            params![turn.id, to_json(&turn)?],
        )?;
        push_event(
            &tx,
            &turn.conversation_id,
            Some(&turn.id),
            &Actor::Studio,
            EventBody::TurnFinished {
                outcome,
                pages,
                cells,
            },
        )?;
        tx.commit()?;
        Ok(turn)
    }

    /// 启动时只补齐失联的对话状态，不重跑内存作业，也不猜测图片是否已发布。
    pub fn reconcile_render_events_after_restart(&mut self) -> Result<()> {
        let tx = self.db.savepoint()?;
        let abandoned: Vec<ChatEvent> = list(
            &tx,
            "SELECT e.body FROM (
                SELECT conversation_id, MAX(seq) AS seq FROM events
                WHERE turn_id IS NOT NULL AND json_extract(body, '$.body.kind') = 'job'
                  AND json_extract(body, '$.body.jobId') GLOB 'render-*'
                GROUP BY conversation_id, turn_id, json_extract(body, '$.body.jobId')
            ) latest JOIN events e USING (conversation_id, seq)
            WHERE json_extract(e.body, '$.body.state.kind') = 'running'
            ORDER BY e.conversation_id, e.seq",
            [],
        )?;
        for mut event in abandoned {
            if let EventBody::Job { state, .. } = &mut event.body {
                *state = JobState::Failed {
                    message: RENDER_RESTART_UNCONFIRMED.into(),
                };
                push_event(
                    &tx,
                    &event.conversation_id,
                    event.turn_id.as_deref(),
                    &Actor::Studio,
                    event.body,
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// 应用启动时把上次没跑完的对话轮次记为中断，其中还在运行的子 Agent 一并记为失败，
    /// 返回处理的轮数。
    pub fn fail_running_chat_turns(&mut self) -> Result<usize> {
        const MESSAGE: &str = "应用重启，本轮中断";
        let running: Vec<Turn> = list(&self.db, "SELECT body FROM turns ORDER BY rowid", [])?
            .into_iter()
            .filter(|t: &Turn| t.outcome.is_none())
            .collect();
        for turn in &running {
            let mut subs: Vec<SubAgentInfo> = Vec::new();
            for event in self.events(&turn.conversation_id, 0)? {
                if let EventBody::SubAgent { agent } = event.body
                    && agent.turn_id == turn.id
                {
                    subs.retain(|s| s.id != agent.id);
                    subs.push(agent);
                }
            }
            for mut sub in subs {
                if sub.state == SubAgentState::Running {
                    sub.state = SubAgentState::Failed {
                        message: MESSAGE.into(),
                    };
                    let actor = Actor::SubAgent {
                        agent_id: sub.id.clone(),
                    };
                    self.append_event(
                        &turn.conversation_id,
                        Some(&turn.id),
                        &actor,
                        EventBody::SubAgent { agent: sub },
                    )?;
                }
            }
            self.finish_turn(
                &turn.id,
                TurnOutcome::Failed {
                    message: MESSAGE.into(),
                },
            )?;
        }
        Ok(running.len())
    }

    /// 一轮里某个执行者写过的页面和格数，如子 Agent 交差时汇报。
    pub fn writes_by(&self, turn_id: &str, actor: &Actor) -> Result<(Vec<String>, u32)> {
        let writes: Vec<PageWrite> = list(
            &self.db,
            "SELECT body FROM page_writes WHERE turn_id = ?1 ORDER BY rowid",
            [turn_id],
        )?;
        let mine: Vec<&PageWrite> = writes.iter().filter(|w| w.actor == *actor).collect();
        let mut pages: Vec<String> = Vec::new();
        for w in &mine {
            if !pages.contains(&w.page_id) {
                pages.push(w.page_id.clone());
            }
        }
        Ok((pages, distinct_cells(mine)?))
    }

    /// 一轮写过的全部格，含已确认和已撤回的，按写入先后。
    pub fn turn_writes(&self, turn_id: &str) -> Result<Vec<PageWrite>> {
        self.turn(turn_id)?;
        list(
            &self.db,
            "SELECT body FROM page_writes WHERE turn_id = ?1 ORDER BY rowid",
            [turn_id],
        )
    }

    pub fn turns(&self, cid: &str) -> Result<Vec<Turn>> {
        self.conversation(cid)?;
        list(
            &self.db,
            "SELECT body FROM turns WHERE conversation_id = ?1 ORDER BY seq",
            [cid],
        )
    }

    pub fn turn(&self, turn_id: &str) -> Result<Turn> {
        let body: Option<String> = self
            .db
            .query_row("SELECT body FROM turns WHERE id = ?1", [turn_id], |r| {
                r.get(0)
            })
            .optional()?;
        match body {
            Some(b) => from_json(&b),
            None => Err(StoreError::NotFound(format!("轮次 {turn_id}"))),
        }
    }

    /// 记下回复、工具调用、提问这类事件。开始和结束一轮、账本、草稿、撤回和冲突
    /// 由对应的操作自己记，不能从这里补。
    pub fn append_event(
        &self,
        cid: &str,
        turn_id: Option<&str>,
        actor: &Actor,
        body: EventBody,
    ) -> Result<ChatEvent> {
        if matches!(
            body,
            EventBody::TurnStarted { .. }
                | EventBody::TurnFinished { .. }
                | EventBody::Task { .. }
                | EventBody::Write { .. }
                | EventBody::Reverted { .. }
                | EventBody::Conflict { .. }
        ) {
            return Err(StoreError::Invalid("这类事件只能由对应的操作记录".into()));
        }
        self.conversation(cid)?;
        check_turn(&self.db, cid, turn_id)?;
        push_event(&self.db, cid, turn_id, actor, body)
    }

    /// 序号在 `after` 之后的事件，事件流断线后按它续接。
    pub fn events(&self, cid: &str, after: u64) -> Result<Vec<ChatEvent>> {
        self.conversation(cid)?;
        list(
            &self.db,
            "SELECT body FROM events WHERE conversation_id = ?1 AND seq > ?2 ORDER BY seq",
            params![cid, sql_int(after)?],
        )
    }

    pub fn update_workbook_goal(
        &mut self,
        mut turn: Turn,
        required: bool,
        inherited: Vec<String>,
    ) -> Result<Turn> {
        if turn.mode == ChatMode::Dispatch && (required || !inherited.is_empty()) {
            if required {
                turn.expect_workbook = Some(true);
            }
            if !inherited.is_empty() {
                let ids = turn.workbook_task_ids.get_or_insert_default();
                ids.extend(inherited);
                ids.sort();
                ids.dedup();
            }
            self.db.execute(
                "UPDATE turns SET body = ?2 WHERE id = ?1",
                params![turn.id, to_json(&turn)?],
            )?;
        }
        Ok(turn)
    }

    /// 自由派活时，本轮登记或推进的生成任务也构成交付要求。
    pub fn workbook_tasks(&self, turn: &Turn) -> Result<Vec<String>> {
        if turn.mode != ChatMode::Dispatch {
            return Ok(Vec::new());
        }
        let mut stmt = self.db.prepare(
            "SELECT id FROM ledger_tasks WHERE conversation_id = ?1
             AND json_extract(body, '$.step') = 'generate' AND json_extract(body, '$.state.kind') <> 'cancelled'
             AND (id IN (SELECT value FROM json_each(?3)) OR id IN (
                 SELECT json_extract(body, '$.body.task.id') FROM events WHERE conversation_id = ?1
                 AND turn_id = ?2 AND json_extract(body, '$.body.kind') = 'task'))",
        )?;
        let inherited = turn.workbook_task_ids.as_deref().unwrap_or_default();
        let rows = stmt.query_map(
            params![turn.conversation_id, turn.id, to_json(&inherited)?],
            |row| row.get(0),
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn expects_workbook(&self, turn_id: &str) -> Result<bool> {
        let turn = self.turn(turn_id)?;
        Ok(turn.expect_workbook == Some(true) || !self.workbook_tasks(&turn)?.is_empty())
    }

    /// 只认本轮尚待回答的问题或与当前项目一致的最后一份修订。
    pub fn workbook_or_question(&self, turn_id: &str) -> Result<bool> {
        let pending: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM events q WHERE q.turn_id = ?1
             AND json_extract(q.body, '$.body.kind') = 'ask' AND NOT EXISTS (
                SELECT 1 FROM events a WHERE a.conversation_id = q.conversation_id AND a.seq > q.seq
                AND json_extract(a.body, '$.body.kind') = 'answer'
                AND json_extract(a.body, '$.body.questionId') = json_extract(q.body, '$.body.questionId')))",
            [turn_id],
            |row| row.get(0),
        )?;
        if pending {
            return Ok(true);
        }
        let book: Option<String> = self.db.query_row(
            "SELECT json_extract(body, '$.body.workbook') FROM events WHERE turn_id = ?1
             AND json_extract(body, '$.body.kind') = 'toolResult'
             AND json_extract(body, '$.body.workbook.revision') IS NOT NULL ORDER BY seq DESC LIMIT 1",
            [turn_id], |row| row.get(0),
        ).optional()?;
        let Some(book) = book else { return Ok(false) };
        let book: sop_model::WorkbookArtifact = from_json(&book)?;
        Ok(self
            .current_revision(&book.project_id)?
            .is_some_and(|rev| rev.number == book.revision && rev.file.sha256 == book.sha256))
    }

    pub fn tasks(&self, cid: &str) -> Result<Vec<LedgerTask>> {
        self.conversation(cid)?;
        list(
            &self.db,
            "SELECT body FROM ledger_tasks WHERE conversation_id = ?1 ORDER BY ord",
            [cid],
        )
    }

    /// 往账本加一项。依赖须是本对话已有的任务，工序须在对话所属项目的路线里。
    pub fn add_task(
        &mut self,
        cid: &str,
        turn_id: Option<&str>,
        actor: &Actor,
        task: NewTask,
    ) -> Result<LedgerTask> {
        let conversation = self.conversation(cid)?;
        check_turn(&self.db, cid, turn_id)?;
        let title = required(&task.title, "任务名称")?;
        let done_when = required(&task.done_when, "完成标准")?;
        let existing = self.tasks(cid)?;
        if let Some(missing) = task
            .depends_on
            .iter()
            .find(|d| !existing.iter().any(|t| t.id == **d))
        {
            return Err(StoreError::Invalid(format!(
                "依赖的任务 {missing} 不在本对话的账本里"
            )));
        }
        if task.step == FlowStep::Draft && task.operation_ids.is_empty() {
            return Err(StoreError::Invalid("起草任务要指定工序".into()));
        }
        if !task.operation_ids.is_empty() {
            let Some(pid) = &conversation.project_id else {
                return Err(StoreError::Invalid("对话还没归到项目，不能指定工序".into()));
            };
            let project = self.project(pid)?;
            if let Some(missing) = task
                .operation_ids
                .iter()
                .find(|o| !project.route.iter().any(|op| op.id == **o))
            {
                return Err(StoreError::Invalid(format!(
                    "工序 {missing} 不在项目 {pid} 的路线里"
                )));
            }
        }
        let ord = count_u32(existing.len())?;
        let entry = LedgerTask {
            id: format!("t{}", ord + 1),
            conversation_id: cid.to_owned(),
            title,
            done_when,
            step: task.step,
            depends_on: task.depends_on,
            state: TaskState::Todo,
            operation_ids: task.operation_ids,
            job_id: None,
        };
        let tx = self.db.savepoint()?;
        tx.execute(
            "INSERT INTO ledger_tasks (conversation_id, id, ord, body) VALUES (?1, ?2, ?3, ?4)",
            params![cid, entry.id, ord, to_json(&entry)?],
        )?;
        push_event(
            &tx,
            cid,
            turn_id,
            actor,
            EventBody::Task {
                task: entry.clone(),
            },
        )?;
        tx.commit()?;
        Ok(entry)
    }

    /// 推进账本项的状态。Studio 不核验完成，也不按依赖挡开始。
    pub fn update_task(
        &mut self,
        cid: &str,
        task_id: &str,
        turn_id: Option<&str>,
        actor: &Actor,
        change: TaskChange,
    ) -> Result<LedgerTask> {
        let tasks = self.tasks(cid)?;
        check_turn(&self.db, cid, turn_id)?;
        let Some(mut task) = tasks.into_iter().find(|t| t.id == task_id) else {
            return Err(StoreError::NotFound(format!("任务 {task_id}")));
        };
        let next = match (&task.state, &change) {
            (TaskState::Todo, TaskChange::Start) => TaskState::InProgress,
            // 账本是 Agent 自己的待办：没开始、等回答中，或旧版本留下停在核验中的任务都能直接标完成。
            (TaskState::Done | TaskState::Cancelled, TaskChange::Complete) => {
                return Err(refuse(&task, &change));
            }
            (_, TaskChange::Complete) => TaskState::Done,
            (
                TaskState::InProgress | TaskState::AwaitingAnswer { .. },
                TaskChange::Await { question_id },
            ) => TaskState::AwaitingAnswer {
                question_id: required(question_id, "问题编号")?,
            },
            (TaskState::AwaitingAnswer { .. }, TaskChange::Resume) => TaskState::InProgress,
            (TaskState::Done | TaskState::Cancelled, TaskChange::Cancel) => {
                return Err(refuse(&task, &change));
            }
            (_, TaskChange::Cancel) => TaskState::Cancelled,
            _ => return Err(refuse(&task, &change)),
        };
        task.state = next;
        let tx = self.db.savepoint()?;
        tx.execute(
            "UPDATE ledger_tasks SET body = ?3 WHERE conversation_id = ?1 AND id = ?2",
            params![cid, task.id, to_json(&task)?],
        )?;
        push_event(
            &tx,
            cid,
            turn_id,
            actor,
            EventBody::Task { task: task.clone() },
        )?;
        tx.commit()?;
        Ok(task)
    }

    /// 工程师已答复（选了选项或另填）的问题所裁定的导入待核项，跨项目里的全部对话。
    pub fn settled_findings(&self, pid: &str) -> Result<HashSet<String>> {
        let events: Vec<ChatEvent> = list(
            &self.db,
            "SELECT e.body FROM events e JOIN conversations c ON c.id = e.conversation_id
             WHERE c.project_id = ?1 ORDER BY e.conversation_id, e.seq",
            [pid],
        )?;
        let mut asked: HashMap<(&str, &str), &[String]> = HashMap::new();
        let mut settled = HashSet::new();
        for e in &events {
            match &e.body {
                EventBody::Ask {
                    question_id,
                    findings,
                    ..
                } if !findings.is_empty() => {
                    asked.insert((&e.conversation_id, question_id), findings);
                }
                EventBody::Answer {
                    question_id,
                    answer,
                } if matches!(e.actor, Actor::Engineer { .. })
                    && *answer != AnswerChoice::Skipped =>
                {
                    if let Some(ids) =
                        asked.get(&(e.conversation_id.as_str(), question_id.as_str()))
                    {
                        settled.extend(ids.iter().cloned());
                    }
                }
                _ => {}
            }
        }
        // 工程师确认了对应实例，这一行关于图号、名称和归属的待核项随之了结；件数相等时才了结件数。
        let reviews = self.current_bom_reviews(pid)?;
        if !reviews.is_empty() {
            let record = self.ingest_record(pid)?;
            for review in reviews {
                let row = review.bom_row;
                let confirmed = review.occurrences(BomReviewVerdict::Confirmed).count();
                if confirmed == 0 {
                    continue;
                }
                settled.extend(
                    ["drawing-variant", "name-only", "ambiguous"]
                        .map(|code| format!("bom:{row}:{code}")),
                );
                if let Some(Quantity::Count { value }) = record
                    .bom_line(None, row)
                    .and_then(|line| line.qty_product.as_ref())
                    && usize::try_from(*value).ok() == Some(confirmed)
                {
                    settled.insert(format!("bom:{row}:count"));
                }
            }
        }
        Ok(settled)
    }

    /// Agent 在运行中的一轮里写一页的若干格，都存成草稿。页面已不是 `base_version`
    /// 时拒绝并在对话里记一条冲突；值没变的格不记。
    pub fn write_drafts(
        &mut self,
        id: &str,
        page_id: &str,
        turn_id: &str,
        actor: &Actor,
        base_version: u64,
        cells: Vec<DraftCell>,
    ) -> Result<Vec<PageWrite>> {
        let turn = self.turn(turn_id)?;
        if turn.outcome.is_some() {
            return Err(StoreError::Conflict(format!(
                "第 {} 轮已经结束，不能再写",
                turn.seq
            )));
        }
        let cid = turn.conversation_id;
        if self.conversation(&cid)?.project_id.as_deref() != Some(id) {
            return Err(StoreError::Invalid(format!("对话 {cid} 没有归到项目 {id}")));
        }
        if cells.is_empty() {
            return Err(StoreError::Invalid("没有要写的格".into()));
        }
        for cell in &cells {
            required(&cell.rationale, "写入理由")?;
            if needs_source(&cell.target)
                && (cell.sources.is_empty()
                    || cell.sources.iter().any(|s| s.reference.trim().is_empty()))
            {
                return Err(StoreError::Invalid("改数量或工艺参数要附出处".into()));
            }
        }
        let current = self.versioned_page(id, page_id)?;
        if current.version != base_version {
            let err = page_conflict(&self.db, id, page_id)?;
            if let StoreError::PageConflict(c) = &err {
                push_event(
                    &self.db,
                    &cid,
                    Some(turn_id),
                    &Actor::Studio,
                    EventBody::Conflict {
                        page_id: page_id.to_owned(),
                        by: c.by.clone(),
                    },
                )?;
            }
            return Err(err);
        }
        let mut page = current.page;
        let f = self.formats(&page)?;
        let at = now()?;
        let next = self.latest_revision(id)?.map_or(1, |r| r.number + 1);
        let mut writes = Vec::new();
        for cell in cells {
            // 按逐格写过的页判断，同一段可以连续追加几条。
            if !editable_fields(&page, &f)
                .iter()
                .any(|e| e.target == cell.target)
            {
                return Err(StoreError::Invalid(format!(
                    "{} 不在这一页可写的位置里：位置照抄 page 返回的 fields，文字段按条写；\
                     署名、修订记录和图片只由工程师处理",
                    to_json(&cell.target)?
                )));
            }
            let Some(before) = field_value(&page, &cell.target, &f) else {
                return Err(StoreError::Invalid("这个位置不能用文字修改".into()));
            };
            // 指认草稿按料号登记，改了料号就对不上是给哪行物料写的。
            if let FieldRef::Material {
                part_no,
                attr: MaterialAttr::PartNo,
            } = &cell.target
                && cell.after.trim() != before.trim()
                && page
                    .materials
                    .iter()
                    .any(|m| m.part_no == *part_no && !m.occurrences.is_empty())
            {
                return Err(StoreError::Invalid(format!(
                    "物料 {part_no} 已登记 STEP 实例，不能改料号；换物料用 draft_operation 重新分料"
                )));
            }
            if let FieldRef::Material {
                part_no,
                attr: MaterialAttr::PartNo,
            } = &cell.target
                && cell.after.trim() != before.trim()
                && let Some(material) = page.materials.iter().find(|m| m.part_no == *part_no)
            {
                self.check_part_no(id, material, cell.after.trim())?;
            }
            let ruling = match &cell.answer {
                Some(question) => Some(self.answer_basis(&cid, &cell.target, question)?),
                None => None,
            };
            apply_value(&mut page, &cell.target, &cell.after, &f)
                .map_err(|e| StoreError::Invalid(format!("无法写入：{e}")))?;
            let after = field_value(&page, &cell.target, &f).unwrap_or_default();
            // 照答复写的格值没变也记下：「无」与默认值相同，也要留下这条裁定。
            if after == before && ruling.is_none() {
                continue;
            }
            // 裁定依据也记进这条写入的出处，撤回时据此删掉这条裁定。
            let mut sources = cell.sources;
            if let Some(basis) = ruling {
                page.overrides.push(FieldOverride {
                    field: cell.target.clone(),
                    before: before.clone(),
                    after: after.clone(),
                    basis: basis.clone(),
                    revision: next,
                });
                sources.push(basis);
            }
            writes.push(PageWrite {
                id: String::new(),
                project_id: id.to_owned(),
                page_id: page_id.to_owned(),
                turn_id: turn_id.to_owned(),
                actor: actor.clone(),
                target: cell.target,
                before,
                after,
                rationale: cell.rationale.trim().to_owned(),
                sources,
                base_version,
                at: at.clone(),
                state: WriteState::Draft,
            });
        }
        if writes.is_empty() {
            return Ok(writes);
        }
        let count: i64 = self.db.query_row(
            "SELECT COUNT(*) FROM page_writes WHERE project_id = ?1",
            [id],
            |r| r.get(0),
        )?;
        let mut project = self.project(id)?;
        mark_operation_edited(&mut project, &page.operation_id);
        let tx = self.db.savepoint()?;
        save_page(&tx, id, &page, actor, Some(turn_id), Some(base_version))?;
        save_project(&tx, &project)?;
        for (n, w) in (uint(count)? + 1..).zip(writes.iter_mut()) {
            w.id = format!("W{n}");
            tx.execute(
                "INSERT INTO page_writes (project_id, id, page_id, turn_id, state, body)
                 VALUES (?1, ?2, ?3, ?4, 'draft', ?5)",
                params![id, w.id, w.page_id, w.turn_id, to_json(w)?],
            )?;
            push_event(
                &tx,
                &cid,
                Some(turn_id),
                actor,
                EventBody::Write { write: w.clone() },
            )?;
        }
        tx.commit()?;
        Ok(writes)
    }

    /// Agent 不能把物料改成别的 BOM 行的料号：来源仍是原来那一行，会拿原行的零件冒充另一行。
    fn check_part_no(&self, id: &str, material: &MaterialLine, part_no: &str) -> Result<()> {
        let record = match self.ingest_record(id) {
            Ok(record) => record,
            // 从成品 SOP 导入的项目没有导入记录。
            Err(StoreError::NotFound(_)) => return Ok(()),
            Err(e) => return Err(e),
        };
        match record.foreign_part_no(material, part_no) {
            Some(line) => Err(StoreError::Invalid(format!(
                "{part_no} 是 BOM {}的料号，物料 {} 不是从那一行分来的，不能改成它；换物料用 draft_operation 重新分料",
                line.source.reference, material.part_no
            ))),
            None => Ok(()),
        }
    }

    /// 一格所照的工程师答复，作为工程师裁定的依据。只有 HSF 要求和静电防护要求能这样裁定；
    /// 问题须在本对话里问的就是这一项，并由工程师答复过，选了选项或另填都算，跳过不算。
    fn answer_basis(&self, cid: &str, target: &FieldRef, question_id: &str) -> Result<Source> {
        let (topic, words): (&str, &[&str]) = match target {
            FieldRef::Header {
                field: HeaderField::Hsf,
            } => ("HSF 要求", &["HSF", "有害物质"]),
            FieldRef::Header {
                field: HeaderField::Esd,
            } => ("静电防护要求", &["ESD", "静电"]),
            _ => {
                return Err(StoreError::Invalid(
                    "只有 HSF 要求和静电防护要求可以按工程师答复裁定".into(),
                ));
            }
        };
        let (prompt, text) = self.question_answer(cid, question_id)?;
        if let Some(prompt) = prompt.map(|p| p.to_uppercase())
            && !words.iter().any(|w| prompt.contains(w))
        {
            return Err(StoreError::Invalid(format!(
                "{question_id} 问的不是{topic}，不能按它的答复裁定"
            )));
        }
        let text = text.ok_or_else(|| no_answer(question_id))?;
        Ok(Source {
            kind: SourceKind::Engineer,
            reference: format!("{question_id} 答复"),
            note: Some(text),
        })
    }

    /// 本对话里的问题原文，和工程师对它最后一次答复的文字（选中的选项或另填的话）。
    /// 没问过时两者都为空；没答复或跳过时答复为空。
    pub(crate) fn question_answer(
        &self,
        cid: &str,
        question_id: &str,
    ) -> Result<(Option<String>, Option<String>)> {
        let events: Vec<ChatEvent> = list(
            &self.db,
            "SELECT body FROM events WHERE conversation_id = ?1
             AND json_extract(body, '$.body.questionId') = ?2 ORDER BY seq",
            params![cid, question_id],
        )?;
        let Some((prompt, options)) = events.iter().find_map(|e| match &e.body {
            EventBody::Ask {
                prompt, options, ..
            } => Some((prompt, options)),
            _ => None,
        }) else {
            return Ok((None, None));
        };
        let answer = events.iter().rev().find_map(|e| match (&e.actor, &e.body) {
            (Actor::Engineer { .. }, EventBody::Answer { answer, .. }) => Some(answer),
            _ => None,
        });
        let text = match answer {
            Some(AnswerChoice::Choice { index }) => usize::try_from(*index)
                .ok()
                .and_then(|i| options.get(i))
                .map(|o| o.label.clone()),
            Some(AnswerChoice::Other { text }) => Some(text.clone()),
            Some(AnswerChoice::Skipped) | None => None,
        };
        Ok((Some(prompt.clone()), text))
    }

    /// Agent 在运行中的一轮里为工序起草类别与分料，写入为待工程师确认的草稿。
    pub fn draft_operation(
        &mut self,
        id: &str,
        page_id: &str,
        turn_id: &str,
        actor: &Actor,
        base_version: u64,
        draft: OperationDraft,
    ) -> Result<Vec<PageWrite>> {
        let turn = self.turn(turn_id)?;
        if turn.outcome.is_some() {
            return Err(StoreError::Conflict(format!(
                "第 {} 轮已经结束，不能再写",
                turn.seq
            )));
        }
        let cid = turn.conversation_id;
        if self.conversation(&cid)?.project_id.as_deref() != Some(id) {
            return Err(StoreError::Invalid(format!("对话 {cid} 没有归到项目 {id}")));
        }
        let rationale = required(&draft.rationale, "写入理由")?;
        if draft.kind.is_none() && draft.no_new_material.is_none() && draft.materials.is_none() {
            return Err(StoreError::Invalid("至少提供工序类别或分料方案".into()));
        }
        let current = self.versioned_page(id, page_id)?;
        if current.version != base_version {
            let err = page_conflict(&self.db, id, page_id)?;
            if let StoreError::PageConflict(c) = &err {
                push_event(
                    &self.db,
                    &cid,
                    Some(turn_id),
                    &Actor::Studio,
                    EventBody::Conflict {
                        page_id: page_id.to_owned(),
                        by: c.by.clone(),
                    },
                )?;
            }
            return Err(err);
        }

        let mut page = current.page;
        let mut project = self.project(id)?;
        let op_index = project
            .route
            .iter()
            .position(|op| op.id == page.operation_id)
            .ok_or_else(|| StoreError::NotFound(format!("工序 {}", page.operation_id)))?;
        let layout = self
            .library()?
            .layouts
            .into_iter()
            .find(|l| l.id == page.layout_id)
            .ok_or_else(|| StoreError::NotFound(format!("版式 {}", page.layout_id)))?;
        let f = layout.map.formats.clone();
        let other_pages = self.pages(id)?;
        let at = now()?;
        let mut writes = Vec::new();

        if let Some(kind) = draft.kind {
            let op_code = project.route[op_index].code.clone();
            check_kind_change(kind, &op_code, &other_pages)?;
            let before = operation_kind_label(project.route[op_index].kind).to_owned();
            let after = operation_kind_label(kind).to_owned();
            project.route[op_index].kind = kind;
            writes.push(PageWrite {
                id: String::new(),
                project_id: id.to_owned(),
                page_id: page_id.to_owned(),
                turn_id: turn_id.to_owned(),
                actor: actor.clone(),
                target: FieldRef::Operation {
                    operation_id: page.operation_id.clone(),
                },
                before,
                after,
                rationale: rationale.clone(),
                sources: draft.sources.clone(),
                base_version,
                at: at.clone(),
                state: WriteState::Draft,
            });
        }

        let old_materials = page.materials.clone();
        if let Some(true) = draft.no_new_material {
            if draft.materials.as_ref().is_some_and(|m| !m.is_empty()) {
                return Err(StoreError::Invalid(
                    "无新增投料工序不能再分配直接用料".into(),
                ));
            }
            project.route[op_index].no_new_material = true;
            page.materials.clear();
            if writes.is_empty() {
                writes.push(PageWrite {
                    id: String::new(),
                    project_id: id.to_owned(),
                    page_id: page_id.to_owned(),
                    turn_id: turn_id.to_owned(),
                    actor: actor.clone(),
                    target: FieldRef::Operation {
                        operation_id: page.operation_id.clone(),
                    },
                    before: String::new(),
                    after: NO_NEW_MATERIAL.to_owned(),
                    rationale: rationale.clone(),
                    sources: draft.sources.clone(),
                    base_version,
                    at: at.clone(),
                    state: WriteState::Draft,
                });
            }
        } else if let Some(inputs) = draft.materials {
            let ingest = self.ingest_record(id)?;
            let capacity = layout.map.materials.capacity();
            let materials = build_materials(
                &ingest,
                &project,
                op_index,
                page_id,
                &other_pages,
                capacity,
                false,
                inputs,
            )?;
            project.route[op_index].no_new_material = false;
            page.materials = materials;
            for line in &page.materials {
                let target = FieldRef::Material {
                    part_no: line.part_no.clone(),
                    attr: MaterialAttr::QtyPage,
                };
                let before = old_materials
                    .iter()
                    .find(|m| m.part_no == line.part_no)
                    .map(|m| sop_audit::expect::quantity(&m.qty_page, &f))
                    .unwrap_or_default();
                let after = sop_audit::expect::quantity(&line.qty_page, &f);
                writes.push(PageWrite {
                    id: String::new(),
                    project_id: id.to_owned(),
                    page_id: page_id.to_owned(),
                    turn_id: turn_id.to_owned(),
                    actor: actor.clone(),
                    target,
                    before,
                    after,
                    rationale: rationale.clone(),
                    sources: line.sources.clone(),
                    base_version,
                    at: at.clone(),
                    state: WriteState::Draft,
                });
            }
        }

        if writes.is_empty() {
            return Ok(writes);
        }
        let count: i64 = self.db.query_row(
            "SELECT COUNT(*) FROM page_writes WHERE project_id = ?1",
            [id],
            |r| r.get(0),
        )?;
        mark_operation_edited(&mut project, &page.operation_id);
        let tx = self.db.savepoint()?;
        save_page(&tx, id, &page, actor, Some(turn_id), Some(base_version))?;
        save_project(&tx, &project)?;
        for (n, w) in (uint(count)? + 1..).zip(writes.iter_mut()) {
            w.id = format!("W{n}");
            tx.execute(
                "INSERT INTO page_writes (project_id, id, page_id, turn_id, state, body)
                 VALUES (?1, ?2, ?3, ?4, 'draft', ?5)",
                params![id, w.id, w.page_id, w.turn_id, to_json(w)?],
            )?;
            push_event(
                &tx,
                &cid,
                Some(turn_id),
                actor,
                EventBody::Write { write: w.clone() },
            )?;
        }
        tx.commit()?;
        Ok(writes)
    }

    /// 一页上还没确认的草稿，按写入先后。
    pub fn page_drafts(&self, id: &str, page_id: &str) -> Result<Vec<PageWrite>> {
        self.page(id, page_id)?;
        list(
            &self.db,
            "SELECT body FROM page_writes
             WHERE project_id = ?1 AND page_id = ?2 AND state = 'draft' ORDER BY rowid",
            [id, page_id],
        )
    }

    /// 撤回一轮里还没确认的草稿。被别人改过的格保留现值。
    pub fn revert_turn(&mut self, turn_id: &str, by: &str) -> Result<Vec<PageWrite>> {
        let by = required(by, "撤回人姓名")?;
        let turn = self.turn(turn_id)?;
        if turn.outcome.is_none() {
            return Err(StoreError::Conflict(format!(
                "第 {} 轮还在运行，先停止再撤回",
                turn.seq
            )));
        }
        let writes: Vec<PageWrite> = list(
            &self.db,
            "SELECT body FROM page_writes WHERE turn_id = ?1 AND state = 'draft' ORDER BY rowid",
            [turn_id],
        )?;
        let Some(project_id) = writes.first().map(|w| w.project_id.clone()) else {
            return Err(StoreError::Conflict("这一轮没有待确认的草稿可撤回".into()));
        };
        self.revert_writes(&project_id, writes, &by)
    }

    /// 撤回一页上全部还没确认的草稿。
    pub fn revert_page_drafts(
        &mut self,
        id: &str,
        page_id: &str,
        by: &str,
    ) -> Result<Vec<PageWrite>> {
        let by = required(by, "撤回人姓名")?;
        let writes = self.page_drafts(id, page_id)?;
        if writes.is_empty() {
            return Err(StoreError::Conflict("这一页没有待确认的草稿".into()));
        }
        self.revert_writes(id, writes, &by)
    }

    /// 确认项目内所有页面的待确认草稿；每页逐格记一条带确认人的改动依据。
    /// 只供工程师在签审页批量确认使用，不向 Agent 暴露。
    pub fn confirm_all_drafts(&mut self, id: &str, by: &str) -> Result<Vec<PageWrite>> {
        let by = required(by, "确认人姓名")?;
        let pages: Vec<String> = {
            let mut stmt = self.db.prepare(
                "SELECT DISTINCT page_id FROM page_writes
                 WHERE project_id = ?1 AND state = 'draft'
                 ORDER BY page_id",
            )?;
            let rows = stmt.query_map([id], |row| row.get(0))?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        if pages.is_empty() {
            return Err(StoreError::Conflict("本项目没有待确认的草稿".into()));
        }
        let mut all = Vec::new();
        for page_id in pages {
            let confirmed = self.confirm_page_drafts(id, &page_id, &by)?;
            all.extend(confirmed);
        }
        Ok(all)
    }

    /// 确认一页上的草稿，每格记一条带确认人的改动依据。确认前那格又被改过的草稿
    /// 不再成立，改记为撤回。
    pub fn confirm_page_drafts(
        &mut self,
        id: &str,
        page_id: &str,
        by: &str,
    ) -> Result<Vec<PageWrite>> {
        let by = required(by, "确认人姓名")?;
        let drafts = self.page_drafts(id, page_id)?;
        if drafts.is_empty() {
            return Err(StoreError::Conflict("这一页没有待确认的草稿".into()));
        }
        let mut page = self.page(id, page_id)?;
        let f = self.formats(&page)?;
        let next = self.latest_revision(id)?.map_or(1, |r| r.number + 1);
        let at = now()?;
        let turns = self.write_turns(&drafts)?;
        let mut groups: Vec<Vec<PageWrite>> = Vec::new();
        for w in drafts {
            match groups
                .iter_mut()
                .find(|g| g.first().is_some_and(|x| x.target == w.target))
            {
                Some(group) => group.push(w),
                None => groups.push(vec![w]),
            }
        }
        let mut confirmed = false;
        let mut out = Vec::new();
        for mut group in groups {
            let (Some(first), Some(last)) = (group.first(), group.last()) else {
                continue;
            };
            let holds = match &last.target {
                FieldRef::Operation { operation_id } => self
                    .project(id)?
                    .route
                    .iter()
                    .find(|o| o.id == *operation_id)
                    .is_some_and(|op| operation_holds(op, &last.after)),
                FieldRef::Panel { .. } => {
                    self.panel_draft_holds(last, &self.project(id)?, &page)?
                }
                _ => field_value(&page, &last.target, &f).as_deref() == Some(last.after.as_str()),
            };
            if holds {
                let ids: Vec<&str> = group.iter().map(|w| w.id.as_str()).collect();
                page.overrides.push(FieldOverride {
                    field: last.target.clone(),
                    // 之前被撤回、又被这组盖掉的草稿值不算原值。
                    before: self.revert_origin(first)?.before,
                    after: last.after.clone(),
                    basis: Source {
                        kind: SourceKind::Engineer,
                        reference: by.clone(),
                        note: Some(format!(
                            "确认 Agent 草稿 {}：{}",
                            ids.join("、"),
                            last.rationale
                        )),
                    },
                    revision: next,
                });
                confirmed = true;
            }
            let state = if holds {
                WriteState::Confirmed {
                    by: by.clone(),
                    at: at.clone(),
                }
            } else {
                WriteState::Reverted {
                    by: by.clone(),
                    at: at.clone(),
                }
            };
            for w in &mut group {
                w.state = state.clone();
            }
            out.extend(group);
        }
        let writer = Actor::Engineer {
            name: Some(by.clone()),
        };
        let project = if confirmed {
            let mut project = self.project(id)?;
            let pages = self.pages(id)?;
            mark_operation_confirmed(&mut project, &pages, &page);
            Some(project)
        } else {
            None
        };
        let tx = self.db.savepoint()?;
        if let Some(project) = &project {
            save_page(&tx, id, &page, &writer, None, None)?;
            save_project(&tx, project)?;
        }
        for (turn_id, cid) in &turns {
            for w in out.iter().filter(|w| w.turn_id == *turn_id) {
                update_write(&tx, w)?;
                if let Some(cid) = cid {
                    push_event(
                        &tx,
                        cid,
                        None,
                        &writer,
                        EventBody::Write { write: w.clone() },
                    )?;
                }
            }
        }
        tx.commit()?;
        Ok(out)
    }

    /// 旧版删除对话后也会保留页面草稿；处理它们时没有对话可追加事件。
    fn write_turns(&self, writes: &[PageWrite]) -> Result<Vec<(String, Option<String>)>> {
        let mut out: Vec<(String, Option<String>)> = Vec::new();
        for w in writes {
            if !out.iter().any(|(t, _)| *t == w.turn_id) {
                let cid = match self.turn(&w.turn_id) {
                    Ok(turn) => Some(turn.conversation_id),
                    Err(StoreError::NotFound(_)) => None,
                    Err(error) => return Err(error),
                };
                out.push((w.turn_id.clone(), cid));
            }
        }
        Ok(out)
    }

    /// 撤回 `w` 时退回到哪次写入之前。`w` 写入时这一格上还挂着的上一条草稿写下的正是 `w`
    /// 写入前的值、那条草稿后来被撤回了，这个值就已被否掉，接着往前退。写入前已经定下的草稿
    /// 不算挂着：之后的值是别人改的，到此为止。新增物料行的草稿也到此为止。
    fn revert_origin(&self, w: &PageWrite) -> Result<PageWrite> {
        let earlier: Vec<PageWrite> = list(
            &self.db,
            "SELECT body FROM page_writes WHERE project_id = ?1 AND page_id = ?2
             AND rowid < (SELECT rowid FROM page_writes WHERE project_id = ?1 AND id = ?3)
             ORDER BY rowid DESC",
            [w.project_id.as_str(), w.page_id.as_str(), w.id.as_str()],
        )?;
        let earlier: Vec<PageWrite> = earlier
            .into_iter()
            .filter(|p| p.target == w.target)
            .collect();
        let pending_at = |p: &PageWrite, t: &str| match &p.state {
            WriteState::Draft => true,
            WriteState::Confirmed { at, .. } | WriteState::Reverted { at, .. } => {
                not_earlier(at, t)
            }
        };
        let mut origin = w.clone();
        let mut rest = &earlier[..];
        while let Some(i) = rest.iter().position(|p| pending_at(p, &origin.at)) {
            let prior = &rest[i];
            let added = adds_material_line(&prior.target, &prior.before);
            // 图位的值只记图片路径；同样的图换了视图或标注也是别人改过，要比整组图位。
            let follows = match prior.target {
                FieldRef::Panel { .. } => self.panel_follows(prior, &origin)?,
                _ => prior.after == origin.before,
            };
            if !matches!(prior.state, WriteState::Reverted { .. }) || added || !follows {
                break;
            }
            origin = prior.clone();
            rest = &rest[i + 1..];
        }
        Ok(origin)
    }

    fn revert_writes(
        &mut self,
        id: &str,
        mut writes: Vec<PageWrite>,
        by: &str,
    ) -> Result<Vec<PageWrite>> {
        let writer = Actor::Engineer {
            name: Some(by.to_owned()),
        };
        let turns = self.write_turns(&writes)?;
        let mut project = self.project(id)?;
        let mut page_ids: Vec<String> = Vec::new();
        for w in &writes {
            if !page_ids.contains(&w.page_id) {
                page_ids.push(w.page_id.clone());
            }
        }
        let mut pages = Vec::new();
        for page_id in &page_ids {
            let mut page = self.page(id, page_id)?;
            let f = self.formats(&page)?;
            let mut changed = false;
            // 倒着撤，同一格写过多次时才能逐次回到最初的值。
            for w in writes.iter().rev().filter(|w| w.page_id == *page_id) {
                match &w.target {
                    FieldRef::Panel { .. } => {
                        let origin = self.revert_origin(w)?;
                        changed |= self.revert_panel_draft(w, &origin, &mut project, &mut page)?;
                    }
                    FieldRef::Operation { operation_id } => {
                        let origin = self.revert_origin(w)?;
                        if let Some(op) = project.route.iter_mut().find(|o| o.id == *operation_id)
                            && operation_holds(op, &w.after)
                        {
                            if w.after == NO_NEW_MATERIAL {
                                op.no_new_material = false;
                                changed = true;
                            } else if let Some(kind) = parse_operation_kind_label(&origin.before) {
                                op.kind = kind;
                                changed = true;
                            }
                        }
                    }
                    FieldRef::Material { part_no, .. }
                        if adds_material_line(&w.target, &w.before) =>
                    {
                        let before_len = page.materials.len();
                        page.materials.retain(|m| m.part_no != *part_no);
                        if page.materials.len() != before_len {
                            for (n, m) in page.materials.iter_mut().enumerate() {
                                m.seq = u32::try_from(n + 1).unwrap_or(u32::MAX);
                            }
                            changed = true;
                        }
                    }
                    _ => {
                        if field_value(&page, &w.target, &f).as_deref() == Some(w.after.as_str()) {
                            let origin = self.revert_origin(w)?;
                            apply_value(&mut page, &w.target, &origin.before, &f)?;
                            changed = true;
                        }
                        // 照工程师答复写下的裁定随草稿一起撤掉；工程师自己改的或确认的不动。
                        if let Some(at) = page.overrides.iter().rposition(|o| {
                            o.field == w.target
                                && o.after == w.after
                                && o.basis.kind == SourceKind::Engineer
                                && o.basis.reference.ends_with(" 答复")
                                && w.sources.contains(&o.basis)
                        }) {
                            page.overrides.remove(at);
                            changed = true;
                        }
                    }
                }
            }
            if changed {
                mark_operation_edited(&mut project, &page.operation_id);
                pages.push(page);
            }
        }
        let at = now()?;
        for w in &mut writes {
            w.state = WriteState::Reverted {
                by: by.to_owned(),
                at: at.clone(),
            };
        }
        let tx = self.db.savepoint()?;
        for page in &pages {
            save_page(&tx, id, page, &writer, None, None)?;
        }
        if !pages.is_empty() {
            save_project(&tx, &project)?;
        }
        for (turn_id, cid) in &turns {
            let own: Vec<&PageWrite> = writes.iter().filter(|w| w.turn_id == *turn_id).collect();
            for w in &own {
                update_write(&tx, w)?;
                if let Some(cid) = cid {
                    push_event(
                        &tx,
                        cid,
                        None,
                        &writer,
                        EventBody::Write {
                            write: (*w).clone(),
                        },
                    )?;
                }
            }
            if let Some(cid) = cid {
                push_event(
                    &tx,
                    cid,
                    None,
                    &writer,
                    EventBody::Reverted {
                        turn_id: turn_id.clone(),
                        cells: distinct_cells(own.iter().copied())?,
                    },
                )?;
            }
        }
        tx.commit()?;
        Ok(writes)
    }
}

/// 工序草稿写“无新增投料”时的新值；其余工序草稿写的是类别名。
const NO_NEW_MATERIAL: &str = "无新增投料";

/// 工序现在还是 `after` 这条草稿写成的样子。
fn operation_holds(op: &Operation, after: &str) -> bool {
    if after == NO_NEW_MATERIAL {
        op.no_new_material
    } else {
        operation_kind_label(op.kind) == after.trim()
    }
}

/// RFC 3339 时间 `a` 不早于 `b`；读不出时间时按早于算。
fn not_earlier(a: &str, b: &str) -> bool {
    let parse = |s: &str| OffsetDateTime::parse(s, &Rfc3339).ok();
    matches!((parse(a), parse(b)), (Some(a), Some(b)) if a >= b)
}

fn operation_kind_label(kind: OperationKind) -> &'static str {
    match kind {
        OperationKind::Prefabrication => "预制",
        OperationKind::Assembly => "装配",
        OperationKind::Testing => "调试",
        OperationKind::Inspection => "检验",
        OperationKind::Packing => "包装",
        OperationKind::Repair => "返修",
        OperationKind::Other => "其他",
    }
}

fn parse_operation_kind_label(label: &str) -> Option<OperationKind> {
    match label.trim() {
        "预制" => Some(OperationKind::Prefabrication),
        "装配" => Some(OperationKind::Assembly),
        "调试" => Some(OperationKind::Testing),
        "检验" => Some(OperationKind::Inspection),
        "包装" => Some(OperationKind::Packing),
        "返修" => Some(OperationKind::Repair),
        "其他" => Some(OperationKind::Other),
        _ => None,
    }
}
