//! 对话运行时：每个对话一个驱动任务，管主 Agent 进程、一轮的推进、插话、停止、子 Agent、
//! 后台作业（出图、导入）的通知和防空转。
//!
//! 一轮从工程师发出消息开始。主 Agent 答完一段后，有排着的消息或待交代的通知（子 Agent
//! 交差、出图或导入完成）就接着再问一段；还有子 Agent 或后台作业没完就等；都没有了这一轮才结束。
//! 运行中工程师再发的消息默认插进正在答的一段，“立即插话”先停下这一段再交给它。
//!
//! 主 Agent 进程跨轮常驻，对话空闲一段时间后结束，下次用时重启并接回原会话；换了模型或
//! 改了模型服务设置也是重启后接回。子 Agent 每个一个进程，交差即结束。
//!
//! 防空转：主 Agent 连续以同样参数调同一工具，或一段时间没有任何动静，就停下这一段并记一条
//! 暂停，等工程师选择继续、插话或停止。子 Agent 出现同样情况直接判失败，交给主 Agent 处理。

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sop_agent::{
    AgentError, AgentProcess, AgentSpec, AgentUpdate, Launcher, Settings, Steered, StopReason,
    StoredProvider, UpdateSink,
};
use sop_model::{
    Actor, CHAT_LIMITS, ChatMode, EventBody, LedgerTask, ModelRef, ModelSpec, Project, Reference,
    RepeatedCall, SubAgentInfo, SubAgentScope, SubAgentState, TaskState, Turn, TurnOutcome,
    UserMessage,
};
use sop_store::{ConversationUpdate, Store, StoreError};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::SendRequest;
use crate::error::ApiError;
use crate::mcp::{self, SeatRole};
use crate::routes::{ApiResult, AppState, with_store};

/// 新对话的默认标题。Rebon 起了标题就换掉它，工程师改过的标题不动。
pub(crate) const DEFAULT_TITLE: &str = "新对话";
/// 主 Agent 的编号，也是它 MCP 地址的末段。
const MAIN: &str = "main";
/// 查询进度的工具，反复调用不算空转。
const POLL_TOOLS: &[&str] = &["render_status"];
/// 停止后等主 Agent 停下的时限，过了就结束它的进程。
const STOP_GRACE: Duration = Duration::from_secs(10);
/// 插话等 Rebon 答复的时限，过了就排到这一段之后。
const STEER_TIMEOUT: Duration = Duration::from_secs(10);
/// 子 Agent 的汇报最多留这么多字，取末尾。
const SUMMARY_CHARS: usize = 2000;
const MAIN_GUIDE: &str = include_str!("../guides/main.md");
const SUB_GUIDE: &str = include_str!("../guides/sub.md");
/// 空转暂停后工程师选择继续时交给主 Agent 的话。
const RESUME_TEXT: &str = "继续刚才的工作。";

/// 对话运行时的参数。
pub struct ChatConfig {
    /// 怎样启动 Rebon。
    pub launcher: Arc<dyn Launcher>,
    /// 档案根目录：模型服务设置 `chat-settings.json` 和各对话 Agent 的档案都放在这里。
    pub root: PathBuf,
    /// 本服务的地址，如 `http://127.0.0.1:5180`，Agent 的 MCP 地址由它拼出。
    pub base_url: String,
    /// 对话空闲多久后结束主 Agent 进程。
    pub idle: Duration,
    /// Agent 多久没有动静算空转。
    pub stall: Duration,
}

impl ChatConfig {
    /// 空闲 10 分钟回收主 Agent 进程，5 分钟没有动静算空转。
    pub fn new(launcher: Arc<dyn Launcher>, root: PathBuf, base_url: String) -> Self {
        Self {
            launcher,
            root,
            base_url,
            idle: Duration::from_secs(600),
            stall: Duration::from_secs(300),
        }
    }
}

/// 全部对话共用：模型服务设置和每个对话的驱动任务。
pub(crate) struct Chat {
    config: ChatConfig,
    settings: Mutex<Settings>,
    drivers: Mutex<HashMap<String, mpsc::UnboundedSender<Input>>>,
}

type Reply<T> = oneshot::Sender<ApiResult<T>>;

/// 随消息一起写进存储的事（回答、确认计划）。驱动核对过这条消息能交出去才写，
/// 和开始一轮或记下插话在同一次存储操作里；它报错时消息不交。
/// 返回答复关联的生成任务编号。
pub(crate) type Record = Box<dyn FnOnce(&mut Store) -> sop_store::Result<Vec<String>> + Send>;

/// 交给驱动任务的事，逐条处理。
enum Input {
    Send {
        request: SendRequest,
        record: Option<Record>,
        reply: Reply<Turn>,
    },
    Stop {
        reply: Reply<()>,
    },
    Resume {
        reply: Reply<()>,
    },
    StopSub {
        agent_id: String,
        reply: Reply<()>,
    },
    Dispatch {
        turn_id: String,
        task_id: String,
        scope: SubAgentScope,
        brief: String,
        reply: Reply<SubAgentInfo>,
    },
    JobStarted {
        turn_id: String,
    },
    JobProgress {
        turn_id: String,
        event: Box<EventBody>,
    },
    /// `note` 为空时作业没排上，只撤掉等待。
    JobDone {
        turn_id: String,
        note: Option<String>,
    },
    /// 主 Agent 答完一段。`generation` 是发问时的进程代号。
    Prompted {
        generation: u64,
        result: Result<StopReason, AgentError>,
    },
    SubDone {
        agent_id: String,
        result: Result<StopReason, AgentError>,
    },
    Update {
        generation: u64,
        update: AgentUpdate,
    },
}

impl Chat {
    pub(crate) fn new(config: ChatConfig) -> Result<Self, AgentError> {
        let settings = Settings::load(&config.root)?;
        Ok(Self {
            config,
            settings: Mutex::new(settings),
            drivers: Mutex::default(),
        })
    }

    /// 对话档案根目录，设置和各 Agent 档案都放在这里。
    pub(crate) fn root(&self) -> &std::path::Path {
        &self.config.root
    }

    /// 对话 `cid` 的附件目录：每份附件一个子目录，以附件编号命名，里面是原文件名的文件。
    pub(crate) fn attachments(&self, cid: &str) -> PathBuf {
        self.config.root.join("attachments").join(cid)
    }

    /// 未指定路径的附件项目由 Studio 独立分配，不接受模型提供的目录名。
    pub(crate) fn attachment_project(&self) -> std::io::Result<tempfile::TempDir> {
        tempfile::Builder::new()
            .prefix("SOP-")
            .tempdir_in(std::path::absolute(&self.config.root)?)
    }

