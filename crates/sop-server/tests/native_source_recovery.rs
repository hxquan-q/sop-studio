//! 归档原件不匹配时，验证 Agent/MCP、公开事件流和实际 XLSX 的恢复行为。

#[allow(dead_code, reason = "只复用合成 BOM")]
mod sample;

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use serde_json::{Value, json};
use sop_agent::fake::FakeLauncher;
use sop_ingest::{ProjectMeta, SolidCraft, import_project};
use sop_model::{
    Actor, AnswerChoice, ChatEvent, ChatMode, EventBody, JobState, ModelRef, ToolOutcome, Turn,
    TurnOutcome, UserMessage, ViewSource,
};
use sop_server::{AppState, ChatConfig, SeatRole, TOKEN_HEADER};
use sop_store::{SourceFile, Store};
use sop_writer::{BookView, SourceBook, drawing::Drawing, package};
use tempfile::TempDir;
use tower::ServiceExt;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;
const PROJECT: &str = "native-source-recovery";
const TARGET: &str = "A02";
const OTHER: &str = "A01";
const SLOT: usize = 1;
const PANEL: &str = "Panel_A02_1";

struct Studio {
    app: Router,
    state: AppState,
    seat: String,
    conversation: String,
    turn: String,
    dir: TempDir,
}

impl Studio {
    fn new(exe: &Path, step: &Path, message: &str) -> Result<Self> {
        Self::with_drawing(exe, step, message, Some("cylinder_twice"))
    }

    fn with_drawing(exe: &Path, step: &Path, message: &str, drawing: Option<&str>) -> Result<Self> {
        Self::with_bom(exe, step, message, sample::bom_xlsx_with_drawing(drawing)?)
    }

