//! 测试用的假 Rebon：在内存管道上按实测的 ACP 消息顺序应答。提示词里以 `!` 开头的行是指令：
//!
//! - `!say 文字`、`!think 文字`：回一段正文或思考；
//! - `!tool 短名 {参数}`：调 Studio 工具，先请求许可，放行后经会话挂的 MCP 通道真的调用；
//! - `!builtin 名称 {参数}`：调 Rebon 自带的工具，只请求许可，放行也不执行；
//! - `!fail 原因`：本轮以 JSON-RPC 错误结束，相当于模型服务出错；
//! - `!hang`：一直等到取消，期间只并入插话；
//! - `!wait`：等一条插话，并入后继续；或等到取消；
//! - `!sleep 毫秒`：期间不并入插话，取消立即停下；
//! - `!title 标题`、`!compact`；
//! - `!exit`：进程退出，不答复这一轮。
//!
//! 没有指令时回一句话。和 Rebon 一样，会话同一时间只答一段，后来的提问排队；插话先排着，
//! 在指令之间和答完前并入，回显 `queued_user_message` 后答一句“收到：…”；一段停下时还没并入的
//! 插话另起一段来答，那一段没有答复。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{Notify, mpsc, oneshot};

use crate::AgentError;
use crate::session::{LaunchSpec, Launched, Launcher, STUDIO_TOOL_PREFIX, TOKEN_HEADER};

/// 起假 Rebon 的启动器。会话编号在多次启动之间保留，`session/load` 能接回。
#[derive(Default, Clone)]
pub struct FakeLauncher {
    registry: Arc<Mutex<Registry>>,
}

#[derive(Default)]
struct Registry {
    sessions: HashSet<String>,
    allow_lists: Vec<String>,
    loads: usize,
    next_session: u32,
    /// 各进程正在答的段数。
    active: usize,
}

impl FakeLauncher {
    /// 所有进程里正在答的段数，包括用没并入的插话另起、没人等答复的段。
    pub fn active(&self) -> usize {
        lock(&self.registry).active
    }

    /// 每次启动收到的放行工具清单，按启动顺序。
    pub fn allow_lists(&self) -> Vec<String> {
        lock(&self.registry).allow_lists.clone()
    }

    /// 启动过几次。
    pub fn launches(&self) -> usize {
        lock(&self.registry).allow_lists.len()
    }

    /// 接回过几次会话。
    pub fn loads(&self) -> usize {
        lock(&self.registry).loads
    }
}

