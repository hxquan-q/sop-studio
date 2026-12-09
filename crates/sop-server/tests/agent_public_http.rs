//! 真实本机 HTTP + ACP 的确定性测试对端 + 真实 SolidCraft。没有外部模型或生产资料。

#[allow(dead_code, reason = "这里只复用合成 BOM 和真实上传表单")]
mod sample;

use std::{env, error::Error, fs, path::PathBuf, sync::Arc, time::Duration};

use axum::body::to_bytes;
use reqwest::{Client, Method, Response, StatusCode, Url, header, redirect::Policy};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sop_agent::fake::FakeLauncher;
use sop_model::{
    AnswerChoice, Attachment, ChatEvent, ChatMode, Conversation, EventBody, FieldRef, JobState,
    ModelRef, Page, PageWrite, Project, ReceiptSourceBinding, ReceiptWorkbook, ReviewState,
    RevisionReceipt, SelectorRole, ShapeKind, SignGate, TextSection, ToolOutcome, Turn,
    TurnOutcome, UserMessage, ViewSource, WorkbookArtifact, WriteState,
};
use sop_server::{AppState, ChatConfig, ConversationView, serve};
use sop_store::{IngestRecord, Store, sha256_hex};
use sop_writer::{
    BookView, SourceBook,
    drawing::Drawing,
    package::{parse_rels, rels_path, resolve_target},
};
use tempfile::TempDir;
use tokio::{
    net::TcpListener,
    time::{Instant, sleep},
};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;
const STEP_SHA: &str = "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870";
const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
const STEP_TEXT: &str = "将支架放进工程师选定的安装位，并与本页配图核对";

struct Studio {
    client: Client,
    origin: Url,
    conversation: String,
    model: ModelRef,
}

impl Studio {
    async fn get(&self, path: &str) -> Result<Response> {
        Ok(self.client.get(self.origin.join(path)?).send().await?)
    }

    async fn read<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        Ok(serde_json::from_slice(
            &self.get(path).await?.error_for_status()?.bytes().await?,
        )?)
    }

    async fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T> {
        let response = self
            .client
            .request(Method::POST, self.origin.join(path)?)
            .header(header::ORIGIN, self.origin.origin().ascii_serialization())
            .header(header::CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(&body)?)
            .send()
            .await?;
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

    /// 从实际界面消费的 SSE 公开投影读取事件，不解析已屏蔽的工具原文或内部参数。
    async fn finish(&self, turn: &Turn) -> Result<Vec<ChatEvent>> {
        let mut response = self
            .get(&format!("{}/events", self.conversation))
            .await?
            .error_for_status()?;
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/event-stream"
        );
        let mut frame = Vec::new();
        let mut events = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            for byte in chunk {
                if byte != b'\n' {
                    frame.push(byte);
                    continue;
                }
                if let Some(body) = frame.strip_prefix(b"data: ") {
                    let event: ChatEvent = serde_json::from_slice(body)?;
                    if event.turn_id.as_deref() == Some(&turn.id)
                        || matches!(event.body, EventBody::Answer { .. })
                    {
                        let finished = match &event.body {
                            EventBody::TurnFinished { outcome, .. } => {
                                assert_eq!(*outcome, TurnOutcome::Completed);
                                true
                            }
                            _ => false,
                        };
                        events.push(event);
                        if finished {
                            return Ok(events);
                        }
                    }
                }
                frame.clear();
            }
        }
        Err(format!("事件流没收到第 {} 轮的结束卡片", turn.seq).into())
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

fn successful_tool<'a>(events: &'a [ChatEvent], name: &str) -> Result<&'a EventBody> {
    let call_id = events
        .iter()
        .find_map(|event| match &event.body {
            EventBody::ToolCall { tool, call_id, .. } if tool == name => Some(call_id),
            _ => None,
        })
        .ok_or_else(|| format!("没有实际工具调用：{name}"))?;
    let result = events
        .iter()
        .find_map(|event| match &event.body {
            result @ EventBody::ToolResult { call_id: id, .. } if id == call_id => Some(result),
            _ => None,
        })
        .ok_or_else(|| format!("没有实际工具回执：{name}"))?;
    let EventBody::ToolResult { outcome, .. } = result else {
        return Err("错误的工具回执类型".into());
    };
    assert_eq!(*outcome, ToolOutcome::Ok, "{name}");
    Ok(result)
}