    fn with_bom(exe: &Path, step: &Path, message: &str, workbook: Vec<u8>) -> Result<Self> {
        let dir = TempDir::new()?;
        let tree = SolidCraft::new(exe).assembly(step, &dir.path().join("cad"))?;
        let route = dir.path().join("route.csv");
        let bom = dir.path().join("bom.xlsx");
        fs::write(
            &route,
            "工序路线表\n工序号,工序名称,关键工序\nA01,来料检验,否\nA02,装配支架,是\n",
        )?;
        fs::write(&bom, workbook)?;
        let draft = import_project(
            ProjectMeta {
                id: PROJECT.into(),
                name: "公开圆柱装配".into(),
                model: String::new(),
                revision: "1".into(),
            },
            &route,
            &bom,
            &tree,
            &[],
        )?;
        let sources = [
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
                path: step,
            },
        ];
        let mut store = Store::open(dir.path().join("studio"))?;
        store.create_project(draft, &sources, Some(2), None)?;
        let mut library = store.library()?;
        library.layouts[0].map.panel_slots = vec!["O4:AD14".into(), "O15:AD26".into()];
        store.put_library(&library)?;
        let local_chat = dir.path().join("chat");
        fs::create_dir_all(&local_chat)?;
        fs::write(
            local_chat.join("chat-settings.json"),
            serde_json::to_vec(&json!({
                "providers":[{"id":"fixture","name":"本机测试","baseUrl":"http://127.0.0.1:1","apiKey":"fixture-only",
                    "models":[{"id":"fixture","contextWindow":8192,"maxOutputTokens":256,"vision":false}]}],
                "subAgents":0
            }))?,
        )?;
        let state = AppState::new(store, None, Some(exe.into()))?.with_chat(ChatConfig::new(
            Arc::new(FakeLauncher::default()),
            dir.path().join("chat"),
            "http://127.0.0.1:1".into(),
        ))?;
        let mut store = Store::open(dir.path().join("studio"))?;
        let model = ModelRef {
            provider_id: "fixture".into(),
            model: "fixture".into(),
        };
        let conversation = store
            .create_conversation("工序配图", Some(PROJECT), ChatMode::Dispatch, model.clone())?
            .id;
        let turn = store
            .start_turn(
                &conversation,
                UserMessage {
                    text: message.into(),
                    mentions: vec![],
                    focus: None,
                    attachments: vec![],
                },
                ChatMode::Dispatch,
                model,
            )?
            .id;
        let seat = state.open_seat(&conversation, "main", SeatRole::Main)?;
        Ok(Self {
            app: state.router(),
            state,
            seat,
            conversation,
            turn,
            dir,
        })
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        mcp: bool,
    ) -> Result<Vec<u8>> {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "127.0.0.1");
        if mcp {
            req = req.header(TOKEN_HEADER, &self.seat);
        }
        let body = match body {
            Some(value) => {
                req = req.header(header::CONTENT_TYPE, "application/json");
                Body::from(serde_json::to_vec(&value)?)
            }
            None => Body::empty(),
        };
        let response = self.app.clone().oneshot(req.body(body)?).await?;
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 8 * 1024 * 1024)
            .await?
            .to_vec();
        assert!(
            status.is_success(),
            "{path}: {status}: {}",
            String::from_utf8_lossy(&bytes)
        );
        Ok(bytes)
    }

    async fn api(&self, path: &str, body: Option<Value>) -> Result<Value> {
        let method = if body.is_some() {
            Method::POST
        } else {
            Method::GET
        };
        Ok(serde_json::from_slice(
            &self
                .request(
                    method,
                    &format!("/api/projects/{PROJECT}/{path}"),
                    body,
                    false,
                )
                .await?,
        )?)
    }

    /// 工程师在资料页裁定唯一的生产 BOM 行。
    async fn review_row(&self, verdict: &str, occurrences: &[&str]) -> Result {
        let table = self.api("bom-reviews", None).await?;
        self.api(
            "bom-reviews/2",
            Some(json!({"verdict":verdict,"occurrences":occurrences,"by":"王工",
                "stepSha256":table["stepSha256"],"bomEvidenceSha256":table["rows"][0]["bomEvidenceSha256"]})),
        )
        .await?;
        Ok(())
    }

    async fn tool_result(&self, name: &str, arguments: Value) -> Result<Value> {
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}});
        let result: Value = serde_json::from_slice(
            &self
                .request(
                    Method::POST,
                    &format!("/mcp/{}/main", self.conversation),
                    Some(call),
                    true,
                )
                .await?,
        )?;
        Ok(result["result"].clone())
    }

    async fn tool(&self, name: &str, arguments: Value) -> Result<Value> {
        let output = self.tool_result(name, arguments).await?;
        assert_ne!(output["isError"], true, "{name}: {output}");
        Ok(serde_json::from_str(
            output["content"][0]["text"].as_str().ok_or("工具输出")?,
        )?)
    }

    async fn assert_render_blocked(&self, arguments: Value, safety_hint: &str) -> Result {
        let page_id = arguments["pageId"].as_str().ok_or("目标工序页")?.to_owned();
        let path = format!("pages/{page_id}");
        let jobs = format!("/api/renders?projectId={PROJECT}");
        let project_before = self.api(&path, None).await?;
        let jobs_before = self.request(Method::GET, &jobs, None, false).await?;
        let store = Store::open(self.dir.path().join("studio"))?;
        let last = store
            .events(&self.conversation, 0)?
            .last()
            .map_or(0, |event| event.seq);
        let blocked = self.tool_result("render", arguments).await?;
        assert_eq!(blocked["isError"], true, "{blocked}");
        let error = blocked["content"][0]["text"]
            .as_str()
            .ok_or("出图拒绝原因")?;
        assert!(error.contains(safety_hint), "{error}");
        assert_eq!(self.api(&path, None).await?, project_before);
        assert_eq!(
            self.request(Method::GET, &jobs, None, false).await?,
            jobs_before
        );
        let events = store.events(&self.conversation, last)?;
        assert!(events.iter().any(|event| matches!(&event.body,
            EventBody::ToolResult{outcome:ToolOutcome::Blocked{..},render_job_id:None,pages,..} if pages.is_empty()
        )));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event.body, EventBody::Job { .. }))
        );
        Ok(())
    }

    async fn public_render_refusal(
        &self,
        order: Value,
        agent_hint: &str,
        expected: Value,
        cad_question: Option<Value>,
    ) -> Result {
        use futures_util::StreamExt;

        let store = Store::open(self.dir.path().join("studio"))?;
        let last = store
            .events(&self.conversation, 0)?
            .last()
            .map_or(0, |event| event.seq);
        let page = order["pageId"].as_str().ok_or("目标工序页")?;
        let drafts = format!("pages/{page}/drafts");
        let before = self.api(&drafts, None).await?;
        self.assert_render_blocked(order, agent_hint).await?;
        assert_eq!(self.api(&drafts, None).await?, before);
        let reply = self
            .app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/conversations/{}/events?after={last}",
                    self.conversation
                ))
                .header(header::HOST, "127.0.0.1")
                .body(Body::empty())?,
            )
            .await?;
        assert_eq!(reply.status(), StatusCode::OK);
        let mut stream = reply.into_body().into_data_stream();
        let event = tokio::time::timeout(Duration::from_secs(8), async {
            let mut render_call = None;
            while let Some(frame) = stream.next().await {
                let frame = frame?;
                for line in std::str::from_utf8(&frame)?
                    .lines()
                    .filter_map(|line| line.strip_prefix("data: "))
                {
                    let event: Value = serde_json::from_str(line)?;
                    let body = &event["body"];
                    if body["kind"] == "toolCall" && body["tool"] == "render" {
                        render_call = body["callId"].as_str().map(str::to_owned);
                    }
                    if body["kind"] == "toolResult"
                        && render_call
                            .as_deref()
                            .is_some_and(|id| body["callId"] == id)
                    {
                        return Result::Ok(event);
                    }
                }
            }
            Err("公开事件流没有出图拒绝回执".into())
        })
        .await??;
        assert_eq!(event["body"]["outcome"], expected, "{event}");
        assert_eq!(
            event["body"].get("cadQuestion"),
            cad_question.as_ref(),
            "{event}"
        );
        assert_eq!(event["body"]["output"], "");
        assert_eq!(event["body"]["pages"], json!([]));
        assert!(event["body"].get("renderJobId").is_none());
        Ok(())
    }

    async fn post_answer(&self, question: &str, answer: AnswerChoice) -> Result<Response> {
        let response = self
            .app
            .clone()
            .oneshot(
                Request::post(format!(
                    "/api/conversations/{}/questions/{question}/answer",
                    self.conversation
                ))
                .header(header::HOST, "127.0.0.1")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({"answer":answer}))?))?,
            )
            .await?;
        Ok(response)
    }

    async fn answer(&mut self, question: &str, answer: AnswerChoice) -> Result {
        let mut store = Store::open(self.dir.path().join("studio"))?;
        store.finish_turn(&self.turn, TurnOutcome::Completed)?;
        let accepted: Turn = serde_json::from_slice(
            &self
                .request(
                    Method::POST,
                    &format!(
                        "/api/conversations/{}/questions/{question}/answer",
                        self.conversation
                    ),
                    Some(json!({"answer":answer})),
                    false,
                )
                .await?,
        )?;
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if store.turn(&accepted.id)?.outcome.is_some() {
                    return Result::Ok(());
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await??;
        let model = store.conversation(&self.conversation)?.model;
        self.turn = store
            .start_turn(
                &self.conversation,
                UserMessage {
                    text: "读取工程师刚提交的结果".into(),
                    mentions: vec![],
                    focus: None,
                    attachments: vec![],
                },
                ChatMode::Dispatch,
                model,
            )?
            .id;
        self.seat = self
            .state
            .open_seat(&self.conversation, "main", SeatRole::Main)?;
        Ok(())
    }

    async fn finish(&self, job_id: &Value) -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(40), async {
            loop {
                let job = self.tool("render_status", json!({"jobId":job_id})).await?;
                if job["state"]["kind"] != "running" {
                    return Ok(job);
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await?
    }

    async fn recipe(&self, count: u32) -> Result {
        self.recipe_at(TARGET, count).await
    }

    async fn recipe_at(&self, page: &str, count: u32) -> Result {
        let materials = if count == 0 {
            json!([])
        } else {
            json!([{"kind":"bom","bomRow":2,"quantity":{"kind":"count","value":count},
                "basis":{"kind":"routing","reference":"合成路线用量栏"}}])
        };
        self.api(
            &format!("pages/{page}/recipe"),
            Some(json!({
                "by":"测试工程师","basis":"合成工艺路线","kind":"assembly","hsf":false,"esd":false,
                "noNewMaterial":count==0,"steps":["按工艺路线核对"],"parameters":[],
                "materials":materials
            })),
        )
        .await?;
        Ok(())
    }

    async fn download(&self, revision: &Value) -> Result<Vec<u8>> {
        self.request(
            Method::GET,
            &format!("/api/projects/{PROJECT}/revisions/{revision}/file"),
            None,
            false,
        )
        .await
    }
}

fn order(occurrence: &str, direction: &str) -> Value {
    order_for(&[occurrence], direction)
}

fn order_for(occurrences: &[&str], direction: &str) -> Value {
    let focus: Vec<_> = occurrences
        .iter()
        .map(|path| json!({"occurrence":path}))
        .collect();
    json!({"pageId":TARGET,"order":{
        "purpose":"localAssembly","focus":focus,"slot":SLOT,
        "intent":"核对支架位置","side":"front","direction":direction,
    }})
}

fn check_workbook(xlsx: &[u8], png: &[u8]) -> Result {
    let book = BookView::open(xlsx)?;
    assert_eq!(book.sheet_names(), [OTHER, TARGET]);
    assert_eq!(book.sheet(TARGET)?.text("B28")?.as_deref(), Some("PART-1"));
    assert!(book.sheet(OTHER)?.shape(PANEL).is_none());
    let book = SourceBook::open(xlsx)?;
    let pkg = book.package();
    let sheet = book
        .sheets()
        .iter()
        .find(|s| s.name == TARGET)
        .ok_or("工序表")?;
    let rels = |part: &str| package::parse_rels(&pkg.text(&package::rels_path(part))?);
    let drawing = rels(&sheet.part)?
        .into_iter()
        .find(|r| r.kind() == "drawing" && !r.external)
        .ok_or("绘图")?;
    let path = package::resolve_target(&sheet.part, &drawing.target);
    let anchor = Drawing::parse(&pkg.text(&path)?)?
        .anchors()?
        .into_iter()
        .find(|a| a.name == PANEL)
        .ok_or("图位")?;
    let [embed] = anchor.embeds.as_slice() else {
        return Err("图位须恰有一张图".into());
    };
    let media = rels(&path)?
        .into_iter()
        .find(|r| &r.id == embed && r.kind() == "image" && !r.external)
        .ok_or("工序图")?;
    assert_eq!(
        pkg.get(&package::resolve_target(&path, &media.target)),
        Some(png)
    );
    Ok(())
}

#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI 与公开 cylinder_twice STEP"]
async fn native_agent_explores_world_geometry_then_reuses_its_preview_in_a_workbook() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    sample::assert_solidcraft_pin(&exe)?;
    let studio = Studio::new(
        &exe,
        &step,
        "装配工序分配两件支架。比较两件的轴向，选择能同时看清两件的视角，再出图",
    )?;
    let source = Store::open(studio.dir.path().join("studio"))?;
    let (archive, file) = source.step_source(PROJECT)?;
    for (tool, invalid) in [
        ("cad_tree", json!({"parent":"../x"})),
        ("cad_placements", json!({"definitionId":"../x"})),
        (
            "cad_properties",
            json!({"occurrence":"2/4","path":"outside.step"}),
        ),
        ("cad_pick", json!({"origin":[0,0,0],"direction":[0,0,0]})),
        ("cad_topology", json!({"body":"","kind":"faces"})),
        ("cad_measure", json!({"items":[]})),
        (
            "cad_preview",
            json!({"purpose":"overview","slot":0,"intent":"试拍","focus":[]}),
        ),
    ] {
        let reply = studio.tool_result(tool, invalid).await?;
        assert_eq!(reply["isError"], true, "{tool}: {reply}");
    }
    assert_eq!(studio.api("viewer", None).await?["session"], "closed");
    let tree = studio
        .tool("cad_tree", json!({"parent":"2","limit":1}))
        .await?;
    assert_eq!(tree["stepSha256"], file.sha256);
    assert_eq!(tree["total"], 2);
    assert_eq!(tree["items"][0]["occurrence"], "2/4");
    let branch = studio.tool("cad_tree", json!({"subtree":"2"})).await?;
    assert_eq!(branch["items"][0]["subtreeOccurrenceCount"], 3);
    assert_eq!(branch["items"][0]["subtreeBodyCount"], 2);
    let bodies = studio
        .tool("cad_tree", json!({"subtree":"2","bodiesOnly":true}))
        .await?;
    assert_eq!(bodies["total"], 2);
    let definition = &tree["items"][0]["definitionId"];
    let placements = studio
        .tool("cad_placements", json!({"definitionId":definition}))
        .await?;
    assert_eq!(placements["stepSha256"], file.sha256);
    assert_eq!(placements["total"], 2);
    assert_eq!(placements["distinctPlacements"], 2);
    assert_eq!(placements["duplicateGroupCount"], 0);
    assert_eq!(placements["items"][1]["occurrences"], json!(["2/5"]));
    assert_eq!(
        placements["items"][1]["placement"][0][3].as_f64(),
        Some(60.0)
    );
    let second = studio
        .tool("cad_tree", json!({"parent":"2","offset":tree["next"]}))
        .await?;
    assert_eq!(second["items"][0]["occurrence"], "2/5");
    let mut selections = Vec::new();
    for (path, x, axis) in [("2/4", 0., [0., 0., 1.]), ("2/5", 75., [1., 0., 0.])] {
        let properties = studio
            .tool("cad_properties", json!({"occurrence":path}))
            .await?;
        assert_eq!(properties["coordinateFrame"], "world");
        let center = properties["centerOfMass"][0].as_f64().ok_or("实例质心")?;
        assert!((center - x).abs() < 1e-6, "{properties}");
        let ray = studio
            .tool("cad_pick", json!({"origin":[x,0,200],"direction":[0,0,-1]}))
            .await?;
        assert_eq!(ray["hit"]["occurrence"], path);
        let traced = studio
            .tool("bom", json!({"occurrence":ray["hit"]["occurrence"]}))
            .await?;
        let row = &traced["bom"]["items"][0];
        assert_eq!(row["row"], 2);
        assert_eq!(row["candidates"].as_array().map(Vec::len), Some(1));
        assert_eq!(row["candidates"][0]["occurrenceId"], path);
        assert_eq!(row["candidates"][0]["contested"], false);
        let body = &ray["hit"]["body"];
        let topology = studio
            .tool("cad_topology", json!({"body":body,"kind":"faces"}))
            .await?;
        let cylinder = topology["items"]
            .as_array()
            .ok_or("实体面")?
            .iter()
            .find(|f| f["surface_type"] == "cylinder")
            .ok_or("圆柱面")?;
        assert_eq!(cylinder["cylinder"]["axis"], json!(axis));
        selections.push(json!({"body":body,"type":"face","index":cylinder["index"]}));
    }
    // 水平视线先碰到 2/4；指定实例时穿过它取到 2/5 的同一场景实体名。
    let ray = json!({"origin":[-200,0,10],"direction":[1,0,0]});
    assert_eq!(
        studio.tool("cad_pick", ray.clone()).await?["hit"]["occurrence"],
        "2/4"
    );
    let mut through = ray;
    through["occurrence"] = json!("2/5");
    let behind = studio.tool("cad_pick", through).await?;
    assert_eq!(behind["hit"]["occurrence"], "2/5", "{behind}");
    assert_eq!(behind["hit"]["body"], selections[1]["body"]);
    assert_eq!(behind["blockedBy"], json!(["2/4"]));
    assert_eq!(behind["stepSha256"], file.sha256);
    // 只给实例路径时由 Studio 对准，取到同一场景实体；拓扑也可直接按实例查。
    let aimed = studio.tool("cad_pick", json!({"occurrence":"2/5"})).await?;
    assert_eq!(aimed["hit"]["occurrence"], "2/5", "{aimed}");
    assert_eq!(aimed["hit"]["body"], selections[1]["body"]);
    assert!(aimed["origin"].is_array() && aimed["blockedBy"].is_array());
    let by_path = studio
        .tool(
            "cad_topology",
            json!({"occurrence":"2/5","kind":"cylinders"}),
        )
        .await?;
    assert_eq!(by_path["requested"], "2/5");
    assert_eq!(by_path["occurrence"], "2/5");
    assert_eq!(by_path["body"], selections[1]["body"]);
    assert!(
        by_path["total"].as_u64().is_some_and(|n| n > 0),
        "{by_path}"
    );
    let result = studio
        .tool("cad_measure", json!({"items":selections}))
        .await?;
    let distance = result["measurement"]["distance_mm"]
        .as_f64()
        .ok_or("面间距")?;
    assert!((distance - 50.0).abs() < 1e-6, "{result}");
    let cropped = studio.tool("cad_preview", json!({
        "purpose":"localAssembly", "focus":[{"occurrence":"2/4"}],
        "direction":"top", "framing":{"target":[0,0,15],"distance":15},"intent":"检查取景边界"
    })).await?;
    assert_eq!(cropped["focus"][0]["boundsOutsideFrame"], true, "{cropped}");
    let refit = studio
        .tool("cad_preview", cropped["retake"].clone())
        .await?;
    assert_eq!(refit["composition"]["confirmedFocus"], 1, "{refit}");
    assert_eq!(refit["risks"], json!([]), "{refit}");
    assert_eq!(refit["manualImageReviewRequired"], true);
    let preview = studio.tool("cad_preview", json!({
        "purpose":"localAssembly", "focus":[{"occurrence":"2/4"},{"occurrence":"2/5"}],
        "direction":"top", "framing":{"target":[40,0,15],"distance":150},"intent":"两处位置对比"
    })).await?;
    assert_eq!(preview["manualImageReviewRequired"], true);
    assert_eq!(
        preview["anchors"].as_array().map(Vec::len),
        Some(2),
        "{preview}"
    );
    assert!(source.turn_writes(&studio.turn)?.is_empty());
    assert!(source.latest_revision(PROJECT)?.is_none());
    let page = studio.tool("page", json!({"pageId":TARGET})).await?;
    let basis = json!({"kind":"engineer","reference":"公开验收：装配工序分配两件支架"});
    let draft = studio.tool("draft_operation", json!({
        "pageId":TARGET, "baseVersion":page["version"], "kind":"assembly", "noNewMaterial":false,
        "materials":[{"kind":"bom","bomRow":2,"quantity":{"kind":"count","value":2},"basis":basis}],
        "rationale":"本页使用两件，图中同时标出两处", "sources":[basis]
    })).await?;
    studio.review_row("confirmed", &["2/4", "2/5"]).await?;
    let grouped = studio
        .tool("assembly_materials", json!({"pageId":TARGET}))
        .await?;
    let material = &grouped["materials"]["items"][0];
    assert_eq!(material["status"], "allAllocated", "{grouped}");
    assert_eq!(material["reliable"], json!(["2/4", "2/5"]));
    let pair = studio
        .tool(
            "cad_assembly_views",
            json!({
                "focus":[{"occurrence":"2/4", "label":"1:支架"}], "context":["2/5"],
                "detail":["2/4"],"detailContext":["2/5"],"intent":"核对轴向和相对位置"
            }),
        )
        .await?;
    assert_eq!(pair["views"][0]["role"], "location");
    assert_eq!(pair["views"][1]["role"], "detail");
    assert_eq!(pair["stepSha256"], file.sha256);
    assert_eq!(pair["manualImageReviewRequired"], true);
    for view in pair["views"].as_array().ok_or("缺少装配图")? {
        assert_eq!(view["focus"][0]["label"], "1:支架");
        let (art, bytes) =
            source.artifact_bytes(PROJECT, view["sha256"].as_str().ok_or("缺少图片摘要")?)?;
        assert_eq!(sop_store::sha256_hex(&bytes), art.sha256);
        assert_eq!(art.sources.len(), 2);
    }
    assert!(source.latest_revision(PROJECT)?.is_none());
    assert!(source.page(PROJECT, TARGET)?.panels.is_empty());
    studio.tool("write_page", json!({
        "pageId":TARGET,"baseVersion":draft["version"],
        "cells":[{"target":{"kind":"text","section":"steps","index":0},
            "value":"按图核对两件 PART-1 的装配位置与轴向。", "rationale":"区分两处装配方向",
            "sources":[{"kind":"cad","reference":"2/4"},{"kind":"cad","reference":"2/5"}]}]
    })).await?;
    let mut order = preview["reuse"].clone();
    order["slot"] = json!(SLOT);
    let job = studio
        .tool("render", json!({"pageId":TARGET,"order":order}))
        .await?;
    let done = studio.finish(&job["jobId"]).await?;
    assert_eq!(done["state"]["kind"], "done", "{done}");
    let slot = studio
        .tool("render_targets", json!({"pageId":TARGET,"slot":SLOT}))
        .await?;
    assert_eq!(slot["cad"]["camera"], preview["camera"]);
    let image = slot["cad"]["image"].as_str().ok_or("工序图")?;
    let revision = studio.tool("generate", json!({})).await?;
    let review = studio
        .tool("review", json!({"revision":revision["revision"]}))
        .await?;
    assert_eq!(review["sha256"], revision["sha256"]);
    assert_eq!(review["current"], true);
    assert_eq!(review["gate"], "draft");
    let workbook = studio.download(&revision["revision"]).await?;
    let png = fs::read(source.project_file(PROJECT, image)?)?;
    check_workbook(&workbook, &png)?;
    assert!(
        BookView::open(&workbook)?
            .sheet(TARGET)?
            .text("A5")?
            .is_some_and(|text| text.contains("装配位置与轴向"))
    );
    fs::write(archive, b"changed")?;
    let refused = studio
        .tool_result("cad_properties", json!({"occurrence":"2/5"}))
        .await?;
    assert_eq!(refused["isError"], true, "热会话也必须重新核对来源");
    Ok(())
}

#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI 与公开 cylinder_twice STEP"]
async fn native_name_candidate_waits_for_bom_review_and_withdrawal_invalidates_it() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    sample::assert_solidcraft_pin(&exe)?;
    let tied = sample::bom_xlsx_rows(
        &[
            ["P1", "1", "支架", "1", "PC"],
            ["P2", "2", "支座", "1", "PC"],
        ],
        Some("cylinder_twice"),
    )?;
    let conflicted = Studio::with_bom(&exe, &step, "核对重复图号", tied)?;
    conflicted.recipe(1).await?;
    let blocked = conflicted
        .tool("assembly_materials", json!({"pageId":TARGET}))
        .await?;
    let line = &blocked["materials"]["items"][0];
    assert_eq!(line["status"], "needsReview");
    assert_eq!(line["reliable"], json!([]));
    assert_eq!(line["contested"].as_array().map(Vec::len), Some(3));
    conflicted
        .assert_render_blocked(order("2/5", "top"), "还没对上")
        .await?;
    let bom = sample::bom_xlsx_rows(&[["P1", "1", "cylinder twice", "1", "PC"]], None)?;
    let studio = Studio::with_bom(&exe, &step, "按名称定位圆柱，安装一件", bom)?;
    let lookup = json!({"occurrence":"2/5"});
    let row = studio.tool("bom", lookup.clone()).await?;
    assert_eq!(
        row["bom"]["items"][0]["candidates"][0]["basis"]["kind"], "name",
        "{row}"
    );
    studio.recipe(1).await?;
    let order = order_for(&["2/5"], "top");
    studio
        .assert_render_blocked(order.clone(), "还没对上")
        .await?;
    let tree = studio.tool("cad_tree", json!({"subtree":"2/5"})).await?;
    let proposal = json!({"bomRow":2,"stepSha256":tree["stepSha256"],"occurrences":["2/5"],"reason":"名称相符，待核实安装位置"});
    let draft = studio.tool("propose_material", proposal).await?;
    let traced = studio.tool("bom", lookup.clone()).await?;
    assert_eq!(
        traced["bom"]["items"][0]["materialProposal"],
        draft["materialProposal"]
    );
    studio
        .assert_render_blocked(order.clone(), "还没对上")
        .await?;
    let ask = json!({"cadSelection":{"pageId":TARGET,"materialSeq":1}});
    let refused = studio.tool_result("ask", ask).await?;
    assert_eq!(refused["isError"], true, "关联草稿不是出图选项: {refused}");
    studio.review_row("confirmed", &["2/5"]).await?;
    let queued = studio.tool("render", order.clone()).await?;
    let result = studio.finish(&queued["jobId"]).await?;
    assert_eq!(result["state"]["kind"], "done", "{result}");
    studio.review_row("withdrawn", &[]).await?;
    studio.assert_render_blocked(order, "还没对上").await?;
    Ok(())
}

