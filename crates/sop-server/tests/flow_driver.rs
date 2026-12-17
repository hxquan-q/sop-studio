//! 验收脚本驱动：让假 Agent 经真实 Studio 的 ACP/MCP 链路逐步调用工具，并在同一进程里执行
//! 工程师的 HTTP 操作，把每一步的完整回包和管道观察到的 MCP 回包写到输出目录。

use std::{
    collections::BTreeMap,
    env,
    error::Error,
    fs,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{Client, Method, Response, Url, header, redirect::Policy};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use sop_agent::{AgentError, LaunchSpec, Launched, Launcher, fake::FakeLauncher};
use sop_model::{ChatEvent, Conversation, EventBody, ToolOutcome, Turn, TurnOutcome, UserMessage};
use sop_server::{AppState, ChatConfig, ConversationView};
use sop_store::Store;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpListener,
    sync::oneshot,
    time::{sleep, timeout},
};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const STUDIO_PREFIX: &str = "mcp__studio__";
const TURN_TIMEOUT: Duration = Duration::from_secs(3600);
const RENDER_TIMEOUT_SECS: u64 = 3600;
const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// 管道里观察到的 Studio 工具回包（由 ACP 的 tool_call_update 携带）。
#[derive(Clone)]
struct McpReply {
    tool: String,
    call_id: String,
    status: String,
    content: Vec<Value>,
}

type McpReadings = Arc<Mutex<Vec<McpReply>>>;

struct McpObserver {
    line: Vec<u8>,
    calls: BTreeMap<String, String>,
    readings: McpReadings,
}

impl McpObserver {
    fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            if let Ok(frame) = serde_json::from_slice::<Value>(&self.line) {
                self.observe(&frame["params"]["update"]);
            }
            self.line.clear();
        }
    }

    fn observe(&mut self, update: &Value) {
        let Some(id) = update["toolCallId"].as_str() else {
            return;
        };
        match update["sessionUpdate"].as_str() {
            Some("tool_call") => {
                if let Some(tool) = update["title"]
                    .as_str()
                    .and_then(|title| title.strip_prefix(STUDIO_PREFIX))
                {
                    self.calls.insert(id.to_owned(), tool.to_owned());
                }
            }
            Some("tool_call_update") => {
                let Some(tool) = self.calls.remove(id) else {
                    return;
                };
                let content = update["content"]
                    .as_array()
                    .map(|items| items.iter().map(unwrap_block).collect())
                    .unwrap_or_default();
                if let Ok(mut readings) = self.readings.lock() {
                    readings.push(McpReply {
                        tool,
                        call_id: id.to_owned(),
                        status: update["status"].as_str().unwrap_or_default().to_owned(),
                        content,
                    });
                }
            }
            _ => {}
        }
    }
}

fn unwrap_block(block: &Value) -> Value {
    if block["type"] == "content" && block.get("content").is_some() {
        block["content"].clone()
    } else {
        block.clone()
    }
}

/// Reader 和 writer 各持一份租约。退出时检查两者确实已被旧 Driver 释放。
struct Pipe<T> {
    inner: T,
    live: Arc<AtomicUsize>,
    observe: Option<McpObserver>,
}

impl<T> Pipe<T> {
    fn new(inner: T, live: &Arc<AtomicUsize>) -> Self {
        live.fetch_add(1, Ordering::SeqCst);
        Self {
            inner,
            live: Arc::clone(live),
            observe: None,
        }
    }
}

impl<T> Drop for Pipe<T> {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::SeqCst);
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for Pipe<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let read = Pin::new(&mut self.inner).poll_read(cx, buf);
        if matches!(read, Poll::Ready(Ok(())))
            && let Some(observer) = self.observe.as_mut()
        {
            observer.feed(&buf.filled()[before..]);
        }
        read
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Pipe<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

struct TrackedLauncher {
    fake: FakeLauncher,
    live: Arc<AtomicUsize>,
    readings: McpReadings,
}

impl Launcher for TrackedLauncher {
    fn launch(&self, spec: &LaunchSpec) -> std::result::Result<Launched, AgentError> {
        let Launched {
            reader,
            writer,
            child,
        } = self.fake.launch(spec)?;
        let mut reader = Pipe::new(reader, &self.live);
        reader.observe = Some(McpObserver {
            line: Vec::new(),
            calls: BTreeMap::new(),
            readings: Arc::clone(&self.readings),
        });
        Ok(Launched {
            reader: Box::new(reader),
            writer: Box::new(Pipe::new(writer, &self.live)),
            child,
        })
    }
}

struct Running {
    origin: Url,
    close: oneshot::Sender<()>,
    retired: oneshot::Receiver<()>,
    owner: JoinHandle<std::result::Result<(), String>>,
    live: Arc<AtomicUsize>,
}

