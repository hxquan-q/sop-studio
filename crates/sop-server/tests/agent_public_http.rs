//! 真实本机 HTTP + ACP 的确定性测试对端 + 真实 SolidCraft。没有外部模型或生产资料。

#[allow(dead_code, reason = "这里只复用合成 BOM 和真实上传表单")]
mod sample;

#[path = "sample/model_acceptance.rs"]
mod model_acceptance;
#[path = "sample/model_capture.rs"]
mod model_capture;

use model_acceptance::STEP_SHA;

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
    time::Duration,
};

use axum::body::to_bytes;
use reqwest::{Client, Method, Response, StatusCode, Url, header, redirect::Policy};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sop_agent::{AgentError, LaunchSpec, Launched, Launcher, fake::FakeLauncher};
use sop_model::{
    Actor, AnswerChoice, Attachment, ChatEvent, ChatMode, Conversation, EventBody, FieldRef,
    JobState, ModelRef, Page, PageWrite, Project, ReceiptSourceBinding, ReviewState,
    RevisionReceipt, SelectorRole, SignGate, TextSection, ToolOutcome, Turn, TurnOutcome,
    UserMessage, ViewSource, WorkbookArtifact, WriteState,
};
use sop_server::{AppState, ChatConfig, ConversationView, RenderJob};
use sop_store::{IngestRecord, Store, sha256_hex};
use tempfile::TempDir;
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpListener,
    sync::oneshot,
    time::{Instant, sleep, timeout},
};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;
const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
const STEP_TEXT: &str = "将支架放进工程师选定的安装位，并与本页配图核对";

/// 只记录测试 ACP 对端从真实 MCP 获得的结构化选择和可操作的拒绝次数；不改帧或存原始回包。
#[derive(Default)]
struct CadEvidence {
    selections: Vec<Value>,
    guided_refusals: usize,
    /// Agent 自主探索工具（查实例、试拍）的实际 MCP 回包。
    probes: Vec<Value>,
}

type CadReadings = Arc<Mutex<CadEvidence>>;

enum ObservedCall {
    Selection,
    Render,
    Probe,
}

struct CadObserver {
    line: Vec<u8>,
    calls: BTreeMap<String, ObservedCall>,
    readings: CadReadings,
}