#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI 与公开 cylinder_twice STEP"]
async fn native_unmatched_proposal_renders_only_after_bom_review() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    sample::assert_solidcraft_pin(&exe)?;
    let studio = Studio::with_drawing(&exe, &step, "装配工序用一件支架，核对候选再出图", None)?;
    let source = Store::open(studio.dir.path().join("studio"))?;
    let original = source.ingest_record(PROJECT)?;
    let groups = studio
        .tool(
            "cad_tree",
            json!({"groupByDefinition":true,"unmatchedOnly":true,"parent":"2"}),
        )
        .await?;
    assert_eq!(groups["total"], 1);
    let group = &groups["items"][0];
    assert_eq!(group["occurrenceCount"], 2);
    let items = studio
        .tool(
            "cad_tree",
            json!({"definitionId":group["definitionId"],"unmatchedOnly":true}),
        )
        .await?;
    assert_eq!(items["items"][1]["occurrence"], "2/5");
    let proposal = json!({"bomRow":2,"stepSha256":groups["stepSha256"],"occurrences":["2/5"],"reason":"横向圆柱，待核实安装位置"});
    for (field, invalid) in [
        ("actor", json!("engineer")),
        ("stepSha256", json!("old")),
        ("occurrences", json!(["2/999"])),
    ] {
        let mut bad = proposal.clone();
        bad[field] = invalid;
        assert_eq!(
            studio.tool_result("propose_material", bad).await?["isError"],
            true
        );
    }
    let proposed = studio.tool("propose_material", proposal.clone()).await?;
    assert_eq!(proposed["status"], "draft");
    let bom = studio.tool("bom", json!({})).await?;
    assert_eq!(
        bom["bom"]["items"][0]["materialProposal"],
        proposed["materialProposal"]
    );
    assert_eq!(bom["bom"]["items"][0]["candidates"], json!([]));
    assert_eq!(source.ingest_record(PROJECT)?.matches, original.matches);
    assert!(source.turn_writes(&studio.turn)?.is_empty());
    let page = studio.tool("page", json!({"pageId":TARGET})).await?;
    let basis = json!({"kind":"engineer","reference":"装配工序用一件支架"});
    studio.tool("draft_operation",json!({
        "pageId":TARGET,"baseVersion":page["version"],"kind":"assembly","noNewMaterial":false,
        "materials":[{"kind":"bom","bomRow":2,"quantity":{"kind":"count","value":1},"basis":basis}],
        "rationale":"按本工序用量分料，不以实例数计件","sources":[basis]
    })).await?;
    let target = json!({"pageId":TARGET,"materialSeq":1});
    let details = studio.tool("render_targets", target).await?;
    assert_eq!(details["materialProposal"], proposed["materialProposal"]);
    assert!(details["cadSelection"].is_null());
    let order = order_for(&["2/5"], "top");
    studio
        .assert_render_blocked(order.clone(), "还没对上")
        .await?;
    let (archive, _) = source.step_source(PROJECT)?;
    fs::write(&archive, b"changed")?;
    let stale = studio.tool("bom", json!({})).await?;
    assert_eq!(stale["bom"]["items"][0]["row"], 2);
    assert!(stale["materialProposalWarning"].is_string());
    assert!(stale["bom"]["items"][0]["materialProposal"].is_null());
    fs::copy(&step, &archive)?;
    studio.tool("propose_material", proposal.clone()).await?;
    studio.review_row("confirmed", &["2/5"]).await?;
    let queued = studio.tool("render", order.clone()).await?;
    let result = studio.finish(&queued["jobId"]).await?;
    assert_eq!(result["state"]["kind"], "done", "{result}");
    let revision = studio.tool("generate", json!({})).await?;
    let review = studio
        .tool("review", json!({"revision":revision["revision"]}))
        .await?;
    assert_eq!(review["gate"], "draft");
    assert_eq!(review["sha256"], revision["sha256"]);
    let slot = studio
        .tool("render_targets", json!({"pageId":TARGET,"slot":SLOT}))
        .await?;
    let png =
        fs::read(source.project_file(PROJECT, slot["cad"]["image"].as_str().ok_or("图位图片")?)?)?;
    check_workbook(&studio.download(&revision["revision"]).await?, &png)?;
    studio.review_row("withdrawn", &[]).await?;
    studio
        .assert_render_blocked(order.clone(), "焦点不在本工序")
        .await?;
    studio.tool("propose_material", proposal.clone()).await?;
    studio
        .assert_render_blocked(order.clone(), "还没对上")
        .await?;
    let mut correction = proposal;
    correction["occurrences"] = json!([]);
    correction["reason"] = json!("撤回错配");
    assert_eq!(
        studio.tool("propose_material", correction).await?["status"],
        "withdrawn"
    );
    studio
        .assert_render_blocked(order, "焦点不在本工序")
        .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI 与公开 cylinder_twice STEP"]