impl Running {
    async fn open(
        root: &Path,
        solidcraft: &Path,
        fake: &FakeLauncher,
        readings: &McpReadings,
    ) -> Result<Self> {
        let root = root.to_owned();
        let solidcraft = solidcraft.to_owned();
        let live = Arc::new(AtomicUsize::new(0));
        let launcher = TrackedLauncher {
            fake: fake.clone(),
            live: Arc::clone(&live),
            readings: Arc::clone(readings),
        };
        let (ready, address) = oneshot::channel();
        let (close, signal) = oneshot::channel();
        let (retired, exited) = oneshot::channel();
        let owner = std::thread::Builder::new()
            .name("sop-flow-service".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .map_err(|e| e.to_string())?;
                let result: Result = runtime.block_on(async move {
                    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
                    let origin = Url::parse(&format!("http://{}/", listener.local_addr()?))?;
                    let config = ChatConfig::new(
                        Arc::new(launcher),
                        root.join("chat"),
                        origin.origin().ascii_serialization(),
                    );
                    let app =
                        AppState::new(Store::open(root.join("store"))?, None, Some(solidcraft))?
                            .with_chat(config)?;
                    ready.send(origin).map_err(|_| "测试客户端没等到服务地址")?;
                    axum::serve(listener, app.router())
                        .with_graceful_shutdown(async {
                            let _ = signal.await;
                        })
                        .await?;
                    Ok(())
                });
                drop(runtime);
                let _ = retired.send(());
                result.map_err(|e| e.to_string())
            })?;
        let origin = timeout(Duration::from_secs(10), address).await??;
        Ok(Self {
            origin,
            close,
            retired: exited,
            owner,
            live,
        })
    }

    async fn stop(self) -> Result {
        let _ = self.close.send(());
        timeout(Duration::from_secs(15), self.retired).await??;
        self.owner.join().map_err(|_| "服务线程未能正常退出")??;
        assert_eq!(
            self.live.load(Ordering::SeqCst),
            0,
            "旧 ACP 读写连接必须全部释放"
        );
        Ok(())
    }
}

struct Studio {
    client: Client,
    runtime: Option<Running>,
    readings: McpReadings,
    origin: Url,
    cid: String,
    cursor: Option<u64>,
    project_hint: Option<String>,
}

impl Studio {
    async fn open(root: &Path, solidcraft: &Path) -> Result<Self> {
        prepare_root(root)?;
        let fake = FakeLauncher::default();
        let readings: McpReadings = Arc::new(Mutex::new(Vec::new()));
        let runtime = Running::open(root, solidcraft, &fake, &readings).await?;
        let origin = runtime.origin.clone();
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .build()?;
        let mut studio = Self {
            client,
            runtime: Some(runtime),
            readings,
            origin,
            cid: String::new(),
            cursor: None,
            project_hint: None,
        };
        if let Err(e) = studio.ensure_conversation(root).await {
            let _ = studio.stop().await;
            return Err(e);
        }
        Ok(studio)
    }

    async fn stop(&mut self) -> Result {
        if let Some(runtime) = self.runtime.take() {
            runtime.stop().await?;
        }
        Ok(())
    }

    async fn ensure_conversation(&mut self, root: &Path) -> Result {
        let file = root.join("conversation.txt");
        if file.exists() {
            let text = fs::read_to_string(&file)?;
            let id = text.trim();
            if !id.is_empty() {
                let view: ConversationView =
                    self.read_ok(&format!("/api/conversations/{id}")).await?;
                self.cid = view.conversation.id;
                return Ok(());
            }
        }
        let conversation: Conversation = self
            .post_ok("/api/conversations", &json!({"mode": "dispatch"}))
            .await?;
        self.cid = conversation.id.clone();
        fs::write(&file, format!("{}\n", self.cid))?;
        Ok(())
    }

    async fn get(&self, path: &str) -> Result<Response> {
        Ok(self.client.get(self.origin.join(path)?).send().await?)
    }

    async fn request(&self, method: &Method, path: &str, body: Option<&Value>) -> Result<Response> {
        let mut builder = self
            .client
            .request(method.clone(), self.origin.join(path)?)
            .header(header::ORIGIN, self.origin.origin().ascii_serialization());
        if let Some(body) = body {
            builder = builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(serde_json::to_vec(body)?);
        }
        Ok(builder.send().await?)
    }