    /// 模型服务设置。持有期间别的请求读不了设置，不要跨 `await` 持有。
    pub(crate) fn settings(&self) -> MutexGuard<'_, Settings> {
        lock(&self.settings)
    }

    fn resolve(&self, model: &ModelRef) -> Result<(StoredProvider, ModelSpec), AgentError> {
        let settings = self.settings();
        let (provider, spec) = settings.resolve(model)?;
        Ok((provider.clone(), spec.clone()))
    }

    /// 这个对话的驱动任务，没有就起一个。驱动任务随应用常驻，空闲时只占一个等待中的任务。
    fn driver(self: &Arc<Self>, state: &AppState, cid: &str) -> mpsc::UnboundedSender<Input> {
        let mut drivers = lock(&self.drivers);
        if let Some(tx) = drivers.get(cid).filter(|tx| !tx.is_closed()) {
            return tx.clone();
        }
        let (tx, inbox) = mpsc::unbounded_channel();
        let driver = Driver {
            state: state.clone(),
            chat: Arc::clone(self),
            cid: cid.to_owned(),
            tx: tx.downgrade(),
            generation: 0,
            main: None,
            turn: None,
            idle_since: None,
        };
        tokio::spawn(driver.run(inbox));
        drivers.insert(cid.to_owned(), tx.clone());
        tx
    }

    async fn request<T>(
        self: &Arc<Self>,
        state: &AppState,
        cid: &str,
        input: impl FnOnce(Reply<T>) -> Input,
    ) -> ApiResult<T> {
        let (reply, answer) = oneshot::channel();
        self.driver(state, cid)
            .send(input(reply))
            .map_err(|_| stopped())?;
        answer.await.map_err(|_| stopped())?
    }

    /// 主 Agent 在 `turn_id` 这一轮派一个子 Agent。
    pub(crate) async fn dispatch(
        self: &Arc<Self>,
        state: &AppState,
        cid: &str,
        turn_id: &str,
        task_id: String,
        scope: SubAgentScope,
        brief: String,
    ) -> ApiResult<SubAgentInfo> {
        let turn_id = turn_id.to_owned();
        self.request(state, cid, |reply| Input::Dispatch {
            turn_id,
            task_id,
            scope,
            brief,
            reply,
        })
        .await
    }

    /// 在 `turn_id` 这一轮里等的一件后台作业（出图、导入）：这一轮等它结束，
    /// 结束后告诉主 Agent。
    pub(crate) fn job_watch(
        self: &Arc<Self>,
        state: &AppState,
        cid: &str,
        turn_id: &str,
    ) -> ApiResult<JobWatch> {
        let tx = self.driver(state, cid);
        tx.send(Input::JobStarted {
            turn_id: turn_id.to_owned(),
        })
        .map_err(|_| stopped())?;
        Ok(JobWatch {
            tx,
            turn_id: turn_id.to_owned(),
            note: None,
        })
    }
}

/// 主 Agent 安排的一件后台作业。结束时调 [`JobWatch::finish`] 交代结果；没排上就丢弃时
/// 只撤掉这一轮的等待，不发通知。
pub(crate) struct JobWatch {
    tx: mpsc::UnboundedSender<Input>,
    turn_id: String,
    note: Option<String>,
}

impl JobWatch {
    #[cfg(test)]
    pub(crate) fn for_test() -> (Self, impl FnOnce() -> Option<String>) {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let watch = Self {
            tx,
            turn_id: "test".into(),
            note: None,
        };
        (watch, move || match rx.try_recv() {
            Ok(Input::JobDone { note, .. }) => note,
            _ => None,
        })
    }

    pub(crate) fn progress(
        &self,
        job_id: &str,
        title: &str,
        done: u32,
        total: u32,
        state: sop_model::JobState,
    ) {
        let _ = self.tx.send(Input::JobProgress {
            turn_id: self.turn_id.clone(),
            event: Box::new(EventBody::Job {
                job_id: job_id.into(),
                title: title.into(),
                done,
                total,
                state,
            }),
        });
    }

    /// `note` 是交给主 Agent 的一行结果。
    pub(crate) fn finish(mut self, note: String) {
        self.note = Some(note);
    }
}

impl Drop for JobWatch {
    fn drop(&mut self) {
        let _ = self.tx.send(Input::JobDone {
            turn_id: std::mem::take(&mut self.turn_id),
            note: self.note.take(),
        });
    }
}

impl AppState {
    /// 对话运行时。没启用时回 503。
    pub(crate) fn chat(&self) -> ApiResult<Arc<Chat>> {
        self.chat
            .clone()
            .ok_or_else(|| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "没有启用对话 Agent"))
    }

    /// 对话运行时，并确认对话存在。没启用运行时回 503。
    async fn chat_for(&self, cid: &str) -> ApiResult<Arc<Chat>> {
        let chat = self.chat()?;
        let id = cid.to_owned();
        with_store(self, move |s| s.conversation(&id)).await?;
        Ok(chat)
    }

    /// 工程师发一条消息。没有进行中的一轮时以它开始新的一轮，用 `mode` 和 `model`；
    /// 否则插进进行中的一轮，`interrupt` 时先停下主 Agent 正在答的一段再交给它。
    /// 返回消息所在的一轮。
    pub async fn send_message(
        &self,
        cid: &str,
        message: UserMessage,
        mode: ChatMode,
        model: ModelRef,
        interrupt: bool,
    ) -> ApiResult<Turn> {
        self.send_recorded(
            cid,
            SendRequest {
                message,
                mode,
                model,
                interrupt,
                expect_workbook: None,
            },
            None,
        )
        .await
    }

    /// 同 [`Self::send_message`]，消息能交出去时先写下 `record`。
    pub(crate) async fn send_recorded(
        &self,
        cid: &str,
        request: SendRequest,
        record: Option<Record>,
    ) -> ApiResult<Turn> {
        let chat = self.chat_for(cid).await?;
        chat.request(self, cid, |reply| Input::Send {
            request,
            record,
            reply,
        })
        .await
    }

    /// 停止进行中的一轮和它的子 Agent。已写的草稿保留。
    pub async fn stop_turn(&self, cid: &str) -> ApiResult<()> {
        let chat = self.chat_for(cid).await?;
        chat.request(self, cid, |reply| Input::Stop { reply }).await
    }

    /// 空转暂停后让主 Agent 继续。
    pub async fn resume_turn(&self, cid: &str) -> ApiResult<()> {
        let chat = self.chat_for(cid).await?;
        chat.request(self, cid, |reply| Input::Resume { reply })
            .await
    }

    /// 停止一个子 Agent，主 Agent 随后收到通知。已写的草稿保留。
    pub async fn stop_sub_agent(&self, cid: &str, agent_id: &str) -> ApiResult<()> {
        let chat = self.chat_for(cid).await?;
        let agent_id = agent_id.to_owned();
        chat.request(self, cid, |reply| Input::StopSub { agent_id, reply })
            .await
    }
}

/// 一个对话的驱动任务。
struct Driver {
    state: AppState,
    chat: Arc<Chat>,
    cid: String,
    tx: mpsc::WeakUnboundedSender<Input>,
    /// 每起一个 Agent 进程加一，用来认出过期的消息。
    generation: u64,
    main: Option<Main>,
    turn: Option<Running>,
    /// 上一轮结束的时刻，主 Agent 进程从这时起算空闲。
    idle_since: Option<Instant>,
}

struct Main {
    process: Arc<AgentProcess>,
    generation: u64,
    /// 启动时的模型服务、模型和工具清单的摘要，变了就重启。
    fingerprint: u64,
}

/// 进行中的一轮。
struct Running {
    id: String,
    workbook_reminded: bool,
    model: ModelRef,
    /// 主 Agent 正在答的一段的进程代号。
    prompting: Option<u64>,
    /// 已让正在答的一段停下，还没答复。这期间的消息排着，不再插话。
    cancelling: bool,
    /// 排着要交给主 Agent 的消息，按发出顺序，下一段一起交。
    followups: Vec<Value>,
    /// 插进正在答的一段、还没送进模型的话，按发出顺序，每条一组。
    injected: VecDeque<Vec<Value>>,
    /// 攒着要告诉主 Agent 的事，它答完一段后一起发。
    notices: Vec<String>,
    /// 还没结束的后台作业。
    jobs: u32,
    subs: BTreeMap<String, Sub>,
    /// 工程师停止后等主 Agent 停下的期限。
    stopping: Option<Instant>,
    /// 空转暂停，等工程师处理。
    stalled: bool,
    /// 主 Agent 最近一次有动静的时刻。
    active_at: Instant,
    repeat: Repeat,
}