async fn native_agent_keeps_prior_artifacts_when_a_restored_step_loses_an_occurrence() -> Result {
    use futures_util::StreamExt;
    use sop_model::ViewDirection;

    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    sample::assert_solidcraft_pin(&exe)?;
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870",
    );
    let studio = Studio::new(&exe, &step, "请画两处已分配零件的前视图")?;
    studio.recipe(2).await?;
    studio.review_row("confirmed", &["2/4", "2/5"]).await?;
    let other = studio.api(&format!("pages/{OTHER}"), None).await?;
    let initial = order_for(&["2/4", "2/5"], "front");
    let queued = studio.tool("render", initial.clone()).await?;
    let first = studio.finish(&queued["jobId"]).await?;
    assert_eq!(first["state"]["kind"], "done", "{first}");
    let page = studio.api(&format!("pages/{TARGET}"), None).await?;
    let image = page["panels"][0]["image"].as_str().ok_or("图位图片")?;
    let source = Store::open(studio.dir.path().join("studio"))?;
    let image_path = source.project_file(PROJECT, image)?;
    let png = fs::read(&image_path)?;
    let rev = studio.tool("generate", json!({})).await?["revision"].clone();
    let xlsx = studio.download(&rev).await?;
    check_workbook(&xlsx, &png)?;

    // 合法 STEP，只移除第二个装配关系；模拟用不对应的修订恢复归档文件，不改导入记录。
    let (archive, _) = source.step_source(PROJECT)?;
    let original = fs::read_to_string(&archive)?;
    let revised = original
        .lines()
        .filter(|line| {
            !["#95=", "#96=", "#97=", "#98=", "#99="]
                .iter()
                .any(|key| line.starts_with(key))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let revised_file = studio.dir.path().join("one-occurrence.step");
    fs::write(&revised_file, &revised)?;
    let tree =
        SolidCraft::new(&exe).assembly(&revised_file, &studio.dir.path().join("revision-cad"))?;
    let remaining: Vec<_> = sop_ingest::read_occurrences(&tree)?
        .into_iter()
        .filter(|occurrence| !occurrence.bodies.is_empty())
        .map(|occurrence| occurrence.occurrence_id)
        .collect();
    assert_eq!(remaining, ["2/4"], "修订只留下另一个同名实例");
    fs::write(&archive, &revised)?;
    studio
        .assert_render_blocked(initial, "原裁定因 STEP 原件或 BOM 行有变已失效")
        .await?;
    assert_eq!(studio.api(&format!("pages/{TARGET}"), None).await?, page);
    assert_eq!(fs::read(&image_path)?, png);
    assert_eq!(studio.download(&rev).await?, xlsx);

    // 不靠工程师确认、图号自动对上的行，在作业里报原件不符。
    let matched = Studio::with_bom(
        &exe,
        &step,
        "整件出图",
        sample::bom_xlsx_rows(
            &[["PART-1", "1", "支架", "1", "PC"]],
            Some("cylinder_twice"),
        )?,
    )?;
    matched.recipe(1).await?;
    let matched_store = Store::open(matched.dir.path().join("studio"))?;
    fs::write(matched_store.step_source(PROJECT)?.0, &revised)?;
    let queued = matched.tool("render", order("2", "front")).await?;
    let rejected = matched.finish(&queued["jobId"]).await?;
    assert_eq!(rejected["state"]["code"], "sourceMismatch", "{rejected}");
    let reply = matched
        .app
        .clone()
        .oneshot(
            Request::get(format!(
                "/api/conversations/{}/events",
                matched.conversation
            ))
            .header(header::HOST, "127.0.0.1")
            .body(Body::empty())?,
        )
        .await?;
    assert_eq!(reply.status(), StatusCode::OK);
    let mut stream = reply.into_body().into_data_stream();
    let failed = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(frame) = stream.next().await {
            let frame = frame?;
            for line in std::str::from_utf8(&frame)?
                .lines()
                .filter_map(|line| line.strip_prefix("data: "))
            {
                let event: ChatEvent = serde_json::from_str(line)?;
                if let EventBody::Job {
                    job_id,
                    state: JobState::Failed { message },
                    ..
                } = event.body
                    && queued["jobId"] == job_id
                {
                    return Result::Ok(message);
                }
            }
        }
        Err("事件流未包含出图失配".into())
    })
    .await??;
    assert_eq!(rejected["state"]["reason"], failed.as_str());
    assert!(failed.contains("恢复原件"), "{failed}");

    // 恢复摘要相符的原件后，明确切换到工序已分配的两个实体的上视图。
    fs::write(&archive, original)?;
    let retry = order_for(&["2/4", "2/5"], "top");
    let queued = studio.tool("render", retry).await?;
    assert_eq!(
        studio.finish(&queued["jobId"]).await?["state"]["kind"],
        "done"
    );
    let after = studio.api(&format!("pages/{TARGET}"), None).await?;
    assert_eq!(after["panels"].as_array().ok_or("工序图")?.len(), 1);
    assert_eq!(after["panels"][0]["id"], PANEL);
    assert_ne!(after["panels"][0]["image"], image);
    let project = source.project(PROJECT)?;
    let view = project
        .views
        .iter()
        .find(|view| view.id == PANEL)
        .ok_or("工序视图")?;
    let ViewSource::Cad { recipe } = &view.source else {
        return Err("不是原生 CAD 视图".into());
    };
    assert_eq!(recipe.direction, Some(ViewDirection::Top));
    assert_eq!(
        recipe
            .selectors
            .iter()
            .map(|selector| selector.occurrence_path.as_str())
            .collect::<Vec<_>>(),
        ["2/4", "2/5"]
    );
    let [x, y, z] = std::array::from_fn(|i| recipe.camera.eye[i] - recipe.camera.target[i]);
    assert!(z.is_normal() && z > 0.0 && x.abs() + y.abs() < z * 1e-7);
    let fresh_image = after["panels"][0]["image"].as_str().ok_or("重试工序图")?;
    let fresh_png = fs::read(source.project_file(PROJECT, fresh_image)?)?;
    assert_ne!(fresh_png, png);
    let fresh_rev = studio.tool("generate", json!({})).await?["revision"].clone();
    assert_ne!(fresh_rev, rev);
    check_workbook(&studio.download(&fresh_rev).await?, &fresh_png)?;
    assert_eq!(studio.api(&format!("pages/{OTHER}"), None).await?, other);
    let unambiguous = Studio::new(&exe, &revised_file, "按唯一匹配实例出图")?;
    unambiguous.recipe(1).await?;
    unambiguous.review_row("confirmed", &["2/4"]).await?;
    let queued = unambiguous.tool("render", order("2/4", "top")).await?;
    assert_eq!(
        unambiguous.finish(&queued["jobId"]).await?["state"]["kind"],
        "done"
    );
    assert_eq!(studio.download(&rev).await?, xlsx);
    Ok(())
}

