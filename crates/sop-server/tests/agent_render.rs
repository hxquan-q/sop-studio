//! Agent 工具 → SolidCraft JSON-RPC → 可撤回的工序配图 → 下载的 XLSX。
//! 常规测试只替换 SolidCraft 子进程；真实双实例样本另有明确标记的可选测试。

#[allow(dead_code, reason = "这里只复用合成 BOM")]
mod sample;

use std::error::Error;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sop_agent::fake::FakeLauncher;
use sop_ingest::{ProjectMeta, SolidCraft, import_project};
use sop_model::{
    ChatEvent, ChatMode, DRAFT_LABEL, EventBody, FileRole, JobState, ModelRef, Quantity,
    ToolOutcome, UserMessage,
};
use sop_server::{AppState, ChatConfig, SeatRole, TOKEN_HEADER};
use sop_store::{FolderCache, SourceFile, Store, scan_folder, sha256_hex};
use sop_writer::{
    BookView, CellRef, Package, SourceBook, drawing::Drawing, package, sheet::SheetXml,
};
use tempfile::TempDir;
use tower::ServiceExt;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;
const PROJECT: &str = "render-demo";
const TARGET: &str = "A02";
const OTHER: &str = "A01";
const SLOT: usize = 1;
const PANEL: &str = "Panel_A02_1";
const INTENT: &str = "核对两处支架的安装位置";
const PEER_LOG: &str = "SOP_TEST_SOLIDCRAFT_PEER_LOG";
const PRIVATE_DIAGNOSTIC: &str = "/private/local-project/engine-stderr sentinel-private-token";
const LEGACY_BOM: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../scripts/fixtures/legacy-production-bom.xls"
);
const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGMQMgkDAAD4AJ3MaiF4AAAAAElFTkSuQmCC";

fn repeated_assembly() -> Value {
    json!([{"components":[
        {"id":0,"parent":null,"name":"Root","bodies":[],"children":[
            {"id":2,"component":80,"name":"Group:1"},{"id":3,"component":80,"name":"Group:2"}]},
        {"id":80,"parent":0,"name":"Group","bodies":[],"children":[
            {"id":6,"component":90,"name":"BR-1200:1"}]},
        {"id":90,"parent":80,"name":"BR-1200","bodies":["Bracket"],"children":[]}
    ]},{"rows":[]}])
}

/// 复用 Rust 测试二进制收发 JSON，不要求安装 SolidCraft、GPU、Node 或 Python。
fn peer_launcher(dir: &Path) -> Result<PathBuf> {
    let test = std::env::current_exe()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let quote = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\'', "'\\''"));
        let launcher = dir.join("solidcraft-test");
        fs::write(
            &launcher,
            format!(
                "#!/bin/sh\nexport {PEER_LOG}={}\nexec {} --ignored --exact solidcraft_stdio_peer --nocapture --quiet\n",
                quote(&dir.join("rpc.jsonl")),
                quote(&test)
            ),
        )?;
        fs::set_permissions(&launcher, fs::Permissions::from_mode(0o700))?;
        Ok(launcher)
    }
    #[cfg(windows)]
    {
        let launcher = dir.join("solidcraft-test.cmd");
        fs::write(
            &launcher,
            format!(
                "@echo off\r\nset \"{PEER_LOG}=%~dp0rpc.jsonl\"\r\n\"{}\" --ignored --exact solidcraft_stdio_peer --nocapture --quiet\r\n",
                test.display()
            ),
        )?;
        Ok(launcher)
    }
}