impl Running {
    fn new(turn: &Turn) -> Self {
        Self {
            workbook_reminded: false,
            id: turn.id.clone(),
            model: turn.model.clone(),
            prompting: None,
            cancelling: false,
            followups: Vec::new(),
            injected: VecDeque::new(),
            notices: Vec::new(),
            jobs: 0,
            subs: BTreeMap::new(),
            stopping: None,
            stalled: false,
            active_at: Instant::now(),
            repeat: Repeat::default(),
        }
    }

    fn unstall(&mut self) {
        self.stalled = false;
        self.repeat = Repeat::default();
        self.active_at = Instant::now();
    }
}

struct Sub {
    info: SubAgentInfo,
    generation: u64,
    task: JoinHandle<()>,
    /// 它的回复，交差时取末尾作汇报。
    text: String,
    active_at: Instant,
    repeat: Repeat,
}

/// 连续同样的调用。
#[derive(Default)]
struct Repeat {
    key: String,
    count: u32,
    since: Option<Instant>,
}

impl Repeat {
    /// 记一次调用，返回连续同样调用的次数。
    fn note(&mut self, key: String) -> u32 {
        if self.key == key {
            self.count += 1;
        } else {
            *self = Self {
                key,
                count: 1,
                since: Some(Instant::now()),
            };
        }
        self.count
    }

    fn idle_secs(&self) -> u32 {
        secs(self.since.map_or(Duration::ZERO, |s| s.elapsed()))
    }
}

impl Driver {
    async fn run(mut self, mut inbox: mpsc::UnboundedReceiver<Input>) {
        loop {
            let input = match self.deadline() {
                Some(at) => tokio::select! {
                    input = inbox.recv() => input,
                    () = tokio::time::sleep_until(at) => {
                        self.tick().await;
                        continue;
                    }
                },
                None => inbox.recv().await,
            };
            let Some(input) = input else { break };
            self.handle(input).await;
        }
        self.close_main().await;
        if let Some(turn) = self.turn.take() {
            for sub in turn.subs.into_values() {
                sub.task.abort();
            }
        }
    }

    async fn handle(&mut self, input: Input) {
        match input {
            Input::Send {
                request,
                record,
                reply,
            } => {
                if self.turn.is_some() {
                    self.steer(request, record, reply).await;
                } else {
                    self.start(request, record, reply).await;
                }
            }
            Input::Stop { reply } => self.stop(reply).await,
            Input::Resume { reply } => self.resume(reply).await,
            Input::StopSub { agent_id, reply } => self.stop_sub(&agent_id, reply).await,
            Input::Dispatch {
                turn_id,
                task_id,
                scope,
                brief,
                reply,
            } => {
                let result = self.dispatch(&turn_id, task_id, scope, brief).await;
                let _ = reply.send(result);
            }
            Input::JobStarted { turn_id } => {
                if let Some(turn) = self.turn_mut(&turn_id) {
                    turn.jobs += 1;
                }
            }
            Input::JobProgress { turn_id, event } => {
                self.record(Some(&turn_id), Actor::Studio, *event).await;
            }
            Input::JobDone { turn_id, note } => {
                if let Some(turn) = self.turn_mut(&turn_id) {
                    turn.jobs = turn.jobs.saturating_sub(1);
                    turn.notices.extend(note);
                    self.advance().await;
                }
            }
            Input::Prompted { generation, result } => self.prompted(generation, result).await,
            Input::SubDone { agent_id, result } => self.sub_done(agent_id, result).await,
            Input::Update { generation, update } => self.update(generation, update).await,
        }
    }

    fn turn_mut(&mut self, id: &str) -> Option<&mut Running> {
        self.turn.as_mut().filter(|t| t.id == id)
    }

    /// 当前设置的空转时限；没设置时用运行参数里的值。
    fn stall_timeout(&self) -> Duration {
        self.chat
            .settings()
            .stall_timeout_secs()
            .map_or(self.chat.config.stall, |secs| {
                Duration::from_secs(u64::from(secs))
            })
    }

    /// 当前设置的主 Agent 空闲回收时限；没设置时用运行参数里的值。
    fn idle_timeout(&self) -> Duration {
        self.chat
            .settings()
            .idle_timeout_secs()
            .map_or(self.chat.config.idle, |secs| {
                Duration::from_secs(u64::from(secs))
            })
    }

    /// 连续相同工具调用的空转上限。
    fn repeat_limit(&self) -> u32 {
        self.chat
            .settings()
            .repeat_limit()
            .unwrap_or(CHAT_LIMITS.repeat_limit_default)
    }

    /// 最近要处理的期限：主 Agent 空闲回收、停止宽限、空转判定。
    fn deadline(&self) -> Option<Instant> {
        let stall = self.stall_timeout();
        let Some(turn) = &self.turn else {
            return self
                .main
                .as_ref()
                .and(self.idle_since)
                .map(|t| t + self.idle_timeout());
        };
        let main = match turn.stopping {
            Some(at) => Some(at),
            None if turn.prompting.is_some() && !turn.stalled => Some(turn.active_at + stall),
            None => None,
        };
        turn.subs
            .values()
            .map(|s| s.active_at + stall)
            .chain(main)
            .min()
    }

    async fn tick(&mut self) {
        let now = Instant::now();
        let stall = self.stall_timeout();
        let idle = self.idle_timeout();
        let Some(turn) = &mut self.turn else {
            if self.idle_since.is_some_and(|t| t + idle <= now) {
                self.idle_since = None;
                self.close_main().await;
            }
            return;
        };
        if turn.stopping.is_some_and(|t| t <= now) {
            // 宽限期内没停下：结束进程。下次用时重启并接回会话。
            self.close_main().await;
            self.finish(TurnOutcome::Stopped).await;
            return;
        }
        let idle_subs: Vec<String> = turn
            .subs
            .iter()
            .filter(|(_, s)| s.active_at + stall <= now)
            .map(|(id, _)| id.clone())
            .collect();
        let main_idle = turn.prompting.is_some()
            && !turn.stalled
            && turn.stopping.is_none()
            && turn.active_at + stall <= now;
        let idle_secs = secs(turn.active_at.elapsed());
        if main_idle {
            self.stall(idle_secs, None).await;
        }
        for id in idle_subs {
            let message = format!("{} 秒没有动静，已停下", stall.as_secs());
            self.fail_sub(&id, message).await;
        }
        self.advance().await;
    }

    /// 没有进行中的一轮：以这条消息开始新的一轮。
    async fn start(&mut self, request: SendRequest, record: Option<Record>, reply: Reply<Turn>) {
        let SendRequest {
            message,
            mode,
            model,
            expect_workbook,
            ..
        } = request;
        if let Err(e) = self.chat.resolve(&model) {
            let _ = reply.send(Err(e.into()));
            return;
        }
        let (cid, first) = (self.cid.clone(), message.clone());
        // 记录、开轮和读上下文一起成败，免得记下了回答却没开出这一轮。
        let started = with_store(&self.state, move |s| {
            s.atomic(|s| {
                let inherited = record
                    .map(|record| record(s))
                    .transpose()?
                    .unwrap_or_default();
                let turn = s.start_turn(&cid, first.clone(), mode, model)?;
                let turn =
                    s.update_workbook_goal(turn, expect_workbook == Some(true), inherited)?;
                let context = turn_context(s, &cid, mode, &first)?;
                Ok((turn, context))
            })
        })
        .await;
        let (turn, context) = match started {
            Ok(started) => started,
            Err(e) => {
                let _ = reply.send(Err(e));
                return;
            }
        };
        self.turn = Some(Running::new(&turn));
        self.idle_since = None;
        let _ = reply.send(Ok(turn));
        let mut blocks = vec![text(context)];
        if !message.text.trim().is_empty() {
            blocks.push(text(message.text));
        }
        self.prompt(blocks).await;
    }