#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI 与公开 cylinder_twice STEP"]
async fn native_cad_choice_records_only_a_current_engineer_selection() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    sample::assert_solidcraft_pin(&exe)?;
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    let mut studio = Studio::new(&exe, &step, "这道工序只装一件，未确认装配位置，请先问我")?;
    studio.recipe(1).await?;
    studio.recipe_at(OTHER, 1).await?;
    studio
        .assert_render_blocked(order("2/5", "top"), "还没对上")
        .await?;
    studio.review_row("confirmed", &["2/4", "2/5"]).await?;
    let targets = json!({"pageId":TARGET,"materialSeq":1});
    let ask = json!({"cadSelection":targets});
    let needs_choice = json!({"kind":"blocked","code":"cadSelectionRequired",
            "reason":"出图前需要确认 CAD 实例。请在 Agent 的选件提问中选择。"});
    studio
        .public_render_refusal(
            order("02/004", "top"),
            "cadSelection",
            needs_choice.clone(),
            None,
        )
        .await?;
    let generic_refusal =
        json!({"kind":"blocked","reason":"工具未获准或缺少所需条件，请核对工序状态"});
    studio
        .public_render_refusal(
            order("2", "top"),
            "不在本工序",
            generic_refusal.clone(),
            None,
        )
        .await?;
    studio
        .assert_render_blocked(order_for(&["2/4", "2/5"], "top"), "实例组合未确定")
        .await?;
    let generic = studio
        .tool(
            "ask",
            json!({
                "question":"按现有信息核对一件？",
                "options":[{"label":"STEP 实例 2/5","sources":[{"kind":"cad","reference":"2/5"}]}],
            }),
        )
        .await?;
    studio
        .answer(
            generic["questionId"].as_str().ok_or("普通问答")?,
            AnswerChoice::Choice { index: 0 },
        )
        .await?;
    assert!(studio.tool("render_targets", targets.clone()).await?["cadSelection"].is_null());
    studio
        .assert_render_blocked(order("2/5", "top"), "cadSelection")
        .await?;
    let asked = studio.tool("ask", ask.clone()).await?;
    let qid = asked["questionId"].as_str().ok_or("工序选择问题")?;
    let store = Store::open(studio.dir.path().join("studio"))?;
    let (_, archived) = store.step_source(PROJECT)?;
    let events = store.events(&studio.conversation, 0)?;
    let scope = events
        .iter()
        .find_map(|event| match &event.body {
            EventBody::Ask {
                question_id,
                options,
                cad_selection: Some(scope),
                ..
            } if question_id == qid && event.actor == Actor::Studio => Some((scope, options)),
            _ => None,
        })
        .ok_or("未产生 Studio 选件问题")?;
    assert_eq!(scope.0.project_id, PROJECT);
    assert_eq!(scope.0.page_id, TARGET);
    assert_eq!(scope.0.operation_id, TARGET);
    assert_eq!((scope.0.material_seq, scope.0.bom_row), (1, 2));
    let record = store.ingest_record(PROJECT)?;
    assert_eq!(
        scope.0.bom_evidence_sha256,
        sop_store::sha256_hex(&serde_json::to_vec(&(
            &record.bom[0],
            Option::<&String>::None
        ))?)
    );
    assert_eq!(scope.0.step_sha256, archived.sha256);
    assert_eq!(scope.0.occurrences, ["2/4", "2/5"]); // 根组件 2 没有自身实体，不是选项。
    studio
        .public_render_refusal(
            order("2/5", "top"),
            "cadSelection",
            needs_choice.clone(),
            Some(json!({"questionId":qid,"projectId":PROJECT,"pageId":TARGET,
                "operationId":TARGET,"materialSeq":1})),
        )
        .await?;
    assert!(!store.events(&studio.conversation, 0)?.iter().any(|event| {
        matches!(&event.body, EventBody::Answer { question_id, .. } if question_id == qid)
    }));
    assert_eq!(
        scope
            .1
            .iter()
            .map(|option| option.label.as_str())
            .collect::<Vec<_>>(),
        ["STEP 实例 2/4", "STEP 实例 2/5"]
    );
    assert!(studio.tool("render_targets", targets.clone()).await?["cadSelection"].is_null());
    studio
        .answer(
            qid,
            AnswerChoice::Other {
                text: "先核对 STEP 实例 2/5".into(),
            },
        )
        .await?;
    assert!(studio.tool("render_targets", targets.clone()).await?["cadSelection"].is_null());

    let older = studio.tool("ask", ask.clone()).await?;
    let older = older["questionId"].as_str().ok_or("较早的工序选择问题")?;
    let asked = studio.tool("ask", ask.clone()).await?;
    let qid = asked["questionId"].as_str().ok_or("工序选择问题")?;
    assert_eq!(
        studio
            .post_answer(older, AnswerChoice::Choice { index: 0 })
            .await?
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        studio
            .post_answer(older, AnswerChoice::Skipped)
            .await?
            .status(),
        StatusCode::CONFLICT,
    );
    assert!(
        !store.events(&studio.conversation, 0)?.iter().any(|e| {
            matches!(&e.body, EventBody::Answer {question_id,..} if question_id==older)
        })
    );
    assert!(studio.tool("render_targets", targets.clone()).await?["cadSelection"].is_null());
    studio
        .answer(qid, AnswerChoice::Choice { index: 1 })
        .await?;
    let proof = studio.tool("render_targets", targets.clone()).await?["cadSelection"].clone();
    assert_eq!(proof, json!({"questionId":qid,"occurrence":"2/5"}));
    assert!(
        studio
            .tool("render_targets", json!({"pageId":OTHER,"materialSeq":1}))
            .await?["cadSelection"]
            .is_null()
    );

    let mut state = Store::open(studio.dir.path().join("studio"))?;
    let second_project = "native-scope-peer";
    let route = studio.dir.path().join("route.csv");
    let bom = studio.dir.path().join("bom.xlsx");
    let tree = SolidCraft::new(&exe).assembly(&step, &studio.dir.path().join("cad"))?;
    state.create_project(
        import_project(
            ProjectMeta {
                id: second_project.into(),
                name: "另一个合成项目".into(),
                model: String::new(),
                revision: "1".into(),
            },
            &route,
            &bom,
            &tree,
            &[],
        )?,
        &[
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
        ],
        Some(2),
        None,
    )?;
    studio.request(Method::POST, &format!("/api/projects/{second_project}/pages/{TARGET}/recipe"), Some(json!({
        "by":"测试工程师","basis":"合成跨项目核验","kind":"assembly","hsf":false,"esd":false,"noNewMaterial":false,
        "steps":["按工艺路线核对"],"parameters":[],
        "materials":[{"kind":"bom","bomRow":2,"quantity":{"kind":"count","value":1},
            "basis":{"kind":"routing","reference":"合成路线用量栏"}}]
    })), false).await?;
    for project in [PROJECT, second_project] {
        let model = state.conversation(&studio.conversation)?.model;
        let cid = state
            .create_conversation("独立核对", Some(project), ChatMode::Dispatch, model.clone())?
            .id;
        state.start_turn(
            &cid,
            UserMessage {
                text: "读取本对话资料".into(),
                mentions: vec![],
                focus: None,
                attachments: vec![],
            },
            ChatMode::Dispatch,
            model,
        )?;
        let seat = studio.state.open_seat(&cid, "main", SeatRole::Main)?;
        let arguments = targets.clone();
        let public = studio.app.clone().oneshot(Request::post(format!("/mcp/{cid}/main"))
            .header(header::HOST,"127.0.0.1").header(header::CONTENT_TYPE,"application/json")
            .header(TOKEN_HEADER,seat)
            .body(Body::from(serde_json::to_vec(&json!({
                "jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"render_targets","arguments":arguments}
            }))?))?).await?;
        let data: Value = serde_json::from_slice(&to_bytes(public.into_body(), 32 * 1024).await?)?;
        assert_ne!(data["result"]["isError"], true);
        let output: Value = serde_json::from_str(
            data["result"]["content"][0]["text"]
                .as_str()
                .ok_or("工序候选")?,
        )?;
        assert_eq!(output["bomRow"], 2);
        // 确认过的项目只剩两个实体；另一个项目还有同图号的空父级。
        let total = if project == PROJECT { 2 } else { 3 };
        assert_eq!(output["candidates"]["total"], total);
        assert!(output["cadSelection"].is_null(), "不继承另一对话的选择证据");
        let wrong = studio
            .app
            .clone()
            .oneshot(
                Request::post(format!("/api/conversations/{cid}/questions/{qid}/answer"))
                    .header(header::HOST, "127.0.0.1")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"answer":{"kind":"choice","index":1}}"#))?,
            )
            .await?;
        assert_eq!(wrong.status(), StatusCode::NOT_FOUND);
        assert_eq!(state.turns(&cid)?.len(), 1);
        assert!(
            !state
                .events(&cid, 0)?
                .iter()
                .any(|e| matches!(e.body, EventBody::Answer { .. }))
        );
    }

    studio
        .public_render_refusal(
            order("2/4", "top"),
            "cadSelection",
            needs_choice.clone(),
            None,
        )
        .await?;
    let queued = studio.tool("render", order("2/5", "top")).await?;
    assert_eq!(
        studio.finish(&queued["jobId"]).await?["state"]["kind"],
        "done"
    );
    let project = store.project(PROJECT)?;
    let view = project
        .views
        .iter()
        .find(|view| view.id == PANEL)
        .ok_or("图位")?;
    let ViewSource::Cad { recipe } = &view.source else {
        return Err("未保存 CAD 配方".into());
    };
    assert_eq!(recipe.selectors[0].occurrence_path, "2/5");
    assert!(recipe.camera.target[0] > 55.0, "相同图号第二件应在装配右侧");

    let drafts = studio.api(&format!("pages/{TARGET}/drafts"), None).await?;
    assert!(
        drafts[0]["sources"]
            .as_array()
            .ok_or("选件出处")?
            .iter()
            .any(|source| source["kind"] == "engineer"
                && source["reference"] == format!("工序选件 {qid}：2/5"))
    );
    let step_path = store.step_source(PROJECT)?.0;
    let archived_bytes = fs::read(&step_path)?;
    let mut mismatched = archived_bytes.clone();
    mismatched.push(b'\n');
    fs::write(&step_path, mismatched)?;
    studio
        .assert_render_blocked(order("2/5", "top"), "原裁定因 STEP 原件或 BOM 行有变已失效")
        .await?;
    fs::write(&step_path, archived_bytes)?;
    let pending = studio.tool("ask", ask).await?;
    studio
        .assert_render_blocked(order("2/5", "top"), "cadSelection")
        .await?;
    let qid = pending["questionId"].as_str().ok_or("待确认问题")?;
    let (source, _) = store.step_source(PROJECT)?;
    let original = fs::read(&source)?;
    let mut restored_wrong = original.clone();
    restored_wrong.push(b'\n'); // 同一有效模型，但不是已确认摘要的原件。
    fs::write(&source, restored_wrong)?;
    studio
        .public_render_refusal(
            order("2/5", "top"),
            "原裁定因 STEP 原件或 BOM 行有变已失效",
            generic_refusal,
            None,
        )
        .await?;
    let response = studio
        .post_answer(qid, AnswerChoice::Choice { index: 0 })
        .await?;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let events = store.events(&studio.conversation, 0)?;
    assert!(
        !events
            .iter()
            .any(|e| matches!(&e.body,EventBody::Answer{question_id,..} if question_id==qid))
    );
    assert!(studio.tool("render_targets", targets.clone()).await?["cadSelection"].is_null());
    fs::write(&source, original)?;
    // 人工工序工作台的明确选件不经过 Agent 问答门禁。
    let manual = studio
        .api(
            &format!("pages/{OTHER}/views"),
            Some(order("2/4", "top")["order"].clone()),
        )
        .await?;
    let manual = studio.finish(&manual["id"]).await?;
    assert_eq!(manual["state"]["kind"], "done");
    let page = studio.api(&format!("pages/{OTHER}"), None).await?;
    let id = page["panels"][0]["viewId"].as_str().ok_or("人工工位")?;
    let project = store.project(PROJECT)?;
    let manual = project
        .views
        .iter()
        .find(|v| v.id == id)
        .ok_or("人工视图")?;
    let ViewSource::Cad { recipe } = &manual.source else {
        return Err("不是人工 CAD 图".into());
    };
    assert_eq!(recipe.selectors[0].occurrence_path, "2/4");
    assert!(recipe.camera.target[0].abs() < 15.0);
    assert_eq!(
        studio.api(&format!("pages/{OTHER}/drafts"), None).await?,
        json!([])
    );

    studio.recipe_at(OTHER, 0).await?;
    studio.recipe(2).await?;
    assert!(studio.tool("render_targets", targets).await?["cadSelection"].is_null());
    studio
        .assert_render_blocked(order("2/4", "top"), "cadSelection")
        .await?;
    let mut hide = order_for(&["2/4", "2/5"], "top");
    hide["order"]["hidden"] = json!(["2/04"]);
    studio.assert_render_blocked(hide, "不能用 hidden").await?;
    let full = studio
        .tool("render", order_for(&["2/4", "2/5"], "top"))
        .await?;
    assert_eq!(
        studio.finish(&full["jobId"]).await?["state"]["kind"],
        "done"
    );
    let full_ask = studio
        .tool(
            "ask",
            json!({"cadSelection":{"pageId":TARGET,"materialSeq":1}}),
        )
        .await?;
    let full_id = full_ask["questionId"].as_str().ok_or("全量工序选件问题")?;
    studio
        .answer(full_id, AnswerChoice::Choice { index: 0 })
        .await?;
    let queued = studio.tool("render", order("2/4", "top")).await?;
    assert_eq!(
        studio.finish(&queued["jobId"]).await?["state"]["kind"],
        "done"
    );
    let project = store.project(PROJECT)?;
    let view = project
        .views
        .iter()
        .find(|v| v.id == PANEL)
        .ok_or("原工序图位")?;
    let ViewSource::Cad { recipe } = &view.source else {
        return Err("未保存 CAD 配方".into());
    };
    assert_eq!(recipe.selectors[0].occurrence_path, "2/4");
    assert!(
        recipe.camera.target[0].abs() < 15.0,
        "同一图号第一件应在装配原点附近"
    );

    // 模拟项目中已有可信的分料实例登记；它不是 Agent 提供的新参数。
    studio.recipe(1).await?;
    let mut store = Store::open(studio.dir.path().join("studio"))?;
    let mut pages = store.pages(PROJECT)?;
    let page = pages
        .iter_mut()
        .find(|p| p.id == TARGET)
        .ok_or("登记工序")?;
    page.materials[0].occurrences = vec!["2/5".into()];
    let project = store.project(PROJECT)?;
    store.put_project(&project, &pages)?;
    assert!(
        studio
            .tool("render_targets", json!({"pageId":TARGET,"materialSeq":1}))
            .await?["cadSelection"]
            .is_null()
    );
    studio
        .assert_render_blocked(order("2/4", "top"), "实例组合未确定")
        .await?;
    let registered = studio.tool("render", order("2/5", "top")).await?;
    assert_eq!(
        studio.finish(&registered["jobId"]).await?["state"]["kind"],
        "done"
    );
    let project = store.project(PROJECT)?;
    let view = project
        .views
        .iter()
        .find(|v| v.id == PANEL)
        .ok_or("登记图位")?;
    let ViewSource::Cad { recipe } = &view.source else {
        return Err("不是登记实例出图".into());
    };
    assert_eq!(recipe.selectors[0].occurrence_path, "2/5");
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI、Node 与公开 cylinder_twice STEP"]
async fn native_gate_does_not_publish_after_the_engineer_choice_changes_mid_render() -> Result {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    sample::assert_solidcraft_pin(&exe)?;
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    let sidecar = TempDir::new()?;
    symlink(exe.canonicalize()?, sidecar.path().join("engine-real"))?;
    fs::write(
        sidecar.path().join("screenshot_recovery.mjs"),
        include_str!("sample/screenshot_recovery.mjs"),
    )?;
    let launcher = sidecar.path().join("engine");
    fs::write(
        &launcher,
        r#"#!/bin/sh
here=$(dirname "$0")
if [ "$1" = mcp ]; then
  exec node "$here/screenshot_recovery.mjs" "$@"
fi
exec "$here/engine-real" "$@"
"#,
    )?;
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o700))?;
    let mut studio = Studio::new(&launcher, &step, "工序需要工程师选择一个实例")?;
    studio.recipe(1).await?;
    studio.review_row("confirmed", &["2/4", "2/5"]).await?;
    let ask = json!({"cadSelection":{"pageId":TARGET,"materialSeq":1}});
    let first = studio.tool("ask", ask.clone()).await?;
    studio
        .answer(
            first["questionId"].as_str().ok_or("工序选件")?,
            AnswerChoice::Choice { index: 1 },
        )
        .await?;
    let queued = studio.tool("render", order("2/5", "front")).await?;
    assert_eq!(
        studio.finish(&queued["jobId"]).await?["state"]["kind"],
        "done"
    );
    let previous = studio.api(&format!("pages/{TARGET}"), None).await?;
    let revision = studio.tool("generate", json!({})).await?["revision"].clone();
    let original = studio.download(&revision).await?;

    let hold = sidecar.path().join("hold-screenshot-reply");
    fs::write(&hold, b"")?;
    let queued = studio.tool("render", order("2/5", "top")).await?;
    tokio::time::timeout(Duration::from_secs(8), async {
        while !sidecar.path().join("screenshot-reply-held").is_file() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    studio.tool("ask", ask).await?;
    fs::remove_file(&hold)?;
    let failed = studio.finish(&queued["jobId"]).await?;
    assert_eq!(failed["state"]["code"], "selectionChanged", "{failed}");
    assert_eq!(
        studio.api(&format!("pages/{TARGET}"), None).await?,
        previous
    );
    assert_eq!(studio.download(&revision).await?, original);
    Ok(())
}

#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI 和公开双实例 STEP"]
async fn preview_current_cad_question_from_existing_viewer_without_writes() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    sample::assert_solidcraft_pin(&exe)?;
    let mut studio = Studio::new(&exe, &step, "先看看两个实例的真实位置")?;
    studio.recipe(1).await?;
    studio.review_row("confirmed", &["2/4", "2/5"]).await?;
    let ask = json!({"cadSelection":{"pageId":TARGET,"materialSeq":1}});
    let asked = studio.tool("ask", ask.clone()).await?;
    let qid = asked["questionId"].as_str().ok_or("工序选择问题")?;
    let other_id = {
        let store = Store::open(studio.dir.path().join("studio"))?;
        store
            .create_conversation(
                "另一个工程师会话",
                Some(PROJECT),
                ChatMode::Dispatch,
                store.conversation(&studio.conversation)?.model,
            )?
            .id
    };
    let preview_app = studio.app.clone();
    let request_preview = |conversation: &str, qid: &str| {
        let uri = format!("/api/conversations/{conversation}/questions/{qid}/cad-preview");
        let app = preview_app.clone();
        async move {
            let response = app
                .oneshot(
                    Request::get(uri)
                        .header(header::HOST, "127.0.0.1")
                        .body(Body::empty())?,
                )
                .await?;
            let (head, body) = response.into_parts();
            assert_eq!(head.headers[header::CACHE_CONTROL], "no-store");
            let body: Value = serde_json::from_slice(&to_bytes(body, 16 * 1024).await?)?;
            Result::Ok((head.status, body))
        }
    };
    assert_eq!(
        request_preview(&other_id, qid).await?.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request_preview(&studio.conversation, qid).await?.1["code"],
        "cadPreviewNeedsViewer"
    );
    let closed = studio.api("viewer", None).await?;
    assert_eq!(closed["session"], "closed");
    assert!(closed["job"].is_null() && closed["model"].is_null());
    let prepared = studio.api("viewer", Some(json!({}))).await?;
    let ready = tokio::time::timeout(Duration::from_secs(25), async {
        loop {
            let current = studio.api("viewer", None).await?;
            assert_ne!(current["job"]["state"]["kind"], "failed", "{current}");
            if current["session"] == "ready" && current["job"]["state"]["kind"] == "done" {
                return Result::Ok(current);
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await??;
    assert_eq!(ready["job"]["id"], prepared["id"]);
    let mut store = Store::open(studio.dir.path().join("studio"))?;
    let before_events = store.events(&studio.conversation, 0)?;
    let page = format!("pages/{TARGET}");
    let before_page = studio.api(&page, None).await?;
    let jobs = format!("/api/renders?projectId={PROJECT}");
    let before_jobs = studio.request(Method::GET, &jobs, None, false).await?;
    let (status, body) = request_preview(&studio.conversation, qid).await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    let preview: sop_model::CadCandidatePreview = serde_json::from_value(body)?;
    assert_eq!(
        (preview.question_id.as_str(), preview.project_id.as_str()),
        (qid, PROJECT)
    );
    assert_eq!(
        (
            preview.page_id.as_str(),
            preview.operation_id.as_str(),
            preview.material_seq
        ),
        (TARGET, TARGET, 1)
    );
    assert_eq!(preview.step, ready["step"]);
    assert_eq!(preview.model, ready["model"]);
    let glb = studio
        .request(
            Method::GET,
            &format!("/api/projects/{PROJECT}/files/{}", preview.model),
            None,
            false,
        )
        .await?;
    assert!(glb.starts_with(b"glTF"));
    assert_eq!(preview.candidates.len(), 2);
    for (candidate, path, pick_x, min, max) in [
        (
            &preview.candidates[0],
            "2/4",
            0.0,
            [-10., -10., 0.],
            [10., 10., 30.],
        ),
        (
            &preview.candidates[1],
            "2/5",
            75.0,
            [60., -10., 0.],
            [90., 10., 20.],
        ),
    ] {
        assert_eq!(candidate.occurrence, path);
        for i in 0..3 {
            assert!((candidate.bounds.min[i] - min[i]).abs() < 1e-6);
            assert!((candidate.bounds.max[i] - max[i]).abs() < 1e-6);
        }
        let bounds = studio
            .api(
                "viewer/bounds",
                Some(json!({"step":preview.step,"occurrence":path})),
            )
            .await?;
        assert_eq!(bounds, serde_json::to_value(candidate.bounds)?);
        let hit = studio
            .api(
                "viewer/pick",
                Some(json!({
                    "step":preview.step,"origin":[pick_x,0.,100.],"direction":[0.,0.,-1.]
                })),
            )
            .await?;
        assert_eq!(hit["occurrence"], path, "{hit}");
    }
    assert_eq!(store.events(&studio.conversation, 0)?, before_events);
    assert_eq!(studio.api(&page, None).await?, before_page);
    assert_eq!(
        studio.request(Method::GET, &jobs, None, false).await?,
        before_jobs
    );
    assert_eq!(studio.api("viewer", None).await?, ready);

    studio.recipe(2).await?;
    assert_eq!(
        request_preview(&studio.conversation, qid).await?.1["code"],
        "cadPreviewStale"
    );
    studio.recipe(1).await?;
    let (archive, _) = store.step_source(PROJECT)?;
    let original = fs::read(&archive)?;
    let mut changed = original.clone();
    changed.extend_from_slice(b"\n/* public fixture differs */\n");
    fs::write(&archive, changed)?;
    assert_eq!(
        request_preview(&studio.conversation, qid).await?.0,
        StatusCode::CONFLICT
    );
    fs::write(&archive, original)?;
    let latest = studio.tool("ask", ask).await?;
    let latest = latest["questionId"].as_str().ok_or("最新工序选件问题")?;
    assert_eq!(
        request_preview(&studio.conversation, qid).await?.1["code"],
        "cadPreviewStale"
    );
    assert_eq!(
        request_preview(&studio.conversation, latest).await?.0,
        StatusCode::OK
    );
    let conversation = studio.conversation.clone();
    studio
        .answer(latest, AnswerChoice::Choice { index: 1 })
        .await?;
    assert_eq!(
        request_preview(&conversation, latest).await?.1["code"],
        "cadPreviewStale"
    );
    let make_question = || {
        studio.tool(
            "ask",
            json!({"cadSelection":{"pageId":TARGET,"materialSeq":1}}),
        )
    };
    let completed = make_question().await?;
    let completed = completed["questionId"].as_str().ok_or("正常结束的提问")?;
    store.finish_turn(&studio.turn, TurnOutcome::Completed)?;
    assert_eq!(
        request_preview(&conversation, completed).await?.0,
        StatusCode::OK
    );
    let model = store.conversation(&conversation)?.model;
    let next = store.start_turn(
        &conversation,
        UserMessage {
            text: "改做另一个任务".into(),
            mentions: vec![],
            focus: None,
            attachments: vec![],
        },
        ChatMode::Dispatch,
        model,
    )?;
    assert_eq!(
        request_preview(&conversation, completed).await?.1["code"],
        "cadPreviewStale"
    );
    let stopped = make_question().await?;
    let stopped = stopped["questionId"].as_str().ok_or("已停止轮次的提问")?;
    assert_eq!(
        request_preview(&conversation, stopped).await?.0,
        StatusCode::OK
    );
    store.request_turn_stop(&next.id)?;
    assert_eq!(
        request_preview(&conversation, stopped).await?.1["code"],
        "cadPreviewStale"
    );
    store.finish_turn(&next.id, TurnOutcome::Stopped)?;
    assert_eq!(
        request_preview(&conversation, stopped).await?.1["code"],
        "cadPreviewStale"
    );
    Ok(())
}