    async fn read_ok<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let response = self.get(path).await?;
        let status = response.status();
        let bytes = response.bytes().await?;
        if !status.is_success() {
            return Err(format!(
                "GET {path} 返回 {status}：{}",
                one_line(&String::from_utf8_lossy(&bytes))
            )
            .into());
        }
        Ok(serde_json::from_slice(&bytes)?)
    }

    async fn post_ok<T: DeserializeOwned>(&self, path: &str, body: &Value) -> Result<T> {
        let response = self.request(&Method::POST, path, Some(body)).await?;
        let status = response.status();
        let bytes = response.bytes().await?;
        if !status.is_success() {
            return Err(format!(
                "POST {path} 返回 {status}：{}",
                one_line(&String::from_utf8_lossy(&bytes))
            )
            .into());
        }
        Ok(serde_json::from_slice(&bytes)?)
    }

    async fn send_message(&mut self, text: String) -> Result<Turn> {
        let view: ConversationView = self
            .read_ok(&format!("/api/conversations/{}", self.cid))
            .await?;
        let message = UserMessage {
            text,
            mentions: Vec::new(),
            focus: None,
            attachments: Vec::new(),
        };
        let body = json!({
            "message": message,
            "mode": view.conversation.mode,
            "model": view.conversation.model,
        });
        self.post_ok(&format!("/api/conversations/{}/messages", self.cid), &body)
            .await
    }

    async fn events_until(&mut self, done: impl Fn(&ChatEvent) -> bool) -> Result<Vec<ChatEvent>> {
        let mut request = self.client.get(
            self.origin
                .join(&format!("/api/conversations/{}/events", self.cid))?,
        );
        if let Some(seq) = self.cursor {
            request = request.header("last-event-id", seq.to_string());
        }
        let mut response = request.send().await?.error_for_status()?;
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        if content_type != "text/event-stream" {
            return Err(format!("事件流类型异常：{content_type}").into());
        }
        let mut frame = Vec::new();
        let mut events = Vec::<ChatEvent>::new();
        let mut reached = false;
        'read: while let Some(chunk) = response.chunk().await? {
            for byte in chunk {
                if byte != b'\n' {
                    frame.push(byte);
                    continue;
                }
                if let Some(body) = frame.strip_prefix(b"data: ") {
                    let event: ChatEvent = serde_json::from_slice(body)?;
                    let previous = events
                        .last()
                        .map(|event: &ChatEvent| event.seq)
                        .or(self.cursor)
                        .unwrap_or(0);
                    if event.seq != previous + 1 {
                        return Err(format!(
                            "事件序号不连续：期望 {}，收到 {}",
                            previous + 1,
                            event.seq
                        )
                        .into());
                    }
                    let stop = done(&event);
                    events.push(event);
                    if stop {
                        reached = true;
                        frame.clear();
                        break 'read;
                    }
                }
                frame.clear();
            }
        }
        if !reached {
            return Err("事件流结束前没有收到指定事件".into());
        }
        if let Some(last) = events.last() {
            self.cursor = Some(last.seq);
        }
        Ok(events)
    }

    async fn wait_turn_id(&mut self, turn_id: &str, limit: Duration) -> Result<Vec<ChatEvent>> {
        let id = turn_id.to_owned();
        let wait = self.events_until(move |event| {
            event.turn_id.as_deref() == Some(id.as_str())
                && matches!(&event.body, EventBody::TurnFinished { .. })
        });
        match timeout(limit, wait).await {
            Ok(events) => events,
            Err(_) => Err(format!("等待轮次 {turn_id} 超时").into()),
        }
    }

    async fn wait_turn(&mut self, turn: &Turn, limit: Duration) -> Result<Vec<ChatEvent>> {
        self.wait_turn_id(&turn.id, limit).await
    }

    async fn project_id(&self) -> Result<String> {
        let view: ConversationView = self
            .read_ok(&format!("/api/conversations/{}", self.cid))
            .await?;
        if let Some(pid) = view.conversation.project_id {
            return Ok(pid);
        }
        if let Some(pid) = &self.project_hint {
            return Ok(pid.clone());
        }
        let projects: Vec<Value> = self.read_ok("/api/projects").await?;
        if projects.len() == 1
            && let Some(pid) = projects[0].get("id").and_then(Value::as_str)
        {
            return Ok(pid.to_owned());
        }
        Err("对话没有绑定项目，也没有可定位的项目".into())
    }

    fn note_response(&mut self, data: &Value) {
        if let Some(pid) = data.get("projectId").and_then(Value::as_str) {
            self.project_hint = Some(pid.to_owned());
        } else if let Some(pid) = data.get("id").and_then(Value::as_str)
            && data.get("folder").is_some()
            && data.get("route").is_some()
        {
            self.project_hint = Some(pid.to_owned());
        }
    }
}

fn prepare_root(root: &Path) -> Result {
    fs::create_dir_all(root.join("store"))?;
    let chat = root.join("chat");
    fs::create_dir_all(&chat)?;
    let settings = chat.join("chat-settings.json");
    if !settings.exists() {
        let fixture = json!({
            "providers": [{
                "id": "local",
                "name": "fixture",
                "baseUrl": "http://127.0.0.1:1",
                "apiKey": "fixture-only",
                "models": [{
                    "id": "fixture",
                    "contextWindow": 128000,
                    "maxOutputTokens": 4096,
                    "vision": false
                }]
            }],
            "subAgents": 1
        });
        fs::write(&settings, serde_json::to_vec(&fixture)?)?;
    }
    Ok(())
}

#[derive(Clone)]
struct StepMeta {
    index: usize,
    render_job_id: Option<String>,
}

struct StepRun {
    ok: bool,
    error: Option<String>,
    payload: Map<String, Value>,
    render_job_id: Option<String>,
}

impl StepRun {
    fn failed(message: impl Into<String>) -> Self {
        let text = message.into();
        Self {
            ok: false,
            error: Some(one_line(&text)),
            payload: Map::new(),
            render_job_id: None,
        }
    }
}