    /// 运行中又发来的消息：记下后插进正在答的一段，或排到它之后。
    async fn steer(&mut self, request: SendRequest, record: Option<Record>, reply: Reply<Turn>) {
        let SendRequest {
            message,
            interrupt,
            expect_workbook,
            ..
        } = request;
        let Some(turn) = &self.turn else { return };
        if turn.stopping.is_some() {
            let _ = reply.send(Err(conflict("正在停止这一轮，停下后再发")));
            return;
        }
        if message.text.trim().is_empty() && message.attachments.is_empty() {
            let _ = reply.send(Err(ApiError::bad_request("请写下要交给 Agent 的事")));
            return;
        }
        let (cid, tid, steer) = (self.cid.clone(), turn.id.clone(), message.clone());
        let recorded = with_store(&self.state, move |s| {
            s.atomic(|s| {
                let inherited = record
                    .map(|record| record(s))
                    .transpose()?
                    .unwrap_or_default();
                s.append_event(
                    &cid,
                    Some(&tid),
                    &engineer(),
                    EventBody::Steer { message: steer },
                )?;
                let turn = s.turn(&tid)?;
                s.update_workbook_goal(turn, expect_workbook == Some(true), inherited)
            })
        })
        .await;
        match recorded {
            Ok(turn) => {
                let _ = reply.send(Ok(turn));
            }
            Err(e) => {
                let _ = reply.send(Err(e));
                return;
            }
        }
        let blocks = steer_blocks(&message);
        let Some(turn) = &mut self.turn else { return };
        if turn.stalled {
            turn.unstall();
        }
        if turn.prompting.is_none() {
            // 暂停时可能还排着先前的话，一起按先后交。
            turn.followups.extend(blocks);
            self.advance().await;
            return;
        }
        if turn.cancelling || interrupt {
            // 正在答的一段要停下：等它停下后和之前排着的一起交。
            turn.followups.extend(blocks);
            self.cancel_segment();
            return;
        }
        if !turn.followups.is_empty() {
            // 前面还有没交出去的话，排在它们后面，免得后发的先到。
            turn.followups.extend(blocks);
            return;
        }
        let Some(process) = self.main.as_ref().map(|m| Arc::clone(&m.process)) else {
            turn.followups.extend(blocks);
            return;
        };
        let steered = tokio::time::timeout(STEER_TIMEOUT, process.steer(blocks.clone())).await;
        let Some(turn) = &mut self.turn else { return };
        match steered {
            Ok(Ok(Steered::Injected)) => turn.injected.push_back(blocks),
            Ok(Ok(Steered::StartedNewTurn)) => {
                // 那一段刚好答完，Rebon 自己以这条消息另起了一段，没有答复可等：停下它，重新交。
                let _ = process.cancel();
                turn.followups.extend(blocks);
                turn.cancelling = true;
            }
            // 没答复时宁可再交一次，也不丢掉工程师的话。
            Ok(Err(_)) | Err(_) => turn.followups.extend(blocks),
        }
    }

    async fn stop(&mut self, reply: Reply<()>) {
        let Some(turn) = &mut self.turn else {
            let _ = reply.send(Err(conflict("没有进行中的一轮")));
            return;
        };
        if turn.stopping.is_some() {
            let _ = reply.send(Ok(()));
            return;
        }
        let id = turn.id.clone();
        let stop_id = id.clone();
        let jobs = Arc::clone(&self.state.renders);
        let imports = Arc::clone(&self.state.imports);
        if let Err(error) = with_store(&self.state, move |store| {
            store.request_turn_stop(&stop_id)?;
            crate::renders::cancel_for_turn(&jobs, &stop_id);
            crate::imports::cancel_for_turn(&imports, &stop_id);
            Ok(())
        })
        .await
        {
            let _ = reply.send(Err(error));
            return;
        }
        self.state.close_seat(&self.cid, MAIN);
        let _ = reply.send(Ok(()));
        let subs = std::mem::take(&mut turn.subs);
        turn.followups.clear();
        turn.notices.clear();
        let prompting = turn.prompting.is_some();
        if prompting {
            turn.stopping = Some(Instant::now() + STOP_GRACE);
        }
        for sub in subs.into_values() {
            self.end_sub(&id, sub, engineer(), SubAgentState::Stopped)
                .await;
        }
        if prompting {
            self.cancel_segment();
        } else {
            self.close_main().await;
            self.finish(TurnOutcome::Stopped).await;
        }
    }

    async fn resume(&mut self, reply: Reply<()>) {
        let Some(turn) = self
            .turn
            .as_mut()
            .filter(|t| t.stalled && t.stopping.is_none())
        else {
            let _ = reply.send(Err(conflict("这一轮没有暂停，不用继续")));
            return;
        };
        let _ = reply.send(Ok(()));
        turn.unstall();
        let id = turn.id.clone();
        // 还排着工程师的话时交那些话；暂停时发出的停止还没答复的，等它停下后再交。
        if turn.followups.is_empty() {
            turn.followups.push(text(RESUME_TEXT.to_owned()));
        }
        self.record(Some(&id), engineer(), EventBody::Resumed).await;
        self.advance().await;
    }

    async fn stop_sub(&mut self, agent_id: &str, reply: Reply<()>) {
        let sub = self
            .turn
            .as_mut()
            .and_then(|turn| turn.subs.remove(agent_id).map(|sub| (turn, sub)));
        let Some((turn, sub)) = sub else {
            let _ = reply.send(Err(ApiError::not_found(format!(
                "没有运行中的子 Agent {agent_id}"
            ))));
            return;
        };
        let _ = reply.send(Ok(()));
        let turn_id = turn.id.clone();
        turn.notices.push(format!(
            "- 工程师停止了子 Agent {agent_id}（任务 {}），它已写的草稿保留。",
            sub.info.task_id
        ));
        self.end_sub(&turn_id, sub, engineer(), SubAgentState::Stopped)
            .await;
        self.advance().await;
    }