impl CadObserver {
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
                let call = match update["title"].as_str() {
                    Some("mcp__studio__render_targets") => ObservedCall::Selection,
                    Some("mcp__studio__render") => ObservedCall::Render,
                    Some("mcp__studio__cad_properties" | "mcp__studio__cad_preview") => {
                        ObservedCall::Probe
                    }
                    _ => return,
                };
                self.calls.insert(id.to_owned(), call);
            }
            Some("tool_call_update")
                if let Some(call) = self.calls.remove(id)
                    && let Some(text) = update["content"][0]["content"]["text"].as_str()
                    && let Ok(mut readings) = self.readings.lock() =>
            {
                match call {
                    ObservedCall::Selection => {
                        if let Ok(reply) = serde_json::from_str::<Value>(text)
                            && let Some(selection) = reply.get("cadSelection")
                        {
                            readings.selections.push(selection.clone());
                        }
                    }
                    ObservedCall::Render
                        if update["status"] == "failed"
                            && text.contains("ask({cadSelection:")
                            && text.contains("render_targets") =>
                    {
                        readings.guided_refusals += 1;
                    }
                    ObservedCall::Render => {}
                    ObservedCall::Probe => {
                        if let Ok(reply) = serde_json::from_str::<Value>(text) {
                            readings.probes.push(reply);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Reader 和 writer 各持一份租约。退出时检查两者确实已被旧 Driver 释放。
struct Pipe<T> {
    inner: T,
    live: Arc<AtomicUsize>,
    observe: Option<CadObserver>,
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
    readings: CadReadings,
}

impl Launcher for TrackedLauncher {
    fn launch(&self, spec: &LaunchSpec) -> std::result::Result<Launched, AgentError> {
        let Launched {
            reader,
            writer,
            child,
        } = self.fake.launch(spec)?;
        let mut reader = Pipe::new(reader, &self.live);
        reader.observe = Some(CadObserver {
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
        readings: &CadReadings,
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
        // 不把服务任务留在测试客户端的 Tokio 上。只有独占运行时已销毁，
        // 它拥有的 Driver 和其他异步任务均已取消后，才通知客户端可重新开库。
        let owner = std::thread::Builder::new()
            .name("sop-test-service".into())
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
    fake: FakeLauncher,
    readings: CadReadings,
    solidcraft: PathBuf,
    root: PathBuf,
    origin: Url,
    conversation: String,
    model: ModelRef,
}

impl Studio {
    async fn stop(&mut self) -> Result {
        if let Some(runtime) = self.runtime.take() {
            runtime.stop().await?;
        }
        Ok(())
    }

    async fn reopen(&mut self) -> Result {
        let running = self.runtime.as_ref().ok_or("服务还没有打开")?;
        assert_eq!(
            running.live.load(Ordering::SeqCst),
            2,
            "必须先观察到旧 ACP 的两个连接端"
        );
        self.stop().await?;
        let service =
            Running::open(&self.root, &self.solidcraft, &self.fake, &self.readings).await?;
        self.origin = service.origin.clone();
        self.runtime = Some(service);
        Ok(())
    }

    async fn get(&self, path: &str) -> Result<Response> {
        Ok(self.client.get(self.origin.join(path)?).send().await?)
    }

    async fn read<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        Ok(serde_json::from_slice(
            &self.get(path).await?.error_for_status()?.bytes().await?,
        )?)
    }

    async fn post_response(&self, path: &str, body: Value) -> Result<Response> {
        Ok(self
            .client
            .request(Method::POST, self.origin.join(path)?)
            .header(header::ORIGIN, self.origin.origin().ascii_serialization())
            .header(header::CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(&body)?)
            .send()
            .await?)
    }

    async fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T> {
        let response = self.post_response(path, body).await?;
        let status = response.status();
        let bytes = response.bytes().await?;
        assert_eq!(
            status,
            StatusCode::OK,
            "{path}: {}",
            String::from_utf8_lossy(&bytes)
        );
        Ok(serde_json::from_slice(&bytes)?)
    }

    async fn create_conversation(&mut self) -> Result {
        let chat: Conversation = self
            .post(
                "/api/conversations",
                json!({"mode": "dispatch", "model": self.model}),
            )
            .await?;
        self.conversation = format!("/api/conversations/{}", chat.id);
        Ok(())
    }

    async fn attach(&self, name: &str, bytes: Vec<u8>) -> Result<Attachment> {
        let path = format!("{}/attachments", self.conversation);
        let (parts, body) = sample::form(&path, &[("file", Some(name), bytes)])?.into_parts();
        let response = self
            .client
            .post(self.origin.join(&path)?)
            .header(header::ORIGIN, self.origin.origin().ascii_serialization())
            .header(
                header::CONTENT_TYPE,
                parts.headers[header::CONTENT_TYPE].clone(),
            )
            .body(to_bytes(body, 1024 * 1024).await?.to_vec())
            .send()
            .await?;
        Ok(serde_json::from_slice(
            &response.error_for_status()?.bytes().await?,
        )?)
    }

    async fn send(&self, text: String, attachments: Vec<Attachment>) -> Result<Turn> {
        let message = UserMessage {
            text,
            mentions: Vec::new(),
            focus: None,
            attachments,
        };
        self.post(
            &format!("{}/messages", self.conversation),
            json!({"message": message, "mode": ChatMode::Dispatch, "model": self.model}),
        )
        .await
    }

    async fn view(&self) -> Result<ConversationView> {
        self.read(&self.conversation).await
    }

    /// 从实际界面消费的 SSE 公开投影读事件；重连用同一公开游标协议，不触发 Agent 调用。
    async fn events_until(
        &self,
        after: Option<u64>,
        done: impl Fn(&ChatEvent) -> bool,
    ) -> Result<Vec<ChatEvent>> {
        let mut request = self
            .client
            .get(self.origin.join(&format!("{}/events", self.conversation))?);
        if let Some(seq) = after {
            request = request.header("last-event-id", seq.to_string());
        }
        let mut response = request.send().await?.error_for_status()?;
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/event-stream"
        );
        let mut frame = Vec::new();
        let mut events = Vec::<ChatEvent>::new();
        while let Some(chunk) = response.chunk().await? {
            for byte in chunk {
                if byte != b'\n' {
                    frame.push(byte);
                    continue;
                }
                if let Some(body) = frame.strip_prefix(b"data: ") {
                    let event: ChatEvent = serde_json::from_slice(body)?;
                    let previous = events.last().map(|e| e.seq).or(after).unwrap_or(0);
                    assert_eq!(event.seq, previous + 1, "重连不能重发游标已读事件或漏事件");
                    let reached = done(&event);
                    events.push(event);
                    if reached {
                        return Ok(events);
                    }
                }
                frame.clear();
            }
        }
        Err("SSE 结束前没有收到指定事件".into())
    }

    async fn finish(&self, turn: &Turn) -> Result<Vec<ChatEvent>> {
        let events = self
            .events_until(None, |event| {
                event.turn_id.as_deref() == Some(&turn.id)
                    && matches!(event.body, EventBody::TurnFinished { .. })
            })
            .await?;
        assert!(matches!(
            events.last().map(|event| &event.body),
            Some(EventBody::TurnFinished {
                outcome: TurnOutcome::Completed,
                ..
            })
        ));
        Ok(events
            .into_iter()
            .filter(|event| {
                event.turn_id.as_deref() == Some(&turn.id)
                    || matches!(event.body, EventBody::Answer { .. })
            })
            .collect())
    }

    async fn cad_status(&self, scope: &Value) -> Result<Value> {
        let previous = self
            .readings
            .lock()
            .map_err(|_| "CAD状态探针锁失败")?
            .selections
            .len();
        self.tool("render_targets", scope.clone()).await?;
        let readings = self.readings.lock().map_err(|_| "CAD状态探针锁失败")?;
        assert_eq!(
            readings.selections.len(),
            previous + 1,
            "没有收到实际 MCP 的一份 CAD 状态"
        );
        Ok(readings.selections[previous].clone())
    }

    fn guided_refusals(&self) -> Result<usize> {
        Ok(self
            .readings
            .lock()
            .map_err(|_| "CAD状态探针锁失败")?
            .guided_refusals)
    }

    /// 只读探索工具：成功、绑定归档 STEP，不排图、不写页、不生成。返回实际 MCP 回包。
    async fn probe(&self, tool: &str, args: Value) -> Result<Value> {
        let previous = self
            .readings
            .lock()
            .map_err(|_| "CAD探索探针锁失败")?
            .probes
            .len();
        let (_, events) = self.tool(tool, args).await?;
        let EventBody::ToolResult {
            render_job_id,
            workbook,
            pages,
            ..
        } = successful_tool(&events, tool)?
        else {
            return Err("错误的工具回执类型".into());
        };
        assert!(
            render_job_id.is_none() && workbook.is_none() && pages.is_empty(),
            "{tool} 只能探索，不能排图、生成或写页"
        );
        assert!(
            !events
                .iter()
                .any(|event| matches!(event.body, EventBody::Job { .. })),
            "{tool} 不能产生后台作业"
        );
        let readings = self.readings.lock().map_err(|_| "CAD探索探针锁失败")?;
        assert_eq!(
            readings.probes.len(),
            previous + 1,
            "没有收到实际 MCP 的 {tool} 回包"
        );
        let reply = readings.probes[previous].clone();
        assert_ne!(
            reply["status"], "preparing",
            "{tool} 没有返回几何结果：{reply}"
        );
        assert_eq!(reply["stepSha256"], STEP_SHA, "{tool} 必须绑定归档 STEP");
        Ok(reply)
    }

    async fn tool(&self, tool: &str, args: Value) -> Result<(Turn, Vec<ChatEvent>)> {
        let turn = self
            .send(format!("!tool {tool} {args}"), Vec::new())
            .await?;
        let events = self.finish(&turn).await?;
        successful_tool(&events, tool)?;
        Ok((turn, events))
    }
}

fn tool_result<'a>(events: &'a [ChatEvent], name: &str) -> Result<&'a EventBody> {
    let call_id = events
        .iter()
        .find_map(|event| match &event.body {
            EventBody::ToolCall { tool, call_id, .. } if tool == name => Some(call_id),
            _ => None,
        })
        .ok_or_else(|| format!("没有实际工具调用：{name}"))?;
    events
        .iter()
        .find_map(|event| match &event.body {
            result @ EventBody::ToolResult { call_id: id, .. } if id == call_id => Some(result),
            _ => None,
        })
        .ok_or_else(|| format!("没有实际工具回执：{name}").into())
}

fn successful_tool<'a>(events: &'a [ChatEvent], name: &str) -> Result<&'a EventBody> {
    let result = tool_result(events, name)?;
    let EventBody::ToolResult { outcome, .. } = result else {
        return Err("错误的工具回执类型".into());
    };
    assert_eq!(*outcome, ToolOutcome::Ok, "{name}");
    Ok(result)
}

#[tokio::test]
#[ignore = "需要 SOP_PUBLIC_STEP 的公开原件及 SOP_SOLIDCRAFT 的仓库当前版本"]
async fn agent_asks_before_binding_a_repeated_step_part_and_exports_actual_xlsx() -> Result {
    run(false).await
}

#[tokio::test]
#[ignore = "需要 SOP_PUBLIC_STEP 的公开原件及 SOP_SOLIDCRAFT 的仓库当前版本"]
async fn unanswered_agent_question_resumes_after_restart_and_replay_is_read_only() -> Result {
    run(true).await
}

async fn run(restart: bool) -> Result {
    let solidcraft = PathBuf::from(env::var_os("SOP_SOLIDCRAFT").ok_or("缺少 SOP_SOLIDCRAFT")?)
        .canonicalize()?;
    sample::assert_solidcraft_pin(&solidcraft)?;
    let step = fs::read(env::var_os("SOP_PUBLIC_STEP").ok_or("缺少 SOP_PUBLIC_STEP")?)?;
    assert_eq!(sha256_hex(&step), STEP_SHA);
    let temp = TempDir::new()?;
    let chat = temp.path().join("chat");
    fs::create_dir(&chat)?;
    fs::write(
        chat.join("chat-settings.json"),
        serde_json::to_vec(&json!({
            "providers":[{"id":"local", "name":"协议夹具", "baseUrl":"http://127.0.0.1:1",
                "apiKey":"fixture-only", "models":[{"id":"fixture", "contextWindow":128000,"maxOutputTokens":4096,"vision":false}]}],
            "subAgents":1
        }))?,
    )?;
    let fake = FakeLauncher::default();
    let readings = Arc::new(Mutex::new(CadEvidence::default()));
    let runtime = Running::open(temp.path(), &solidcraft, &fake, &readings).await?;
    let origin = runtime.origin.clone();
    let client = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(90))
        .build()?;
    let mut studio = Studio {
        client,
        runtime: Some(runtime),
        solidcraft,
        fake,
        readings,
        root: temp.path().to_owned(),
        origin,
        conversation: String::new(),
        model: ModelRef {
            provider_id: "local".into(),
            model: "fixture".into(),
        },
    };
    let result = exercise(&mut studio, &temp, step, restart).await;
    let stopped = studio.stop().await;
    result?;
    stopped?;
    assert!(studio.fake.launches() > 0, "必须实际经过 ACP 连接");
    Ok(())
}