impl Launcher for FakeLauncher {
    fn launch(&self, spec: &LaunchSpec) -> Result<Launched, AgentError> {
        lock(&self.registry).allow_lists.push(spec.allow.clone());
        let (ours, theirs) = tokio::io::duplex(1 << 20);
        let (reader, writer) = tokio::io::split(ours);
        let (their_read, their_write) = tokio::io::split(theirs);
        let (out, queue) = mpsc::unbounded_channel();
        tokio::spawn(pump(their_write, queue));
        let fake = Fake {
            out,
            registry: self.registry.clone(),
            state: Arc::new(Mutex::new(State::default())),
            exit: Arc::new(Notify::new()),
            released: Arc::new(Notify::new()),
        };
        tokio::spawn(fake.run(their_read));
        Ok(Launched {
            reader: Box::new(reader),
            writer: Box::new(writer),
            child: None,
        })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn pump(mut writer: impl AsyncWrite + Unpin, mut queue: mpsc::UnboundedReceiver<String>) {
    while let Some(mut line) = queue.recv().await {
        line.push('\n');
        if writer.write_all(line.as_bytes()).await.is_err() {
            break;
        }
    }
}

enum Signal {
    Cancel,
    /// 有插话排进来了。
    Steered,
}

type Signals = mpsc::UnboundedReceiver<Signal>;

#[derive(Default)]
struct State {
    /// 会话挂的 MCP 地址和令牌。
    mcp: Option<(String, String)>,
    session: String,
    /// 正在答的一段：编号，和它收取消、插话提醒的通道。
    running: Option<(u64, mpsc::UnboundedSender<Signal>)>,
    /// 回过 `injected`、还没并入的插话。
    steers: VecDeque<String>,
    /// 我方发给客户端、等答复的请求。
    replies: HashMap<u64, oneshot::Sender<Value>>,
    next_id: u64,
    next_call: u32,
    next_turn: u64,
    next_steer: u64,
}

#[derive(Clone)]
struct Fake {
    out: mpsc::UnboundedSender<String>,
    registry: Arc<Mutex<Registry>>,
    state: Arc<Mutex<State>>,
    exit: Arc<Notify>,
    /// 一段答完、会话空出来了。
    released: Arc<Notify>,
}

enum Done {
    Stop(&'static str),
    Fail(String),
    Exit,
}

impl Fake {
    async fn run(self, read: impl tokio::io::AsyncRead + Unpin) {
        let mut lines = BufReader::new(read).lines();
        loop {
            let line = tokio::select! {
                line = lines.next_line() => line,
                () = self.exit.notified() => break,
            };
            let Ok(Some(line)) = line else { break };
            if let Ok(message) = serde_json::from_str::<Value>(&line) {
                self.handle(message);
            }
        }
        // 连接断了：正在等的一轮和许可请求都结束，进程随之“退出”。
        let mut state = lock(&self.state);
        state.running = None;
        state.replies.clear();
    }

    fn send(&self, message: Value) {
        let _ = self.out.send(message.to_string());
    }

    fn reply(&self, id: &Value, result: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn fail(&self, id: &Value, code: i64, message: &str) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}));
    }

    fn notify(&self, update: Value) {
        let session = lock(&self.state).session.clone();
        self.send(json!({"jsonrpc": "2.0", "method": "session/update",
                         "params": {"sessionId": session, "update": update}}));
    }

    fn handle(&self, message: Value) {
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        let params = &message["params"];
        let Some(method) = message["method"].as_str() else {
            let waiter = id
                .as_u64()
                .and_then(|id| lock(&self.state).replies.remove(&id));
            if let Some(waiter) = waiter {
                let _ = waiter.send(message["result"].clone());
            }
            return;
        };
        match method {
            "initialize" => self.reply(
                &id,
                json!({"protocolVersion": 1, "agentInfo": {"name": "fake-rebon"}}),
            ),
            "session/new" => {
                let session = {
                    let mut registry = lock(&self.registry);
                    registry.next_session += 1;
                    let session = format!("fake-{}", registry.next_session);
                    registry.sessions.insert(session.clone());
                    session
                };
                self.attach(&session, params);
                self.reply(&id, json!({"sessionId": session}));
            }
            "session/load" => {
                let session = params["sessionId"].as_str().unwrap_or_default().to_owned();
                let known = {
                    let mut registry = lock(&self.registry);
                    let known = registry.sessions.contains(&session);
                    if known {
                        registry.loads += 1;
                    }
                    known
                };
                if known {
                    self.attach(&session, params);
                    self.reply(&id, json!({}));
                } else {
                    self.fail(&id, -32602, &format!("session not found: {session}"));
                }
            }
            "session/prompt" => {
                let text = blocks_text(&params["prompt"]);
                tokio::spawn(self.clone().queued(id, text));
            }
            "session/cancel" => {
                if let Some((_, running)) = &lock(&self.state).running {
                    let _ = running.send(Signal::Cancel);
                }
            }
            "_session/steering" => {
                let text = blocks_text(&params["prompt"]);
                let started = {
                    let mut state = lock(&self.state);
                    match state.running.as_ref().map(|(_, r)| r.clone()) {
                        Some(running) => {
                            state.steers.push_back(text.clone());
                            let _ = running.send(Signal::Steered);
                            None
                        }
                        None => Some(self.take_slot(&mut state)),
                    }
                };
                let outcome = match started {
                    None => "injected",
                    // 没有在答的一段：这条插话另起一段，没有答复。
                    Some((turn, signals)) => {
                        self.spawn_turn(turn, None, text, signals);
                        "startedNewTurn"
                    }
                };
                self.reply(&id, json!({"outcome": outcome}));
            }
            other if !id.is_null() => self.fail(&id, -32601, &format!("unknown method {other}")),
            _ => {}
        }
    }

