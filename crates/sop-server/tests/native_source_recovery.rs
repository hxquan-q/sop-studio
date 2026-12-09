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
use serde_json::{Value, json};
use sop_agent::fake::FakeLauncher;
use sop_ingest::{ProjectMeta, SolidCraft, import_project};
use sop_model::{ChatEvent, ChatMode, EventBody, JobState, ModelRef, UserMessage};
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
    seat: String,
    conversation: String,
    turn: String,
    dir: TempDir,
}

impl Studio {
    fn new(exe: &Path, step: &Path) -> Result<Self> {
        let dir = TempDir::new()?;
        let tree = SolidCraft::new(exe).assembly(step, &dir.path().join("cad"))?;
        let route = dir.path().join("route.csv");
        let bom = dir.path().join("bom.xlsx");
        fs::write(
            &route,
            "工序路线表\n工序号,工序名称,关键工序\nA01,来料检验,否\nA02,装配支架,是\n",
        )?;
        fs::write(&bom, sample::bom_xlsx_with_drawing(Some("cylinder_twice"))?)?;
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
                    text: "确认实例 2/5 的前视图".into(),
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

    async fn tool(&self, name: &str, arguments: Value) -> Result<Value> {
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
        let output = &result["result"];
        assert_ne!(output["isError"], true, "{name}: {output}");
        Ok(serde_json::from_str(
            output["content"][0]["text"].as_str().ok_or("工具输出")?,
        )?)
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

    async fn recipe(&self) -> Result {
        self.api(
            &format!("pages/{TARGET}/recipe"),
            Some(json!({
                "by":"测试工程师","basis":"合成工艺路线","kind":"assembly","hsf":false,"esd":false,
                "noNewMaterial":false,"steps":["按工艺路线核对"],"parameters":[],
                "materials":[{"kind":"bom","bomRow":2,"quantity":{"kind":"count","value":2},
                    "basis":{"kind":"routing","reference":"合成路线用量栏"}}]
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
    json!({"pageId":TARGET,"order":{
        "purpose":"localAssembly","focus":[{"occurrence":occurrence}],"slot":SLOT,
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
#[ignore = "需要 SolidCraft CLI 0.58.1 与公开 cylinder_twice STEP"]
async fn native_agent_keeps_prior_artifacts_when_a_restored_step_loses_an_occurrence() -> Result {
    use futures_util::StreamExt;
    use sop_model::{Actor, ViewDirection, ViewSource};

    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    assert_eq!(SolidCraft::new(&exe).version()?, "0.58.1");
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870",
    );
    let studio = Studio::new(&exe, &step)?;
    studio.recipe().await?;
    let other = studio.api(&format!("pages/{OTHER}"), None).await?;
    let initial = order("2/5", "front");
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
    fs::write(&archive, revised)?;
    let queued = studio.tool("render", initial).await?;
    let rejected = studio.finish(&queued["jobId"]).await?;
    assert_eq!(rejected["state"]["code"], "sourceMismatch", "{rejected}");
    assert_eq!(studio.api(&format!("pages/{TARGET}"), None).await?, page);
    assert_eq!(fs::read(&image_path)?, png);
    assert_eq!(studio.download(&rev).await?, xlsx);

    let reply = studio
        .app
        .clone()
        .oneshot(
            Request::get(format!("/api/conversations/{}/events", studio.conversation))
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

    // 恢复摘要相符的原件，明确选定另一个实例与上视角；不从同名列表的顺序作决定。
    fs::write(&archive, original)?;
    let candidates = studio
        .tool("render_targets", json!({"pageId":TARGET,"materialSeq":1}))
        .await?;
    let chosen = "2/4";
    assert!(
        candidates["candidates"]["items"]
            .as_array()
            .ok_or("候选")?
            .iter()
            .any(|candidate| candidate["occurrence"] == chosen
                && candidate["basis"] == "exactDrawing")
    );
    source.append_event(
        &studio.conversation,
        Some(&studio.turn),
        &Actor::Engineer { name: None },
        EventBody::Steer {
            message: UserMessage {
                text: format!("确认使用实例 {chosen} 的上视图"),
                mentions: vec![],
                focus: None,
                attachments: vec![],
            },
        },
    )?;
    let retry = order(chosen, "top");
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
    assert_eq!(recipe.selectors.len(), 1);
    assert_eq!(recipe.selectors[0].occurrence_path, chosen);
    assert!(
        view.anchors
            .iter()
            .any(|anchor| anchor.occurrence_path.as_deref() == Some(chosen))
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
    assert_eq!(studio.download(&rev).await?, xlsx);
    Ok(())
}
