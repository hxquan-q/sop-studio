//! 常驻的 Rebon ACP 会话：对话里每个 Agent 一个 `rebon --acp` 进程。
//!
//! 同一进程里的多个会话是串行执行的，所以主 Agent 和每个子 Agent 各起一个进程。进程启动时
//! 按设置整份生成配置，挂上 Studio 的 MCP 通道；档案目录里记着会话编号，重启进程（换模型、
//! 空闲回收后再用）时用 `session/load` 接回原会话。
//!
//! 读循环常驻：回复和思考的片段攒成段再交出，工具许可只对放行的 Studio 工具回 `allow_once`，
//! 其余一律 `reject_once`；Studio 工具的卡片由 MCP 服务记录，这里只记其他工具。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use sop_model::{ActivityStage, EventBody, ModelSpec};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};

use crate::AgentError;
use crate::acp::{child_env, choose_option, kill_tree};
use crate::profile::Profile;
use crate::settings::StoredProvider;

/// Studio 工具在 Rebon 里的全名前缀。
pub const STUDIO_TOOL_PREFIX: &str = "mcp__studio__";

/// Agent 调 Studio MCP 时每次请求都带的令牌头。
pub const TOKEN_HEADER: &str = "x-studio-token";

/// 启动到会话就绪的时限。
const START_TIMEOUT: Duration = Duration::from_secs(60);
/// 回复片段攒到这么多字节就交出。
const FLUSH_BYTES: usize = 128;
/// 攒着的片段最多等这么久就交出。
const FLUSH_EVERY: Duration = Duration::from_millis(60);
/// 档案目录里记会话编号的文件。
const SESSION_FILE: &str = "session.json";
/// Rebon 给插话编的消息编号前缀；回显 `queued_user_message` 时带这个编号的就是插话已送进模型。
const STEER_UUID_PREFIX: &str = "u-steer-";

/// 启动一个 Agent 进程所需的东西。
pub struct LaunchSpec {
    pub profile: Profile,
    /// 放行的工具全名，逗号分隔。
    pub allow: String,
    /// 模型服务连接用的代理地址。
    pub proxy_url: Option<String>,
}

/// 启动好的进程：读它的输出、写它的输入。`child` 为空时没有真实进程（测试用的假 Rebon）。
pub struct Launched {
    pub reader: Box<dyn AsyncRead + Send + Unpin>,
    pub writer: Box<dyn AsyncWrite + Send + Unpin>,
    pub child: Option<Child>,
}

/// 怎样起一个 ACP 进程。正式运行用 [`RebonLauncher`]。
pub trait Launcher: Send + Sync {
    fn launch(&self, spec: &LaunchSpec) -> Result<Launched, AgentError>;
}

/// 在档案里隔离启动 `rebon --acp`：只给系统必需的环境变量，主目录、临时目录和配置都指向档案，
/// 标准错误写到档案目录的 `stderr.log`。
pub struct RebonLauncher {
    pub exe: PathBuf,
}

impl Launcher for RebonLauncher {
    fn launch(&self, spec: &LaunchSpec) -> Result<Launched, AgentError> {
        let stderr = std::fs::File::create(spec.profile.root.join("stderr.log"))?;
        let mut command = Command::new(&self.exe);
        command
            .arg("--acp")
            .current_dir(&spec.profile.work)
            .env_clear()
            .envs(child_env(
                &spec.profile,
                &spec.allow,
                spec.proxy_url.as_deref(),
            ))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(stderr))
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(crate::acp::CREATE_NO_WINDOW);
        let mut child = command
            .spawn()
            .map_err(|e| AgentError::Protocol(format!("无法启动 {}：{e}", self.exe.display())))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.start_kill();
            return Err(AgentError::Protocol("拿不到 Rebon 的输入输出".to_owned()));
        };
        Ok(Launched {
            reader: Box::new(stdout),
            writer: Box::new(stdin),
            child: Some(child),
        })
    }
}