    fn attach(&self, session: &str, params: &Value) {
        let server = &params["mcpServers"][0];
        let token = server["headers"]
            .as_array()
            .and_then(|h| h.iter().find(|h| h["name"] == TOKEN_HEADER))
            .and_then(|h| h["value"].as_str())
            .unwrap_or_default()
            .to_owned();
        let mut state = lock(&self.state);
        state.session = session.to_owned();
        state.mcp = server["url"].as_str().map(|url| (url.to_owned(), token));
    }

    /// 占住会话；已有在答的一段时返回 `None`。
    fn occupy(&self) -> Option<(u64, Signals)> {
        let mut state = lock(&self.state);
        if state.running.is_some() {
            return None;
        }
        Some(self.take_slot(&mut state))
    }

    /// 在空着的会话上开一段。
    fn take_slot(&self, state: &mut State) -> (u64, Signals) {
        let (tx, rx) = mpsc::unbounded_channel();
        state.next_turn += 1;
        state.running = Some((state.next_turn, tx));
        lock(&self.registry).active += 1;
        (state.next_turn, rx)
    }

    /// 提问排在正在答的一段之后。
    async fn queued(self, id: Value, text: String) {
        let (turn, signals) = loop {
            let released = self.released.notified();
            tokio::pin!(released);
            // 先登记再查，查完到等之间空出来也不会错过。
            released.as_mut().enable();
            if let Some(slot) = self.occupy() {
                break slot;
            }
            released.await;
        };
        self.spawn_turn(turn, Some(id), text, signals);
    }

    fn spawn_turn(&self, turn: u64, id: Option<Value>, text: String, signals: Signals) {
        tokio::spawn(self.clone().turn(turn, id, text, signals));
    }

    /// 答一段。`id` 为空的段没有答复。
    async fn turn(self, turn: u64, id: Option<Value>, text: String, mut signals: Signals) {
        let done = self.play(&text, &mut signals).await;
        let leftover: Vec<String> = {
            let mut state = lock(&self.state);
            if state.running.as_ref().is_some_and(|(n, _)| *n == turn) {
                state.running = None;
            }
            if matches!(done, Done::Exit) {
                Vec::new()
            } else {
                state.steers.drain(..).collect()
            }
        };
        {
            let mut registry = lock(&self.registry);
            registry.active = registry.active.saturating_sub(1);
        }
        // 和 Rebon 一样，先用没并入的插话另起一段，再答复这一段。
        if !leftover.is_empty()
            && let Some((next, signals)) = self.occupy()
        {
            self.spawn_turn(next, None, leftover.join("\n"), signals);
        }
        self.released.notify_waiters();
        match (done, id) {
            (Done::Exit, _) => self.exit.notify_one(),
            (_, None) => {}
            (Done::Stop(reason), Some(id)) => self.reply(&id, json!({"stopReason": reason})),
            (Done::Fail(message), Some(id)) => self.fail(&id, -32603, &message),
        }
    }

    /// 指令之间：有取消就停下；否则并入排着的插话。返回是否取消了。
    fn poll(&self, signals: &mut Signals) -> bool {
        let mut cancelled = false;
        while let Ok(signal) = signals.try_recv() {
            cancelled |= matches!(signal, Signal::Cancel);
        }
        if !cancelled {
            self.deliver();
        }
        cancelled
    }