#[test]
#[ignore = "协议对端，由集成测试作为子进程启动"]
fn solidcraft_stdio_peer() -> Result {
    let Some(log) = std::env::var_os(PEER_LOG) else {
        return Ok(());
    };
    let trace_path = PathBuf::from(log);
    let mut trace = fs::File::create(&trace_path)?;
    let mut isolated = Vec::new();
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let msg: Value = serde_json::from_str(&line?)?;
        let Some(id) = msg.get("id") else { continue };
        writeln!(trace, "{msg}")?;
        let args = &msg["params"]["arguments"];
        let content = match (msg["method"].as_str(), msg["params"]["name"].as_str()) {
            (Some("initialize"), _) => json!({}),
            (Some("tools/call"), Some("version")) => json!({"version":"test-protocol-peer"}),
            (Some("tools/call"), Some("open")) => {
                assert!(Path::new(args["path"].as_str().ok_or("open path")?).is_file());
                json!({})
            }
            (Some("tools/call"), Some("call_command")) => {
                let params = &args["params"];
                match args["id"].as_str() {
                    Some("occurrence.properties") => {
                        let x = if params["path"] == json!([2, 6]) {
                            0
                        } else {
                            20
                        };
                        json!({"name":"BR-1200","bodies":[{"bbox":{"min":[x,0,0],"max":[x+4,4,4]}}]})
                    }
                    Some("browser.visibility") => {
                        if params["isolate"] == true {
                            isolated = params["paths"].as_array().ok_or("isolate paths")?.clone();
                        }
                        json!({})
                    }
                    Some("appearance.assign") => json!({}),
                    Some("view.pick") => {
                        let count = params["rays"].as_array().ok_or("pick rays")?.len();
                        assert!(!isolated.is_empty() && count.is_multiple_of(isolated.len()));
                        let hits: Vec<_> = (0..count)
                            .map(|i| {
                                let k = i / (count / isolated.len());
                                json!([{"point":[20 * k,0,0],"occurrence":isolated[k]}])
                            })
                            .collect();
                        json!({"hits":hits})
                    }
                    other => return Err(format!("unexpected CAD command: {other:?}").into()),
                }
            }
            (Some("tools/call"), Some("screenshot")) => {
                let path = args["path"].as_str().ok_or("screenshot path")?;
                if trace_path.with_extension("partial").exists() {
                    fs::write(path, STANDARD.decode(PNG)?)?;
                    return Ok(());
                }
                if trace_path.with_extension("reject").exists() {
                    writeln!(
                        out,
                        "{}",
                        json!({"jsonrpc":"2.0","id":id,
                        "error":{"code":-32000,"message":PRIVATE_DIAGNOSTIC}})
                    )?;
                    out.flush()?;
                    continue;
                }
                let hold = trace_path.with_extension("hold");
                if hold.exists() {
                    fs::write(trace_path.with_extension("entered"), b"")?;
                    let deadline = std::time::Instant::now() + Duration::from_secs(10);
                    while hold.exists() {
                        if std::time::Instant::now() >= deadline {
                            return Err("test screenshot timed out".into());
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
                if !trace_path.with_extension("empty").exists() {
                    let mut png = STANDARD.decode(PNG)?;
                    let damage = trace_path.with_extension("damage");
                    if damage.is_file() {
                        match fs::read_to_string(damage)?.as_str() {
                            "truncated" => png.truncate(png.len() - 6),
                            "crc" => png[42] ^= 1,
                            other => return Err(format!("unknown damage: {other}").into()),
                        }
                    }
                    fs::write(path, png)?;
                }
                json!({})
            }
            other => return Err(format!("unexpected RPC: {other:?}").into()),
        };
        writeln!(
            out,
            "{}",
            json!({"jsonrpc":"2.0","id":id,"result":{"structuredContent":content}})
        )?;
        out.flush()?;
    }
    Ok(())
}

struct Studio {
    app: Router,
    token: String,
    conversation: String,
    turn: String,
    exe: PathBuf,
    dir: TempDir,
}

impl Studio {
    fn new(native: Option<(&Path, &Path)>, strong: bool) -> Result<Self> {
        Self::new_with_competing_drawing(native, strong, false)
    }

    fn new_with_competing_drawing(
        native: Option<(&Path, &Path)>,
        strong: bool,
        competing: bool,
    ) -> Result<Self> {
        let dir = TempDir::new()?;
        let step = dir.path().join("controlled.step");
        let (exe, drawing, tree) = if let Some((exe, source)) = native {
            fs::copy(source, &step)?;
            let tree = SolidCraft::new(exe).assembly(&step, &dir.path().join("cad-cache"))?;
            (exe.to_owned(), "cylinder_twice", tree)
        } else {
            // 协议替身不解析几何；这个原件仅用于走归档、哈希和会话打开。
            fs::write(&step, b"ISO-10303-21;\nEND-ISO-10303-21;\n")?;
            (
                peer_launcher(dir.path())?,
                "BR-1200",
                serde_json::to_vec(&repeated_assembly())?,
            )
        };
        let route = dir.path().join("route.csv");
        let bom = dir.path().join("bom.xlsx");
        fs::write(
            &route,
            "工序路线表\n工序号,工序名称,关键工序\nA01,来料检验,否\nA02,装配支架,是\n",
        )?;
        let mut pkg = Package::from_bytes(&sample::bom_xlsx()?)?;
        let part = "xl/worksheets/sheet1.xml";
        let mut sheet = SheetXml::parse(&pkg.text(part)?)?;
        if strong {
            sheet.set_text(CellRef::parse("G1")?, None, "图号");
            sheet.set_text(CellRef::parse("G2")?, None, drawing);
        } else {
            // 只有名称相似，不能因此将两个实例分配给 BOM。
            sheet.set_text(CellRef::parse("D2")?, None, drawing);
        }
        if competing {
            for (cell, value) in [
                ("B3", "PART-2"),
                ("C3", "2"),
                ("D3", "支架替件"),
                ("E3", "2"),
                ("F3", "PC"),
                ("G3", drawing),
            ] {
                sheet.set_text(CellRef::parse(cell)?, None, value);
            }
        }
        pkg.set(part, sheet.to_xml().into_bytes());
        fs::write(&bom, pkg.to_bytes()?)?;
        let draft = import_project(
            ProjectMeta {
                id: PROJECT.into(),
                name: "合成装配".into(),
                model: String::new(),
                revision: "1".into(),
            },
            &route,
            &bom,
            &tree,
            &[],
        )?;
        let files = [
            SourceFile {
                name: "route.csv",
                path: &route,
            },
            SourceFile {
                name: "bom.xlsx",
                path: &bom,
            },
            SourceFile {
                name: "controlled.step",
                path: &step,
            },
        ];
        let data = dir.path().join("studio");
        let mut store = Store::open(&data)?;
        store.create_project(draft, &files, Some(2), None)?;
        // 同一打印区上下各一处图位，避免误写第一页或第一个图位也能通过。
        let mut library = store.library()?;
        library.layouts[0].map.panel_slots = vec!["O4:AD14".into(), "O15:AD26".into()];
        store.put_library(&library)?;
        drop(store);
        Self::open(dir, exe, None)
    }

    fn open(dir: TempDir, exe: PathBuf, conversation: Option<String>) -> Result<Self> {
        let data = dir.path().join("studio");
        let state = AppState::new(Store::open(&data)?, None, Some(exe.clone()))?.with_chat(
            ChatConfig::new(
                Arc::new(FakeLauncher::default()),
                dir.path().join("chat"),
                "http://127.0.0.1:1".into(),
            ),
        )?;
        let mut side = Store::open(&data)?;
        let model = ModelRef {
            provider_id: "test".into(),
            model: "test-agent".into(),
        };
        let mode = ChatMode::Dispatch;
        let conversation = if let Some(id) = conversation {
            id
        } else {
            side.create_conversation("工序配图", Some(PROJECT), mode, model.clone())?
                .id
        };
        let turn = side.start_turn(
            &conversation,
            UserMessage {
                text: INTENT.into(),
                mentions: vec![],
                focus: None,
                attachments: vec![],
            },
            mode,
            model,
        )?;
        let token = state.open_seat(&conversation, "main", SeatRole::Main)?;
        Ok(Self {
            app: state.router(),
            token,
            conversation,
            turn: turn.id,
            exe,
            dir,
        })
    }

    fn reopen(self) -> Result<Self> {
        let Self {
            app,
            conversation,
            exe,
            dir,
            ..
        } = self;
        drop(app);
        Self::open(dir, exe, Some(conversation))
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        token: bool,
    ) -> Result<(StatusCode, Vec<u8>)> {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "127.0.0.1");
        if token {
            req = req.header(TOKEN_HEADER, &self.token);
        }
        let body = if let Some(v) = body {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(serde_json::to_vec(v)?)
        } else {
            Body::empty()
        };
        let response = self.app.clone().oneshot(req.body(body)?).await?;
        let status = response.status();
        Ok((
            status,
            to_bytes(response.into_body(), usize::MAX).await?.to_vec(),
        ))
    }

    async fn api(&self, path: &str, body: Option<&Value>) -> Result<Value> {
        let uri = format!("/api/projects/{PROJECT}/{path}");
        let (status, bytes) = self
            .request(
                if body.is_some() {
                    Method::POST
                } else {
                    Method::GET
                },
                &uri,
                body,
                false,
            )
            .await?;
        assert!(
            status.is_success(),
            "{path}: {status}: {}",
            String::from_utf8_lossy(&bytes)
        );
        Ok(serde_json::from_slice(&bytes)?)
    }

    async fn tool(&self, name: &str, arguments: Value, ok: bool) -> Result<Value> {
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}});
        let (status, bytes) = self
            .request(
                Method::POST,
                &format!("/mcp/{}/main", self.conversation),
                Some(&call),
                true,
            )
            .await?;
        assert_eq!(status, StatusCode::OK);
        let response: Value = serde_json::from_slice(&bytes)?;
        let result = &response["result"];
        let text = result["content"][0]["text"]
            .as_str()
            .ok_or_else(|| format!("{name}: {response}"))?;
        assert_eq!(result["isError"] == true, !ok, "{name}: {text}");
        if ok {
            Ok(serde_json::from_str(text)?)
        } else {
            Ok(Value::from(text))
        }
    }

    async fn recipe(&self, page: &str, count: u32) -> Result {
        let materials = if count > 0 {
            json!([{"kind":"bom","bomRow":2,"quantity":{"kind":"count","value":count},
                "basis":{"kind":"routing","reference":"合成工艺路线 工序 A02 用量栏"}}])
        } else {
            json!([])
        };
        self.api(&format!("pages/{page}/recipe"), Some(&json!({
            "by":"测试工程师","basis":"合成工艺路线","kind": if count > 0 {"assembly"} else {"inspection"},
            "hsf":false,"esd":false,"noNewMaterial":count==0,"steps":["按工艺路线核对"],"materials":materials,"parameters":[]
        }))).await?;
        Ok(())
    }

    async fn finish(&self, job_id: &Value, seconds: u64) -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(seconds), async {
            loop {
                let job = self
                    .tool("render_status", json!({"jobId":job_id}), true)
                    .await?;
                if job["state"]["kind"] != "running" {
                    return Result::Ok(job);
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await?
    }

    async fn job_events(&self, id: &str) -> Result<Vec<(u32, u32, JobState)>> {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let events: Vec<_> = self
                    .events()?
                    .into_iter()
                    .filter_map(|event| match event.body {
                        EventBody::Job {
                            job_id,
                            done,
                            total,
                            state,
                            ..
                        } if job_id == id => Some((done, total, state)),
                        _ => None,
                    })
                    .collect();
                if events
                    .last()
                    .is_some_and(|(_, _, state)| *state != JobState::Running)
                {
                    return Result::Ok(events);
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?
    }

    async fn targets(&self, page: &str) -> Result<Value> {
        self.tool("render_targets", json!({"pageId":page}), true)
            .await
    }

    fn events(&self) -> Result<Vec<ChatEvent>> {
        Ok(Store::open(self.dir.path().join("studio"))?.events(&self.conversation, 0)?)
    }

    async fn download(&self, revision: &Value) -> Result<Vec<u8>> {
        let path = &format!("/api/projects/{PROJECT}/revisions/{revision}/file");
        let (status, workbook) = self.request(Method::GET, path, None, false).await?;
        assert_eq!(status, StatusCode::OK, "{path}");
        Ok(workbook)
    }
}

fn order(page: &str, version: &Value, rows: Value) -> Value {
    json!({"pageId":page,"baseVersion":version,"order":{
        "purpose":"localAssembly","bomRows":rows,"slot":SLOT,"intent":INTENT,"side":"front"
    }})
}

#[tokio::test]
async fn refuses_unallocated_wrong_operation_weak_and_partial_matches_before_kernel() -> Result {
    for strong in [true, false] {
        let studio = Studio::new(None, strong)?;
        let targets = studio.targets(TARGET).await?;
        studio
            .tool(
                "render",
                order(TARGET, &targets["version"], json!([2])),
                false,
            )
            .await?;
        studio.recipe(TARGET, if strong { 1 } else { 2 }).await?;
        let targets = studio.targets(TARGET).await?;
        let item = &targets["materials"]["items"][0];
        assert_eq!(item["status"], "blocked", "{targets}");
        assert_eq!(item["occurrences"], json!([]));
        assert_eq!(item["evidence"]["wholeCount"], 2);
        assert_eq!(
            item["evidence"]["operationCount"],
            if strong { json!(1) } else { json!(2) }
        );
        assert_eq!(
            item["evidence"]["exactDrawingCount"],
            if strong { json!(2) } else { json!(0) }
        );
        assert_eq!(
            item["evidence"]["weakCandidateCount"],
            if strong { json!(0) } else { json!(2) }
        );
        assert_eq!(item["evidence"]["detailNeedsExplicitOccurrence"], false);
        assert!(!item["reason"].as_str().unwrap_or_default().is_empty());
        studio
            .tool(
                "render",
                order(TARGET, &targets["version"], json!([2])),
                false,
            )
            .await?;
        let other = studio.targets(OTHER).await?;
        studio
            .tool("render", order(OTHER, &other["version"], json!([2])), false)
            .await?;
        assert!(
            !studio.dir.path().join("rpc.jsonl").exists(),
            "不该调用 SolidCraft"
        );
        assert_eq!(
            studio.api(&format!("pages/{TARGET}/drafts"), None).await?,
            json!([])
        );
    }
    Ok(())
}

#[tokio::test]
async fn competing_drawing_reports_both_blocked_instances_without_choosing_a_row() -> Result {
    let studio = Studio::new_with_competing_drawing(None, true, true)?;
    studio.recipe(TARGET, 2).await?;
    let before = studio.api(&format!("pages/{TARGET}"), None).await?;
    let targets = studio.targets(TARGET).await?;
    let item = &targets["materials"]["items"][0];
    assert_eq!(item["bomRow"], 2);
    assert_eq!(item["status"], "blocked");
    assert_eq!(item["occurrences"], json!([]));
    assert!(
        item["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("其他 BOM 行"))
    );
    assert_eq!(item["evidence"]["wholeCount"], 2);
    assert_eq!(item["evidence"]["operationCount"], 2);
    assert_eq!(item["evidence"]["exactDrawingCount"], 2);
    assert_eq!(item["evidence"]["contestedCount"], 2);
    assert_eq!(item["evidence"]["detailNeedsExplicitOccurrence"], false);
    let mut detail = order(TARGET, &targets["version"], json!([2]));
    detail["order"]["detailOccurrence"] = json!("2/6");
    studio.tool("render", detail, false).await?;
    assert!(!studio.dir.path().join("rpc.jsonl").exists());
    assert_eq!(studio.api(&format!("pages/{TARGET}"), None).await?, before);
    assert_eq!(
        studio.api(&format!("pages/{TARGET}/drafts"), None).await?,
        json!([])
    );
    Ok(())
}

#[tokio::test]
async fn engineer_edit_while_rendering_does_not_publish_an_outdated_view() -> Result {
    let studio = Studio::new(None, true)?;
    studio.recipe(TARGET, 2).await?;
    let t = studio.targets(TARGET).await?;
    let hold = studio.dir.path().join("rpc.hold");
    fs::write(&hold, b"")?;
    let queued = studio
        .tool("render", order(TARGET, &t["version"], json!([2])), true)
        .await?;
    tokio::time::timeout(Duration::from_secs(8), async {
        while !studio.dir.path().join("rpc.entered").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    let refused = studio.tool("generate", json!({}), false).await?;
    assert!(
        refused.as_str().unwrap_or_default().contains("出图"),
        "{refused}"
    );
    assert!(studio.events()?.iter().any(|e| matches!(
        &e.body,
        EventBody::ToolResult {
            outcome: ToolOutcome::Blocked { .. },
            workbook: None,
            ..
        }
    )));
    assert!(!studio.events()?.iter().any(|e| matches!(
        &e.body,
        EventBody::ToolResult {
            workbook: Some(_),
            ..
        }
    )));
    let (status, body) = studio
        .request(
            Method::POST,
            &format!("/api/projects/{PROJECT}/generate"),
            Some(&json!({})),
            false,
        )
        .await?;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(String::from_utf8_lossy(&body).contains("出图"));
    studio.recipe(TARGET, 1).await?;
    let human_edit = studio.api(&format!("pages/{TARGET}"), None).await?;
    fs::remove_file(hold)?;
    let job = studio.finish(&queued["jobId"], 10).await?;
    assert_eq!(job["state"]["kind"], "failed", "{job}");
    assert!(
        job["state"]["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("页"),
        "{job}"
    );
    assert_eq!(
        studio.api(&format!("pages/{TARGET}"), None).await?,
        human_edit
    );
    assert_eq!(
        studio.api(&format!("pages/{TARGET}/drafts"), None).await?,
        json!([])
    );
    let (status, _) = studio
        .request(
            Method::GET,
            &format!("/api/projects/{PROJECT}/revisions/1/file"),
            None,
            false,
        )
        .await?;
    assert_eq!(status, StatusCode::NOT_FOUND);
    Ok(())
}

fn engineer_order(slot: usize) -> Value {
    json!({"slot": slot, "side":"front", "purpose":"localAssembly", "intent":"人工核对装配面",
        "focus":[{"occurrence":"2/6"}]})
}

#[tokio::test]
async fn engineer_request_does_not_publish_after_page_changes_or_overtake_same_slot() -> Result {
    let studio = Studio::new(None, true)?;
    studio.recipe(TARGET, 2).await?;
    let render = format!("/api/projects/{PROJECT}/pages/{TARGET}/views");
    let hold = studio.dir.path().join("rpc.hold");
    fs::write(&hold, b"")?;
    let request = engineer_order(SLOT);
    let (status, body) = studio
        .request(Method::POST, &render, Some(&request), false)
        .await?;
    assert_eq!(status, StatusCode::ACCEPTED);
    let queued: Value = serde_json::from_slice(&body)?;
    tokio::time::timeout(Duration::from_secs(8), async {
        while !studio.dir.path().join("rpc.entered").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    for (path, payload) in [
        (&render, request),
        (&format!("/api/projects/{PROJECT}/generate"), json!({})),
    ] {
        let (status, body) = studio
            .request(Method::POST, path, Some(&payload), false)
            .await?;
        assert_eq!(
            status,
            StatusCode::CONFLICT,
            "{}",
            String::from_utf8_lossy(&body)
        );
    }
    studio.recipe(TARGET, 1).await?;
    let changed = studio.api(&format!("pages/{TARGET}"), None).await?;
    fs::remove_file(hold)?;
    let finished = studio.finish(&queued["id"], 10).await?;
    assert_eq!(finished["state"]["kind"], "failed");
    assert_eq!(finished["state"]["code"], "pageChanged");
    assert!(
        finished["state"]["reason"]
            .to_string()
            .contains("工序页已变更")
    );
    assert_eq!(studio.api(&format!("pages/{TARGET}"), None).await?, changed);
    assert!(changed["panels"].as_array().ok_or("panels")?.is_empty());
    let generated = studio.api("generate", Some(&json!({}))).await?;
    let bytes = studio.download(&generated["number"]).await?;
    let book = BookView::open(&bytes)?;
    assert!(
        book.sheet(changed["sheetName"].as_str().ok_or("sheetName")?)?
            .shape(PANEL)
            .is_none()
    );
    Ok(())
}

#[tokio::test]
async fn engineer_can_render_a_neighbour_slot_but_cannot_overwrite_a_pending_agent_panel() -> Result
{
    let studio = Studio::new(None, true)?;
    studio.recipe(TARGET, 2).await?;
    let t = studio.targets(TARGET).await?;
    let queued = studio
        .tool("render", order(TARGET, &t["version"], json!([2])), true)
        .await?;
    assert_eq!(
        studio.finish(&queued["jobId"], 10).await?["state"]["kind"],
        "done"
    );
    let before = studio.api(&format!("pages/{TARGET}"), None).await?;
    let drafts_path = format!("pages/{TARGET}/drafts");
    let pending = studio.api(&drafts_path, None).await?;
    assert_eq!(pending.as_array().ok_or("drafts")?.len(), 1);
    let path = format!("/api/projects/{PROJECT}/pages/{TARGET}/views");
    for request in [engineer_order(SLOT), {
        let mut both = engineer_order(0);
        both["side"] = json!("both");
        both
    }] {
        let (status, body) = studio
            .request(Method::POST, &path, Some(&request), false)
            .await?;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(String::from_utf8_lossy(&body).contains("待确认的 Agent 配图"));
    }
    assert_eq!(studio.api(&format!("pages/{TARGET}"), None).await?, before);
    let (status, body) = studio
        .request(Method::POST, &path, Some(&engineer_order(0)), false)
        .await?;
    assert_eq!(status, StatusCode::ACCEPTED);
    let queued: Value = serde_json::from_slice(&body)?;
    let job = studio.finish(&queued["id"], 10).await?;
    assert_eq!(job["state"]["kind"], "done", "{job}");
    let changed = studio.api(&format!("pages/{TARGET}"), None).await?;
    assert_eq!(changed["panels"].as_array().ok_or("panels")?.len(), 2);
    assert!(
        changed["panels"]
            .as_array()
            .ok_or("panels")?
            .contains(&before["panels"][0])
    );
    assert_eq!(studio.api(&drafts_path, None).await?, pending);
    let generated = studio.tool("generate", json!({}), true).await?;
    assert_eq!(generated["gate"], "draft");
    studio
        .api(
            &format!("{drafts_path}/revert"),
            Some(&json!({"by":"测试工程师"})),
        )
        .await?;
    let (status, body) = studio
        .request(Method::POST, &path, Some(&engineer_order(SLOT)), false)
        .await?;
    assert_eq!(status, StatusCode::ACCEPTED);
    let queued: Value = serde_json::from_slice(&body)?;
    assert_eq!(
        studio.finish(&queued["id"], 10).await?["state"]["kind"],
        "done"
    );
    assert_eq!(studio.api(&drafts_path, None).await?, json!([]));
    Ok(())
}

#[tokio::test]
async fn rejected_render_reports_a_safe_action_in_rest_and_mcp() -> Result {
    let studio = Studio::new(None, true)?;
    studio.recipe(TARGET, 2).await?;
    let t = studio.targets(TARGET).await?;
    fs::write(studio.dir.path().join("rpc.reject"), b"")?;
    let queued = studio
        .tool("render", order(TARGET, &t["version"], json!([2])), true)
        .await?;
    let mcp = studio.finish(&queued["jobId"], 10).await?;
    assert_eq!(mcp["state"]["kind"], "failed");
    assert_eq!(mcp["state"]["code"], "engineRejected");
    assert!(mcp["state"]["reason"].to_string().contains("选件与视角"));
    let job_id = queued["jobId"].as_str().ok_or("job id")?;
    let (status, bytes) = studio
        .request(Method::GET, &format!("/api/renders/{job_id}"), None, false)
        .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(serde_json::from_slice::<Value>(&bytes)?, mcp);
    let content = bytes
        .iter()
        .copied()
        .chain(serde_json::to_vec(&studio.events()?)?)
        .collect::<Vec<_>>();
    let observed = String::from_utf8_lossy(&content);
    assert!(
        !observed.contains("private/local-project") && !observed.contains("sentinel-private-token")
    );
    assert_eq!(
        studio.api(&format!("pages/{TARGET}/drafts"), None).await?,
        json!([])
    );
    assert_eq!(
        studio.api(&format!("pages/{TARGET}"), None).await?["panels"],
        json!([])
    );
    Ok(())
}

#[tokio::test]
async fn retry_cannot_publish_a_png_from_a_disconnected_renderer() -> Result {
    let studio = Studio::new(None, true)?;
    studio.recipe(TARGET, 2).await?;
    let t = studio.targets(TARGET).await?;
    let args = order(TARGET, &t["version"], json!([2]));
    let first_page = studio.api(&format!("pages/{TARGET}"), None).await?;
    let shot_path = || -> Result<PathBuf> {
        let trace = fs::read_to_string(studio.dir.path().join("rpc.jsonl"))?;
        for line in trace.lines().rev() {
            let call: Value = serde_json::from_str(line)?;
            if call["params"]["name"] == "screenshot" {
                let path = call["params"]["arguments"]["path"].as_str().ok_or("path")?;
                return Ok(PathBuf::from(path));
            }
        }
        Err("missing screenshot call".into())
    };
    let interrupted = studio.dir.path().join("rpc.partial");
    fs::write(&interrupted, b"")?;
    let first = studio.tool("render", args.clone(), true).await?;
    assert_eq!(
        studio.finish(&first["jobId"], 10).await?["state"]["code"],
        "engineUnavailable"
    );
    let interrupted_output = shot_path()?;
    fs::remove_file(interrupted)?;

    // 新会话确认了截图调用，但尚未写新图片；绝不能借用上次留下的文件。
    let missing = studio.dir.path().join("rpc.empty");
    fs::write(&missing, b"")?;
    let mut retry = args.clone();
    retry["order"]["direction"] = json!("right");
    let second = studio.tool("render", retry.clone(), true).await?;
    assert_ne!(first["jobId"], second["jobId"]);
    let outcome = studio.finish(&second["jobId"], 10).await?;
    assert_eq!(outcome["state"]["kind"], "failed", "{outcome}");
    assert_eq!(outcome["state"]["code"], "engineRejected", "{outcome}");
    let missing_output = shot_path()?;
    assert_ne!(interrupted_output, missing_output);
    assert!(!interrupted_output.exists());
    assert!(!missing_output.exists());
    assert_eq!(
        studio.api(&format!("pages/{TARGET}"), None).await?,
        first_page
    );
    assert_eq!(
        studio.api(&format!("pages/{TARGET}/drafts"), None).await?,
        json!([])
    );
    let uri = format!("/api/renders/{}", second["jobId"].as_str().ok_or("job ID")?);
    let (status, bytes) = studio.request(Method::GET, &uri, None, false).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(serde_json::from_slice::<Value>(&bytes)?, outcome);

    fs::remove_file(missing)?;
    let fresh = studio.tool("render", retry, true).await?;
    assert_ne!(fresh["jobId"], second["jobId"]);
    assert_eq!(
        studio.finish(&fresh["jobId"], 10).await?["state"]["kind"],
        "done"
    );
    let fresh_output = shot_path()?;
    assert_ne!(missing_output, fresh_output);
    assert!(!fresh_output.exists());
    let page = studio.api(&format!("pages/{TARGET}"), None).await?;
    assert_eq!(page["panels"][0]["id"], PANEL);
    assert_eq!(page["panels"][0]["rect"], t["slots"]["items"][SLOT]["rect"]);
    let generated = studio.tool("generate", json!({}), true).await?;
    assert_eq!(generated["gate"], "draft");
    let workbook = studio.download(&generated["revision"]).await?;
    assert_workbook(
        &workbook,
        &STANDARD.decode(PNG)?,
        &t["slots"]["items"][SLOT],
        true,
    )?;
    Ok(())
}

#[tokio::test]
async fn corrupt_cad_screenshot_cannot_be_published_or_embedded() -> Result {
    let studio = Studio::new(None, true)?;
    studio.recipe(TARGET, 2).await?;
    let t = studio.targets(TARGET).await?;
    let args = order(TARGET, &t["version"], json!([2]));
    let slot = &t["slots"]["items"][SLOT];
    let page = format!("pages/{TARGET}");
    let before = studio.api(&page, None).await?;
    let damage = studio.dir.path().join("rpc.damage");
    for kind in ["truncated", "crc"] {
        fs::write(&damage, kind)?;
        let queued = studio.tool("render", args.clone(), true).await?;
        let outcome = studio.finish(&queued["jobId"], 10).await?;
        if kind == "truncated" && outcome["state"]["kind"] == "done" {
            let bad = STANDARD.decode(PNG)?;
            let generated = studio.tool("generate", json!({}), true).await?;
            let xlsx = studio.download(&generated["revision"]).await?;
            // 基线应能复现真正写入了坏 PNG，而不只是作业标签错误。
            assert_workbook(&xlsx, &bad[..bad.len() - 6], slot, true)?;
        }
        assert_eq!(
            outcome["state"]["code"], "engineRejected",
            "{kind}: {outcome}"
        );
        assert_eq!(studio.api(&page, None).await?, before);
        assert_eq!(
            studio.api(&format!("{page}/drafts"), None).await?,
            json!([])
        );
    }
    fs::remove_file(damage)?;
    let queued = studio.tool("render", args, true).await?;
    assert_eq!(
        studio.finish(&queued["jobId"], 10).await?["state"]["kind"],
        "done"
    );
    let generated = studio.tool("generate", json!({}), true).await?;
    let workbook = studio.download(&generated["revision"]).await?;
    assert_workbook(&workbook, &STANDARD.decode(PNG)?, slot, true)?;
    assert_eq!(generated["gate"], "draft");
    Ok(())
}

#[tokio::test]
async fn cancelled_render_leaves_no_panel_and_records_a_terminal_job() -> Result {
    let studio = Studio::new(None, true)?;
    studio.recipe(TARGET, 2).await?;
    let t = studio.targets(TARGET).await?;
    let hold = studio.dir.path().join("rpc.hold");
    fs::write(&hold, b"")?;
    let queued = studio
        .tool("render", order(TARGET, &t["version"], json!([2])), true)
        .await?;
    tokio::time::timeout(Duration::from_secs(8), async {
        while !studio.dir.path().join("rpc.entered").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    let id = queued["jobId"].as_str().ok_or("job id")?;
    let (status, _) = studio
        .request(Method::DELETE, &format!("/api/renders/{id}"), None, false)
        .await?;
    assert_eq!(status, StatusCode::OK);
    fs::remove_file(hold)?;
    assert_eq!(
        studio.job_events(id).await?,
        [(0, 1, JobState::Running), (0, 1, JobState::Cancelled)]
    );
    assert_eq!(
        studio.api(&format!("pages/{TARGET}"), None).await?["panels"],
        json!([])
    );
    let studio = studio.reopen()?;
    let t = studio.targets(TARGET).await?;
    let fresh = studio
        .tool("render", order(TARGET, &t["version"], json!([2])), true)
        .await?;
    assert_ne!(fresh["jobId"], id);
    let (status, _) = studio
        .request(Method::DELETE, &format!("/api/renders/{id}"), None, false)
        .await?;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        studio.finish(&fresh["jobId"], 10).await?["state"]["kind"],
        "done"
    );
    Ok(())
}

#[tokio::test]
async fn repeated_instances_reach_page_slot_draft_and_downloadable_workbook() -> Result {
    check_workflow(
        Studio::new(None, true)?,
        &["2/6", "3/6"],
        false,
        DraftEnd::Revert,
    )
    .await
}

#[tokio::test]
async fn reopened_studio_accepts_the_panel_without_rewriting_the_draft_revision() -> Result {
    check_workflow(
        Studio::new(None, true)?,
        &["2/6", "3/6"],
        false,
        DraftEnd::ConfirmAfterRestart,
    )
    .await
}

enum DraftEnd {
    Revert,
    ConfirmAfterRestart,
}

/// v0.53.0 上游 tests/step-conformance/cylinder_twice.step；不读取任意生产模型。
#[tokio::test]
#[ignore = "需要 v0.53.0 SolidCraft、Vulkan 和公开双圆柱测试原件"]
async fn native_repeat_fixture_reaches_downloadable_workbook() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    check_workflow(
        Studio::new(Some((&exe, &step)), true)?,
        &["2/4", "2/5"],
        true,
        DraftEnd::ConfirmAfterRestart,
    )
    .await
}

#[test]
fn legacy_bom_scanner_reads_only_the_production_sheet() -> Result {
    let legacy = Path::new(LEGACY_BOM);
    let legacy_bytes = fs::read(legacy)?;
    assert!(legacy_bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"));
    let rows = sop_ingest::read_bom(legacy)?;
    let [line] = rows.as_slice() else {
        return Err("只应导入生产物料清单的一条物料".into());
    };
    assert_eq!(line.part_no, "PART-1");
    assert_eq!(line.drawing_no.as_deref(), Some("cylinder_twice"));
    assert_eq!(line.position.as_deref(), Some("P01,P02"));
    assert_eq!(line.quantity, Some(Quantity::Count { value: 2 }));
    assert_eq!(line.row, 2);

    let dir = TempDir::new()?;
    let scan_dir = dir.path().join("scan");
    fs::create_dir(&scan_dir)?;
    fs::copy(legacy, scan_dir.join("legacy-bom.xls"))?;
    let mut scan_db = Store::open(dir.path().join("scan-state"))?;
    let folder = scan_db.open_folder(scan_dir.to_str().ok_or("scan folder")?)?;
    let scanned = scan_folder(
        &scan_db.folder_snapshot(&folder.id)?,
        &FolderCache::default(),
    )?;
    let source = scanned
        .files
        .iter()
        .find(|file| file.path == "legacy-bom.xls")
        .ok_or("缺少旧版 BOM 原件")?;
    assert_eq!(source.recognized, [FileRole::Bom]);
    Ok(())
}

fn studio_with_legacy_bom(exe: &Path, source: &Path) -> Result<Studio> {
    let dir = TempDir::new()?;
    let step = dir.path().join("controlled.step");
    let route = dir.path().join("route.csv");
    let bom = Path::new(LEGACY_BOM);
    fs::copy(source, &step)?;
    fs::write(
        &route,
        "工序路线表\n工序号,工序名称,关键工序\nA01,来料检验,否\nA02,装配支架,是\n",
    )?;
    let tree = SolidCraft::new(exe).assembly(&step, &dir.path().join("cad-cache"))?;
    let draft = import_project(
        ProjectMeta {
            id: PROJECT.into(),
            name: "合成装配".into(),
            model: String::new(),
            revision: "1".into(),
        },
        &route,
        bom,
        &tree,
        &[],
    )?;
    let files = [
        SourceFile {
            name: "route.csv",
            path: &route,
        },
        SourceFile {
            name: "legacy-bom.xls",
            path: bom,
        },
        SourceFile {
            name: "controlled.step",
            path: &step,
        },
    ];
    let mut store = Store::open(dir.path().join("studio"))?;
    store.create_project(draft, &files, Some(2), None)?;
    let mut library = store.library()?;
    library.layouts[0].map.panel_slots = vec!["O4:AD14".into(), "O15:AD26".into()];
    store.put_library(&library)?;
    drop(store);
    Studio::open(dir, exe.to_owned(), None)
}

/// 双圆柱公开样本、合成工序和真实 BIFF8 物料工作簿；不依赖私有生产资料。
#[tokio::test]
#[ignore = "由 scripts/check-cad-workbook.mjs 提供固定版本 SolidCraft 和公开 STEP"]
async fn native_legacy_bom_reaches_its_exact_operation_and_workbook_slot() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    let legacy = Path::new(LEGACY_BOM);
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    let studio = studio_with_legacy_bom(&exe, &step)?;
    let store = Store::open(studio.dir.path().join("studio"))?;
    let archived = store.ingest_record(PROJECT)?;
    assert_eq!(archived.bom, sop_ingest::read_bom(legacy)?);
    let bom_hash = sop_ingest::file_sha256(legacy)?;
    assert!(archived.sources.iter().any(|file| file.sha256 == bom_hash));
    assert_eq!(
        studio.targets(TARGET).await?["materials"]["total"],
        0,
        "不自动分料"
    );
    studio.recipe(TARGET, 2).await?;
    let untouched = studio.api(&format!("pages/{OTHER}"), None).await?;
    let targets = studio.targets(TARGET).await?;
    let evidence = &targets["materials"]["items"][0]["evidence"];
    assert_eq!(
        evidence,
        &json!({
            "wholeCount":2, "operationCount":2, "exactDrawingCount":2, "controlledAliasCount":0,
            "weakCandidateCount":0, "contestedCount":0, "detailNeedsExplicitOccurrence":true
        }),
        "重复的真实零件应报告只读核对证据"
    );
    assert_eq!(
        studio.api(&format!("pages/{TARGET}/drafts"), None).await?,
        json!([])
    );
    assert_eq!(
        targets["materials"]["items"][0]["occurrences"][1]["occurrence"],
        "2/5"
    );
    let mut detail = order(TARGET, &targets["version"], json!([2]));
    detail["order"]["detailOccurrence"] = json!("2/5");
    detail["order"]["style"] = json!("whiteModel");
    detail["order"]["direction"] = json!("top");
    let queued = studio.tool("render", detail, true).await?;
    let job = studio.finish(&queued["jobId"], 120).await?;
    assert_eq!(job["state"]["kind"], "done", "{job}");

    let page = studio.api(&format!("pages/{TARGET}"), None).await?;
    let panels = page["panels"].as_array().ok_or("工序图位")?;
    assert_eq!(panels.len(), 1);
    assert_eq!(panels[0]["id"], PANEL);
    let (status, project) = studio
        .request(
            Method::GET,
            &format!("/api/projects/{PROJECT}"),
            None,
            false,
        )
        .await?;
    assert_eq!(status, StatusCode::OK);
    let project: Value = serde_json::from_slice(&project)?;
    let views = project["views"].as_array().ok_or("工序视图")?;
    assert_eq!(views.len(), 1);
    assert_eq!(
        views[0]["source"]["recipe"]["selectors"],
        json!([{"occurrencePath":"2/5","role":"focus"}])
    );
    assert_eq!(views[0]["anchors"][0]["occurrencePath"], "2/5");

    let image = panels[0]["image"].as_str().ok_or("工序配图")?;
    let (status, png) = studio
        .request(
            Method::GET,
            &format!("/api/projects/{PROJECT}/files/{image}"),
            None,
            false,
        )
        .await?;
    assert_eq!(status, StatusCode::OK);
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n") && png.len() > 1024);
    assert_eq!(
        studio.api(&format!("pages/{OTHER}"), None).await?,
        untouched
    );

    let generated = studio.tool("generate", json!({}), true).await?;
    assert_eq!(generated["gate"], "draft");
    let workbook = studio.download(&generated["revision"]).await?;
    assert_workbook(&workbook, &png, &targets["slots"]["items"][SLOT], true)?;
    let number = u32::try_from(generated["revision"].as_u64().ok_or("修订号")?)?;
    assert_eq!(
        store.revision(PROJECT, number)?.file.sha256,
        sha256_hex(&workbook)
    );
    Ok(())
}

#[tokio::test]
async fn detail_cannot_bypass_bom_or_use_an_occurrence_from_another_branch() -> Result {
    let studio = Studio::new(None, true)?;
    studio.recipe(TARGET, 1).await?;
    let t = studio.targets(TARGET).await?;
    let mut detail = order(TARGET, &t["version"], json!([2]));
    detail["order"]["detailOccurrence"] = json!("3/6");
    detail["order"]["style"] = json!("whiteModel");
    detail["order"]["direction"] = json!("top");
    let message = studio.tool("render", detail.clone(), false).await?;
    assert!(message.to_string().contains("用量"), "{message}");
    studio.recipe(TARGET, 2).await?;
    let t = studio.targets(TARGET).await?;
    let blocked = studio.tool("render", detail.clone(), false).await?;
    assert!(blocked.to_string().contains("重读"), "{blocked}");
    detail["baseVersion"] = t["version"].clone();
    detail["order"]["detailOccurrence"] = json!("8/6");
    let message = studio.tool("render", detail.clone(), false).await?;
    assert!(message.to_string().contains("已核对实例"), "{message}");
    detail["order"]["bomRows"] = json!([]);
    let message = studio.tool("render", detail.clone(), false).await?;
    assert!(message.to_string().contains("一条 bomRows"), "{message}");
    detail["order"]["bomRows"] = json!([2]);
    detail["order"]["detailOccurrence"] = json!("3/6");
    detail["order"]["purpose"] = json!("overview");
    studio.tool("render", detail.clone(), false).await?;
    assert!(!studio.dir.path().join("rpc.jsonl").exists());
    assert_eq!(
        studio.api(&format!("pages/{TARGET}/drafts"), None).await?,
        json!([])
    );
    detail["order"]["purpose"] = json!("localAssembly");
    let queued = studio.tool("render", detail, true).await?;
    let job = studio.finish(&queued["jobId"], 10).await?;
    assert_eq!(job["state"]["kind"], "done", "{job}");
    let trace = fs::read_to_string(studio.dir.path().join("rpc.jsonl"))?;
    let calls: Vec<Value> = trace
        .lines()
        .map(serde_json::from_str)
        .collect::<std::result::Result<_, _>>()?;
    let change = |i: &'static str| {
        calls
            .iter()
            .filter(move |v| v["params"]["arguments"]["id"] == i)
    };
    let isolate = change("browser.visibility")
        .find(|v| v["params"]["arguments"]["params"]["isolate"] == true)
        .ok_or("isolate step")?;
    assert_eq!(
        isolate["params"]["arguments"]["params"]["paths"],
        json!([[3, 6]])
    );
    let applied = change("appearance.assign")
        .find(|v| v["params"]["arguments"]["params"]["color"].is_string())
        .ok_or("neutral color")?;
    assert_eq!(applied["params"]["arguments"]["params"]["color"], "#ECEFF3");
    assert!(
        change("appearance.assign").any(|v| v["params"]["arguments"]["params"]["color"].is_null())
    );
    let pick = change("view.pick").next().ok_or("probe")?;
    assert_eq!(
        pick["params"]["arguments"]["params"]["rays"][0]["dir"][2],
        -1.0
    );
    Ok(())
}

#[tokio::test]
#[ignore = "需要 v0.53.0 SolidCraft、Vulkan 和公开双圆柱测试原件"]
async fn native_white_model_presets_isolate_one_repeat_and_export_exact_slot() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    let controlled_hash = "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870";
    assert_eq!(sop_ingest::file_sha256(&step)?, controlled_hash);
    let studio = Studio::new(Some((&exe, &step)), true)?;
    studio.recipe(TARGET, 2).await?;
    let untouched = studio.api(&format!("pages/{OTHER}"), None).await?;
    let mut photos: Vec<Vec<u8>> = Vec::new();
    let presets = [
        ("isometric", "front", [-1.0, -1.0, 1.0]),
        ("front", "front", [0.0, -1.0, 0.0]),
        ("top", "front", [0.0, 0.0, 1.0]),
        ("right", "front", [1.0, 0.0, 0.0]),
        ("top", "back", [0.0, 0.0, -1.0]),
    ];
    for (direction, opposite, eye_delta) in presets {
        let t = studio.targets(TARGET).await?;
        assert_eq!(
            t["materials"]["items"][0]["occurrences"][1]["occurrence"],
            "2/5"
        );
        let mut detail = order(TARGET, &t["version"], json!([2]));
        detail["order"]["detailOccurrence"] = json!("2/5");
        detail["order"]["style"] = json!("whiteModel");
        detail["order"]["direction"] = json!(direction);
        detail["order"]["side"] = json!(opposite);
        let queued = studio.tool("render", detail, true).await?;
        let job = studio.finish(&queued["jobId"], 120).await?;
        assert_eq!(job["state"]["kind"], "done", "{job}");
        let page = studio.api(&format!("pages/{TARGET}"), None).await?;
        assert_eq!(page["panels"].as_array().ok_or("panels")?.len(), 1);
        let panel = &page["panels"][0];
        assert_eq!(panel["id"], PANEL);
        assert_eq!(panel["rect"], t["slots"]["items"][SLOT]["rect"]);
        let (status, bytes) = studio
            .request(
                Method::GET,
                &format!("/api/projects/{PROJECT}"),
                None,
                false,
            )
            .await?;
        assert_eq!(status, StatusCode::OK);
        let project: Value = serde_json::from_slice(&bytes)?;
        let view = &project["views"][0];
        let recipe = &view["source"]["recipe"];
        assert_eq!(recipe["style"], "whiteModel");
        assert_eq!(recipe["direction"], direction);
        assert_eq!(recipe["side"], opposite);
        assert_eq!(
            recipe["selectors"],
            json!([{"occurrencePath":"2/5","role":"focus"}])
        );
        assert_eq!(
            view["anchors"].as_array().ok_or("anchors")?.len(),
            1,
            "{job}"
        );
        assert_eq!(view["anchors"][0]["occurrencePath"], "2/5");
        let camera = &recipe["camera"];
        assert_eq!(camera["projection"], "orthographic");
        for (i, axis) in eye_delta.into_iter().enumerate() {
            let d = camera["eye"][i].as_f64().ok_or("eye")?
                - camera["target"][i].as_f64().ok_or("target")?;
            assert!(
                if axis == 0.0 {
                    d.abs() < 1e-7
                } else {
                    d * axis > 0.0
                },
                "{camera}"
            );
        }
        if direction == "top" {
            assert_eq!(camera["up"][1], 1.0);
        }
        let path = panel["image"].as_str().ok_or("panel image")?;
        let (status, image) = studio
            .request(
                Method::GET,
                &format!("/api/projects/{PROJECT}/files/{path}"),
                None,
                false,
            )
            .await?;
        assert_eq!(status, StatusCode::OK);
        assert!(image.starts_with(b"\x89PNG\r\n\x1a\n") && image.len() > 1024);
        if let Some(dir) = std::env::var_os("SOP_TEST_WHITE_PREVIEWS") {
            fs::write(
                PathBuf::from(dir).join(format!("{direction}-{opposite}.png")),
                &image,
            )?;
        }
        if direction == "right" {
            let generated = studio.tool("generate", json!({}), true).await?;
            let workbook = studio.download(&generated["revision"]).await?;
            assert_workbook(&workbook, &image, &t["slots"]["items"][SLOT], true)?;
            assert_eq!(generated["gate"], "draft");
        }
        photos.push(image);
    }
    assert_ne!(
        photos[2], photos[3],
        "top/right cannot be the same screenshot"
    );
    assert_eq!(
        studio.api(&format!("pages/{OTHER}"), None).await?,
        untouched
    );
    assert_eq!(sop_ingest::file_sha256(&step)?, controlled_hash);
    Ok(())
}

#[tokio::test]
async fn stopping_live_turn_unblocks_export_before_its_worker_returns() -> Result {
    check_stop_boundary(Studio::new(None, true)?, false).await
}

#[tokio::test]
#[ignore = "需要 v0.53.0 SolidCraft、Vulkan 和公开双圆柱测试原件"]
async fn stopping_live_turn_cancels_a_native_solidcraft_job() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    check_stop_boundary(Studio::new(Some((&exe, &step)), true)?, true).await
}

async fn check_stop_boundary(studio: Studio, native: bool) -> Result {
    studio.recipe(TARGET, 2).await?;
    let t = studio.targets(TARGET).await?;
    let Studio { app, exe, dir, .. } = studio;
    drop(app);

    let data = dir.path().join("studio");
    let root = dir.path().join("live-chat");
    fs::create_dir_all(&root)?;
    fs::write(
        root.join("chat-settings.json"),
        serde_json::to_vec(&json!({
            "providers":[{"id":"local","name":"合成测试","baseUrl":"http://127.0.0.1:1","apiKey":"fixture",
                "models":[{"id":"m","contextWindow":128000,"maxOutputTokens":8192,"vision":false}]}],
            "subAgents":0
        }))?,
    )?;
    let state =
        AppState::new(Store::open(&data)?, None, Some(exe.clone()))?.with_chat(ChatConfig::new(
            Arc::new(FakeLauncher::default()),
            root,
            "http://127.0.0.1:1".into(),
        ))?;
    let side = Store::open(&data)?;
    let model = ModelRef {
        provider_id: "local".into(),
        model: "m".into(),
    };
    let cid = side
        .create_conversation("停止出图", Some(PROJECT), ChatMode::Dispatch, model.clone())?
        .id;
    let hold = dir.path().join("rpc.hold");
    if !native {
        fs::write(&hold, b"")?;
    }
    let send = |message: String| UserMessage {
        text: message,
        mentions: vec![],
        focus: None,
        attachments: vec![],
    };
    let turn = state
        .send_message(
            &cid,
            send("!say 开始\n!hang".into()),
            ChatMode::Dispatch,
            model.clone(),
            false,
        )
        .await
        .map_err(|e| e.message)?;
    let mut live = Studio {
        app: state.router(),
        token: String::new(),
        conversation: cid.clone(),
        turn: turn.id.clone(),
        exe,
        dir,
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if live
                .events()?
                .iter()
                .any(|e| matches!(&e.body, EventBody::Reply { text } if text == "开始"))
            {
                return Result::Ok(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await??;
    // 通过实际 MCP 路由提交工作，模型替身负责 ACP 的停止确认。
    live.token = state.open_seat(&cid, "main", SeatRole::Main)?;
    let queued = live
        .tool("render", order(TARGET, &t["version"], json!([2])), true)
        .await?;
    let id = queued["jobId"].as_str().ok_or("missing job id")?.to_owned();
    if native {
        // 进入这个阶段意味着真实 SolidCraft 已完成初始化、打开归档 STEP。
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let (code, bytes) = live
                    .request(Method::GET, &format!("/api/renders/{id}"), None, false)
                    .await?;
                assert_eq!(code, StatusCode::OK);
                let job: Value = serde_json::from_slice(&bytes)?;
                assert_eq!(job["state"]["kind"], "running", "{job}");
                if job["state"]["stage"] == "生成视图" {
                    return Result::Ok(());
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await??;
    } else {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !live.dir.path().join("rpc.entered").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
    }
    let blocked = live
        .request(
            Method::POST,
            &format!("/api/projects/{PROJECT}/generate"),
            Some(&json!({})),
            false,
        )
        .await?;
    assert_eq!(blocked.0, StatusCode::CONFLICT);
    state.stop_turn(&cid).await.map_err(|e| e.message)?;
    assert!(side.turn_stop_requested(&turn.id)?);
    let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"tasks","arguments":{}}});
    assert_eq!(
        live.request(Method::POST, &format!("/mcp/{cid}/main"), Some(&body), true)
            .await?
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (code, bytes) = live
        .request(Method::GET, &format!("/api/renders/{id}"), None, false)
        .await?;
    assert_eq!(code, StatusCode::OK);
    let cancelled: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(cancelled["state"]["code"], "cancelled");
    // 导出不等 SolidCraft 的截图请求返回，也不会带入后来才计算完的新图。
    let revision = live.api("generate", Some(&json!({}))).await?;
    let page = live.api(&format!("pages/{TARGET}"), None).await?;
    let book = BookView::open(&live.download(&revision["number"]).await?)?;
    assert!(
        book.sheet(page["sheetName"].as_str().ok_or("missing sheet")?)?
            .shape(PANEL)
            .is_none()
    );
    if !native {
        fs::remove_file(hold)?;
    }
    assert_eq!(
        live.job_events(&id).await?,
        [(0, 1, JobState::Running), (0, 1, JobState::Cancelled)]
    );
    assert_eq!(
        live.api(&format!("pages/{TARGET}/drafts"), None).await?,
        json!([])
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if side.turn(&turn.id)?.outcome == Some(sop_model::TurnOutcome::Stopped) {
                return Result::Ok(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await??;
    let next = state
        .send_message(
            &cid,
            send("!say 可以继续".into()),
            ChatMode::Dispatch,
            model,
            false,
        )
        .await
        .map_err(|e| e.message)?;
    assert_ne!(next.id, turn.id);
    assert_eq!(
        live.request(Method::POST, &format!("/mcp/{cid}/main"), Some(&body), true)
            .await?
            .0,
        StatusCode::UNAUTHORIZED
    );
    Ok(())
}

async fn check_workflow(studio: Studio, paths: &[&str], native: bool, end: DraftEnd) -> Result {
    studio.recipe(TARGET, 2).await?;
    studio.recipe(OTHER, 0).await?;
    let original = studio.api(&format!("pages/{TARGET}"), None).await?;
    let untouched = studio.api(&format!("pages/{OTHER}"), None).await?;
    let t = studio.targets(TARGET).await?;
    assert_eq!(
        (&t["pageId"], &t["operationId"]),
        (&json!(TARGET), &json!(TARGET))
    );
    assert_eq!(t["stepAvailable"], true);
    let slot = &t["slots"]["items"][SLOT];
    assert_eq!(slot["slot"], SLOT);
    assert_eq!(slot["range"], "O15:AD26");
    let material = &t["materials"]["items"][0];
    assert_eq!(material["bomRow"], 2);
    assert_eq!(material["status"], "ready", "{t}");
    let occurrences: Vec<_> = material["occurrences"]
        .as_array()
        .ok_or("occurrences")?
        .iter()
        .map(|o| o["occurrence"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(occurrences, paths);
    // 过期版本、未分配的行和不存在的图位都不能排入后台。
    let version = &t["version"];
    let mut bad_slot = order(TARGET, version, json!([2]));
    bad_slot["order"]["slot"] = json!(usize::MAX);
    for bad in [
        bad_slot,
        order(TARGET, &json!(0), json!([2])),
        order(TARGET, version, json!([404])),
    ] {
        studio.tool("render", bad, false).await?;
    }

    let queued = studio
        .tool("render", order(TARGET, version, json!([2])), true)
        .await?;
    let job = studio
        .finish(&queued["jobId"], if native { 120 } else { 15 })
        .await?;
    assert_eq!(job["state"]["kind"], "done", "{job}");
    assert_eq!(job["pageId"], TARGET);
    let id = queued["jobId"].as_str().ok_or("job id")?;
    assert_eq!(
        studio.job_events(id).await?,
        [(0, 1, JobState::Running), (1, 1, JobState::Completed)]
    );
    assert!(studio.events()?.iter().any(|event| matches!(&event.body,
        EventBody::ToolResult { render_job_id: Some(reported), outcome: ToolOutcome::Ok, output, .. }
            if reported == id && output.is_empty()
    )));
    let page = studio.api(&format!("pages/{TARGET}"), None).await?;
    let panel = &page["panels"][0];
    assert_eq!(panel["id"], PANEL);
    assert_eq!(panel["rect"], slot["rect"]);
    assert_eq!(
        page["callouts"].as_array().ok_or("callouts")?.len(),
        paths.len()
    );
    assert!(
        page["callouts"]
            .as_array()
            .ok_or("callouts")?
            .iter()
            .all(|c| c["panelId"] == PANEL)
    );
    assert_eq!(
        studio.api(&format!("pages/{OTHER}"), None).await?,
        untouched
    );
    let project_uri = format!("/api/projects/{PROJECT}");
    let (status, data) = studio
        .request(Method::GET, &project_uri, None, false)
        .await?;
    assert_eq!(status, StatusCode::OK);
    let project: Value = serde_json::from_slice(&data)?;
    let view = project["views"]
        .as_array()
        .ok_or("views")?
        .iter()
        .find(|v| v["id"] == PANEL)
        .ok_or("stored view")?;
    let recipe = &view["source"]["recipe"];
    assert_eq!(recipe["intent"], INTENT);
    let selectors: Vec<_> = recipe["selectors"]
        .as_array()
        .ok_or("selectors")?
        .iter()
        .filter(|s| s["role"] == "focus")
        .map(|s| s["occurrencePath"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(selectors, paths);
    for path in paths {
        assert!(
            view["anchors"]
                .as_array()
                .ok_or("anchors")?
                .iter()
                .any(|a| a["occurrencePath"] == *path),
            "{view}"
        );
    }

    let drafts = studio.api(&format!("pages/{TARGET}/drafts"), None).await?;
    assert_eq!(drafts.as_array().ok_or("drafts")?.len(), 1);
    let write = &drafts[0];
    assert!(studio.events()?.iter().any(|e| {
        e.turn_id.as_deref() == Some(&studio.turn)
            && matches!(&e.body, EventBody::Write { write: w }
            if w.project_id == PROJECT && w.page_id == TARGET && w.after == panel["image"] &&
               serde_json::to_value(&w.target).ok().as_ref() == Some(&write["target"]))
    }));
    assert_eq!(write["target"], json!({"kind":"panel","id":PANEL}));
    assert_eq!(write["turnId"], studio.turn);
    assert_eq!(write["actor"]["kind"], "agent");
    assert_eq!(write["state"]["kind"], "draft");
    assert_eq!(write["baseVersion"], *version);
    assert_eq!(write["rationale"], INTENT);
    assert_eq!(write["after"], panel["image"]);
    let sources = write["sources"].as_array().ok_or("sources")?;
    for kind in ["bom", "routing", "cad"] {
        assert!(
            sources
                .iter()
                .any(|s| s["kind"] == kind
                    && !s["reference"].as_str().unwrap_or_default().is_empty()),
            "{sources:?}"
        );
    }
    let image_uri = format!(
        "/api/projects/{PROJECT}/files/{}",
        panel["image"].as_str().ok_or("panel image")?
    );
    let (status, image) = studio.request(Method::GET, &image_uri, None, false).await?;
    assert_eq!(status, StatusCode::OK);
    assert!(image.starts_with(b"\x89PNG\r\n\x1a\n"));
    if native {
        let dim = |start| -> Result<u32> {
            Ok(u32::from_be_bytes(
                image.get(start..start + 4).ok_or("PNG IHDR")?.try_into()?,
            ))
        };
        assert_eq!(recipe["resolution"], json!([dim(16)?, dim(20)?]));
    } else {
        assert_eq!(image, STANDARD.decode(PNG)?);
        assert_kernel_trace(&studio.dir.path().join("rpc.jsonl"))?;
    }

    let rev = studio.api("generate", Some(&json!({}))).await?;
    let fresh = studio.api("review", None).await?;
    assert_eq!(
        fresh["workbookFreshness"],
        json!([{"revision":rev["number"],"state":"current"}])
    );
    let n = rev["number"].as_u64().ok_or("revision")?;
    let xlsx = studio.download(&rev["number"]).await?;
    assert_workbook(&xlsx, &image, slot, true)?;
    let review = studio
        .tool("review", json!({"operationId":TARGET}), true)
        .await?;
    assert_eq!(review["gate"], "draft");
    assert!(
        review["items"]["items"]
            .as_array()
            .ok_or("review items")?
            .iter()
            .any(|i| {
                let f = &i["finding"];
                f["pageId"] == TARGET
                    && f["target"] == write["target"]
                    && f["severity"] == "blocking"
            }),
        "{review}"
    );
    let (status, body) = studio
        .request(
            Method::POST,
            &format!("/api/projects/{PROJECT}/revisions/{n}/sign"),
            Some(&json!({"sha256":rev["file"]["sha256"],"name":"测试工程师","role":"drafter"})),
            false,
        )
        .await?;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "{}",
        String::from_utf8_lossy(&body)
    );
    assert!(
        String::from_utf8_lossy(&body).contains("草稿"),
        "{}",
        String::from_utf8_lossy(&body)
    );

    if matches!(end, DraftEnd::ConfirmAfterRestart) {
        return confirm_after_restart(studio, &rev, &xlsx, &image, slot).await;
    }

    let reverted = studio
        .api(
            &format!("pages/{TARGET}/drafts/revert"),
            Some(&json!({"by":"测试工程师"})),
        )
        .await?;
    assert_eq!(reverted[0]["state"]["kind"], "reverted");
    assert_eq!(
        studio.api(&format!("pages/{TARGET}"), None).await?,
        original
    );
    assert_eq!(
        studio.api(&format!("pages/{OTHER}"), None).await?,
        untouched
    );
    let (_, bytes) = studio
        .request(Method::GET, &project_uri, None, false)
        .await?;
    let after_undo: Value = serde_json::from_slice(&bytes)?;
    assert!(
        !after_undo["views"]
            .as_array()
            .ok_or("views")?
            .iter()
            .any(|v| v["id"] == PANEL)
    );
    // 旧修订不可变：撤回页面草稿不改动工程师已经下载的 XLSX。
    assert_eq!(studio.download(&rev["number"]).await?, xlsx);
    assert_eq!(
        studio.api("review", None).await?["workbookFreshness"],
        json!([{"revision":rev["number"],"state":"stale"}])
    );
    Ok(())
}

async fn confirm_after_restart(
    studio: Studio,
    preview: &Value,
    preview_bytes: &[u8],
    image: &[u8],
    slot: &Value,
) -> Result {
    let drafts_path = format!("pages/{TARGET}/drafts");
    let pending = studio.api(&drafts_path, None).await?;
    let comment = studio
        .api(
            "comments",
            Some(&json!({
                "pageId": TARGET, "target": {"kind":"slot","slot":SLOT},
                "text": "核对现场作业面后再放行", "by": "测试工程师",
            })),
        )
        .await?;
    let comment_id = comment["id"].as_str().ok_or("comment id")?;
    let previous_turn = studio.turn.clone();
    let studio = studio.reopen()?;
    assert_ne!(studio.turn, previous_turn);
    assert_eq!(studio.api(&drafts_path, None).await?, pending);
    let confirmed = studio
        .api(
            &format!("{drafts_path}/confirm"),
            Some(&json!({"by":"测试工程师"})),
        )
        .await?;
    assert_eq!(confirmed[0]["id"], pending[0]["id"]);
    assert_eq!(confirmed[0]["after"], pending[0]["after"]);
    assert_eq!(confirmed[0]["turnId"], previous_turn);
    assert_eq!(confirmed[0]["state"]["kind"], "confirmed");
    assert_eq!(confirmed[0]["state"]["by"], "测试工程师");
    assert_eq!(studio.api(&drafts_path, None).await?, json!([]));
    assert_eq!(
        studio.api("review", None).await?["workbookFreshness"],
        json!([{"revision":preview["number"],"state":"stale"}])
    );
    let before = studio.tool("review", json!({}), true).await?;
    assert_eq!(before["revision"], preview["number"]);
    assert_eq!(before["gate"], "draft");
    assert_eq!(before["current"], false);

    let accepted = studio.api("generate", Some(&json!({}))).await?;
    assert_eq!(
        accepted["number"].as_u64(),
        preview["number"].as_u64().map(|n| n + 1)
    );
    assert_eq!(accepted["parent"], preview["number"]);
    assert_ne!(accepted["file"]["sha256"], preview["file"]["sha256"]);
    assert_eq!(
        studio.api("review", None).await?["workbookFreshness"],
        json!([
            {"revision":preview["number"],"state":"stale"}, {"revision":accepted["number"],"state":"current"}
        ])
    );
    let accepted_bytes = studio.download(&accepted["number"]).await?;
    assert_workbook(&accepted_bytes, image, slot, false)?;
    assert_eq!(studio.download(&preview["number"]).await?, preview_bytes);

    // 相同内容再次出表不建新修订，仍然保留独立的人工复核门禁。
    let repeat = studio.tool("generate", json!({}), true).await?;
    assert_eq!(repeat["revision"], accepted["number"]);
    assert_eq!(repeat["verdict"], "pass", "{repeat}");
    assert_eq!(repeat["gate"], "openComments", "{repeat}");
    let events = studio.events()?;
    let (call, archived) = events
        .iter()
        .rev()
        .find_map(|e| match &e.body {
            EventBody::ToolResult {
                call_id,
                outcome: ToolOutcome::Ok,
                workbook: Some(w),
                ..
            } if e.turn_id.as_deref() == Some(&studio.turn) => Some((call_id, w)),
            _ => None,
        })
        .ok_or("missing workbook artifact")?;
    assert!(events.iter().any(|e| matches!(&e.body,
        EventBody::ToolCall { call_id, tool, .. } if call_id == call && tool == "generate")));
    assert_eq!(archived.project_id, PROJECT);
    assert_eq!(
        archived.revision,
        u32::try_from(accepted["number"].as_u64().ok_or("revision")?)?
    );
    let output = studio.dir.path().join("downloaded.xlsx");
    fs::write(&output, &accepted_bytes)?;
    assert_eq!(archived.sha256, sop_ingest::file_sha256(&output)?);

    let sign = json!({"sha256":accepted["file"]["sha256"],"name":"测试工程师","role":"drafter"});
    let sign_path = format!("revisions/{}/sign", accepted["number"]);
    let (status, body) = studio
        .request(
            Method::POST,
            &format!("/api/projects/{PROJECT}/{sign_path}"),
            Some(&sign),
            false,
        )
        .await?;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(String::from_utf8_lossy(&body).contains("未解决的评论"));

    let settled = studio
        .api(
            &format!("comments/{comment_id}/resolve"),
            Some(&json!({"by":"测试工程师"})),
        )
        .await?;
    assert_eq!(settled["state"], "resolved");
    let signature = studio.api(&sign_path, Some(&sign)).await?;
    assert_eq!(signature["revision"], accepted["number"]);
    assert_eq!(signature["sha256"], accepted["file"]["sha256"]);
    assert_eq!(studio.download(&accepted["number"]).await?, accepted_bytes);
    assert_eq!(studio.download(&preview["number"]).await?, preview_bytes);
    Ok(())
}

fn assert_kernel_trace(file: &Path) -> Result {
    let calls: Vec<Value> = fs::read_to_string(file)?
        .lines()
        .map(serde_json::from_str)
        .collect::<std::result::Result<_, _>>()?;
    let commands: Vec<_> = calls
        .iter()
        .filter(|m| m["params"]["name"] == "call_command")
        .map(|m| &m["params"]["arguments"])
        .collect();
    let queried: Vec<_> = commands
        .iter()
        .filter(|a| a["id"] == "occurrence.properties")
        .map(|a| &a["params"]["path"])
        .collect();
    assert_eq!(queried, [&json!([2, 6]), &json!([3, 6])]);
    assert!(commands.iter().any(|a| a["id"] == "browser.visibility"
        && a["params"]["isolate"] == true
        && a["params"]["paths"] == json!([[2, 6], [3, 6]])));
    assert!(calls.iter().any(|m| m["params"]["name"] == "screenshot"));
    Ok(())
}

fn assert_workbook(xlsx: &[u8], png: &[u8], slot: &Value, draft: bool) -> Result {
    let view = BookView::open(xlsx)?;
    assert_eq!(view.sheet_names(), [OTHER, TARGET]);
    let target = view.sheet(TARGET)?;
    assert_eq!(
        target
            .text("I2")?
            .ok_or("操作名称")?
            .starts_with(DRAFT_LABEL),
        draft,
    );
    assert_eq!(target.text("B28")?.as_deref(), Some("PART-1"));
    let other = view.sheet(OTHER)?;
    assert!(other.shape(PANEL).is_none());
    let shape = target.shape(PANEL).ok_or("工序工作表缺少面板")?;
    let rect = &slot["rect"];
    assert_eq!(
        shape.off,
        Some((
            rect["x"].as_i64().ok_or("slot x")?,
            rect["y"].as_i64().ok_or("slot y")?
        ))
    );
    assert_eq!(
        shape.ext,
        Some((
            rect["cx"].as_i64().ok_or("slot width")?,
            rect["cy"].as_i64().ok_or("slot height")?
        ))
    );

    // 沿工作表关系 → 工序绘图 → 该面板的 r:embed → 实际图片。ZIP 里孤立的 PNG 不算。
    let book = SourceBook::open(xlsx)?;
    let pkg = book.package();
    let sheet = book
        .sheets()
        .iter()
        .find(|s| s.name == TARGET)
        .ok_or("工作表")?;
    let relations = |part: &str| package::parse_rels(&pkg.text(&package::rels_path(part))?);
    let drawing = relations(&sheet.part)?
        .into_iter()
        .find(|r| r.kind() == "drawing" && !r.external)
        .ok_or("drawing relationship")?;
    let drawing = package::resolve_target(&sheet.part, &drawing.target);
    let anchor = Drawing::parse(&pkg.text(&drawing)?)?
        .anchors()?
        .into_iter()
        .find(|a| a.name == PANEL)
        .ok_or("image anchor")?;
    assert_eq!(anchor.embeds.len(), 1);
    let media = relations(&drawing)?
        .into_iter()
        .find(|r| r.id == anchor.embeds[0] && r.kind() == "image" && !r.external)
        .ok_or("image relationship")?;
    assert_eq!(
        pkg.get(&package::resolve_target(&drawing, &media.target)),
        Some(png)
    );
    Ok(())
}