#[tokio::test]
#[ignore = "需要 SOP_FLOW_ROOT、SOP_FLOW_SCRIPT、SOP_FLOW_OUT 和 SOP_SOLIDCRAFT"]
async fn drive_flow_script() -> Result {
    let root = PathBuf::from(env::var_os("SOP_FLOW_ROOT").ok_or("缺少 SOP_FLOW_ROOT")?);
    let script_path = PathBuf::from(env::var_os("SOP_FLOW_SCRIPT").ok_or("缺少 SOP_FLOW_SCRIPT")?);
    let out = PathBuf::from(env::var_os("SOP_FLOW_OUT").ok_or("缺少 SOP_FLOW_OUT")?);
    let solidcraft = PathBuf::from(env::var_os("SOP_SOLIDCRAFT").ok_or("缺少 SOP_SOLIDCRAFT")?)
        .canonicalize()?;
    let script: Value = serde_json::from_slice(&fs::read(&script_path)?)?;
    fs::create_dir_all(&out)?;

    let mut studio = Studio::open(&root, &solidcraft).await?;
    let result = drive(&mut studio, &out, &script).await;
    let stopped = studio.stop().await;
    result?;
    stopped?;
    Ok(())
}

async fn drive(studio: &mut Studio, out: &Path, script: &Value) -> Result {
    let stop_on_error = script
        .get("stopOnError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let steps = script
        .get("steps")
        .and_then(Value::as_array)
        .ok_or("脚本缺少 steps 数组")?;
    let first = next_index(out)?;
    let mut summary = Vec::<Value>::new();
    let mut metas = Vec::<StepMeta>::new();

    for (index, step) in (first..).zip(steps) {
        let (kind, name) = step_identity(step);
        let clock = Instant::now();
        let started_at = now_rfc3339();
        let run = match run_step(studio, out, index, kind, &name, step, &metas).await {
            Ok(run) => run,
            Err(e) => StepRun::failed(e.to_string()),
        };
        let finished_at = now_rfc3339();
        let duration_ms = clock.elapsed().as_millis() as u64;

        let mut record = Map::new();
        record.insert("index".to_owned(), json!(index));
        record.insert("name".to_owned(), json!(name));
        record.insert("step".to_owned(), step.clone());
        record.insert("startedAt".to_owned(), json!(started_at));
        record.insert("finishedAt".to_owned(), json!(finished_at));
        record.insert("durationMs".to_owned(), json!(duration_ms));
        record.insert("ok".to_owned(), json!(run.ok));
        record.insert(
            "error".to_owned(),
            match &run.error {
                Some(error) => json!(error),
                None => Value::Null,
            },
        );
        for (key, value) in run.payload {
            record.insert(key, value);
        }
        let file = format!("{:03}-{}.json", index, safe_name(&name));
        fs::write(
            out.join(&file),
            serde_json::to_vec_pretty(&Value::Object(record))?,
        )?;
        summary.push(json!({
            "index": index,
            "name": name,
            "ok": run.ok,
            "durationMs": duration_ms,
            "error": run.error,
        }));
        metas.push(StepMeta {
            index,
            render_job_id: run.render_job_id,
        });
        if stop_on_error && !run.ok {
            break;
        }
    }

    write_summary(out, &studio.cid, &summary)?;
    Ok(())
}

const PREPARING_RETRIES: usize = 120;
const PREPARING_WAIT: Duration = Duration::from_secs(10);

fn preparing(run: &StepRun) -> bool {
    run.payload
        .get("mcp")
        .and_then(|mcp| mcp.get("content"))
        .and_then(Value::as_array)
        .is_some_and(|content| {
            content.iter().any(|block| {
                block
                    .get("text")
                    .and_then(Value::as_str)
                    .and_then(|text| serde_json::from_str::<Value>(text).ok())
                    .is_some_and(|reply| {
                        reply.get("status").and_then(Value::as_str) == Some("preparing")
                    })
            })
        })
}

async fn run_step(
    studio: &mut Studio,
    out: &Path,
    index: usize,
    kind: &str,
    name: &str,
    step: &Value,
    metas: &[StepMeta],
) -> Result<StepRun> {
    match kind {
        "tool" => {
            // CAD 会话打开大模型时先回 preparing；真实 Agent 等 Studio 通知，这里等一会儿重发。
            let mut run = run_tool(studio, out, index, name, step).await?;
            for _ in 0..PREPARING_RETRIES {
                if !preparing(&run) {
                    break;
                }
                tokio::time::sleep(PREPARING_WAIT).await;
                run = run_tool(studio, out, index, name, step).await?;
            }
            Ok(run)
        }
        "http" => run_http(studio, step).await,
        "waitImport" => run_wait_import(studio, step).await,
        "waitJob" => run_wait_job(studio, step).await,
        "waitRender" => run_wait_render(studio, step, metas).await,
        "say" => run_say(studio, step).await,
        _ => Ok(StepRun::failed(format!(
            "无法识别的步骤：{}",
            one_line(&step.to_string())
        ))),
    }
}

async fn run_tool(
    studio: &mut Studio,
    out: &Path,
    index: usize,
    name: &str,
    step: &Value,
) -> Result<StepRun> {
    let args = step.get("args").cloned().unwrap_or_else(|| json!({}));
    let before = readings_len(studio)?;
    let turn = studio.send_message(format!("!tool {name} {args}")).await?;
    let events = studio.wait_turn(&turn, TURN_TIMEOUT).await?;
    let finish = turn_outcome(&events, &turn.id)?;

    let call_id = events.iter().find_map(|event| {
        if event.turn_id.as_deref() != Some(turn.id.as_str()) {
            return None;
        }
        match &event.body {
            EventBody::ToolCall { call_id, tool, .. } if tool == name => Some(call_id.clone()),
            _ => None,
        }
    });
    let result_event = match call_id.as_deref() {
        Some(call_id) => events.iter().find(|event| {
            matches!(
                &event.body,
                EventBody::ToolResult { call_id: id, .. } if id == call_id
            )
        }),
        None => None,
    }
    .or_else(|| {
        events.iter().rev().find(|event| {
            event.turn_id.as_deref() == Some(turn.id.as_str())
                && matches!(&event.body, EventBody::ToolResult { .. })
        })
    });
    let outcome = match result_event.map(|event| &event.body) {
        Some(EventBody::ToolResult { outcome, .. }) => Some(outcome.clone()),
        _ => None,
    };
    let render_job_id = match result_event.map(|event| &event.body) {
        Some(EventBody::ToolResult { render_job_id, .. }) => render_job_id.clone(),
        _ => None,
    };

    let reading = readings_since(studio, before, name)?.pop();
    let (mcp, mcp_ok) = match &reading {
        Some(reply) => mcp_record(out, index, name, reply),
        None => (Value::Null, true),
    };

    let mut problems = Vec::new();
    if !matches!(&finish, TurnOutcome::Completed) {
        problems.push(format!("轮次未完成：{}", outcome_desc(&finish)));
    }
    match &outcome {
        Some(ToolOutcome::Ok) => {}
        Some(outcome) => problems.push(tool_failure_detail(outcome, &mcp)),
        None => problems.push("没有 ToolResult 事件".to_owned()),
    }
    if reading.is_none() {
        problems.push("没有观察到 MCP 回包".to_owned());
    }
    if !mcp_ok {
        problems.push("MCP 图片解码失败".to_owned());
    }
    let ok = problems.is_empty();

    let outcome_value = match &outcome {
        Some(outcome) => serde_json::to_value(outcome)?,
        None => Value::Null,
    };
    let tool_result = match result_event {
        Some(event) => serde_json::to_value(&event.body)?,
        None => Value::Null,
    };
    let tool_result_event = match result_event {
        Some(event) => serde_json::to_value(event)?,
        None => Value::Null,
    };
    let payload = as_map(json!({
        "turnId": turn.id,
        "turnOutcome": serde_json::to_value(&finish)?,
        "outcome": outcome_value,
        "toolResult": tool_result,
        "toolResultEvent": tool_result_event,
        "mcp": mcp,
        "events": serde_json::to_value(&events)?,
    }));
    Ok(StepRun {
        ok,
        error: (!ok).then(|| one_line(&problems.join("；"))),
        payload,
        render_job_id,
    })
}

async fn run_say(studio: &mut Studio, step: &Value) -> Result<StepRun> {
    let text = step
        .get("say")
        .and_then(Value::as_str)
        .ok_or("say 步骤缺少文字")?;
    let turn = studio.send_message(text.to_owned()).await?;
    let events = studio.wait_turn(&turn, TURN_TIMEOUT).await?;
    let finish = turn_outcome(&events, &turn.id)?;
    let reply = reply_text(&events, &turn.id);
    let ok = matches!(&finish, TurnOutcome::Completed);
    let payload = as_map(json!({
        "turnId": turn.id,
        "turnOutcome": serde_json::to_value(&finish)?,
        "reply": reply,
        "events": serde_json::to_value(&events)?,
    }));
    Ok(StepRun {
        ok,
        error: (!ok).then(|| one_line(&format!("轮次未完成：{}", outcome_desc(&finish)))),
        payload,
        render_job_id: None,
    })
}

async fn run_http(studio: &mut Studio, step: &Value) -> Result<StepRun> {
    let http = step.get("http").ok_or("http 步骤格式错误")?;
    let method_text = http
        .get("method")
        .and_then(Value::as_str)
        .ok_or("http 步骤缺少 method")?
        .to_ascii_uppercase();
    let method = match method_text.as_str() {
        "GET" => Method::GET,
        "POST" => Method::POST,
        "PUT" => Method::PUT,
        "PATCH" => Method::PATCH,
        "DELETE" => Method::DELETE,
        other => return Ok(StepRun::failed(format!("不支持的 HTTP 方法：{other}"))),
    };
    let template = http
        .get("path")
        .and_then(Value::as_str)
        .ok_or("http 步骤缺少 path")?;
    let path = template.replace("{conversation}", &studio.cid);
    let body = http.get("body").filter(|value| !value.is_null()).cloned();
    let response = studio.request(&method, &path, body.as_ref()).await?;
    let status = response.status();
    let bytes = response.bytes().await?;
    let data = body_value(&bytes);
    let success = status.is_success();
    studio.note_response(&data);

    let mut ok = success;
    let mut error =
        (!success).then(|| format!("HTTP {}：{}", status.as_u16(), response_detail(&data)));
    let mut render_job_id = None;
    if is_render_job(&data) {
        render_job_id = data.get("id").and_then(Value::as_str).map(str::to_owned);
    }
    let mut payload = as_map(json!({
        "status": status.as_u16(),
        "body": data.clone(),
    }));
    if success
        && is_turn(&data, &studio.cid)
        && let Some(turn_id) = data.get("id").and_then(Value::as_str)
    {
        match studio.wait_turn_id(turn_id, TURN_TIMEOUT).await {
            Ok(events) => {
                let finish = turn_outcome(&events, turn_id)?;
                payload.insert("turnOutcome".to_owned(), serde_json::to_value(&finish)?);
                payload.insert("reply".to_owned(), json!(reply_text(&events, turn_id)));
                payload.insert("turnEvents".to_owned(), serde_json::to_value(&events)?);
            }
            Err(e) => {
                ok = false;
                error = Some(one_line(&format!("等待 HTTP 触发的轮次失败：{e}")));
            }
        }
    }
    Ok(StepRun {
        ok,
        error,
        payload,
        render_job_id,
    })
}

async fn run_wait_import(studio: &mut Studio, step: &Value) -> Result<StepRun> {
    let options = step.get("waitImport").ok_or("waitImport 步骤格式错误")?;
    let timeout_secs = options
        .get("timeoutSecs")
        .and_then(Value::as_u64)
        .unwrap_or(300);
    let pid = match studio.project_id().await {
        Ok(pid) => pid,
        Err(e) => {
            let mut payload = Map::new();
            payload.insert("projectId".to_owned(), Value::Null);
            return Ok(StepRun {
                ok: false,
                error: Some(one_line(&e.to_string())),
                payload,
                render_job_id: None,
            });
        }
    };
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    let mut last: Value;
    let mut last_status: Option<u16>;
    let mut attempts = 0u64;
    let (ok, error) = loop {
        attempts += 1;
        let path = format!("/api/projects/{pid}/folder");
        let response = studio.get(&path).await?;
        let status = response.status();
        let bytes = response.bytes().await?;
        let data = body_value(&bytes);
        last = data.clone();
        last_status = Some(status.as_u16());
        if !status.is_success() {
            break (
                false,
                Some(format!(
                    "HTTP {}：{}",
                    status.as_u16(),
                    response_detail(&data)
                )),
            );
        }
        let import = data.get("import").cloned().unwrap_or(Value::Null);
        let kind = import
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match kind {
            "imported" => break (true, None),
            "failed" => {
                let reason = import
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("导入失败");
                break (false, Some(format!("导入失败：{}", one_line(reason))));
            }
            "waiting" => {
                break (
                    false,
                    Some(format!(
                        "导入未开始或资料不齐：{}",
                        one_line(&import.to_string())
                    )),
                );
            }
            "running" => {}
            _ => {}
        }
        if Instant::now() >= deadline {
            break (false, Some(format!("导入超时（{timeout_secs} 秒）")));
        }
        sleep(POLL_INTERVAL).await;
    };
    let payload = as_map(json!({
        "projectId": pid,
        "status": last_status,
        "folderState": last,
        "attempts": attempts,
    }));
    Ok(StepRun {
        ok,
        error: error.map(|text| one_line(&text)),
        payload,
        render_job_id: None,
    })
}

async fn run_wait_job(studio: &mut Studio, step: &Value) -> Result<StepRun> {
    let options = step.get("waitJob").ok_or("waitJob 步骤格式错误")?;
    let job_id = options
        .get("jobId")
        .and_then(Value::as_str)
        .ok_or("waitJob 步骤缺少 jobId")?
        .to_owned();
    let timeout_secs = options
        .get("timeoutSecs")
        .and_then(Value::as_u64)
        .unwrap_or(RENDER_TIMEOUT_SECS);
    let (ok, error, job) = poll_render(studio, &job_id, timeout_secs).await?;
    let payload = as_map(json!({
        "jobId": job_id,
        "job": job,
    }));
    Ok(StepRun {
        ok,
        error: error.map(|text| one_line(&text)),
        payload,
        render_job_id: None,
    })
}

async fn run_wait_render(studio: &mut Studio, step: &Value, metas: &[StepMeta]) -> Result<StepRun> {
    let options = step.get("waitRender").ok_or("waitRender 步骤格式错误")?;
    let from_step = options
        .get("fromStep")
        .and_then(Value::as_u64)
        .ok_or("waitRender 步骤缺少 fromStep")?;
    let timeout_secs = options
        .get("timeoutSecs")
        .and_then(Value::as_u64)
        .unwrap_or(RENDER_TIMEOUT_SECS);
    let Some(job_id) = resolve_render_job(metas, from_step) else {
        return Ok(StepRun {
            ok: false,
            error: Some(format!("第 {from_step} 步起没有 render 作业")),
            payload: as_map(json!({"fromStep": from_step})),
            render_job_id: None,
        });
    };
    let (ok, error, job) = poll_render(studio, &job_id, timeout_secs).await?;
    let payload = as_map(json!({
        "fromStep": from_step,
        "jobId": job_id,
        "job": job,
    }));
    Ok(StepRun {
        ok,
        error: error.map(|text| one_line(&text)),
        payload,
        render_job_id: None,
    })
}

async fn poll_render(
    studio: &mut Studio,
    job_id: &str,
    timeout_secs: u64,
) -> Result<(bool, Option<String>, Option<Value>)> {
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    loop {
        let response = studio.get(&format!("/api/renders/{job_id}")).await?;
        let status = response.status();
        let bytes = response.bytes().await?;
        if !status.is_success() {
            let data = body_value(&bytes);
            return Ok((
                false,
                Some(format!(
                    "HTTP {}：{}",
                    status.as_u16(),
                    response_detail(&data)
                )),
                None,
            ));
        }
        let job: Value = serde_json::from_slice(&bytes)?;
        let kind = job
            .get("state")
            .and_then(|state| state.get("kind"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        match kind {
            "done" => return Ok((true, None, Some(job))),
            "failed" => {
                let reason = job
                    .get("state")
                    .and_then(|state| state.get("reason"))
                    .and_then(Value::as_str)
                    .unwrap_or("出图作业失败");
                return Ok((
                    false,
                    Some(format!("出图作业失败：{}", one_line(reason))),
                    Some(job),
                ));
            }
            "running" => {}
            _ => {}
        }
        if Instant::now() >= deadline {
            return Ok((
                false,
                Some(format!("等待出图作业超时（{timeout_secs} 秒）")),
                Some(job),
            ));
        }
        sleep(POLL_INTERVAL).await;
    }
}

fn resolve_render_job(metas: &[StepMeta], from_step: u64) -> Option<String> {
    let from = usize::try_from(from_step).ok()?;
    if from == 0 {
        return metas
            .iter()
            .rev()
            .find_map(|meta| meta.render_job_id.clone());
    }
    if let Some(hit) = metas
        .iter()
        .find(|meta| meta.index == from && meta.render_job_id.is_some())
    {
        return hit.render_job_id.clone();
    }
    metas
        .iter()
        .filter(|meta| meta.index >= from)
        .find_map(|meta| meta.render_job_id.clone())
}

fn mcp_record(out: &Path, index: usize, name: &str, reply: &McpReply) -> (Value, bool) {
    let mut texts = Vec::new();
    let mut images = Vec::new();
    let mut image_errors = Vec::new();
    let mut image_index = 0usize;
    for block in &reply.content {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    texts.push(text.to_owned());
                }
            }
            Some("image") => {
                let mime = block
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .unwrap_or("image/png")
                    .to_owned();
                let Some(data) = block.get("data").and_then(Value::as_str) else {
                    image_errors.push("图片缺少 data".to_owned());
                    image_index += 1;
                    continue;
                };
                match STANDARD.decode(data) {
                    Ok(bytes) => {
                        let file = format!("{:03}-{}-{image_index}.png", index, safe_name(name));
                        match fs::write(out.join(&file), &bytes) {
                            Ok(()) => images.push(json!({"file": file, "mimeType": mime})),
                            Err(e) => image_errors.push(format!("写图片失败：{e}")),
                        }
                        image_index += 1;
                    }
                    Err(e) => {
                        image_errors.push(format!("图片 base64 解码失败：{e}"));
                        image_index += 1;
                    }
                }
            }
            _ => {}
        }
    }
    let mut record = Map::new();
    record.insert("tool".to_owned(), json!(reply.tool));
    record.insert("callId".to_owned(), json!(reply.call_id));
    record.insert("status".to_owned(), json!(reply.status));
    record.insert("content".to_owned(), Value::Array(reply.content.clone()));
    record.insert("data".to_owned(), text_value(&texts));
    record.insert("images".to_owned(), Value::Array(images));
    if !image_errors.is_empty() {
        record.insert("imageErrors".to_owned(), json!(image_errors));
    }
    (Value::Object(record), image_errors.is_empty())
}