    /// 把一段消息交给主 Agent，必要时先启动它。
    async fn prompt(&mut self, blocks: Vec<Value>) {
        let Some((turn_id, model)) = self.turn.as_ref().map(|t| (t.id.clone(), t.model.clone()))
        else {
            return;
        };
        let (process, generation) = match self.ensure_main(&turn_id, &model).await {
            Ok(main) => main,
            Err(e) => {
                self.fail(e).await;
                return;
            }
        };
        if let Some(turn) = &mut self.turn {
            turn.prompting = Some(generation);
            turn.cancelling = false;
            turn.active_at = Instant::now();
        }
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let result = process.prompt(blocks).await;
            if let Some(tx) = tx.upgrade() {
                let _ = tx.send(Input::Prompted { generation, result });
            }
        });
    }

    /// 主 Agent 答完一段。
    async fn prompted(&mut self, generation: u64, result: Result<StopReason, AgentError>) {
        let Some(turn) = self
            .turn
            .as_mut()
            .filter(|t| t.prompting == Some(generation))
        else {
            return;
        };
        turn.prompting = None;
        turn.cancelling = false;
        turn.active_at = Instant::now();
        // 插进来还没送进模型的话，Rebon 会在这一段结束时拿它们另起一段，那一段没有答复可等，
        // 停止也停不到它：停下它，把这些话排回最前面，由我方重新交。
        let leftover = std::mem::take(&mut turn.injected);
        if !leftover.is_empty() {
            let queued = std::mem::take(&mut turn.followups);
            turn.followups = leftover.into_iter().flatten().chain(queued).collect();
            if let Some(main) = &self.main {
                let _ = main.process.cancel();
            }
        }
        if turn.stopping.is_some() {
            self.close_main().await;
            self.finish(TurnOutcome::Stopped).await;
            return;
        }
        if turn.stalled {
            return;
        }
        match result {
            Err(e) => self.fail(e).await,
            // 停下的一段（立即插话）也接着推进：只有工程师停止才结束这一轮。
            Ok(_) => self.advance().await,
        }
    }

    /// 主 Agent 停下时决定下一步：交排着的消息、交通知、等子 Agent 和后台作业，或结束这一轮。
    async fn advance(&mut self) {
        let Some(turn) = &mut self.turn else { return };
        if turn.prompting.is_some() || turn.stalled || turn.stopping.is_some() {
            return;
        }
        if !turn.followups.is_empty() {
            let blocks = std::mem::take(&mut turn.followups);
            self.prompt(blocks).await;
            return;
        }
        if !turn.notices.is_empty() {
            let notice = format!(
                "<studio_notice>\n{}\n</studio_notice>",
                turn.notices.join("\n")
            );
            turn.notices.clear();
            self.prompt(vec![text(notice)]).await;
            return;
        }
        if turn.jobs == 0 && turn.subs.is_empty() {
            let id = turn.id.clone();
            let cid = self.cid.clone();
            let status = with_store(&self.state, move |s| {
                if !s.expects_workbook(&id)? || s.workbook_or_question(&id)? {
                    return Ok((true, None));
                }
                Ok((false, s.conversation(&cid)?.project_id))
            })
            .await;
            if let Ok((false, Some(pid))) = &status
                && crate::imports::watch_running(&self.state.imports, pid, || JobWatch {
                    tx: self.chat.driver(&self.state, &self.cid),
                    turn_id: turn.id.clone(),
                    note: None,
                })
            {
                turn.jobs += 1;
                return;
            }
            match status {
                Ok((true, _)) => {}
                Ok((false, _)) if !turn.workbook_reminded => {
                    turn.workbook_reminded = true;
                    self.prompt(vec![text("<studio_notice>本轮尚无与当前内容一致的 SOP 工作簿。请根据已有成果继续完成整本编制，生成修订并复审。若缺资料或需要工程师裁定，用 ask 说明具体缺项。已完成的内容沿用即可。</studio_notice>".into())]).await;
                    return;
                }
                Ok((false, _)) => {
                    self.finish(TurnOutcome::Failed {
                        message: "本轮缺少与当前内容一致的 SOP 修订，可继续编制。".into(),
                    })
                    .await;
                    return;
                }
                Err(error) => {
                    self.finish(TurnOutcome::Failed {
                        message: error.message,
                    })
                    .await;
                    return;
                }
            }
            self.finish(TurnOutcome::Completed).await;
        }
    }

    /// 主 Agent 出错：记下原文（密钥已由 Rebon 会话一侧换掉），这一轮失败。
    async fn fail(&mut self, error: AgentError) {
        let Some(turn) = &self.turn else { return };
        let id = turn.id.clone();
        let provider = match &error {
            AgentError::Rejected(_) => self.chat.resolve(&turn.model).ok().map(|(p, _)| p.name),
            _ => None,
        };
        let message = Self::clean_error_message(&error.to_string());
        self.record(
            Some(&id),
            Actor::Studio,
            EventBody::Error {
                message: message.clone(),
                provider,
            },
        )
        .await;
        self.finish(TurnOutcome::Failed { message }).await;
    }

    /// 结束这一轮：停下还在跑的子 Agent，记下结果，主 Agent 进程开始算空闲。
    async fn finish(&mut self, outcome: TurnOutcome) {
        let Some(mut turn) = self.turn.take() else {
            return;
        };
        for sub in std::mem::take(&mut turn.subs).into_values() {
            self.end_sub(&turn.id, sub, Actor::Studio, SubAgentState::Stopped)
                .await;
        }
        let id = turn.id.clone();
        let jobs = Arc::clone(&self.state.renders);
        let imports = Arc::clone(&self.state.imports);
        let finished = with_store(&self.state, move |s| {
            if outcome != TurnOutcome::Completed {
                crate::renders::cancel_for_turn(&jobs, &id);
                crate::imports::cancel_for_turn(&imports, &id);
            }
            s.finish_turn(&id, outcome)
        })
        .await;
        if let Err(e) = finished
            && e.status != StatusCode::CONFLICT
        {
            eprintln!(
                "对话 {} 的第 {} 轮未能结束：{}",
                self.cid, turn.id, e.message
            );
        }
        self.idle_since = Some(Instant::now());
    }

    /// 折叠 Rebon 错误链里重复出现的 "prompt executor failed:" 前缀，避免错误卡片冗余。
    fn clean_error_message(raw: &str) -> String {
        let mut parts: Vec<&str> = Vec::new();
        for seg in raw.split(": ") {
            let trimmed = seg.trim();
            if trimmed.is_empty() {
                continue;
            }
            if parts
                .last()
                .is_some_and(|prev| prev.eq_ignore_ascii_case(trimmed))
            {
                continue;
            }
            parts.push(trimmed);
        }
        if parts.is_empty() {
            raw.trim().to_owned()
        } else {
            parts.join(": ")
        }
    }

    /// 给一轮对话建新的模型上下文：主 Agent 进程，没有或设置变了就（重新）启动并接回会话。
    async fn ensure_main(
        &mut self,
        turn_id: &str,
        model: &ModelRef,
    ) -> Result<(Arc<AgentProcess>, u64), AgentError> {
        let (provider, spec, instructions, proxy_url) = {
            let settings = self.chat.settings();
            let (provider, spec) = settings.resolve(model)?;
            (
                provider.clone(),
                spec.clone(),
                settings.custom_instructions().map(str::to_owned),
                settings.proxy_url().map(str::to_owned),
            )
        };
        let tools = mcp::tool_names(&SeatRole::Main);
        let fingerprint = fingerprint(
            &provider,
            &spec,
            &tools,
            instructions.as_deref(),
            proxy_url.as_deref(),
        );
        if let Some(main) = self.main.as_ref().filter(|m| m.fingerprint == fingerprint) {
            self.state.reuse_seat_vision(&self.cid, MAIN, turn_id);
            return Ok((Arc::clone(&main.process), main.generation));
        }
        self.close_main().await;
        let vision = spec.vision.then(|| mcp::VisionGrant {
            turn_id: turn_id.to_owned(),
            settings: fingerprint,
        });
        let token = self
            .state
            .open_launched_seat(&self.cid, MAIN, SeatRole::Main, vision)?;
        let spec = AgentSpec {
            home: self.home(MAIN),
            provider,
            model: spec,
            guide: guide_with(MAIN_GUIDE, instructions.as_deref()),
            mcp_url: self.mcp_url(MAIN),
            token,
            tools,
            proxy_url,
        };
        self.generation += 1;
        let generation = self.generation;
        let launcher = Arc::clone(&self.chat.config.launcher);
        let started =
            AgentProcess::start(launcher.as_ref(), spec, MAIN, self.sink(generation)).await;
        let process = match started {
            Ok(process) => Arc::new(process),
            Err(e) => {
                self.state.close_seat(&self.cid, MAIN);
                return Err(e);
            }
        };
        self.main = Some(Main {
            process: Arc::clone(&process),
            generation,
            fingerprint,
        });
        Ok((process, generation))
    }

    async fn close_main(&mut self) {
        if let Some(main) = self.main.take() {
            main.process.shutdown().await;
            self.state.close_seat(&self.cid, MAIN);
        }
    }

    /// 让主 Agent 停下正在答的一段。它答复前再来的消息都排着，停下后一起交。
    fn cancel_segment(&mut self) {
        let pending = match &mut self.turn {
            Some(turn) if turn.prompting.is_some() && !turn.cancelling => {
                turn.cancelling = true;
                // 静默从发出停止算起，免得刚停就因之前的安静被判空转。
                turn.active_at = Instant::now();
                true
            }
            _ => false,
        };
        if pending && let Some(main) = &self.main {
            // 进程已经退出时这一段随之失败，不必另行处理。
            let _ = main.process.cancel();
        }
    }

    fn sink(&self, generation: u64) -> UpdateSink {
        let tx = self.tx.clone();
        Arc::new(move |update| {
            if let Some(tx) = tx.upgrade() {
                let _ = tx.send(Input::Update { generation, update });
            }
        })
    }

    fn home(&self, agent: &str) -> PathBuf {
        self.chat
            .config
            .root
            .join("conversations")
            .join(&self.cid)
            .join("agents")
            .join(agent)
    }

    fn mcp_url(&self, agent: &str) -> String {
        format!(
            "{}/mcp/{}/{agent}",
            self.chat.config.base_url.trim_end_matches('/'),
            self.cid
        )
    }

    async fn update(&mut self, generation: u64, update: AgentUpdate) {
        if self
            .main
            .as_ref()
            .is_some_and(|m| m.generation == generation)
        {
            self.main_update(update).await;
            return;
        }
        let sub = self.turn.as_ref().and_then(|turn| {
            turn.subs
                .iter()
                .find(|(_, s)| s.generation == generation)
                .map(|(id, _)| id.clone())
        });
        if let Some(agent_id) = sub {
            self.sub_update(&agent_id, update).await;
        }
    }

    async fn main_update(&mut self, update: AgentUpdate) {
        let update = match update {
            AgentUpdate::Exited { .. } => {
                // 正在答的一段随之失败，由 `prompted` 收尾；下次用时重启。
                self.main = None;
                self.state.close_seat(&self.cid, MAIN);
                return;
            }
            AgentUpdate::Title { title, .. } => {
                if self
                    .turn
                    .as_ref()
                    .is_some_and(|turn| turn.stopping.is_some())
                {
                    return;
                }
                self.retitle(title).await;
                return;
            }
            other => other,
        };
        let repeat_limit = self.repeat_limit();
        let Some(turn) = &mut self.turn else { return };
        if turn.stopping.is_some() {
            return;
        }
        turn.active_at = Instant::now();
        match update {
            AgentUpdate::Event { body, .. } => {
                let (id, actor) = (
                    turn.id.clone(),
                    Actor::Agent {
                        model: turn.model.clone(),
                    },
                );
                self.record(Some(&id), actor, *body).await;
            }
            AgentUpdate::ToolUsed { tool, input, .. } => {
                if POLL_TOOLS.contains(&tool.as_str()) {
                    return;
                }
                let count = turn.repeat.note(format!("{tool} {input}"));
                if count >= repeat_limit
                    && turn.prompting.is_some()
                    && !turn.cancelling
                    && !turn.stalled
                    && turn.stopping.is_none()
                {
                    let idle_secs = turn.repeat.idle_secs();
                    let repeat = RepeatedCall {
                        title: mcp::title(&tool).into(),
                        count,
                    };
                    self.stall(idle_secs, Some(repeat)).await;
                }
            }
            AgentUpdate::Delivered { .. } => {
                turn.injected.pop_front();
            }
            AgentUpdate::Title { .. } | AgentUpdate::Exited { .. } => {}
        }
    }

    /// 空转：停下主 Agent 正在答的一段，记一条暂停，等工程师处理。
    async fn stall(&mut self, idle_secs: u32, repeat: Option<RepeatedCall>) {
        let Some(turn) = &mut self.turn else { return };
        turn.stalled = true;
        let id = turn.id.clone();
        self.cancel_segment();
        self.record(
            Some(&id),
            Actor::Studio,
            EventBody::Stalled { idle_secs, repeat },
        )
        .await;
    }

    async fn retitle(&self, title: String) {
        let title = title.trim().to_owned();
        if title.is_empty() {
            return;
        }
        let cid = self.cid.clone();
        let renamed = with_store(&self.state, move |s| {
            if s.conversation(&cid)?.title == DEFAULT_TITLE {
                s.update_conversation(
                    &cid,
                    ConversationUpdate {
                        title: Some(title),
                        ..ConversationUpdate::default()
                    },
                )?;
            }
            Ok(())
        })
        .await;
        if let Err(e) = renamed {
            eprintln!("对话 {} 的标题未能更新：{}", self.cid, e.message);
        }
    }

    /// 主 Agent 在这一轮派一个子 Agent：记下、开通道、起进程交代任务。
    async fn dispatch(
        &mut self,
        turn_id: &str,
        task_id: String,
        scope: SubAgentScope,
        brief: String,
    ) -> ApiResult<SubAgentInfo> {
        let turn = self
            .turn
            .as_ref()
            .filter(|t| t.id == turn_id && t.stopping.is_none())
            .ok_or_else(|| conflict("这一轮已经结束，不再派子 Agent"))?;
        let limit = lock(&self.chat.settings).sub_agents();
        if turn.subs.len() >= usize::try_from(limit).unwrap_or(usize::MAX) {
            return Err(conflict(format!(
                "同时最多运行 {limit} 个子 Agent，等前面的交差后再派"
            )));
        }
        let turn_model = turn.model.clone();
        let (provider, spec, instructions, proxy_url) = {
            let settings = self.chat.settings();
            let model = settings
                .sub_agent_model()
                .unwrap_or_else(|| turn_model.clone());
            let (provider, spec) = settings.resolve(&model)?;
            (
                provider.clone(),
                spec.clone(),
                settings.custom_instructions().map(str::to_owned),
                settings.proxy_url().map(str::to_owned),
            )
        };
        let actor = Actor::Agent { model: turn_model };
        let (cid, tid) = (self.cid.clone(), turn.id.clone());
        let (info, context) = with_store(&self.state, move |s| {
            new_sub(s, &cid, &tid, task_id, scope, brief)
        })
        .await?;
        let role = SeatRole::Sub(info.clone());
        let tools = mcp::tool_names(&role);
        let vision = spec.vision.then(|| mcp::VisionGrant {
            turn_id: turn_id.to_owned(),
            settings: fingerprint(
                &provider,
                &spec,
                &tools,
                instructions.as_deref(),
                proxy_url.as_deref(),
            ),
        });
        let token = self
            .state
            .open_launched_seat(&self.cid, &info.id, role, vision)
            .map_err(|e| ApiError::internal(format!("子 Agent 的通道开不了：{e}")))?;
        let (cid, tid, running) = (self.cid.clone(), turn_id.to_owned(), info.clone());
        let recorded = with_store(&self.state, move |s| {
            s.append_event(
                &cid,
                Some(&tid),
                &actor,
                EventBody::SubAgent { agent: running },
            )
        })
        .await;
        if let Err(e) = recorded {
            self.state.close_seat(&self.cid, &info.id);
            return Err(e);
        }

        let spec = AgentSpec {
            home: self.home(&info.id),
            provider,
            model: spec,
            guide: guide_with(SUB_GUIDE, instructions.as_deref()),
            mcp_url: self.mcp_url(&info.id),
            token,
            tools,
            proxy_url,
        };
        self.generation += 1;
        let generation = self.generation;
        let blocks = vec![text(context), text(info.brief.clone())];
        let (launcher, sink, tx, agent_id) = (
            Arc::clone(&self.chat.config.launcher),
            self.sink(generation),
            self.tx.clone(),
            info.id.clone(),
        );
        let task = tokio::spawn(async move {
            let result = run_sub(launcher.as_ref(), spec, &agent_id, sink, blocks).await;
            if let Some(tx) = tx.upgrade() {
                let _ = tx.send(Input::SubDone { agent_id, result });
            }
        });
        if let Some(turn) = &mut self.turn {
            turn.subs.insert(
                info.id.clone(),
                Sub {
                    info: info.clone(),
                    generation,
                    task,
                    text: String::new(),
                    active_at: Instant::now(),
                    repeat: Repeat::default(),
                },
            );
        }
        Ok(info)
    }

    async fn sub_update(&mut self, agent_id: &str, update: AgentUpdate) {
        let repeat_limit = self.repeat_limit();
        let Some(turn) = &mut self.turn else { return };
        let turn_id = turn.id.clone();
        let Some(sub) = turn.subs.get_mut(agent_id) else {
            return;
        };
        sub.active_at = Instant::now();
        match update {
            AgentUpdate::Event { body, .. } => {
                if let EventBody::Reply { text } = body.as_ref() {
                    sub.text.push_str(text);
                }
                let actor = Actor::SubAgent {
                    agent_id: agent_id.to_owned(),
                };
                self.record(Some(&turn_id), actor, *body).await;
            }
            AgentUpdate::ToolUsed { tool, input, .. } => {
                if POLL_TOOLS.contains(&tool.as_str()) {
                    return;
                }
                let count = sub.repeat.note(format!("{tool} {input}"));
                if count >= repeat_limit {
                    let message =
                        format!("连续 {count} 次「{}」，没有进展，已停下", mcp::title(&tool));
                    self.fail_sub(agent_id, message).await;
                    self.advance().await;
                }
            }
            // 退出时它的这一段随之失败，由 `sub_done` 收尾；子 Agent 不收插话。
            AgentUpdate::Title { .. }
            | AgentUpdate::Exited { .. }
            | AgentUpdate::Delivered { .. } => {}
        }
    }

    /// 子 Agent 答完：汇总它写过的页和格，告诉主 Agent。
    async fn sub_done(&mut self, agent_id: String, result: Result<StopReason, AgentError>) {
        let Some(turn) = &mut self.turn else { return };
        let Some(sub) = turn.subs.remove(&agent_id) else {
            return;
        };
        let turn_id = turn.id.clone();
        let task_id = sub.info.task_id.clone();
        let state = match result {
            Ok(StopReason::Cancelled) => SubAgentState::Failed {
                message: "被取消".into(),
            },
            Err(e) => SubAgentState::Failed {
                message: e.to_string(),
            },
            Ok(_) => {
                let (tid, actor) = (
                    turn_id.clone(),
                    Actor::SubAgent {
                        agent_id: agent_id.clone(),
                    },
                );
                match with_store(&self.state, move |s| s.writes_by(&tid, &actor)).await {
                    Ok((pages, cells)) => SubAgentState::Completed {
                        summary: tail(sub.text.trim(), SUMMARY_CHARS),
                        pages,
                        cells,
                    },
                    Err(e) => SubAgentState::Failed { message: e.message },
                }
            }
        };
        let notice = match &state {
            SubAgentState::Completed { summary, .. }
                if matches!(sub.info.scope, SubAgentScope::Review { .. }) =>
            {
                format!("- 子 Agent {agent_id}（任务 {task_id}）复核完毕。它的结论：{summary}")
            }
            SubAgentState::Completed {
                summary,
                pages,
                cells,
            } => format!(
                "- 子 Agent {agent_id}（任务 {task_id}）已交差：在 {} 页写了 {cells} 格草稿。它的汇报：{summary}",
                pages.len()
            ),
            SubAgentState::Failed { message } => format!(
                "- 子 Agent {agent_id}（任务 {task_id}）失败：{message}。它已写的草稿保留。"
            ),
            SubAgentState::Running | SubAgentState::Stopped => String::new(),
        };
        if let Some(turn) = &mut self.turn {
            turn.notices.push(notice);
        }
        let actor = Actor::SubAgent { agent_id };
        self.end_sub(&turn_id, sub, actor, state).await;
        self.advance().await;
    }

    /// 子 Agent 判为失败，告诉主 Agent。
    async fn fail_sub(&mut self, agent_id: &str, message: String) {
        let Some(turn) = &mut self.turn else { return };
        let Some(sub) = turn.subs.remove(agent_id) else {
            return;
        };
        let turn_id = turn.id.clone();
        turn.notices.push(format!(
            "- 子 Agent {agent_id}（任务 {}）失败：{message}。它已写的草稿保留。",
            sub.info.task_id
        ));
        self.end_sub(
            &turn_id,
            sub,
            Actor::Studio,
            SubAgentState::Failed { message },
        )
        .await;
    }

    /// 结束一个子 Agent：停进程、关通道、记下最终状态。
    async fn end_sub(&self, turn_id: &str, sub: Sub, actor: Actor, state: SubAgentState) {
        sub.task.abort();
        self.state.close_seat(&self.cid, &sub.info.id);
        let agent = SubAgentInfo { state, ..sub.info };
        self.record(Some(turn_id), actor, EventBody::SubAgent { agent })
            .await;
    }

    async fn record(&self, turn_id: Option<&str>, actor: Actor, body: EventBody) {
        let (cid, turn) = (self.cid.clone(), turn_id.map(str::to_owned));
        let recorded = with_store(&self.state, move |s| {
            s.append_event(&cid, turn.as_deref(), &actor, body)
        })
        .await;
        if let Err(e) = recorded {
            eprintln!("对话 {} 的事件未能记录：{}", self.cid, e.message);
        }
    }
}