/// 一个 Agent 的启动参数。含密钥和令牌，不实现 `Debug`。
pub struct AgentSpec {
    /// 这个 Agent 的档案目录。
    pub home: PathBuf,
    pub provider: StoredProvider,
    pub model: ModelSpec,
    /// 工作说明，写成配置目录里的 `REBON.md`。
    pub guide: String,
    /// 这个 Agent 的 MCP 地址。
    pub mcp_url: String,
    /// MCP 令牌。
    pub token: String,
    /// 放行的 Studio 工具短名。
    pub tools: Vec<String>,
    /// 模型服务连接用的代理地址，写进子进程的代理环境变量。
    pub proxy_url: Option<String>,
}

/// 进程交出的事。`agent` 是启动时给的编号，如 `main`、`sa1`。
#[derive(Debug, Clone)]
pub enum AgentUpdate {
    /// 要记进对话的事件：回复、思考、非 Studio 工具的卡片、上下文已整理。
    Event { agent: String, body: Box<EventBody> },
    /// 一次工具调用的参数已确定，用于发现重复调用。Studio 工具给短名。
    ToolUsed {
        agent: String,
        call_id: String,
        tool: String,
        input: Value,
    },
    /// Rebon 给会话起的标题。
    Title { agent: String, title: String },
    /// 一条回过 [`Steered::Injected`] 的插话已送进模型，按插话的先后逐条交出。
    /// 一段结束时还没送达的插话，Rebon 会用它们另起一段，那一段没有 `session/prompt` 的答复。
    Delivered { agent: String },
    /// 进程退出了，未完成的请求随后失败。
    Exited { agent: String, message: String },
}

/// 一轮提问为什么停下。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    EndTurn,
    Cancelled,
    Other(String),
}

/// 插话的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Steered {
    /// 并入了正在进行的一轮。
    Injected,
    /// 那一轮刚好结束，Rebon 自己另起了一轮；这一轮不会有 `session/prompt` 的答复。
    StartedNewTurn,
}

type Waiter = oneshot::Sender<Result<Value, AgentError>>;

/// 接收 [`AgentUpdate`] 的回调，在读循环里同步调用，不能阻塞。
pub type UpdateSink = Arc<dyn Fn(AgentUpdate) + Send + Sync>;

/// 读循环和发请求的一方共享：等答复的请求。进程退出后为空，之后的请求立即失败。
struct Shared {
    pending: Mutex<Option<HashMap<u64, Waiter>>>,
    next_id: AtomicU64,
}

/// 一个常驻的 Rebon 进程和它里面的会话。丢弃时结束整棵进程树。
pub struct AgentProcess {
    agent: String,
    session_id: String,
    log: PathBuf,
    lines: Mutex<Option<mpsc::UnboundedSender<String>>>,
    shared: Arc<Shared>,
    child: Mutex<Option<Child>>,
}