fn text_value(texts: &[String]) -> Value {
    match texts.len() {
        0 => Value::Null,
        1 => parse_text(&texts[0]),
        _ => Value::Array(texts.iter().map(|text| parse_text(text)).collect()),
    }
}

fn parse_text(text: &str) -> Value {
    serde_json::from_str::<Value>(text).unwrap_or_else(|_| Value::String(text.to_owned()))
}

fn tool_failure_detail(outcome: &ToolOutcome, mcp: &Value) -> String {
    if let Some(data) = mcp.get("data") {
        let detail = match data {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        if !detail.trim().is_empty() {
            return one_line(&detail);
        }
    }
    match outcome {
        ToolOutcome::Ok => String::new(),
        ToolOutcome::Blocked { reason, .. } => one_line(reason),
        ToolOutcome::Failed { message } => one_line(message),
    }
}

fn turn_outcome(events: &[ChatEvent], turn_id: &str) -> Result<TurnOutcome> {
    events
        .iter()
        .rev()
        .find_map(|event| match (&event.turn_id, &event.body) {
            (Some(id), EventBody::TurnFinished { outcome, .. }) if id.as_str() == turn_id => {
                Some(outcome.clone())
            }
            _ => None,
        })
        .ok_or_else(|| format!("轮次 {turn_id} 没有结束事件").into())
}

fn reply_text(events: &[ChatEvent], turn_id: &str) -> String {
    events
        .iter()
        .filter_map(|event| {
            if event.turn_id.as_deref() != Some(turn_id) {
                return None;
            }
            match &event.body {
                EventBody::Reply { text } => Some(text.as_str()),
                _ => None,
            }
        })
        .collect::<String>()
}

fn outcome_desc(outcome: &TurnOutcome) -> String {
    match outcome {
        TurnOutcome::Completed => "completed".to_owned(),
        TurnOutcome::Stopped => "stopped".to_owned(),
        TurnOutcome::Failed { message } => format!("失败：{message}"),
    }
}

fn readings_len(studio: &Studio) -> Result<usize> {
    Ok(studio.readings.lock().map_err(|_| "MCP 观测锁失败")?.len())
}

fn readings_since(studio: &Studio, before: usize, tool: &str) -> Result<Vec<McpReply>> {
    let readings = studio.readings.lock().map_err(|_| "MCP 观测锁失败")?;
    if before > readings.len() {
        return Err("MCP 观测序号倒退".into());
    }
    Ok(readings[before..]
        .iter()
        .filter(|reply| reply.tool == tool)
        .cloned()
        .collect())
}

fn is_turn(data: &Value, cid: &str) -> bool {
    data.get("conversationId").and_then(Value::as_str) == Some(cid)
        && data.get("id").and_then(Value::as_str).is_some()
        && data.get("seq").and_then(Value::as_u64).is_some()
}

fn is_render_job(data: &Value) -> bool {
    data.get("id").and_then(Value::as_str).is_some()
        && data.get("projectId").is_some()
        && data.get("pageId").is_some()
        && data.get("state").is_some()
}

fn body_value(bytes: &[u8]) -> Value {
    if bytes.is_empty() {
        return Value::Null;
    }
    serde_json::from_slice(bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(bytes).into_owned()))
}