/// 起子 Agent、交代一次、等它答完后结束进程。
async fn run_sub(
    launcher: &dyn Launcher,
    spec: AgentSpec,
    agent: &str,
    sink: UpdateSink,
    blocks: Vec<Value>,
) -> Result<StopReason, AgentError> {
    let process = AgentProcess::start(launcher, spec, agent, sink).await?;
    let result = process.prompt(blocks).await;
    process.shutdown().await;
    result
}

/// 核对派活请求，编出子 Agent 和交给它的现状说明。
fn new_sub(
    store: &Store,
    cid: &str,
    turn_id: &str,
    task_id: String,
    scope: SubAgentScope,
    brief: String,
) -> sop_store::Result<(SubAgentInfo, String)> {
    let pid = store
        .conversation(cid)?
        .project_id
        .ok_or_else(|| StoreError::Invalid("对话还没归到项目，先用 open_project".into()))?;
    let task = store
        .tasks(cid)?
        .into_iter()
        .find(|t| t.id == task_id)
        .ok_or_else(|| StoreError::NotFound(format!("任务 {task_id}")))?;
    let project = store.project(&pid)?;
    let (SubAgentScope::Draft { operation_ids } | SubAgentScope::Review { operation_ids }) = &scope;
    if let Some(op) = operation_ids
        .iter()
        .find(|o| !project.route.iter().any(|r| r.id == **o))
    {
        return Err(StoreError::Invalid(format!("工序 {op} 不在项目路线里")));
    }
    let used: HashSet<String> = store
        .events(cid, 0)?
        .into_iter()
        .filter_map(|e| match e.body {
            EventBody::SubAgent { agent } => Some(agent.id),
            _ => None,
        })
        .collect();
    let info = SubAgentInfo {
        id: format!("sa{}", used.len() + 1),
        turn_id: turn_id.to_owned(),
        task_id,
        scope,
        brief,
        state: SubAgentState::Running,
    };
    let context = sub_context(&project, &task, &info);
    Ok((info, context))
}

