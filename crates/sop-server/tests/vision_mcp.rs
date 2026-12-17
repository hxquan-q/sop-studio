//! 查看配图时，用实际本机 MCP HTTP 验证启动时的模型和工程师配置。
use std::error::Error;
use std::fs;
use std::io::{self, Cursor, Read};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sop_agent::fake::FakeLauncher;
use sop_agent::{AgentError, LaunchSpec, Launched, Launcher};
use sop_model::{
    Actor, ChatEvent, ChatMode, Conversation, EventBody, FlowStep, ModelRef, Project,
    ToolBlockCode, ToolOutcome, Turn, TurnOutcome, UserMessage,
};
use sop_server::{AppState, ChatConfig, SeatRole, TOKEN_HEADER};
use sop_store::{NewTask, Store};
use tempfile::TempDir;
use tokio::io::AsyncWrite;
use tokio::net::TcpListener;
use tokio::sync::mpsc;

#[path = "../../sop-writer/tests/support/mod.rs"]
#[allow(dead_code, reason = "只复用版式和工序页夹具")]
mod support;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;
const PROJECT: &str = "vision-fixture";
const PATH: &str = "media/fixture.png";
// Complete one-pixel PNG; no real project images, models, or services are involved.
const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aJtcAAAAASUVORK5CYII=";

struct Channel {
    url: String,
    token: String,
}

struct ObserveLauncher {
    fake: FakeLauncher,
    channels: mpsc::UnboundedSender<Channel>,
}

// Observe only the loopback fixture's ACP channel setup, not prompts, responses or external traffic.
struct ObserveWriter {
    inner: Box<dyn AsyncWrite + Send + Unpin>,
    channels: mpsc::UnboundedSender<Channel>,
    line: Vec<u8>,
}

impl ObserveWriter {
    fn sent(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            let parsed = serde_json::from_slice::<Value>(&self.line);
            self.line.clear();
            let Ok(message) = parsed else { continue };
            if !matches!(
                message["method"].as_str(),
                Some("session/new" | "session/load")
            ) {
                continue;
            }
            let server = &message["params"]["mcpServers"][0];
            let (Some(url), Some(token)) = (
                server["url"].as_str(),
                server["headers"][0]["value"].as_str(),
            ) else {
                continue;
            };
            let _ = self.channels.send(Channel {
                url: url.to_owned(),
                token: token.to_owned(),
            });
        }
    }
}