#[tokio::test]
#[ignore = "需要 SOP_PUBLIC_STEP 的公开原件及 SOP_SOLIDCRAFT 的仓库当前版本"]
async fn agent_asks_before_binding_a_repeated_step_part_and_exports_actual_xlsx() -> Result {
    let solidcraft = PathBuf::from(env::var_os("SOP_SOLIDCRAFT").ok_or("缺少 SOP_SOLIDCRAFT")?)
        .canonicalize()?;
    let version = sop_ingest::SolidCraft::new(&solidcraft).version()?;
    let manifest: Value = serde_json::from_str(include_str!("../../../scripts/sidecars.json"))?;
    let pin = manifest["x86_64-pc-windows-msvc"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["name"] == "solidcraft-cli"))
        .and_then(|item| item["version"].as_str())
        .ok_or("缺少当前 SolidCraft 固定版本")?;
    assert_eq!(version, pin);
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
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let origin = Url::parse(&format!("http://{}/", listener.local_addr()?))?;
    let fake = FakeLauncher::default();
    let config = ChatConfig::new(
        Arc::new(fake.clone()),
        chat,
        origin.origin().ascii_serialization(),
    );
    let data = temp.path().join("store");
    let app = AppState::new(Store::open(&data)?, None, Some(solidcraft))?.with_chat(config)?;
    let server = tokio::spawn(serve(listener, app.router()));
    let client = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(90))
        .build()?;
    let mut studio = Studio {
        client,
        origin,
        conversation: String::new(),
        model: ModelRef {
            provider_id: "local".into(),
            model: "fixture".into(),
        },
    };
    let result = exercise(&mut studio, &temp, step).await;
    server.abort();
    let _ = server.await;
    result?;
    assert!(fake.launches() > 0, "必须实际经过 ACP 连接");
    Ok(())
}