fn sub_context(project: &Project, task: &LedgerTask, info: &SubAgentInfo) -> String {
    let (scope, report) = match &info.scope {
        SubAgentScope::Draft { operation_ids } => (
            format!(
                "起草工序 {}，只能写这些工序的页面",
                operation_ids.join("、")
            ),
            "做完后用一段话汇报：改了哪些页和格、依据哪些出处、还有什么没解决。",
        ),
        SubAgentScope::Review { operation_ids } => (
            format!("复核工序 {}，只读不写", operation_ids.join("、")),
            "做完后用一段话汇报：每道工序通过还是不通过；不通过的写明哪一页哪一格、页面上写的什么、出处说的什么。",
        ),
    };
    [
        "<studio_context>".to_owned(),
        format!("你是子 Agent {}。", info.id),
        format!("项目：{} {}", project.id, project.name),
        format!(
            "任务：{} {}（完成标准：{}）",
            task.id, task.title, task.done_when
        ),
        format!("范围：{scope}"),
        report.to_owned(),
        "</studio_context>".to_owned(),
    ]
    .join("\n")
}

/// 新一轮开头交给主 Agent 的现状：模式、项目、未完成的任务和工程师引用的对象。
fn turn_context(
    store: &Store,
    cid: &str,
    mode: ChatMode,
    message: &UserMessage,
) -> sop_store::Result<String> {
    let mut lines = vec![
        "<studio_context>".to_owned(),
        format!("模式：{}", mode_note(mode)),
    ];
    match store.conversation(cid)?.project_id {
        Some(pid) => {
            let project = store.project(&pid)?;
            lines.push(format!("项目：{} {}", project.id, project.name));
        }
        None => lines
            .push("项目：本对话还没归到项目，需要时用 list_projects 和 open_project 选定，或用 open_folder 打开项目文件夹".into()),
    }
    let open: Vec<String> = store.tasks(cid)?.iter().filter_map(task_line).collect();
    if !open.is_empty() {
        lines.push("未完成的任务：".into());
        lines.extend(open);
    }
    lines.extend(reference_lines(message));
    lines.push("</studio_context>".into());
    Ok(lines.join("\n"))
}