    /// 并入排着的插话：回显后答一句。
    fn deliver(&self) {
        let steers: Vec<(u64, String)> = {
            let mut state = lock(&self.state);
            let steers: Vec<String> = state.steers.drain(..).collect();
            steers
                .into_iter()
                .map(|text| {
                    state.next_steer += 1;
                    (state.next_steer, text)
                })
                .collect()
        };
        for (n, text) in steers {
            self.notify(
                json!({"sessionUpdate": "queued_user_message", "uuid": format!("u-steer-{n:x}"),
                               "content": [{"type": "text", "text": text}]}),
            );
            self.say(&format!("收到：{text}"));
        }
    }

    async fn play(&self, text: &str, signals: &mut Signals) -> Done {
        let directives: Vec<&str> = text
            .lines()
            .filter_map(|l| l.trim().strip_prefix('!'))
            .collect();
        if directives.is_empty() {
            self.say("好的。");
        }
        for directive in directives {
            if self.poll(signals) {
                return Done::Stop("cancelled");
            }
            let (verb, rest) = directive.split_once(' ').unwrap_or((directive, ""));
            match verb {
                "say" => self.say(rest),
                "think" => self.notify(json!({"sessionUpdate": "thinking_delta", "text": rest})),
                "title" => {
                    self.notify(json!({"sessionUpdate": "session_info_update", "title": rest}))
                }
                "compact" => {
                    self.notify(json!({"sessionUpdate": "compacting_started"}));
                    self.notify(json!({"sessionUpdate": "compacting_done"}));
                }
                "sleep" => {
                    let ms = rest.trim().parse().unwrap_or(0);
                    let until = tokio::time::Instant::now() + Duration::from_millis(ms);
                    loop {
                        match tokio::time::timeout_at(until, signals.recv()).await {
                            Err(_) => break,
                            Ok(Some(Signal::Steered)) => {}
                            Ok(Some(Signal::Cancel) | None) => return Done::Stop("cancelled"),
                        }
                    }
                }
                "tool" | "builtin" => self.tool(verb == "tool", rest).await,
                "fail" => return Done::Fail(rest.to_owned()),
                "hang" => loop {
                    match signals.recv().await {
                        Some(Signal::Steered) => self.deliver(),
                        Some(Signal::Cancel) | None => return Done::Stop("cancelled"),
                    }
                },
                "wait" => match signals.recv().await {
                    Some(Signal::Steered) => self.deliver(),
                    Some(Signal::Cancel) | None => return Done::Stop("cancelled"),
                },
                "exit" => return Done::Exit,
                _ => {}
            }
        }
        // 答完前再并入一次。
        if self.poll(signals) {
            return Done::Stop("cancelled");
        }
        Done::Stop("end_turn")
    }

    fn say(&self, text: &str) {
        self.notify(json!({"sessionUpdate": "agent_message_chunk",
                           "content": {"type": "text", "text": text}}));
    }