async fn exercise(studio: &mut Studio, temp: &TempDir, step: Vec<u8>, restart: bool) -> Result {
    studio.create_conversation().await?;
    let folder = temp.path().join("public-agent-workspace");
    let mut attachments = Vec::new();
    for (name, bytes) in [
        ("route.csv", sample::ROUTE.as_bytes().to_vec()),
        (
            "bom.xlsx",
            sample::bom_xlsx_with_drawing(Some("cylinder_twice"))?,
        ),
        ("public.step", step),
    ] {
        attachments.push(studio.attach(name, bytes).await?);
    }
    let ids: Vec<_> = attachments.iter().map(|item| &item.id).collect();
    let opening = studio
        .send(
            format!(
                "请用这些原件创建 SOP；项目路径：{}\n!tool open_folder {}",
                folder.display(),
                json!({"path": folder, "attachments": ids})
            ),
            attachments,
        )
        .await?;
    successful_tool(&studio.finish(&opening).await?, "open_folder")?;
    let pid = studio
        .view()
        .await?
        .conversation
        .project_id
        .ok_or("会话没有绑定已导入的项目")?;
    let project = format!("/api/projects/{pid}");
    let ingest = wait_ingest(studio, &project).await?;
    let archived_step = ingest
        .sources
        .iter()
        .find(|file| file.sha256 == STEP_SHA)
        .ok_or("找不到 STEP 归档摘要")?;
    assert!(ingest.allocations.is_empty());
    let candidates = &ingest.matches.lines[0].candidates;
    let [first, chosen] = candidates.as_slice() else {
        return Err("公开样件需要两个候选".into());
    };
    sample::assert_public_cylinders(first, chosen);

    let pages: Vec<Page> = studio.read(&format!("{project}/pages")).await?;
    let page = pages
        .iter()
        .find(|p| p.header.operation_code == "A01")
        .ok_or("缺 A01")?;
    let neighbor = pages
        .iter()
        .find(|p| p.header.operation_code == "A02")
        .ok_or("缺 A02")?;
    let page_uri = format!("{project}/pages/{}", page.id);
    let version = || {
        let observer = Store::open(temp.path().join("store"))?;
        Ok::<_, Box<dyn Error>>(observer.versioned_page(&pid, &page.id)?.version)
    };
    let reason = json!({"kind":"engineer","reference":"合成验收明确指示 A01 只装一件"});
    studio.tool("draft_operation", json!({
        "pageId": page.id, "baseVersion": version()?, "kind": "assembly",
        "noNewMaterial": false, "materials":[{"kind":"bom","bomRow":2,"quantity":{"kind":"count","value":1},"basis":reason}],
        "rationale":"先分配一件，装配位置有两个候选，不能猜实例", "sources":[reason]
    })).await?;
    let scope = json!({"pageId":page.id,"materialSeq":1});
    assert_eq!(studio.cad_status(&scope).await?, Value::Null);
    let mut canonical = [first.occurrence_id.clone(), chosen.occurrence_id.clone()];
    canonical.sort_unstable();

    // 普通模型问题允许引用 CAD，但即使工程师选择该文本，也不是结构化选件授权。
    let (_, generic) = studio
        .tool(
            "ask",
            json!({
                "question":"先核对第一个候选？",
                "options":[{"label":format!("STEP 实例 {}", canonical[0]),
                    "sources":[{"kind":"cad","reference":canonical[0]}]}]
            }),
        )
        .await?;
    let generic_id = generic
        .iter()
        .find_map(|e| match &e.body {
            EventBody::Ask {
                question_id,
                cad_selection: None,
                ..
            } if matches!(e.actor, Actor::Agent { .. }) => Some(question_id),
            _ => None,
        })
        .ok_or("普通问题不应有结构化选件范围")?;
    let ordinary: Turn = studio
        .post(
            &format!("{}/questions/{generic_id}/answer", studio.conversation),
            json!({"answer":{"kind":"choice","index":0}}),
        )
        .await?;
    studio.finish(&ordinary).await?;
    assert_eq!(studio.cad_status(&scope).await?, Value::Null);
    let custom = json!({"cadSelection":scope,"options":[{"label":canonical[0]}]});
    let invalid_ask = studio
        .send(format!("!tool ask {custom}"), Vec::new())
        .await?;
    let refused = studio.finish(&invalid_ask).await?;
    assert!(matches!(
        tool_result(&refused, "ask")?,
        EventBody::ToolResult {
            outcome: ToolOutcome::Blocked { .. },
            ..
        }
    ));
    assert!(
        !refused
            .iter()
            .any(|event| matches!(event.body, EventBody::Ask { .. }))
    );

    let review_uri = format!("{project}/review");
    let jobs_uri = format!("/api/renders?projectId={pid}");
    // 2/4 是归档的真实候选，不是不存在的 ID；普通问答也不能让模型先用它出图。
    assert_agent_render_stays_blocked(
        studio,
        &page_uri,
        &review_uri,
        &jobs_uri,
        &page.id,
        &canonical[0],
    )
    .await?;

    // 选件确认前，Agent 可自主查实例、试拍视角来比较候选；这些都不挂图、不确认选件。
    let page_before: Page = studio.read(&page_uri).await?;
    studio
        .probe("cad_properties", json!({"occurrence":canonical[1]}))
        .await?;
    let preview = studio
        .probe(
            "cad_preview",
            json!({
                "purpose":"localAssembly","direction":"top",
                "intent":"比较候选装配位","focus":[{"occurrence":canonical[1]}]
            }),
        )
        .await?;
    // 夹具模型未启用读图：只给几何元数据，要求人工核图，不伪装看过图片。
    assert_eq!(preview["manualImageReviewRequired"], true);
    assert_eq!(preview["image"], json!({"width":1024,"height":768}));
    assert_eq!(preview["camera"]["projection"], "orthographic");
    for point in ["eye", "target", "up"] {
        let xyz = preview["camera"][point]
            .as_array()
            .ok_or("试拍缺少实际相机")?;
        assert!(xyz.len() == 3 && xyz.iter().all(|v| v.as_f64().is_some_and(f64::is_finite)));
    }
    assert_eq!(preview["focus"][0]["occurrence"], canonical[1].as_str());
    // 拾取锚点只能落在焦点件自身或其子件上；精确命中必须是其中一个锚点。
    let anchors = preview["anchors"]
        .as_array()
        .ok_or("试拍缺少拾取锚点列表")?;
    let under = format!("{}/", canonical[1]);
    assert!(anchors.iter().all(|anchor| {
        anchor["occurrence"]
            .as_str()
            .is_some_and(|path| path == canonical[1] || path.starts_with(&under))
    }));
    let hit = &preview["focus"][0]["surfaceHit"];
    assert!(hit.is_null() || anchors.iter().any(|anchor| anchor["point"] == hit["point"]));
    let reuse = &preview["reuse"];
    assert_eq!(reuse["direction"], "top");
    assert_eq!(reuse["focus"], json!([{"occurrence":canonical[1]}]));
    assert_eq!(reuse["framing"]["target"], preview["camera"]["target"]);
    assert!(reuse.get("slot").is_none() && reuse.get("pageId").is_none());
    assert!(
        studio.read::<Vec<RenderJob>>(&jobs_uri).await?.is_empty(),
        "试拍不能留下出图作业"
    );
    assert_eq!(studio.read::<Page>(&page_uri).await?, page_before);
    assert_waiting(studio, &page_uri, &review_uri).await?;
    assert_eq!(
        studio.cad_status(&scope).await?,
        Value::Null,
        "试拍过的实例不等于工程师已指认"
    );
    // 试拍过同一实例后，正式出图仍须先由工程师指认。
    assert_agent_render_stays_blocked(
        studio,
        &page_uri,
        &review_uri,
        &jobs_uri,
        &page.id,
        &canonical[1],
    )
    .await?;

    let (ask_turn, asked) = studio.tool("ask", json!({"cadSelection":scope})).await?;
    let (ask_seq, question_id, choice_scope, labels) = asked
        .iter()
        .find_map(|e| match &e.body {
            EventBody::Ask {
                question_id,
                options,
                cad_selection: Some(scope),
                ..
            } if e.actor == Actor::Studio => Some((e.seq, question_id, scope, options)),
            _ => None,
        })
        .ok_or("真实 Agent 的 ask 未产生 Studio 规范候选")?;
    assert_eq!(choice_scope.project_id, pid);
    assert_eq!(choice_scope.operation_id, page.operation_id);
    assert_eq!(choice_scope.page_id, page.id);
    assert_eq!((choice_scope.material_seq, choice_scope.bom_row), (1, 2));
    assert_eq!(choice_scope.step_sha256, STEP_SHA);
    let bom_evidence = (
        &ingest.bom[0],
        ingest.bom_source.as_ref().map(|source| &source.sha256),
    );
    assert_eq!(
        choice_scope.bom_evidence_sha256,
        sha256_hex(&serde_json::to_vec(&bom_evidence)?)
    );
    assert_eq!(choice_scope.occurrences, canonical);
    assert_eq!(
        labels
            .iter()
            .map(|option| option.label.clone())
            .collect::<Vec<_>>(),
        canonical
            .iter()
            .map(|occurrence| format!("STEP 实例 {occurrence}"))
            .collect::<Vec<_>>()
    );
    assert!(labels.iter().all(|option| option.sources.is_empty()));
    assert_waiting(studio, &page_uri, &review_uri).await?;
    let ask_end = asked.last().ok_or("没有提问轮结束事件")?.seq;
    let before_launches = studio.fake.launches();
    if restart {
        // 关闭实际监听与运行时，重用磁盘项目、对话和测试对端保存的 ACP 会话。
        studio.reopen().await?;
        assert_eq!(
            studio.view().await?.conversation.project_id.as_deref(),
            Some(pid.as_str())
        );
        assert_eq!(
            studio.view().await?.turns.last().map(|t| t.id.as_str()),
            Some(ask_turn.id.as_str())
        );
        let replay = studio
            .events_until(Some(ask_seq - 1), |event| event.seq == ask_end)
            .await?;
        assert_eq!(
            replay,
            asked
                .iter()
                .filter(|e| e.seq >= ask_seq)
                .cloned()
                .collect::<Vec<_>>(),
            "重启后只有原提问，不能造一个新的提问或提前出图"
        );
        assert_waiting(studio, &page_uri, &review_uri).await?;
    }
    let answer_uri = format!("{}/questions/{question_id}/answer", studio.conversation);
    let choice = json!({"answer":{"kind":"choice","index":1}});
    let neighbor_chat: Conversation = studio.post("/api/conversations", json!({
        "projectId":pid,"title":"同项目的另一条正常对话","mode":"dispatch","model":studio.model
    })).await?;
    assert_eq!(
        studio
            .post_response(
                &format!(
                    "/api/conversations/{}/questions/{question_id}/answer",
                    neighbor_chat.id
                ),
                choice.clone()
            )
            .await?
            .status(),
        StatusCode::NOT_FOUND
    );
    let wrong: ConversationView = studio
        .read(&format!("/api/conversations/{}", neighbor_chat.id))
        .await?;
    assert!(wrong.turns.is_empty());
    assert_eq!(
        studio
            .post_response(&answer_uri, json!({"answer":{"kind":"choice","index":2}}))
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        studio.cad_status(&scope).await?,
        Value::Null,
        "别的对话或无效索引不会写入确认"
    );
    assert_waiting(studio, &page_uri, &review_uri).await?;
    let answer_turn: Turn = studio.post(&answer_uri, choice.clone()).await?;
    let answer_events = studio.finish(&answer_turn).await?;
    if restart {
        assert!(
            studio.fake.launches() > before_launches,
            "必须有新 ACP 连接而不是沿用内存中的旧运行时"
        );
        assert!(
            studio.fake.loads() > 0,
            "支持的 ACP session/load 应恢复会话"
        );
        let turns = studio.view().await?.turns;
        // 模拟答复已保存、客户端没收到回执而普通重发。同一个问题不能再开一轮。
        assert_eq!(
            studio.post_response(&answer_uri, choice).await?.status(),
            StatusCode::CONFLICT
        );
        assert_eq!(studio.view().await?.turns, turns);
        assert_waiting(studio, &page_uri, &review_uri).await?;
    }
    assert!(answer_events.iter().any(|event| matches!(&event.body,
        EventBody::Answer { question_id: id, answer: AnswerChoice::Choice { index: 1 } } if id == question_id)));
    assert!(answer_events.iter().any(|event| matches!(&event.body,
        EventBody::TurnStarted { message, .. } if message.text.contains(&labels[1].label))));
    // 用真实 MCP 回执中的规范实例，而不是模型的普通选项或一段用户文本。
    let proof = studio.cad_status(&scope).await?;
    assert_eq!(
        proof,
        json!({"questionId":question_id,"occurrence":canonical[1]})
    );
    let selected = proof["occurrence"].as_str().ok_or("正式回执没有确认实例")?;
    // 已确认 2/5 不等于准许同一 BOM 的任意实例；尝试旧候选也不能写挂图。
    assert_agent_render_stays_blocked(
        studio,
        &page_uri,
        &review_uri,
        &jobs_uri,
        &page.id,
        &canonical[0],
    )
    .await?;
    let answer_citation = format!("工程师回答 {question_id}：{selected}");
    let (step_turn, _) = studio.tool("write_page", json!({
        "pageId":page.id,"baseVersion":version()?,
        "cells":[{"target":{"kind":"text","section":"steps","index":0},"value":STEP_TEXT,
            "rationale":"区分实际装配位","sources":[{"kind":"engineer","reference":answer_citation}]}]
    })).await?;
    let step_writes: Vec<PageWrite> = studio
        .read(&format!("/api/turns/{}/writes", step_turn.id))
        .await?;
    assert!(step_writes.iter().any(|write| {
        write.page_id == page.id
            && matches!(
                write.target,
                FieldRef::Text {
                    section: TextSection::Steps,
                    index: Some(0)
                }
            )
            && write.after == STEP_TEXT
            && write.state == WriteState::Draft
            && write.sources.iter().any(|s| s.reference == answer_citation)
    }));

    // 同一条验收链覆盖显式白模和无参照单件的默认白模。
    let mut order = json!({
        "purpose":"localAssembly","direction":"top","side":"front","slot":0,
        "intent":"只核对工程师指认的装配位","focus":[{"occurrence":selected}]
    });
    if !restart {
        order["style"] = json!("whiteModel");
    }
    let (render_turn, trace) = studio
        .tool("render", json!({"pageId":page.id,"order":order}))
        .await?;
    let EventBody::ToolResult {
        render_job_id: Some(job),
        ..
    } = successful_tool(&trace, "render")?
    else {
        return Err("出图回执没有作业编号".into());
    };
    let at = |expected| {
        trace.iter().position(|e| {
            matches!(&e.body,
        EventBody::Job { job_id, state, .. } if job_id == job && *state == expected)
        })
    };
    let (Some(running), Some(done)) = (at(JobState::Running), at(JobState::Completed)) else {
        return Err("未看到同一真实出图作业从运行到完成".into());
    };
    assert!(running < done);
    assert_eq!(
        studio
            .read::<Vec<RenderJob>>(&jobs_uri)
            .await?
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<Vec<_>>(),
        [job],
        "只有被工程师明确指认的实例能创建一份出图作业"
    );
    let output: Page = studio.read(&page_uri).await?;
    let [panel] = output.panels.as_slice() else {
        return Err("目标工序必须恰好一张图".into());
    };
    let product: Project = studio.read(&project).await?;
    let view = product
        .views
        .iter()
        .find(|view| view.id == panel.view_id)
        .ok_or("视图未挂到工序")?;
    let ViewSource::Cad { recipe } = &view.source else {
        return Err("图不是实际 CAD 配方".into());
    };
    assert_eq!(recipe.style.is_none(), restart);
    assert_eq!(
        recipe
            .selectors
            .iter()
            .filter(|s| s.role == SelectorRole::Focus)
            .map(|s| s.occurrence_path.as_str())
            .collect::<Vec<_>>(),
        [selected]
    );
    let writes: Vec<PageWrite> = studio
        .read(&format!("/api/turns/{}/writes", render_turn.id))
        .await?;
    assert!(writes.iter().any(|write| {
        write.page_id == page.id
            && matches!(&write.target, FieldRef::Panel { id } if *id == panel.id)
            && write.after == panel.image
            && write.state == WriteState::Draft
            && write.sources.iter().any(|s| s.reference == selected)
            && write.sources.iter().any(|s| {
                s.reference == archived_step.path
                    && s.note.as_deref() == Some(&format!("SHA-256 {STEP_SHA}"))
            })
    }));
    let png = studio
        .get(&format!("{project}/files/{}", panel.image))
        .await?
        .error_for_status()?;
    assert_eq!(png.headers()[header::CONTENT_TYPE], "image/png");
    let png = png.bytes().await?;
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n") && png.len() > 1024);
    let neighbor_after: Page = studio
        .read(&format!("{project}/pages/{}", neighbor.id))
        .await?;
    assert_eq!(neighbor_after, *neighbor);

    let (_, generated) = studio.tool("generate", json!({})).await?;
    let EventBody::ToolResult {
        workbook: Some(artifact),
        ..
    } = successful_tool(&generated, "generate")?
    else {
        return Err("Agent 的生成事件未附上可下载的工作簿回执".into());
    };
    let WorkbookArtifact {
        project_id,
        revision,
        sha256,
    } = artifact;
    assert_eq!((project_id, *revision), (&pid, 1));
    let file = studio
        .get(&format!("{project}/revisions/{revision}/file"))
        .await?
        .error_for_status()?;
    assert_eq!(file.headers()[header::CONTENT_TYPE], XLSX);
    let xlsx = file.bytes().await?;
    assert_eq!(*sha256, sha256_hex(&xlsx));
    let review: ReviewState = studio.read(&format!("{project}/review")).await?;
    assert_eq!(
        review.gates[0].gate,
        SignGate::Draft,
        "没有人工确认不得当放行版"
    );
    assert!(review.history.signatures.is_empty());
    assert_eq!(output.steps, [STEP_TEXT]);
    let receipt: RevisionReceipt = studio
        .read(&format!("{project}/revisions/{revision}/receipt"))
        .await?;
    assert_eq!(receipt.source_binding, ReceiptSourceBinding::NotRecorded);
    model_acceptance::check(
        &product,
        [&output, &neighbor_after],
        &review,
        &receipt,
        &xlsx,
        &png,
    )?;
    let proof = temp.path().join("model-proof");
    let port = studio.origin.port().ok_or("缺少本机服务端口")?;
    model_capture::collect(port, &pid, &proof).await?;
    assert_eq!(fs::read_dir(&proof)?.count(), 6);
    let snapshot: Project = serde_json::from_slice(&fs::read(proof.join("project.json"))?)?;
    assert_eq!(snapshot.id, pid);
    assert!(snapshot.folder.is_none());
    assert_eq!(fs::read(proof.join("r1.xlsx"))?, xlsx);
    assert_eq!(fs::read(proof.join("figure.png"))?, png);
    assert!(model_capture::collect(port, &pid, &proof).await.is_err());
    let mut stale = review.clone();
    stale.workbook_freshness.as_mut().ok_or("缺少修订核验")?[0].state =
        sop_model::WorkbookFreshness::Stale;
    assert!(
        model_acceptance::check(
            &product,
            [&output, &neighbor_after],
            &stale,
            &receipt,
            &xlsx,
            &png
        )
        .is_err(),
        "旧版文件不能证明当前项目输出"
    );
    if restart {
        let end = generated.last().ok_or("没有生成轮结束事件")?.seq;
        let replay = studio
            .events_until(Some(ask_end), |event| event.seq == end)
            .await?;
        let again = studio
            .events_until(Some(ask_end), |event| event.seq == end)
            .await?;
        assert_eq!(replay, again, "客户端两次重连只重读同一批公开事件");
        assert_eq!(
            replay
                .iter()
                .filter(|e| matches!(&e.body,
            EventBody::Answer { question_id: id, .. } if id == question_id))
                .count(),
            1
        );
        assert_eq!(
            replay
                .iter()
                .filter(|e| matches!(
                    &e.body,
                    EventBody::ToolResult {
                        render_job_id: Some(_),
                        ..
                    }
                ))
                .count(),
            1
        );
        assert_eq!(
            replay
                .iter()
                .filter(|e| matches!(
                    &e.body,
                    EventBody::ToolResult {
                        workbook: Some(_),
                        ..
                    }
                ))
                .count(),
            1
        );
        assert_eq!(studio.read::<Page>(&page_uri).await?, output);
        assert_eq!(studio.read::<ReviewState>(&review_uri).await?, review);
        // 再重开服务，从持久归档而不是运行中的图片缓存复核同一份 R1。
        let turns = studio.view().await?.turns;
        studio.reopen().await?;
        assert_eq!(studio.view().await?.turns, turns);
        assert_eq!(
            studio
                .events_until(Some(ask_end), |event| event.seq == end)
                .await?,
            replay
        );
        assert_eq!(studio.read::<Page>(&page_uri).await?, output);
        assert_eq!(
            studio
                .read::<Vec<PageWrite>>(&format!("/api/turns/{}/writes", step_turn.id))
                .await?,
            step_writes
        );
        assert_eq!(
            studio
                .read::<Vec<PageWrite>>(&format!("/api/turns/{}/writes", render_turn.id))
                .await?,
            writes
        );
        let after: ReviewState = studio.read(&review_uri).await?;
        assert_eq!(after.history.revisions.len(), 1);
        assert_eq!(after, review);
        assert_eq!(
            studio
                .read::<RevisionReceipt>(&format!("{project}/revisions/1/receipt"))
                .await?,
            receipt
        );
        assert_eq!(
            studio
                .get(&format!("{project}/revisions/1/file"))
                .await?
                .error_for_status()?
                .bytes()
                .await?,
            xlsx
        );
        assert_eq!(
            studio
                .get(&format!("{project}/revisions/2/file"))
                .await?
                .status(),
            StatusCode::NOT_FOUND
        );
        eprintln!(
            "restart: one saved answer, figure job and workbook receipt; replay twice left draft R1 intact"
        );
    }
    eprintln!(
        "confirmed candidate {selected}: A01/O4 PNG {}; XLSX {}",
        sha256_hex(&png),
        sha256
    );
    Ok(())
}