fn mode_note(mode: ChatMode) -> &'static str {
    match mode {
        ChatMode::Dispatch => "派活。直接动手，写入都存为草稿，工程师确认后才算数",
        ChatMode::Plan => "计划。先用 add_task 列任务、propose_plan 交工程师确认，确认后才能写",
        ChatMode::Ask => "问答。只查不写",
    }
}

fn task_line(task: &LedgerTask) -> Option<String> {
    let state = match &task.state {
        TaskState::Done | TaskState::Cancelled => return None,
        TaskState::Todo => "待办".to_owned(),
        TaskState::InProgress => "进行中".to_owned(),
        TaskState::Verifying => "核验中".to_owned(),
        TaskState::Blocked { reason } => format!("卡住：{reason}"),
        TaskState::AwaitingAnswer { question_id } => format!("等工程师回答 {question_id}"),
    };
    Some(format!(
        "- {} [{state}] {}（完成标准：{}）",
        task.id, task.title, task.done_when
    ))
}

fn reference_lines(message: &UserMessage) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(focus) = &message.focus {
        lines.push(format!("工程师正在看：{}", reference(focus)));
    }
    if !message.mentions.is_empty() {
        let mentions: Vec<String> = message.mentions.iter().map(reference).collect();
        lines.push(format!("引用：{}", mentions.join("、")));
    }
    for a in &message.attachments {
        lines.push(format!(
            "附件：{}（{}，{} 字节，编号 {}）",
            a.name, a.media_type, a.bytes, a.id
        ));
    }
    lines
}

fn reference(r: &Reference) -> String {
    match r {
        Reference::Operation { operation_id } => format!("工序 {operation_id}"),
        Reference::Part { part_no } => format!("零件 {part_no}"),
        Reference::Page { page_id } => format!("页面 {page_id}"),
    }
}

/// 运行中插入的消息：引用的对象另起一段说明。
fn steer_blocks(message: &UserMessage) -> Vec<Value> {
    let refs = reference_lines(message);
    let mut blocks = Vec::new();
    if !refs.is_empty() {
        blocks.push(text(format!(
            "<studio_context>\n{}\n</studio_context>",
            refs.join("\n")
        )));
    }
    if !message.text.trim().is_empty() {
        blocks.push(text(message.text.clone()));
    }
    blocks
}

fn text(content: String) -> Value {
    json!({"type": "text", "text": content})
}

/// 模型服务、模型和工具清单的摘要。密钥只进摘要，不外露。
pub(crate) fn fingerprint(
    provider: &StoredProvider,
    spec: &ModelSpec,
    tools: &[String],
    custom_instructions: Option<&str>,
    proxy_url: Option<&str>,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    provider.id.hash(&mut hasher);
    provider.base_url.hash(&mut hasher);
    provider.api_key.hash(&mut hasher);
    provider.api_format.hash(&mut hasher);
    provider.headers.hash(&mut hasher);
    spec.id.hash(&mut hasher);
    spec.context_window.hash(&mut hasher);
    spec.max_output_tokens.hash(&mut hasher);
    spec.vision.hash(&mut hasher);
    spec.temperature.map(f64::to_bits).hash(&mut hasher);
    spec.top_p.map(f64::to_bits).hash(&mut hasher);
    spec.reasoning_effort.hash(&mut hasher);
    tools.hash(&mut hasher);
    custom_instructions.hash(&mut hasher);
    proxy_url.hash(&mut hasher);
    hasher.finish()
}

/// 把工程师的附加要求接在工作说明末尾。
fn guide_with(base: &str, instructions: Option<&str>) -> String {
    match instructions.map(str::trim).filter(|text| !text.is_empty()) {
        Some(extra) => format!("{base}\n\n## 工程师附加要求\n\n{extra}"),
        None => base.to_owned(),
    }
}

/// 末尾 `chars` 个字，截掉的部分用省略号代替。
fn tail(content: &str, chars: usize) -> String {
    let count = content.chars().count();
    if count <= chars {
        return content.to_owned();
    }
    let kept: String = content.chars().skip(count - chars).collect();
    format!("…{kept}")
}

fn secs(d: Duration) -> u32 {
    u32::try_from(d.as_secs()).unwrap_or(u32::MAX)
}

fn conflict(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, message)
}

fn engineer() -> Actor {
    Actor::Engineer { name: None }
}

fn stopped() -> ApiError {
    ApiError::internal("对话运行时已停止，请重启应用")
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_error_message_deduplicates_repeated_segments() {
        let raw = "prompt executor failed: prompt executor failed: connection refused";
        assert_eq!(
            Driver::clean_error_message(raw),
            "prompt executor failed: connection refused"
        );
        assert_eq!(
            Driver::clean_error_message("  single error  "),
            "single error"
        );
    }
}