    /// 按实测顺序：待定卡片（MCP 工具不带参数）→ 请求许可 → 带参数的卡片 → 结果。
    async fn tool(&self, studio: bool, rest: &str) {
        let (name, args) = rest.split_once(' ').unwrap_or((rest, "{}"));
        let args: Value = serde_json::from_str(args).unwrap_or_else(|_| json!({}));
        let full = if studio {
            format!("{STUDIO_TOOL_PREFIX}{name}")
        } else {
            name.to_owned()
        };
        let call = {
            let mut state = lock(&self.state);
            state.next_call += 1;
            format!("call-{}", state.next_call)
        };
        let mut pending = json!({"sessionUpdate": "tool_call", "toolCallId": call, "title": full,
                   "kind": "other", "status": "pending"});
        if !studio {
            pending["rawInput"] = args.clone();
        }
        self.notify(pending);
        let session = lock(&self.state).session.clone();
        let decision = self
            .request(
                "session/request_permission",
                json!({
                    "sessionId": session,
                    "toolName": full,
                    "title": full,
                    "toolCall": {"toolCallId": call},
                    "toolInput": {},
                    "options": [
                        {"kind": "allow_once", "name": "允许", "optionId": "allow_once"},
                        {"kind": "allow_always", "name": "总是允许", "optionId": "allow_always"},
                        {"kind": "reject_once", "name": "拒绝", "optionId": "reject_once"},
                    ],
                }),
            )
            .await;
        if decision["outcome"]["optionId"] != "allow_once" {
            self.notify(json!({"sessionUpdate": "tool_call_update", "toolCallId": call,
                               "status": "failed",
                               "content": [{"type": "content",
                                            "content": {"type": "text", "text": "permission denied"}}]}));
            return;
        }
        self.notify(
            json!({"sessionUpdate": "tool_call", "toolCallId": call, "title": full,
                           "kind": "other", "status": "in_progress", "rawInput": args}),
        );
        let (ok, output) = if studio {
            let mcp = lock(&self.state).mcp.clone();
            call_mcp(mcp, name, args).await
        } else {
            (true, "ok".to_owned())
        };
        self.notify(
            json!({"sessionUpdate": "tool_call_update", "toolCallId": call,
                           "status": if ok { "completed" } else { "failed" },
                           "content": [{"type": "content",
                                        "content": {"type": "text", "text": output}}]}),
        );
    }

    async fn request(&self, method: &str, params: Value) -> Value {
        let (tx, rx) = oneshot::channel();
        let id = {
            let mut state = lock(&self.state);
            state.next_id += 1;
            let id = state.next_id;
            state.replies.insert(id, tx);
            id
        };
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        rx.await.unwrap_or(Value::Null)
    }
}

fn blocks_text(blocks: &Value) -> String {
    blocks
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// 经 MCP 通道调一次工具，返回是否成功和结果文字。
async fn call_mcp(mcp: Option<(String, String)>, name: &str, args: Value) -> (bool, String) {
    let Some((url, token)) = mcp else {
        return (false, "会话没有挂 MCP 通道".to_owned());
    };
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                      "params": {"name": name, "arguments": args}});
    match post(&url, &token, &body).await {
        Ok(reply) => {
            let result = &reply["result"];
            let text = result["content"]
                .as_array()
                .and_then(|c| c.iter().find(|b| b["type"] == "text"))
                .and_then(|b| b["text"].as_str())
                .unwrap_or_default()
                .to_owned();
            (!result["isError"].as_bool().unwrap_or(true), text)
        }
        Err(e) => (false, e),
    }
}

/// 最小的 HTTP/1.1 POST，只用于测试里连本机的 Studio。
async fn post(url: &str, token: &str, body: &Value) -> Result<Value, String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("只支持 http：{url}"))?;
    let (host, path) = match rest.split_once('/') {
        Some((host, path)) => (host, format!("/{path}")),
        None => (rest, "/".to_owned()),
    };
    let mut stream = TcpStream::connect(host)
        .await
        .map_err(|e| format!("连不上 {host}：{e}"))?;
    let body = body.to_string();
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\n{TOKEN_HEADER}: {token}\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let mut raw = Vec::new();
    async {
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(body.as_bytes()).await?;
        stream.read_to_end(&mut raw).await
    }
    .await
    .map_err(|e| format!("MCP 请求失败：{e}"))?;
    let raw = String::from_utf8_lossy(&raw);
    let (head, body) = raw
        .split_once("\r\n\r\n")
        .ok_or_else(|| "MCP 答复不完整".to_owned())?;
    let status = head.lines().next().unwrap_or_default();
    if !status.contains(" 200 ") {
        return Err(format!("MCP 答复 {status}：{body}"));
    }
    serde_json::from_str(body).map_err(|e| format!("MCP 答复不是 JSON：{e}"))
}