fn response_detail(data: &Value) -> String {
    if let Some(text) = data.get("error").and_then(Value::as_str) {
        return one_line(text);
    }
    if let Some(text) = data.get("message").and_then(Value::as_str) {
        return one_line(text);
    }
    one_line(&data.to_string())
}

fn step_identity(step: &Value) -> (&'static str, String) {
    if let Some(tool) = step.get("tool").and_then(Value::as_str) {
        ("tool", tool.to_owned())
    } else if step.get("http").is_some() {
        ("http", "http".to_owned())
    } else if step.get("waitImport").is_some() {
        ("waitImport", "waitImport".to_owned())
    } else if step.get("waitJob").is_some() {
        ("waitJob", "waitJob".to_owned())
    } else if step.get("waitRender").is_some() {
        ("waitRender", "waitRender".to_owned())
    } else if step.get("say").is_some() {
        ("say", "say".to_owned())
    } else {
        ("invalid", "invalid".to_owned())
    }
}

fn next_index(out: &Path) -> Result<usize> {
    let mut max = 0usize;
    for entry in fs::read_dir(out)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let digits: String = name.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            continue;
        }
        if let Ok(value) = digits.parse::<usize>() {
            max = max.max(value);
        }
    }
    Ok(max + 1)
}

fn write_summary(out: &Path, cid: &str, steps: &[Value]) -> Result {
    let lines: Vec<String> = steps.iter().map(Value::to_string).collect();
    let body = lines
        .iter()
        .map(|line| format!("    {line}"))
        .collect::<Vec<_>>()
        .join(",\n");
    let doc = format!(
        "{{\n  \"conversation\": {},\n  \"steps\": [\n{body}\n  ]\n}}\n",
        json!(cid)
    );
    fs::write(out.join("summary.json"), doc)?;
    Ok(())
}

fn safe_name(raw: &str) -> String {
    let name: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() {
        "step".to_owned()
    } else {
        name
    }
}

fn one_line(text: &str) -> String {
    let single: String = text
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    let trimmed = single.trim();
    if trimmed.chars().count() > 300 {
        let head: String = trimmed.chars().take(300).collect();
        format!("{head}…")
    } else {
        trimmed.to_owned()
    }
}

fn as_map(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned())
}