impl AgentProcess {
    /// 生成配置、启动进程、完成握手，接回档案里记着的会话，接不回就新建。
    pub async fn start(
        launcher: &dyn Launcher,
        spec: AgentSpec,
        agent: &str,
        on_update: UpdateSink,
    ) -> Result<Self, AgentError> {
        let profile = Profile::for_agent(&spec.home)?;
        profile.write_agent_config(&spec.provider, &spec.model, &spec.guide)?;
        let allow = spec
            .tools
            .iter()
            .map(|t| format!("{STUDIO_TOOL_PREFIX}{t}"))
            .collect::<Vec<_>>()
            .join(",");
        let launched = launcher.launch(&LaunchSpec {
            profile: profile.clone(),
            allow,
            proxy_url: spec.proxy_url.clone(),
        })?;

        let (lines, queue) = mpsc::unbounded_channel();
        tokio::spawn(write_lines(launched.writer, queue));
        let shared = Arc::new(Shared {
            pending: Mutex::new(Some(HashMap::new())),
            next_id: AtomicU64::new(1),
        });
        let log = profile.root.join("stderr.log");
        let secrets =
            crate::connection::sensitive_secrets(&spec.provider, spec.proxy_url.as_deref());
        let reader = Reader {
            agent: agent.to_owned(),
            lines: lines.downgrade(),
            shared: shared.clone(),
            allow: spec.tools.iter().cloned().collect(),
            secrets,
            on_update,
            log: log.clone(),
            text: String::new(),
            model_working: false,
            calls: HashMap::new(),
        };
        tokio::spawn(reader.run(launched.reader));

        let mut process = Self {
            agent: agent.to_owned(),
            session_id: String::new(),
            log,
            lines: Mutex::new(Some(lines)),
            shared,
            child: Mutex::new(launched.child),
        };
        let ready = tokio::time::timeout(START_TIMEOUT, process.open(&profile, &spec)).await;
        match ready {
            Ok(Ok(id)) => {
                process.session_id = id;
                Ok(process)
            }
            Ok(Err(e)) => {
                process.shutdown().await;
                Err(e)
            }
            Err(_) => {
                process.shutdown().await;
                Err(AgentError::Timeout(START_TIMEOUT.as_secs()))
            }
        }
    }

    pub fn agent(&self) -> &str {
        &self.agent
    }

    /// 握手并打开会话，返回会话编号。
    async fn open(&self, profile: &Profile, spec: &AgentSpec) -> Result<String, AgentError> {
        self.request(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": {"readTextFile": false, "writeTextFile": false},
                    "terminal": false,
                },
            }),
        )
        .await?;
        let cwd = profile.work.to_string_lossy().into_owned();
        let servers = json!([{
            "type": "http",
            "name": "studio",
            "url": spec.mcp_url,
            "headers": [{"name": TOKEN_HEADER, "value": spec.token}],
        }]);
        let file = profile.root.join(SESSION_FILE);
        if let Some(id) = saved_session(&file) {
            let loaded = self
                .request(
                    "session/load",
                    json!({"sessionId": id, "cwd": cwd, "mcpServers": servers}),
                )
                .await;
            match loaded {
                Ok(_) => return Ok(id),
                // 会话记录丢了或损坏，Rebon 回错误；另开一个。
                Err(AgentError::Rejected(_)) => {}
                Err(e) => return Err(e),
            }
        }
        let opened = self
            .request("session/new", json!({"cwd": cwd, "mcpServers": servers}))
            .await?;
        let id = opened["sessionId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| AgentError::Protocol("session/new 没有返回 sessionId".to_owned()))?
            .to_owned();
        std::fs::write(&file, serde_json::to_vec(&json!({"sessionId": id}))?)?;
        Ok(id)
    }

    /// 问一轮，直到 Rebon 停下。模型服务出错时是 [`AgentError::Rejected`]，原文照录。
    pub async fn prompt(&self, blocks: Vec<Value>) -> Result<StopReason, AgentError> {
        let done = self
            .request(
                "session/prompt",
                json!({"sessionId": self.session_id, "prompt": blocks}),
            )
            .await?;
        Ok(match done["stopReason"].as_str().unwrap_or_default() {
            "end_turn" => StopReason::EndTurn,
            "cancelled" => StopReason::Cancelled,
            other => StopReason::Other(other.to_owned()),
        })
    }

    /// 把消息插进正在进行的一轮。
    pub async fn steer(&self, blocks: Vec<Value>) -> Result<Steered, AgentError> {
        let reply = self
            .request(
                "_session/steering",
                json!({"sessionId": self.session_id, "prompt": blocks}),
            )
            .await?;
        Ok(if reply["outcome"] == "injected" {
            Steered::Injected
        } else {
            Steered::StartedNewTurn
        })
    }

    /// 让 Rebon 停下当前一轮；那一轮的 `session/prompt` 随后以 `cancelled` 答复。
    pub fn cancel(&self) -> Result<(), AgentError> {
        self.send(json!({
            "jsonrpc": "2.0",
            "method": "session/cancel",
            "params": {"sessionId": self.session_id},
        }))
    }

    /// 结束整棵进程树并断开连接。
    pub async fn shutdown(&self) {
        lock(&self.lines).take();
        let child = lock(&self.child).take();
        if let Some(mut child) = child {
            kill_tree(&mut child).await;
        }
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value, AgentError> {
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        match lock(&self.shared.pending).as_mut() {
            Some(pending) => pending.insert(id, tx),
            None => return Err(exited(&self.log)),
        };
        if let Err(e) =
            self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
        {
            if let Some(pending) = lock(&self.shared.pending).as_mut() {
                pending.remove(&id);
            }
            return Err(e);
        }
        rx.await.unwrap_or_else(|_| Err(exited(&self.log)))
    }

    fn send(&self, message: Value) -> Result<(), AgentError> {
        lock(&self.lines)
            .as_ref()
            .and_then(|lines| lines.send(message.to_string()).ok())
            .ok_or_else(|| exited(&self.log))
    }
}