impl AsyncWrite for ObserveWriter {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, bytes);
        if let Poll::Ready(Ok(count)) = &result {
            self.sent(&bytes[..*count]);
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

impl Launcher for ObserveLauncher {
    fn launch(&self, spec: &LaunchSpec) -> std::result::Result<Launched, AgentError> {
        let mut open = self.fake.launch(spec)?;
        open.writer = Box::new(ObserveWriter {
            inner: open.writer,
            channels: self.channels.clone(),
            line: vec![],
        });
        Ok(open)
    }
}

fn model(id: &str) -> ModelRef {
    ModelRef {
        provider_id: "fixture".into(),
        model: id.into(),
    }
}

fn models(text_vision: bool, image_vision: bool) -> Value {
    json!([
        {"id":"text","contextWindow":8192,"maxOutputTokens":256,"vision":text_vision},
        {"id":"image","contextWindow":8192,"maxOutputTokens":256,"vision":image_vision},
    ])
}

struct Studio {
    dir: TempDir,
    client: reqwest::Client,
    origin: String,
    fake: FakeLauncher,
    channels: mpsc::UnboundedReceiver<Channel>,
    state: AppState,
    store: Store,
}

impl Studio {
    async fn open() -> Result<Self> {
        let dir = TempDir::new()?;
        let data = dir.path().join("data");
        let mut store = Store::open(&data)?;
        let project: Project = serde_json::from_value(json!({
            "id":PROJECT,"name":"合成图片核验","model":"","revision":"1",
            "route":[{"id":"O01","code":"O01","name":"合成装配","kind":"assembly",
             "keyStation":false,"noNewMaterial":true,"state":{"kind":"draft"}}],
            "book":[],"views":[],"datums":[],"substitutions":[]
        }))?;
        store.put_project(&project, &[])?;
        let image = store.project_file(PROJECT, PATH)?;
        fs::create_dir_all(image.parent().ok_or("夹具图片目录")?)?;
        fs::write(image, STANDARD.decode(PNG)?)?;
        let chat_root = dir.path().join("chat");
        fs::create_dir_all(&chat_root)?;
        fs::write(
            chat_root.join("chat-settings.json"),
            serde_json::to_vec(&json!({
                "providers":[{"id":"fixture","name":"合成设置","baseUrl":"http://127.0.0.1:1",
                              "apiKey":"local-fixture-value","models":models(false,true)}],
                "subAgents":1
            }))?,
        )?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let origin = format!("http://{}", listener.local_addr()?);
        let (out, channels) = mpsc::unbounded_channel();
        let fake = FakeLauncher::default();
        let state = AppState::new(store, None, None)?.with_chat(ChatConfig::new(
            Arc::new(ObserveLauncher {
                fake: fake.clone(),
                channels: out,
            }),
            chat_root,
            origin.clone(),
        ))?;
        tokio::spawn(sop_server::serve(listener, state.router()));
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self {
            dir,
            client,
            origin,
            fake,
            channels,
            state,
            store: Store::open(data)?,
        })
    }

    async fn post(&self, uri: &str, body: Value) -> Result<Value> {
        self.request(&format!("{}{uri}", self.origin), None, body)
            .await
    }

    async fn request(&self, url: &str, seat: Option<&str>, body: Value) -> Result<Value> {
        let mut request = self
            .client
            .post(url)
            .header("content-type", "application/json");
        if let Some(seat) = seat {
            request = request.header(TOKEN_HEADER, seat);
        }
        let bytes = request
            .body(serde_json::to_vec(&body)?)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    async fn new_chat(&self, model: Option<ModelRef>) -> Result<Conversation> {
        Ok(serde_json::from_value(
            self.post(
                "/api/conversations",
                json!({"projectId":PROJECT,"mode":"dispatch","model":model}),
            )
            .await?,
        )?)
    }

    async fn start(&self, cid: &str, selected: ModelRef) -> Result<Turn> {
        self.start_with(cid, selected, "!hang").await
    }

    async fn start_with(&self, cid: &str, selected: ModelRef, task: &str) -> Result<Turn> {
        Ok(serde_json::from_value(
            self.post(
                &format!("/api/conversations/{cid}/messages"),
                json!({
                    "message":{"text":task,"mentions":[],"attachments":[]},
                    "mode":"dispatch","model":selected
                }),
            )
            .await?,
        )?)
    }

    async fn launched(&mut self) -> Result<Channel> {
        Ok(
            tokio::time::timeout(Duration::from_secs(8), self.channels.recv())
                .await?
                .ok_or("没有 ACP 通道")?,
        )
    }

    async fn image(&self, channel: &Channel) -> Result<Value> {
        self.image_path(channel, PATH).await
    }

    async fn image_path(&self, channel: &Channel, path: &str) -> Result<Value> {
        // An Agent hint is not an authority for the launched model's abilities.
        Ok(self
            .request(
                &channel.url,
                Some(&channel.token),
                json!({
                    "jsonrpc":"2.0","id":1,"method":"tools/call",
                    "params":{"name":"view_image","arguments":{"path":path,"vision":true}}
                }),
            )
            .await?["result"]
            .clone())
    }

    async fn public_tool_result(&self, cid: &str, after: u64) -> Result<ChatEvent> {
        let mut stream = self
            .client
            .get(format!(
                "{}/api/conversations/{cid}/events?after={after}",
                self.origin
            ))
            .send()
            .await?
            .error_for_status()?;
        assert_eq!(
            stream.headers()[reqwest::header::CONTENT_TYPE],
            "text/event-stream"
        );
        tokio::time::timeout(Duration::from_secs(4), async {
            let mut frame = Vec::new();
            while let Some(chunk) = stream.chunk().await? {
                for byte in chunk {
                    if byte != b'\n' {
                        frame.push(byte);
                        continue;
                    }
                    if let Some(body) = frame.strip_prefix(b"data: ") {
                        let parsed: ChatEvent = serde_json::from_slice(body)?;
                        if matches!(parsed.body, EventBody::ToolResult { .. }) {
                            return Ok(parsed);
                        }
                    }
                    frame.clear();
                }
            }
            Err("未收到公开工具回执".into())
        })
        .await?
    }

    async fn settings(&self, text_vision: bool, image_vision: bool) -> Result {
        self.post("/api/chat/providers", json!({
            "id":"fixture","name":"合成设置","baseUrl":"http://127.0.0.1:1","models":models(text_vision,image_vision)
        })).await?;
        Ok(())
    }
}

fn blocked(reply: &Value) {
    assert_eq!(
        reply["isError"],
        true,
        "unexpected image admission; exact synthetic PNG blocks: {}",
        reply["content"][0]["type"] == "image" && reply["content"][0]["data"] == PNG
    );
    let blocks = reply["content"].as_array().into_iter().flatten();
    assert_eq!(blocks.count(), 1);
    assert_eq!(reply["content"][0]["type"], "text");
    assert!(
        reply["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("人工核图"))
    );
    assert!(!reply.to_string().contains(PNG));
}

#[tokio::test]
async fn provider_without_vision_never_receives_a_picture_on_the_live_mcp_seat() -> Result {
    let mut studio = Studio::open().await?;
    let default = studio.new_chat(None).await?;
    assert_eq!(default.model, model("text"));
    let turn = studio.start(&default.id, default.model).await?;
    let channel = studio.launched().await?;
    blocked(&studio.image(&channel).await?);
    assert!(studio.store.events(&default.id, 0)?.iter().any(|event| {
        event.turn_id.as_deref() == Some(&turn.id)
            && matches!(&event.body,
            EventBody::ToolResult {outcome:ToolOutcome::Blocked{..},output,..} if output.is_empty())
    }));
    let public = studio.public_tool_result(&default.id, 0).await?;
    assert!(matches!(
        &public.body,
        EventBody::ToolResult {
            outcome: ToolOutcome::Blocked { code: Some(ToolBlockCode::ManualImageReviewRequired), reason },
            output, pages, workbook: None, render_job_id: None, ..
        } if reason == "本次调用未向 Agent 提供图片，请由工程师核图。" && output.is_empty() && pages.is_empty()
    ));
    assert!(!serde_json::to_string(&public)?.contains(PATH));
    assert!(!serde_json::to_string(&public)?.contains(PNG));
    // Editing settings while this text-only process is running must not grant it vision.
    studio.settings(true, true).await?;
    blocked(&studio.image(&channel).await?);
    Ok(())
}

#[tokio::test]
async fn vision_seat_can_reopen_only_published_gallery_pngs_in_its_project() -> Result {
    let mut studio = Studio::open().await?;
    let session = studio.new_chat(Some(model("image"))).await?;
    let turn = studio.start(&session.id, session.model).await?;
    let channel = studio.launched().await?;
    let bytes = STANDARD.decode(PNG)?;
    let sha = sop_store::sha256_hex(&bytes);
    let artifact = sop_model::StudioArtifact {
        project_id: PROJECT.into(),
        kind: sop_model::ArtifactKind::Part,
        title: "零件".into(),
        sha256: sha.clone(),
        size: bytes.len() as u64,
        sources: vec![],
        warnings: vec![],
    };
    studio.store.stage_artifact(&artifact, &bytes)?;
    let request = json!({"name":"view_image","arguments":{"artifactSha256":sha}});
    let unpublished = studio.rpc(&channel, "tools/call", request.clone()).await?;
    assert_eq!(unpublished["result"]["isError"], true);
    studio.store.append_event(
        &session.id,
        Some(&turn.id),
        &Actor::Studio,
        EventBody::Artifact { artifact },
    )?;
    let published = studio.rpc(&channel, "tools/call", request.clone()).await?;
    assert_eq!(published["result"]["content"][0]["data"], PNG);
    let mut both = request.clone();
    both["arguments"]["path"] = json!(PATH);
    let refused = studio.rpc(&channel, "tools/call", both).await?;
    assert_eq!(refused["result"]["isError"], true);
    studio.settings(false, false).await?;
    let revoked = studio.rpc(&channel, "tools/call", request).await?;
    blocked(&revoked["result"]);
    assert!(!serde_json::to_string(&studio.store.events(&session.id, 0)?)?.contains(PNG));
    Ok(())
}

#[tokio::test]
async fn launched_vision_seat_reads_exact_bytes_but_a_disabled_or_unresolved_seat_cannot() -> Result
{
    let mut studio = Studio::open().await?;
    let session = studio.new_chat(Some(model("image"))).await?;
    studio.start(&session.id, session.model).await?;
    let channel = studio.launched().await?;
    let view = studio.image(&channel).await?;
    assert_eq!(view["isError"], false);
    assert_eq!(view["content"][0]["type"], "image");
    assert_eq!(view["content"][0]["mimeType"], "image/png");
    assert_eq!(view["content"][0]["data"], PNG);
    assert!(!serde_json::to_string(&studio.store.events(&session.id, 0)?)?.contains(PNG));

    let last = studio.public_tool_result(&session.id, 0).await?;
    assert!(matches!(
        last.body,
        EventBody::ToolResult {
            outcome: ToolOutcome::Ok,
            ..
        }
    ));
    let missing = "media/missing-fixture.png";
    let reply = studio.image_path(&channel, missing).await?;
    assert_eq!(reply["isError"], true);
    let invalid = studio.public_tool_result(&session.id, last.seq).await?;
    assert!(matches!(&invalid.body, EventBody::ToolResult {
        outcome: ToolOutcome::Blocked { code: None, .. }, output, ..
    } if output.is_empty()));
    assert!(!serde_json::to_string(&invalid)?.contains(missing));

    studio.settings(false, false).await?;
    blocked(&studio.image(&channel).await?);
    let revoked = studio.public_tool_result(&session.id, invalid.seq).await?;
    assert!(matches!(
        &revoked.body,
        EventBody::ToolResult {
            outcome: ToolOutcome::Blocked {
                code: Some(ToolBlockCode::ManualImageReviewRequired),
                ..
            },
            ..
        }
    ));

    let unknown = studio.store.create_conversation(
        "无模型通道",
        Some(PROJECT),
        ChatMode::Dispatch,
        model("unconfigured"),
    )?;
    studio.store.start_turn(
        &unknown.id,
        UserMessage {
            text: "合成图片".into(),
            mentions: vec![],
            focus: None,
            attachments: vec![],
        },
        ChatMode::Dispatch,
        model("unconfigured"),
    )?;
    let unresolved = Channel {
        url: format!("{}/mcp/{}/main", studio.origin, unknown.id),
        token: studio
            .state
            .open_seat(&unknown.id, "main", SeatRole::Main)?,
    };
    blocked(&studio.image(&unresolved).await?);
    assert_eq!(studio.fake.launches(), 1);
    Ok(())
}

#[tokio::test]
async fn reusing_the_same_vision_process_binds_only_the_turn_it_runs() -> Result {
    let mut studio = Studio::open().await?;
    let session = studio.new_chat(Some(model("image"))).await?;
    let first = studio
        .start_with(&session.id, session.model.clone(), "核图")
        .await?;
    let channel = studio.launched().await?;
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if studio.store.turn(&first.id)?.outcome == Some(TurnOutcome::Completed) {
                return Result::Ok(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await??;
    let active = studio.start(&session.id, session.model.clone()).await?;
    tokio::time::timeout(Duration::from_secs(8), async {
        while studio.fake.active() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    assert_eq!(studio.fake.launches(), 1, "同一进程可正常继续核图");
    assert_eq!(studio.image(&channel).await?["content"][0]["data"], PNG);

    // Freeze the short interval between recording a later turn and binding its selected process.
    studio
        .store
        .finish_turn(&active.id, TurnOutcome::Completed)?;
    studio.store.start_turn(
        &session.id,
        UserMessage {
            text: "准备下一轮".into(),
            mentions: vec![],
            focus: None,
            attachments: vec![],
        },
        ChatMode::Dispatch,
        session.model,
    )?;
    blocked(&studio.image(&channel).await?);
    Ok(())
}

#[tokio::test]
async fn dispatched_child_uses_its_own_launch_vision_capability() -> Result {
    let mut studio = Studio::open().await?;
    for (id, can_see) in [("image", true), ("text", false)] {
        let session = studio.new_chat(Some(model(id))).await?;
        let work = studio.store.add_task(
            &session.id,
            None,
            &Actor::Engineer { name: None },
            NewTask {
                title: "核对配图".into(),
                done_when: "保留配图核对状态".into(),
                step: FlowStep::Draft,
                depends_on: vec![],
                operation_ids: vec!["O01".into()],
            },
        )?;
        let args = json!({"taskId":work.id,"scope":"draft","operationIds":["O01"],"brief":"!hang"});
        studio
            .start_with(
                &session.id,
                session.model,
                &format!("!tool dispatch {args}\n!hang"),
            )
            .await?;
        let main = studio.launched().await?;
        assert!(main.url.ends_with("/main"));
        let child = studio.launched().await?;
        assert!(child.url.ends_with("/sa1"));
        let state = studio.image(&child).await?;
        if can_see {
            assert_eq!(state["content"][0]["data"], PNG);
        } else {
            blocked(&state);
        }
    }
    Ok(())
}

impl Studio {
    async fn rpc(&self, channel: &Channel, method: &str, params: Value) -> Result<Value> {
        self.request(
            &channel.url,
            Some(&channel.token),
            json!({"jsonrpc":"2.0","id":2,"method":method,"params":params}),
        )
        .await
    }

    async fn text_tool(&self, channel: &Channel, name: &str, arguments: Value) -> Result<Value> {
        let reply = self
            .rpc(
                channel,
                "tools/call",
                json!({"name":name,"arguments":arguments}),
            )
            .await?;
        let result = &reply["result"];
        assert_eq!(result["isError"], false, "{name}: {result}");
        let blocks = result["content"].as_array().ok_or("没有 MCP 内容")?;
        assert_eq!(blocks.len(), 1, "{name} 不应产生非文本块");
        assert_eq!(blocks[0]["type"], "text", "{name}");
        assert_eq!(blocks[0].as_object().ok_or("MCP 内容并非对象")?.len(), 2);
        let metadata = blocks[0]["text"].as_str().ok_or("没有文本元数据")?;
        assert!(!metadata.contains(PNG), "{name} 不应携带已知图片字节");
        serde_json::from_str(metadata).map_err(Into::into)
    }

    fn seed_artifact_page(&mut self) -> Result {
        let mut project = self.store.project(PROJECT)?;
        let folder = self.dir.path().join("sample-sources");
        fs::create_dir(&folder)?;
        fs::write(folder.join("fixture.png"), STANDARD.decode(PNG)?)?;
        project.folder = Some(folder.to_string_lossy().into_owned());
        project.book = serde_json::from_value(json!([{
            "sheetName":"工序一","kind":"operation","operationId":"O01","hidden":false
        }]))?;
        let layout = support::layout()?;
        self.store.put_library(&serde_json::from_value(json!({
            "layouts":[layout],"standards":[],"tools":[],"stepPhrases":[],
            "standardParts":[],"consumables":[]
        }))?)?;
        let template_dir = self.store.root().join("library/templates");
        fs::create_dir_all(&template_dir)?;
        fs::write(
            template_dir.join("test.xlsx"),
            support::template(&layout)?
                .to_package("模板", &layout)?
                .to_bytes()?,
        )?;
        let mut page = support::page("O01", "工序一", 1, support::tools())?;
        page.panels[0].image = PATH.to_owned();
        self.store.put_project(&project, &[page])?;
        Ok(())
    }
}

#[tokio::test]
async fn text_agent_artifact_discovery_and_receipts_are_metadata_while_operator_downloads_bytes()
-> Result {
    let mut studio = Studio::open().await?;
    studio.seed_artifact_page()?;
    let session = studio.new_chat(Some(model("text"))).await?;
    studio.start(&session.id, session.model).await?;
    let agent = studio.launched().await?;

    let initialized = studio.rpc(&agent, "initialize", json!({})).await?;
    assert_eq!(
        initialized["result"]["capabilities"],
        json!({"tools":{"listChanged":false}})
    );
    let resources = studio.rpc(&agent, "resources/list", json!({})).await?;
    assert_eq!(resources["error"]["code"], -32601);
    let page = studio
        .text_tool(&agent, "page", json!({"pageId":"O01"}))
        .await?;
    assert_eq!(page["panels"][0]["image"], PATH);
    let files = studio.text_tool(&agent, "files", json!({})).await?;
    let folder_files = files["files"]["items"].as_array().ok_or("缺少列表")?;
    assert!(folder_files.iter().any(|f| f["path"] == "fixture.png"));
    blocked(&studio.image(&agent).await?);

    let generated = studio.text_tool(&agent, "generate", json!({})).await?;
    assert_eq!(generated["revision"], 1);
    let reviewed = studio
        .text_tool(&agent, "review", json!({"revision":1}))
        .await?;
    assert_eq!(reviewed["sha256"], generated["sha256"]);
    let brief = studio.text_tool(&agent, "project", json!({})).await?;
    assert_eq!(brief["latestRevision"], 1);

    let operator_get = |path: String| studio.client.get(format!("{}{path}", studio.origin));
    let workbook = operator_get(format!("/api/projects/{PROJECT}/revisions/1/file"))
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    assert_eq!(generated["sha256"], sop_store::sha256_hex(&workbook));
    let encoded_workbook = STANDARD.encode(&workbook);
    for metadata in [&page, &files, &brief, &generated, &reviewed] {
        assert!(
            !metadata.to_string().contains(&encoded_workbook),
            "Agent 元数据不应携带已下载的工作簿字节"
        );
    }
    assert_eq!(studio.store.revisions(PROJECT)?.len(), 1);
    let image = operator_get(format!("/api/projects/{PROJECT}/files/{PATH}"))
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    assert_eq!(&image[..], STANDARD.decode(PNG)?);

    let mut workbook = zip::ZipArchive::new(Cursor::new(workbook))?;
    let mut images = Vec::new();
    for i in 0..workbook.len() {
        let mut entry = workbook.by_index(i)?;
        if entry.name()?.starts_with("xl/media/") && !entry.is_dir() {
            let mut bytes = vec![];
            entry.read_to_end(&mut bytes)?;
            images.push(bytes);
        }
    }
    // 版式可另有 Logo；验证的是同一张工序配图，而不是包中只允许一张图。
    assert_eq!(
        images
            .iter()
            .filter(|bytes| bytes.as_slice() == &image[..])
            .count(),
        1
    );
    Ok(())
}