/// 从受支持的 Agent 入口发送可解析的实际候选，再独立观察公共 API 没发生写入。
async fn assert_agent_render_stays_blocked(
    studio: &Studio,
    page_uri: &str,
    review_uri: &str,
    jobs_uri: &str,
    page_id: &str,
    occurrence: &str,
) -> Result {
    let before: Page = studio.read(page_uri).await?;
    let previous_guidance = studio.guided_refusals()?;
    let args = json!({"pageId":page_id,"order":{
        "purpose":"localAssembly","style":"whiteModel","direction":"top","side":"front","slot":0,
        "intent":"核对实际存在的圆柱装配位","focus":[{"occurrence":occurrence}]
    }});
    let turn = studio
        .send(format!("!tool render {args}"), Vec::new())
        .await?;
    let events = studio.finish(&turn).await?;
    let EventBody::ToolResult {
        outcome,
        render_job_id,
        workbook,
        pages,
        ..
    } = tool_result(&events, "render")?
    else {
        return Err("没有可识别的出图回执".into());
    };
    let jobs: Vec<RenderJob> = studio.read(jobs_uri).await?;
    let writes: Vec<PageWrite> = studio
        .read(&format!("/api/turns/{}/writes", turn.id))
        .await?;
    let after: Page = studio.read(page_uri).await?;
    assert!(
        matches!(outcome, ToolOutcome::Blocked { .. })
            && render_job_id.is_none()
            && workbook.is_none()
            && pages.is_empty(),
        "不能为未指认的真实实例 {occurrence} 排图：outcome={outcome:?}, queued={}, jobs={}, panels={}, writes={}",
        render_job_id.is_some(),
        jobs.len(),
        after.panels.len(),
        writes.len(),
    );
    // 公开事件故意不给原始工具错误；Agent 必须从实际 MCP 拒绝中得到下一步。
    assert_eq!(
        studio.guided_refusals()?,
        previous_guidance + 1,
        "Agent 的实际工具回执应说明先指认，再读取规范实例"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event.body, EventBody::Job { .. }))
    );
    assert!(jobs.is_empty());
    assert!(writes.is_empty());
    assert_eq!(after, before);
    assert_waiting(studio, page_uri, review_uri).await
}

async fn assert_waiting(studio: &Studio, page: &str, review: &str) -> Result {
    assert!(
        studio.read::<Page>(page).await?.panels.is_empty(),
        "未回答时不能先放图"
    );
    assert!(
        studio
            .read::<ReviewState>(review)
            .await?
            .history
            .revisions
            .is_empty(),
        "未回答时不能先生成工作簿"
    );
    Ok(())
}

async fn wait_ingest(studio: &Studio, path: &str) -> Result<IngestRecord> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let response = studio.get(&format!("{path}/ingest")).await?;
        if response.status() == StatusCode::OK {
            return Ok(serde_json::from_slice(&response.bytes().await?)?);
        }
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        if Instant::now() >= deadline {
            return Err("没有生成真实 STEP 导入记录".into());
        }
        sleep(Duration::from_millis(100)).await;
    }
}