impl Drop for AgentProcess {
    fn drop(&mut self) {
        let child = self
            .child
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // 没来得及 shutdown 时在后台结束整棵树；子进程自身另由 kill_on_drop 结束。
        #[cfg(windows)]
        if let Some(pid) = child.as_ref().and_then(Child::id) {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("taskkill")
                .args(["/T", "/F", "/PID", &pid.to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(crate::acp::CREATE_NO_WINDOW)
                .spawn();
        }
        drop(child);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn exited(log: &Path) -> AgentError {
    AgentError::Protocol(format!("Rebon 已退出，详见 {}", log.display()))
}

fn saved_session(file: &Path) -> Option<String> {
    let saved: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    saved["sessionId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

async fn write_lines(
    mut writer: Box<dyn AsyncWrite + Send + Unpin>,
    mut queue: mpsc::UnboundedReceiver<String>,
) {
    while let Some(mut line) = queue.recv().await {
        line.push('\n');
        if writer.write_all(line.as_bytes()).await.is_err() || writer.flush().await.is_err() {
            break;
        }
    }
}

/// ACP 的 Studio 工具通知只用于检测空转，真实调用和结果由 MCP 服务记录。
#[derive(Default)]
struct Call {
    name: String,
    used: bool,
}

struct Reader {
    agent: String,
    /// 回许可请求用；不持有强引用，进程对象丢弃后连接才能断开。
    lines: mpsc::WeakUnboundedSender<String>,
    shared: Arc<Shared>,
    /// 放行的 Studio 工具短名。
    allow: HashSet<String>,
    /// 启动时用的密钥、敏感请求头值和代理凭证。Rebon 的错误原文里回显时换成 `***`，
    /// 不进对话记录。
    secrets: Vec<String>,
    on_update: UpdateSink,
    log: PathBuf,
    text: String,
    model_working: bool,
    calls: HashMap<String, Call>,
}

impl Reader {
    async fn run(mut self, reader: Box<dyn AsyncRead + Send + Unpin>) {
        let mut lines = BufReader::new(reader).lines();
        let mut tick = tokio::time::interval(FLUSH_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                // 已到的行优先，计时只在暂时没有新行时交出攒着的片段。
                biased;
                line = lines.next_line() => match line {
                    Ok(Some(line)) => self.handle(&line),
                    Ok(None) | Err(_) => break,
                },
                _ = tick.tick() => self.flush(),
            }
        }
        self.flush();
        let waiters = lock(&self.shared.pending).take();
        // 先通知退出再让等待方失败，接收方处理失败时已经知道进程不在了。
        self.emit(AgentUpdate::Exited {
            agent: self.agent.clone(),
            message: exited(&self.log).to_string(),
        });
        for (_, waiter) in waiters.into_iter().flatten() {
            let _ = waiter.send(Err(exited(&self.log)));
        }
    }

    fn emit(&self, update: AgentUpdate) {
        (self.on_update)(update);
    }

    fn event(&self, body: EventBody) {
        self.emit(AgentUpdate::Event {
            agent: self.agent.clone(),
            body: Box::new(body),
        });
    }

    fn handle(&mut self, line: &str) {
        let Ok(message) = serde_json::from_str::<Value>(line.trim()) else {
            return;
        };
        let method = message.get("method").and_then(Value::as_str);
        let id = message.get("id").filter(|id| !id.is_null());
        match (method, id) {
            (Some(method), Some(id)) => {
                let reply = match self.answer(method, &message["params"]) {
                    Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                    Err(text) => json!({"jsonrpc": "2.0", "id": id,
                                        "error": {"code": -32601, "message": text}}),
                };
                if let Some(lines) = self.lines.upgrade() {
                    let _ = lines.send(reply.to_string());
                }
            }
            (Some("session/update"), None) => self.update(&message["params"]["update"]),
            (None, Some(id)) => {
                // 答复前先交出攒着的片段，等答复的一方看到的事件是完整的。
                self.flush();
                let waiter = id.as_u64().and_then(|id| {
                    lock(&self.shared.pending)
                        .as_mut()
                        .and_then(|pending| pending.remove(&id))
                });
                if let Some(waiter) = waiter {
                    let result = match message.get("error") {
                        Some(error) => {
                            let mut said = error["message"]
                                .as_str()
                                .unwrap_or("Rebon 回了错误但没说明原因")
                                .to_owned();
                            for secret in &self.secrets {
                                said = said.replace(secret, "***");
                            }
                            Err(AgentError::Rejected(said))
                        }
                        None => Ok(message["result"].clone()),
                    };
                    let _ = waiter.send(result);
                }
            }
            _ => {}
        }
    }

    /// Rebon 发来的请求。只处理工具许可；文件读写、终端等能力我方没有声明。
    fn answer(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        if method != "session/request_permission" {
            return Err(format!("不支持 {method}"));
        }
        let tool = params["toolName"].as_str().unwrap_or_default();
        let allow = tool
            .strip_prefix(STUDIO_TOOL_PREFIX)
            .is_some_and(|short| self.allow.contains(short));
        if !allow {
            self.flush();
            self.event(EventBody::Activity {
                stage: ActivityStage::ToolPermissionDenied,
            });
        }
        Ok(choose_option(&params["options"], allow))
    }

    fn update(&mut self, update: &Value) {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        match update["sessionUpdate"].as_str().unwrap_or_default() {
            "agent_message_chunk" if update["content"]["type"] == "text" => {
                self.model_working = false;
                self.push(&text(&update["content"]["text"]));
            }
            "agent_thought_chunk" | "thinking_delta" => {
                self.flush();
                if !self.model_working {
                    self.model_working = true;
                    self.event(EventBody::Activity {
                        stage: ActivityStage::ModelWorking,
                    });
                }
            }
            "thinking_end" => self.model_working = false,
            "tool_call" | "tool_call_update" => {
                self.model_working = false;
                self.flush();
                self.tool(update);
            }
            "compacting_done" => {
                self.flush();
                self.event(EventBody::Compacted);
            }
            "queued_user_message"
                if update["uuid"]
                    .as_str()
                    .is_some_and(|u| u.starts_with(STEER_UUID_PREFIX)) =>
            {
                self.emit(AgentUpdate::Delivered {
                    agent: self.agent.clone(),
                });
            }
            "session_info_update" => {
                if let Some(title) = update["title"].as_str().filter(|t| !t.trim().is_empty()) {
                    self.emit(AgentUpdate::Title {
                        agent: self.agent.clone(),
                        title: title.trim().to_owned(),
                    });
                }
            }
            _ => {}
        }
    }

    fn push(&mut self, text: &str) {
        self.text.push_str(text);
        if self.text.len() >= FLUSH_BYTES {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if !self.text.is_empty() {
            let text = std::mem::take(&mut self.text);
            self.event(EventBody::Reply { text });
        }
    }

    fn tool(&mut self, update: &Value) {
        let Some(call_id) = update["toolCallId"].as_str() else {
            return;
        };
        let call = self.calls.entry(call_id.to_owned()).or_default();
        if call.name.is_empty()
            && let Some(title) = update["title"].as_str()
        {
            call.name = title.to_owned();
        }
        let Some(tool) = call
            .name
            .strip_prefix(STUDIO_TOOL_PREFIX)
            .filter(|name| self.allow.contains(*name))
        else {
            return;
        };
        let Some(input) = update.get("rawInput").filter(|v| !v.is_null()) else {
            return;
        };
        if !call.used {
            call.used = true;
            let event = AgentUpdate::ToolUsed {
                agent: self.agent.clone(),
                call_id: call_id.to_owned(),
                tool: tool.to_owned(),
                input: input.clone(),
            };
            self.emit(event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeLauncher;
    use std::sync::Mutex as StdMutex;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn spec(home: &Path, tools: &[&str]) -> AgentSpec {
        AgentSpec {
            home: home.to_path_buf(),
            provider: StoredProvider {
                id: "p1".into(),
                name: "测试".into(),
                base_url: "http://127.0.0.1:1/v1".into(),
                api_key: "sk-test-secret".into(),
                api_format: Default::default(),
                enabled: true,
                headers: Vec::new(),
                models: Vec::new(),
                last_test: None,
            },
            model: ModelSpec {
                id: "m".into(),
                context_window: 128_000,
                max_output_tokens: 8_192,
                vision: false,
                reasoning: false,
                temperature: None,
                top_p: None,
                reasoning_effort: None,
            },
            guide: "# 工作说明".into(),
            // 没有 MCP 服务；这里的用例不调用放行的 Studio 工具。
            mcp_url: "http://127.0.0.1:9/mcp/c1/main".into(),
            token: "t".into(),
            tools: tools.iter().map(|t| (*t).to_owned()).collect(),
            proxy_url: None,
        }
    }

    fn collector() -> (UpdateSink, Arc<StdMutex<Vec<AgentUpdate>>>) {
        let seen = Arc::new(StdMutex::new(Vec::new()));
        let sink = seen.clone();
        let on_update: UpdateSink = Arc::new(move |u| lock(&sink).push(u));
        (on_update, seen)
    }

    fn text(blocks: &str) -> Vec<Value> {
        vec![json!({"type": "text", "text": blocks})]
    }

    #[tokio::test]
    async fn coalesces_text_and_rejects_tools_outside_studio() -> TestResult {
        let dir = tempfile::tempdir()?;
        let launcher = FakeLauncher::default();
        let (on_update, seen) = collector();
        let process =
            AgentProcess::start(&launcher, spec(dir.path(), &["page"]), "main", on_update).await?;
        let stop = process
            .prompt(text(
                "!think 先看\n!think 一下\n!say 依据\n!say 如下\n!builtin Bash {\"command\":\"dir\"}\n!title 起草 A09",
            ))
            .await?;
        assert_eq!(stop, StopReason::EndTurn);

        let seen = lock(&seen).clone();
        let bodies: Vec<&EventBody> = seen
            .iter()
            .filter_map(|u| match u {
                AgentUpdate::Event { body, .. } => Some(body.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(bodies.len(), 3);
        assert!(matches!(
            bodies[0],
            EventBody::Activity {
                stage: ActivityStage::ModelWorking
            }
        ));
        assert!(matches!(bodies[1], EventBody::Reply { text } if text == "依据如下"));
        assert!(matches!(
            bodies[2],
            EventBody::Activity {
                stage: ActivityStage::ToolPermissionDenied
            }
        ));
        assert!(
            !seen
                .iter()
                .any(|u| matches!(u, AgentUpdate::ToolUsed { tool, .. } if tool == "Bash"))
        );
        let public = serde_json::to_string(&bodies)?;
        assert!(
            !public.contains("先看") && !public.contains("command") && !public.contains("Bash")
        );
        assert!(
            seen.iter()
                .any(|u| matches!(u, AgentUpdate::Title { title, .. } if title == "起草 A09"))
        );
        assert_eq!(
            launcher.allow_lists(),
            ["mcp__studio__page"],
            "只放行给定的 Studio 工具"
        );

        let config = std::fs::read_to_string(dir.path().join("config").join("config.json"))?;
        assert!(config.contains("\"contextWindow\": 128000"));
        assert!(dir.path().join("config").join("REBON.md").is_file());
        process.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn steer_cancel_errors_and_reload() -> TestResult {
        let dir = tempfile::tempdir()?;
        let launcher = FakeLauncher::default();
        let (on_update, seen) = collector();
        let process = Arc::new(
            AgentProcess::start(
                &launcher,
                spec(dir.path(), &["page"]),
                "main",
                on_update.clone(),
            )
            .await?,
        );
        assert_eq!(
            process.steer(text("空闲时插话")).await?,
            Steered::StartedNewTurn
        );

        // 运行中插话并入当前一轮。
        let running = tokio::spawn({
            let process = process.clone();
            async move { process.prompt(text("!wait")).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(process.steer(text("改成 A10")).await?, Steered::Injected);
        assert_eq!(running.await??, StopReason::EndTurn);
        assert!(lock(&seen).iter().any(
            |u| matches!(u, AgentUpdate::Event { body, .. } if matches!(body.as_ref(), EventBody::Reply { text } if text.contains("改成 A10")))
        ));

        // 取消让这一轮以 cancelled 结束。
        let running = tokio::spawn({
            let process = process.clone();
            async move { process.prompt(text("!hang")).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        process.cancel()?;
        assert_eq!(running.await??, StopReason::Cancelled);

        // 模型服务出错时原文交回。
        let failed = process.prompt(text("!fail 429 too many requests")).await;
        assert!(matches!(failed, Err(AgentError::Rejected(m)) if m.contains("429")));
        // 原文回显的密钥换掉。
        let leaked = process
            .prompt(text("!fail 401 bad key sk-test-secret"))
            .await;
        assert!(matches!(leaked, Err(AgentError::Rejected(m)) if m == "401 bad key ***"));

        // 重启进程时接回原会话。
        process.shutdown().await;
        let first = std::fs::read_to_string(dir.path().join(SESSION_FILE))?;
        let again =
            AgentProcess::start(&launcher, spec(dir.path(), &["page"]), "main", on_update).await?;
        assert_eq!(
            std::fs::read_to_string(dir.path().join(SESSION_FILE))?,
            first
        );
        assert_eq!(launcher.loads(), 1);
        again.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn exit_fails_waiting_requests() -> TestResult {
        let dir = tempfile::tempdir()?;
        let launcher = FakeLauncher::default();
        let (on_update, seen) = collector();
        let process =
            AgentProcess::start(&launcher, spec(dir.path(), &["page"]), "main", on_update).await?;
        let outcome = process.prompt(text("!say 半句\n!exit")).await;
        assert!(matches!(outcome, Err(AgentError::Protocol(_))));
        tokio::time::sleep(Duration::from_millis(50)).await;
        let seen = lock(&seen).clone();
        assert!(seen.iter().any(
            |u| matches!(u, AgentUpdate::Event { body, .. } if matches!(body.as_ref(), EventBody::Reply { text } if text == "半句"))
        ));
        assert!(matches!(seen.last(), Some(AgentUpdate::Exited { .. })));
        assert!(process.prompt(text("再问")).await.is_err());
        Ok(())
    }
}