async fn exercise(studio: &mut Studio, temp: &TempDir, step: Vec<u8>) -> Result {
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
    assert_ne!(first.occurrence_id, chosen.occurrence_id);
    let base_name = |name: &str| {
        name.rsplit_once(':')
            .map_or(name, |(name, _)| name)
            .to_owned()
    };
    assert_eq!(
        base_name(first.path.last().ok_or("没有首个候选名称")?),
        base_name(chosen.path.last().ok_or("没有第二个候选名称")?),
    );
    assert!(first.body_count > 0 && chosen.body_count > 0);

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
    let observer = Store::open(temp.path().join("store"))?;
    let version = || Ok::<_, Box<dyn Error>>(observer.versioned_page(&pid, &page.id)?.version);
    let reason = json!({"kind":"engineer","reference":"合成验收明确指示 A01 只装一件"});
    studio.tool("draft_operation", json!({
        "pageId": page.id, "baseVersion": version()?, "kind": "assembly",
        "noNewMaterial": false, "materials":[{"kind":"bom","bomRow":2,"quantity":{"kind":"count","value":1},"basis":reason}],
        "rationale":"先分配一件，装配位置有两个候选，不能猜实例", "sources":[reason]
    })).await?;
    studio
        .tool("render_targets", json!({"pageId":page.id,"materialSeq":1}))
        .await?;

    let labels = [
        format!("首个候选 {}", first.occurrence_id),
        format!("另一个候选 {}", chosen.occurrence_id),
    ];
    let (_, asked) = studio
        .tool(
            "ask",
            json!({
                "question":"A01只装一件，但公开图中两处同名支架，工艺应取哪个实例？",
                "options":[{"label":labels[0]},{"label":labels[1]}]
            }),
        )
        .await?;
    let question_id = asked
        .iter()
        .find_map(|e| match &e.body {
            EventBody::Ask {
                question_id,
                options,
                ..
            } if options.iter().map(|o| &o.label).eq(labels.iter()) => Some(question_id),
            _ => None,
        })
        .ok_or("有两个真实候选的提问没有出现在界面事件中")?;
    assert!(studio.read::<Page>(&page_uri).await?.panels.is_empty());
    assert!(
        studio
            .read::<ReviewState>(&format!("{project}/review"))
            .await?
            .history
            .revisions
            .is_empty()
    );
    let answer_turn: Turn = studio
        .post(
            &format!("{}/questions/{question_id}/answer", studio.conversation),
            json!({"answer":{"kind":"choice","index":1}}),
        )
        .await?;
    let answer_events = studio.finish(&answer_turn).await?;
    assert!(answer_events.iter().any(|event| matches!(&event.body,
        EventBody::Answer { question_id: id, answer: AnswerChoice::Choice { index: 1 } } if id == question_id)));
    assert!(answer_events.iter().any(|event| matches!(&event.body,
        EventBody::TurnStarted { message, .. } if message.text.contains(&labels[1]))));
    // 只有从公开事件看到人的实际选择后，才把这项选择写入确定性的后续 ACP 指令。
    let selected = labels[1]
        .rsplit_once(' ')
        .ok_or("选项未带有实际实例路径")?
        .1;
    assert_eq!(selected, chosen.occurrence_id);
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

    let (render_turn, trace) = studio.tool("render", json!({"pageId":page.id,"order":{
        "purpose":"localAssembly", "style":"whiteModel","direction":"top","side":"front","slot":0,
        "intent":"只核对工程师指认的装配位","focus":[{"occurrence":selected}]
    }})).await?;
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
    let book = BookView::open(&xlsx)?;
    let sheet = book.sheet(&page.sheet_name)?;
    assert_eq!(sheet.text("S1")?.as_deref(), Some("A01"));
    assert_eq!(sheet.text("B28")?.as_deref(), Some("PART-1"));
    assert_eq!(sheet.text("A5")?, Some(format!("1、{STEP_TEXT}")));
    let pos = sheet
        .shape(&panel.id)
        .and_then(|record| record.from)
        .ok_or("缺图位")?;
    assert_eq!((pos.col, pos.row), (14, 3));
    let other = book.sheet(&neighbor.sheet_name)?;
    assert_eq!(other.text("S1")?.as_deref(), Some("A02"));
    assert!(
        !other
            .shapes()
            .iter()
            .any(|shape| shape.kind == ShapeKind::Picture)
    );
    assert_eq!(
        embedded_png(&xlsx, &page.sheet_name, &panel.id)?,
        png.as_ref()
    );
    let receipt: RevisionReceipt = studio
        .read(&format!("{project}/revisions/{revision}/receipt"))
        .await?;
    assert_eq!(receipt.xlsx_sha256, *sha256);
    assert_eq!(receipt.source_binding, ReceiptSourceBinding::NotRecorded);
    let ReceiptWorkbook::Observed {
        embedded_pictures, ..
    } = receipt.workbook
    else {
        return Err("归档回执未观察到图片".into());
    };
    assert_eq!(embedded_pictures.len(), 1);
    assert_eq!(embedded_pictures[0].sheet_name, page.sheet_name);
    assert_eq!(embedded_pictures[0].drawing_name, panel.id);
    assert_eq!(embedded_pictures[0].from_cell.as_deref(), Some("O4"));
    assert_eq!(embedded_pictures[0].sha256, sha256_hex(&png));
    eprintln!(
        "confirmed candidate {selected}: A01/O4 PNG {}; XLSX {}",
        sha256_hex(&png),
        sha256
    );
    Ok(())
}

/// 独立沿 OOXML 关系读字节，不能只信 API 回执或任意包内图片。
fn embedded_png(workbook: &[u8], sheet: &str, panel: &str) -> Result<Vec<u8>> {
    let book = SourceBook::open(workbook)?;
    let package = book.package();
    let sheet_part = &book
        .sheets()
        .iter()
        .find(|s| s.name == sheet)
        .ok_or("没有目标工作表")?
        .part;
    let drawing = parse_rels(&package.text(&rels_path(sheet_part))?)?
        .into_iter()
        .find(|rel| rel.kind() == "drawing" && !rel.external)
        .ok_or("没有工作表绘图关系")?;
    let drawing_part = resolve_target(sheet_part, &drawing.target);
    let anchor = Drawing::parse(&package.text(&drawing_part)?)?
        .anchors()?
        .into_iter()
        .find(|anchor| anchor.name == panel)
        .ok_or("没有指定工序图位锚点")?;
    let image = parse_rels(&package.text(&rels_path(&drawing_part))?)?
        .into_iter()
        .find(|rel| rel.kind() == "image" && !rel.external && anchor.embeds.contains(&rel.id))
        .ok_or("图位没有内嵌图片关系")?;
    Ok(package
        .get(&resolve_target(&drawing_part, &image.target))
        .ok_or("没有实际图片字节")?
        .to_vec())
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
