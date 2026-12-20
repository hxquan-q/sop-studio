//! 对话运行时：用假 Rebon 走一轮的推进、插话、立即插话、停止、出错、防空转、
//! 派子 Agent、主 Agent 进程的复用、换模型重启和空闲回收，以及重启应用时收尾未结束的轮次。
//! 再经 `/api` 走模型服务设置和测试连接、新建对话和事件流、传附件、回答提问、确认计划，
//! 主 Agent 打开项目文件夹并放进附件，以及没启用运行时的情形。
//!
//! 运行：`cargo test -p sop-server --test chat`

mod sample;
#[path = "../../sop-writer/tests/support/mod.rs"]
#[allow(dead_code, reason = "共用辅助里只用到版式和页面")]
mod support;

use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::routing::get;
use futures_util::StreamExt;
use sample::{ROUTE, assembly, bom_xlsx, bom_xlsx_with_drawing, form};
use serde_json::{Value, json};
use sop_agent::fake::FakeLauncher;
use sop_ingest::ProductDraft;
use sop_model::{
    ActivityStage, Actor, ChatEvent, ChatMode, CompanyLibrary, DRAFT_LABEL, EventBody, FlowStep,
    JobState, ModelRef, Page, Project, Revision, SubAgentInfo, SubAgentScope, SubAgentState,
    ToolOutcome, Turn, TurnOutcome, UserMessage,
};
use sop_server::{ApiError, AppState, ChatConfig, SeatRole, TOKEN_HEADER};
use sop_store::{NewTask, Store, StoreError, sha256_hex};
use sop_writer::drawing::Drawing;
use sop_writer::package::{parse_rels, rels_path, resolve_target};
use sop_writer::{BookView, SourceBook};
use support::{layout, page, template, tools};
use tempfile::TempDir;
use tokio::time::Instant;
use tower::ServiceExt;

type TestResult = Result<(), Box<dyn Error>>;

const ID: &str = "demo";
/// 测试用的模型服务密钥，不能出现在对话记录里。
const KEY: &str = "sk-test-secret";
/// 不希望触发空闲回收或空转判定的测试用的时限。
const LONG: Duration = Duration::from_secs(60);

fn library() -> Result<CompanyLibrary, Box<dyn Error>> {
    let mut lib: CompanyLibrary = serde_json::from_value(json!({
        "layouts": [], "standards": [], "tools": [], "stepPhrases": [],
        "standardParts": [], "consumables": []
    }))?;
    lib.layouts.push(layout()?);
    Ok(lib)
}

fn project() -> Result<Project, Box<dyn Error>> {
    Ok(serde_json::from_value(json!({
        "id": ID, "name": "示例产品", "model": "M-1", "revision": "V1.00",
        "route": [{"id": "OP2", "code": "OP2", "name": "装配支架", "kind": "assembly",
                   "keyStation": false, "noNewMaterial": false, "state": {"kind": "draft"}}],
        "book": [{"sheetName": "工序二", "kind": "operation", "operationId": "OP2", "hidden": false}],
        "views": [], "datums": [], "substitutions": []
    }))?)
}

fn recipe() -> Result<Page, Box<dyn Error>> {
    page("OP2", "工序二", 1, tools())
}

fn api<T>(result: Result<T, ApiError>) -> Result<T, Box<dyn Error>> {
    result.map_err(|e| format!("{} {}", e.status, e.message).into())
}

fn model(id: &str) -> ModelRef {
    ModelRef {
        provider_id: "local".into(),
        model: id.into(),
    }
}

fn message(text: &str) -> UserMessage {
    UserMessage {
        text: text.into(),
        mentions: Vec::new(),
        focus: None,
        attachments: Vec::new(),
    }
}

struct Harness {
    dir: TempDir,
    side: Store,
    state: AppState,
    fake: FakeLauncher,
    cid: String,
}

/// 带项目 demo 的存储、两种模型的设置、在本机端口上服务的应用，以及一个归到 demo 的新对话。
async fn harness(idle: Duration, stall: Duration) -> Result<Harness, Box<dyn Error>> {
    harness_with_solidcraft(idle, stall, None).await
}

async fn harness_with_solidcraft(
    idle: Duration,
    stall: Duration,
    solidcraft: Option<PathBuf>,
) -> Result<Harness, Box<dyn Error>> {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    store.put_library(&library()?)?;
    store.put_project(&project()?, &[recipe()?])?;

    let root = dir.path().join("chat");
    fs::create_dir_all(&root)?;
    fs::write(
        root.join("chat-settings.json"),
        serde_json::to_vec(&json!({
            "providers": [{"id": "local", "name": "本机", "baseUrl": "http://127.0.0.1:1",
                           "apiKey": KEY, "models": [
                {"id": "m", "contextWindow": 128000, "maxOutputTokens": 8192, "vision": false},
                {"id": "m2", "contextWindow": 64000, "maxOutputTokens": 4096, "vision": false}]}],
            "subAgents": 3
        }))?,
    )?;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base_url = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    let fake = FakeLauncher::default();
    let mut config = ChatConfig::new(Arc::new(fake.clone()), root, base_url);
    config.idle = idle;
    config.stall = stall;
    let state = AppState::new(store, None, solidcraft)?.with_chat(config)?;
    tokio::spawn(sop_server::serve(listener, state.router()));

    let side = Store::open(dir.path().join("data"))?;
    let cid = side
        .create_conversation("新对话", Some(ID), ChatMode::Dispatch, model("m"))?
        .id;
    Ok(Harness {
        dir,
        side,
        state,
        fake,
        cid,
    })
}

async fn scripted_tool(
    h: &Harness,
    text: &str,
) -> Result<(Turn, ToolOutcome, Option<String>), Box<dyn Error>> {
    let (status, result) = h
        .http(
            Method::POST,
            &format!("/api/conversations/{}/messages", h.cid),
            Some(json!({"message": message(text), "mode": "dispatch", "model": model("m")})),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{result}");
    let turn: Turn = serde_json::from_value(result)?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let output = h
        .events()?
        .into_iter()
        .rev()
        .filter(|e| e.turn_id.as_deref() == Some(&turn.id))
        .find_map(|e| match e.body {
            EventBody::ToolResult {
                outcome,
                output,
                render_job_id,
                ..
            } => {
                assert!(output.is_empty(), "工具正文不写入对话事件");
                Some((outcome, render_job_id))
            }
            _ => None,
        })
        .ok_or("没有 MCP 工具结果")?;
    Ok((turn, output.0, output.1))
}

async fn choose_instance(h: &Harness, page: &Page, occurrence: &str) -> TestResult {
    let scope = json!({"pageId":page.id,"materialSeq":1});
    let (turn, outcome, _) =
        scripted_tool(h, &format!("!tool ask {}", json!({"cadSelection":scope}))).await?;
    assert_eq!(outcome, ToolOutcome::Ok);
    let (id, index) = h
        .events()?
        .into_iter()
        .find_map(|e| match e.body {
            EventBody::Ask {
                question_id,
                cad_selection: Some(s),
                ..
            } if e.turn_id.as_ref() == Some(&turn.id) => s
                .occurrences
                .iter()
                .position(|path| path == occurrence)
                .map(|i| (question_id, i)),
            _ => None,
        })
        .ok_or("没有对应的结构化选件问题")?;
    let uri = format!("/api/conversations/{}/questions/{id}/answer", h.cid);
    let (status, answer) = h
        .http(
            Method::POST,
            &uri,
            Some(json!({"answer":{"kind":"choice","index":index}})),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        h.outcome(&serde_json::from_value(answer)?).await?,
        TurnOutcome::Completed
    );
    Ok(())
}

#[tokio::test]
async fn overlong_recipe_preserves_saved_review_and_check_reports_the_cell() -> TestResult {
    let mut h = harness(LONG, LONG).await?;
    let mut lib = library()?;
    lib.layouts.clear(); // Use the same built-in workbook choice as a new project.
    h.side.put_library(&lib)?;
    let mut project = project()?;
    project.id = "recipe-capacity".into();
    let project = h.side.create_project(
        ProductDraft {
            project,
            bom: Vec::new(),
            bom_fields: Vec::new(),
            bom_sheets: Vec::new(),
            matches: serde_json::from_value(json!({"lines": [], "unmatchedOccurrences": []}))?,
            allocations: Vec::new(),
            findings: Vec::new(),
        },
        &[],
        None,
        None,
    )?;
    let id = &project.id;
    let root = format!("/api/projects/{id}");
    let page = h.side.pages(id)?.into_iter().next().ok_or("没有工序页")?;
    let recipe_uri = format!("{root}/pages/{}/recipe", page.id);
    let review_uri = format!("{root}/review");
    let generate_uri = format!("{root}/generate");
    let recipe = |step| {
        json!({
            "by": "示例工程师", "basis": "合成工序依据", "kind": "assembly",
            "hsf": false, "esd": false, "noNewMaterial": true,
            "steps": [step], "materials": [], "parameters": []
        })
    };
    h.cid = h
        .side
        .create_conversation("复审修订", Some(id), ChatMode::Dispatch, model("m"))?
        .id;
    let turn = h.side.start_turn(
        &h.cid,
        message("按当前工序核验修订"),
        ChatMode::Dispatch,
        model("m"),
    )?;
    let token = h.state.open_seat(&h.cid, "main", SeatRole::Main)?;
    let (status, saved) = h
        .http(Method::POST, &recipe_uri, Some(recipe("核对工装".into())))
        .await?;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, generated) = h.http(Method::POST, &generate_uri, None).await?;
    assert_eq!(status, StatusCode::OK, "{generated}");
    let r1: Revision = serde_json::from_value(generated)?;
    assert_eq!(r1.number, 1);
    let (status, signed) = h
        .http(
            Method::POST,
            &format!("{root}/revisions/1/sign"),
            Some(json!({"sha256": r1.file.sha256, "name": "示例复核人", "role": "reviewer"})),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{signed}");
    let (status, initial_review) = h.http(Method::GET, &review_uri, None).await?;
    assert_eq!(status, StatusCode::OK, "{initial_review}");
    assert_eq!(initial_review["history"]["signatures"], json!([signed]));
    let initial_history = h.side.review(id)?;
    let current = h.mcp(&token, "review", json!({})).await?;
    assert_eq!(current["revision"], 1, "{current}");
    assert_eq!(current["current"], true, "{current}");

    let long = "检".repeat(32_767); // Authoring is allowed; numbered export is not.
    let (status, saved) = h
        .http(Method::POST, &recipe_uri, Some(recipe(long.clone())))
        .await?;
    assert_eq!(status, StatusCode::OK);
    assert!(saved["steps"][0] == long, "草稿保存不能截断");
    let (status, review) = h.http(Method::GET, &review_uri, None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        review["history"]["revisions"],
        initial_review["history"]["revisions"]
    );
    assert_eq!(
        review["history"]["signatures"],
        initial_review["history"]["signatures"]
    );
    assert!(
        h.side.review(id)? == initial_history,
        "已存的 R1 审计记录不随草稿改变"
    );
    let response = h
        .state
        .router()
        .oneshot(
            Request::get(format!("{root}/revisions/1/file"))
                .header(header::HOST, "127.0.0.1:5180")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        sha256_hex(&to_bytes(response.into_body(), 1024 * 1024).await?),
        r1.file.sha256
    );
    let archived = h.mcp(&token, "review", json!({})).await?;
    assert_eq!(archived["revision"], 1, "{archived}");
    assert_eq!(archived["current"], false, "{archived}");
    assert_eq!(
        archived["verdict"],
        review["history"]["audits"][0]["verdict"]
    );
    assert_eq!(archived["gate"], review["gates"][0]["gate"]);
    assert!(h.side.current_revision(id)?.is_none());

    let (status, result) = h.http(Method::POST, &generate_uri, None).await?;
    let message = result["error"].as_str().ok_or("没有生成错误")?;
    assert!(
        [page.id.as_str(), "A5", "32767"]
            .iter()
            .all(|text| message.contains(text)),
        "{result}"
    );
    assert_eq!(status, StatusCode::BAD_REQUEST, "{result}");
    assert_eq!(h.side.latest_revision(id)?, Some(r1.clone()));

    let task = h.side.add_task(
        &h.cid,
        None,
        &Actor::Engineer { name: None },
        NewTask {
            title: "生成有效工作簿".into(),
            done_when: "有当前有效工作簿".into(),
            step: FlowStep::Generate,
            depends_on: Vec::new(),
            operation_ids: vec![page.operation_id.clone()],
        },
    )?;
    h.mcp(&token, "start_task", json!({"taskId": task.id}))
        .await?;
    let checked = h.mcp(&token, "check", json!({})).await?;
    assert_eq!(checked["revision"], Value::Null, "{checked}");
    assert!(
        checked["problems"][0]
            .as_str()
            .is_some_and(|problem| problem.contains("A5") && problem.contains("32767")),
        "{checked}"
    );
    let completed = h
        .mcp(&token, "complete_task", json!({"taskId": task.id}))
        .await?;
    assert_eq!(completed["state"]["kind"], "done", "{completed}");
    let (status, saved) = h
        .http(
            Method::POST,
            &recipe_uri,
            Some(recipe("重新核对工装".into())),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, generated) = h.http(Method::POST, &generate_uri, None).await?;
    assert_eq!(status, StatusCode::OK, "{generated}");
    let r2: Revision = serde_json::from_value(generated)?;
    assert_eq!(r2.parent, Some(1));
    assert_eq!(h.side.current_revision(id)?, Some(r2));
    let review = h.mcp(&token, "review", json!({})).await?;
    assert_eq!(review["revision"], 2, "{review}");
    assert_eq!(review["current"], true, "{review}");
    let checked = h.mcp(&token, "check", json!({})).await?;
    assert_eq!(checked["revision"], 2, "{checked}");
    assert_eq!(checked["total"], 0, "无拦截的 R2 没有剩余问题：{checked}");

    let layout = h
        .side
        .library()?
        .layouts
        .into_iter()
        .next()
        .ok_or("没有母版")?;
    fs::write(
        h.side.root().join("library").join(layout.template_file),
        b"not a workbook",
    )?;
    assert!(
        matches!(h.side.current_revision(id), Err(StoreError::Write(_))),
        "无关的母版错误应原样返回"
    );
    let (status, _) = h.http(Method::POST, &generate_uri, None).await?;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    h.side.finish_turn(&turn.id, TurnOutcome::Completed)?;
    Ok(())
}

#[tokio::test]
#[ignore = "需要公开 cylinder_twice STEP 和 SolidCraft CLI 0.53.0：SOP_PUBLIC_STEP 与 SOP_SOLIDCRAFT"]
async fn chat_uses_real_step_evidence_to_place_a_draft_picture_in_excel() -> TestResult {
    let solidcraft =
        PathBuf::from(std::env::var_os("SOP_SOLIDCRAFT").ok_or("缺少 SOP_SOLIDCRAFT")?);
    let step = fs::read(std::env::var_os("SOP_PUBLIC_STEP").ok_or("缺少 SOP_PUBLIC_STEP")?)?;
    // https://github.com/tangency-labs/solidcraft/blob/v0.53.0/tests/step-conformance/cylinder_twice.step
    assert_eq!(
        sha256_hex(&step),
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    let mut h = harness_with_solidcraft(LONG, LONG, Some(solidcraft)).await?;
    let mut library = library()?;
    let first = &mut library.layouts[0];
    first.map.panel_slots.push("E6:H8".into());
    let tpl = h.side.root().join("library").join(&first.template_file);
    fs::create_dir_all(tpl.parent().ok_or("没有母版目录")?)?;
    fs::write(
        &tpl,
        template(first)?.to_package("模板", first)?.to_bytes()?,
    )?;
    h.side.put_library(&library)?;
    h.cid = h
        .side
        .create_conversation("公开样件", None, ChatMode::Dispatch, model("m"))?
        .id;
    let mut attachments = Vec::new();
    for (name, bytes) in [
        ("路线.csv", ROUTE.as_bytes().to_vec()),
        ("bom.xlsx", bom_xlsx_with_drawing(Some("cylinder_twice"))?),
        ("公开样件.step", step),
    ] {
        let (status, item) = h.attach(&h.cid, name, bytes).await?;
        assert_eq!(status, StatusCode::OK, "{item}");
        attachments.push(item["id"].as_str().ok_or("没有附件编号")?.to_owned());
    }
    let folder = h.dir.path().join("公开样件");
    let (_, opened, _) = scripted_tool(
        &h,
        &format!(
            "项目放在 {}\n!tool open_folder {}",
            folder.display(),
            json!({"path": folder, "attachments": attachments})
        ),
    )
    .await?;
    assert_eq!(opened, ToolOutcome::Ok);
    let conversation = h.side.conversation(&h.cid)?;
    let pid = conversation.project_id.as_deref().ok_or("没有项目编号")?;
    let project = format!("/api/projects/{pid}");
    let (status, imported) = h
        .http(Method::GET, &format!("{project}/ingest"), None)
        .await?;
    assert_eq!(status, StatusCode::OK, "{imported}");
    assert_eq!(
        imported["matches"]["lines"][0]["candidates"]
            .as_array()
            .map(Vec::len),
        Some(2),
        "{imported}"
    );
    let pages = h.side.pages(pid)?;
    let page = pages
        .iter()
        .find(|p| p.header.operation_code == "A01")
        .ok_or("没有装配工序页")?;
    let other = pages
        .iter()
        .find(|p| p.header.operation_code == "A02")
        .ok_or("没有检验工序页")?;
    let (status, saved) = h.http(Method::POST, &format!("{project}/pages/{}/recipe", page.id), Some(json!({
        "by": "工程师", "basis": "合成工序依据", "kind": "assembly", "hsf": false, "esd": false,
        "noNewMaterial": false, "steps": ["确认指定装配位置"], "parameters": [],
        "materials": [{"kind": "bom", "bomRow": 2, "quantity": {"kind": "count", "value": 1}, "basis": {"kind": "engineer", "reference": "合成分料"}}]
    }))).await?;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let original_chat = h.cid.clone();
    h.cid = h
        .side
        .create_conversation("核对候选", Some(pid), ChatMode::Ask, model("m"))?
        .id;
    let inspection = h
        .side
        .start_turn(&h.cid, message("核对候选"), ChatMode::Ask, model("m"))?;
    let token = h.state.open_seat(&h.cid, "main", SeatRole::Main)?;
    let targets = h
        .mcp(&token, "render_targets", json!({"pageId": page.id}))
        .await?;
    assert_eq!(targets["stepAvailable"], true);
    assert_eq!(targets["slots"][1]["range"], "E6:H8");
    assert_eq!(targets["materials"]["items"][0]["occurrences"], json!([]));
    assert_eq!(targets["materials"]["items"][0]["bomRow"], 2, "{targets}");
    assert_eq!(targets["materials"]["items"][0]["candidateCount"], 2);
    let detail = h
        .mcp(
            &token,
            "render_targets",
            json!({"pageId":page.id,"materialSeq":1}),
        )
        .await?;
    h.side.finish_turn(&inspection.id, TurnOutcome::Completed)?;
    h.cid = original_chat;
    let choices = detail["candidates"]["items"].as_array().ok_or("没有候选")?;
    assert_eq!(choices.len(), 2);
    assert!(choices.iter().all(|c| c["basis"] == "exactDrawing" && c["bodyCount"].as_u64().is_some_and(|b| b > 0)));
    let occurrence = "2/5";
    choose_instance(&h, page, occurrence).await?;
    assert!(
        choices.iter().any(|c| c["occurrence"] == occurrence),
        "{choices:?}"
    );
    let order = |slot| {
        format!(
            "工程师确认画实例 {occurrence}，放在图位 {slot}。\n!tool render {}",
            json!({"pageId": page.id, "order": {"purpose": "localAssembly", "slot": slot, "side": "front", "intent": "看清指定装配位置", "focus": [{"occurrence": occurrence}]}})
        )
    };
    let (archived_path, original_metadata) = h.side.step_source(pid)?;
    let original = fs::read(&archived_path)?;
    assert_eq!(sha256_hex(&original), original_metadata.sha256);
    // 模拟把一份形状一样、仅说明不同的 STEP 从备份误盖到归档。原公开夹具不改动。
    let other_copy = std::str::from_utf8(&original)?.replace(
        "step-conformance generated part",
        "step-conformance restored copy ",
    );
    assert_eq!(other_copy.len(), original.len());
    assert_ne!(sha256_hex(other_copy.as_bytes()), original_metadata.sha256);
    fs::write(&archived_path, &other_copy)?;
    let (failed, outcome, job) = scripted_tool(&h, &order(1)).await?;
    assert!(job.is_none(), "选件依据已改变，不能创建作业");
    let ToolOutcome::Blocked { reason, code: None } = outcome else {
        return Err("错误原件应在出图前被拒绝".into());
    };
    assert!(
        !reason.contains(archived_path.to_str().ok_or("没有归档位置")?),
        "不应交出本机绝对路径：{reason}"
    );
    assert!(h.side.page(pid, &page.id)?.panels.is_empty());
    assert_eq!(
        h.http(
            Method::GET,
            &format!("/api/turns/{}/writes", failed.id),
            None
        )
        .await?
        .1,
        json!([])
    );

    // 恢复归档里的完全相同字节后，工程师显式重试；不重传或改写案件资料。
    fs::write(&archived_path, &original)?;
    let (turn, result) = scripted_render(&h, &order(1)).await?;
    assert_eq!(result["state"]["kind"], "done", "{result}");
    assert!(h.side.page(pid, &other.id)?.panels.is_empty());
    let actual = h.side.page(pid, &page.id)?;
    assert_eq!(actual.panels.len(), 1);
    let panel = &actual.panels[0];
    let png = fs::read(h.side.project_file(pid, &panel.image)?)?;
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let (_, writes) = h
        .http(Method::GET, &format!("/api/turns/{}/writes", turn.id), None)
        .await?;
    assert!(
        writes.as_array().is_some_and(|rows| {
            rows.iter().any(|row| {
                row["after"] == panel.image
                    && row["sources"]
                        .as_array()
                        .is_some_and(|sources| sources.iter().any(|s| s["reference"] == occurrence))
            })
        }),
        "{writes}"
    );
    let (status, revision) = h
        .http(
            Method::POST,
            &format!("{project}/generate"),
            Some(json!({})),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{revision}");
    let download = || {
        Request::get(format!("{project}/revisions/1/file"))
            .header(header::HOST, "127.0.0.1:5180")
            .body(Body::empty())
    };
    let file = h.state.router().oneshot(download()?).await?;
    assert_eq!(file.status(), StatusCode::OK);
    let workbook = to_bytes(file.into_body(), usize::MAX).await?;
    assert_eq!(revision["file"]["sha256"], sha256_hex(&workbook));
    let view = BookView::open(&workbook)?;
    let sheet = view.sheet(&page.sheet_name)?;
    let picture = sheet.shape(&panel.id).ok_or("Excel 缺少指定图位的图")?;
    let from = picture.from.ok_or("Excel 图没有锚点")?;
    assert_eq!((from.col, from.row), (4, 5), "该图锚在第二图位 E6");
    assert_eq!(sheet.text("A5")?.as_deref(), Some("PART-1"));
    assert!(
        sheet
            .text("B2")?
            .is_some_and(|text| text.contains(DRAFT_LABEL))
    );
    assert!(view.sheet(&other.sheet_name)?.shape(&panel.id).is_none());
    assert_eq!(
        picture_sha256(&workbook, &page.sheet_name, &panel.id)?,
        sha256_hex(&png)
    );
    let (status, _) = h
        .http(
            Method::POST,
            &format!("{project}/revisions/1/sign"),
            Some(
                json!({"sha256": revision["file"]["sha256"], "name": "工程师", "role": "drafter"}),
            ),
        )
        .await?;
    assert_eq!(status, StatusCode::CONFLICT, "保留 Agent 草稿时不能署名");
    // 即使会话中已有这个 STEP，错误还原后也不能多挂一张图，现有归档保持不变。
    fs::write(&archived_path, &other_copy)?;
    let (_, warm_result, job) = scripted_tool(&h, &order(0)).await?;
    assert!(matches!(warm_result, ToolOutcome::Blocked { code: None, .. }) && job.is_none());
    assert_eq!(h.side.page(pid, &page.id)?.panels, actual.panels);
    let after = h.state.router().oneshot(download()?).await?;
    assert_eq!(after.status(), StatusCode::OK);
    assert_eq!(to_bytes(after.into_body(), usize::MAX).await?, workbook);
    fs::write(&archived_path, &original)?;
    let second = choices
        .iter()
        .filter_map(|c| c["occurrence"].as_str())
        .find(|&id| id != occurrence)
        .ok_or("没有第二个实例")?;
    choose_instance(&h, page, second).await?;
    let (_, result) = scripted_render(&h, &format!("工程师指定画另一个实例 {second}，放第一图位。\n!tool render {}", json!({"pageId": page.id, "order": {"purpose": "localAssembly", "slot": 0, "side": "back", "intent": "对照另一侧的实例", "context": [occurrence], "focus": [{"occurrence": second}]}}))).await?;
    assert_eq!(result["state"]["kind"], "done", "{result}");
    let second_panel = h
        .side
        .page(pid, &page.id)?
        .panels
        .into_iter()
        .find(|p| p.id != panel.id)
        .ok_or("第一个图位没有配图")?;
    assert_ne!(
        second_panel.image, panel.image,
        "两个图位需各有可区分的图片"
    );
    check_return_with_missing_picture(&h, &project, page, &second_panel, panel).await?;
    Ok(())
}

async fn scripted_render(h: &Harness, call: &str) -> Result<(Turn, Value), Box<dyn Error>> {
    let (turn, outcome, job) = scripted_tool(h, call).await?;
    assert_eq!(outcome, ToolOutcome::Ok);
    let job = job.ok_or("没有出图作业编号")?;
    let (status, result) = h
        .http(Method::GET, &format!("/api/renders/{job}"), None)
        .await?;
    assert_eq!(status, StatusCode::OK, "{result}");
    Ok((turn, result))
}

/// 沿指定工作表、图形锚点和 OOXML 关系定位最终图片，不能把任意包内媒体当成该图位的图。
fn picture_sha256(workbook: &[u8], sheet: &str, panel: &str) -> Result<String, Box<dyn Error>> {
    let book = SourceBook::open(workbook)?;
    let media = embedded_picture_part(&book, sheet, panel)?;
    Ok(sha256_hex(book.package().get(&media).ok_or("缺少图片")?))
}

fn embedded_picture_part(
    book: &SourceBook,
    sheet: &str,
    panel: &str,
) -> Result<String, Box<dyn Error>> {
    let package = book.package();
    let sheet = &book
        .sheets()
        .iter()
        .find(|entry| entry.name == sheet)
        .ok_or("没有工作表")?
        .part;
    let drawing = parse_rels(&package.text(&rels_path(sheet))?)?
        .into_iter()
        .find(|r| r.kind() == "drawing" && !r.external)
        .ok_or("没有绘图关系")?;
    let part = resolve_target(sheet, &drawing.target);
    let anchor = Drawing::parse(&package.text(&part)?)?
        .anchors()?
        .into_iter()
        .find(|anchor| anchor.name == panel)
        .ok_or("没有指定绘图锚点")?;
    let image = parse_rels(&package.text(&rels_path(&part))?)?
        .into_iter()
        .find(|r| r.kind() == "image" && !r.external && anchor.embeds.contains(&r.id))
        .ok_or("图位没有图片关系")?;
    Ok(resolve_target(&part, &image.target))
}

async fn check_return_with_missing_picture(
    h: &Harness,
    project: &str,
    page: &Page,
    lost: &sop_model::Panel,
    kept: &sop_model::Panel,
) -> TestResult {
    let (status, revision) = h
        .http(
            Method::POST,
            &format!("{project}/generate"),
            Some(json!({})),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{revision}");
    assert_eq!(revision["number"], 2);
    let download = || {
        Request::get(format!("{project}/revisions/2/file"))
            .header(header::HOST, "127.0.0.1:5180")
            .body(Body::empty())
    };
    let file = h.state.router().oneshot(download()?).await?;
    assert_eq!(file.status(), StatusCode::OK);
    let original = to_bytes(file.into_body(), usize::MAX).await?;
    assert_eq!(revision["file"]["sha256"], sha256_hex(&original));
    let book = SourceBook::open(&original)?;
    let lost_part = embedded_picture_part(&book, &page.sheet_name, &lost.id)?;
    let kept_part = embedded_picture_part(&book, &page.sheet_name, &kept.id)?;
    assert_ne!(lost_part, kept_part);
    let view = BookView::open(&original)?.sheet(&page.sheet_name)?;
    let anchor = |panel: &sop_model::Panel| {
        view.shape(&panel.id)
            .and_then(|s| s.from)
            .map(|p| (p.col, p.row))
    };
    assert_eq!(anchor(lost), Some((0, 5)));
    assert_eq!(anchor(kept), Some((4, 5)));
    let mut returned = book.package().clone();
    // 归还的 XLSX 仍保留原图位与关系，但首张图的部件没有随文件送回。
    returned.remove(&lost_part);
    let kept_bytes = returned.get(&kept_part).ok_or("完整图位不应被移除")?;
    assert_eq!(
        sha256_hex(kept_bytes),
        picture_sha256(&original, &page.sheet_name, &kept.id)?
    );
    let response = h
        .state
        .router()
        .oneshot(
            Request::post(format!("{project}/revisions?fileName=returned.xlsx"))
                .header(header::HOST, "127.0.0.1:5180")
                .header(
                    header::CONTENT_TYPE,
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                )
                .body(Body::from(returned.to_bytes()?))?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let returned: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await?)?;
    assert_eq!(returned["number"], 3);
    let (status, review) = h
        .http(Method::GET, &format!("{project}/review"), None)
        .await?;
    assert_eq!(status, StatusCode::OK, "{review}");
    let findings = review["history"]["audits"]
        .as_array()
        .and_then(|rows| rows.iter().find(|a| a["revision"] == 3))
        .and_then(|a| a["findings"].as_array())
        .ok_or("缺少返回版本的复审明细")?;
    let missing_picture = |panel: &sop_model::Panel| format!("{}:panel:{}", page.id, panel.id);
    assert!(
        findings.iter().any(|finding| finding["pageId"] == page.id
            && finding["id"] == missing_picture(lost)
            && finding["target"] == json!({"kind": "panel", "id": lost.id})
            && finding["severity"] == "blocking"),
        "缺图应定位到该工序的第一图位：{findings:?}"
    );
    assert!(
        !findings
            .iter()
            .any(|finding| finding["id"] == missing_picture(kept)),
        "不应归咎正常图位：{findings:?}"
    );
    let retained = h.state.router().oneshot(download()?).await?;
    assert_eq!(retained.status(), StatusCode::OK);
    assert_eq!(to_bytes(retained.into_body(), usize::MAX).await?, original);
    Ok(())
}

#[tokio::test]
async fn review_keeps_the_revision_generated_by_the_agent_when_a_new_one_exists() -> TestResult {
    let mut h = harness(LONG, LONG).await?;
    let mut lib = library()?;
    lib.layouts.clear();
    h.side.put_library(&lib)?;
    let mut project = project()?;
    project.id = "review-pin".into();
    let project = h.side.create_project(
        ProductDraft {
            project,
            bom: Vec::new(),
            bom_fields: Vec::new(),
            bom_sheets: Vec::new(),
            matches: serde_json::from_value(json!({"lines": [], "unmatchedOccurrences": []}))?,
            allocations: Vec::new(),
            findings: Vec::new(),
        },
        &[],
        None,
        None,
    )?;
    let id = &project.id;
    h.cid = h
        .side
        .create_conversation("核对生成修订", Some(id), ChatMode::Dispatch, model("m"))?
        .id;
    let page = h.side.pages(id)?.into_iter().next().ok_or("没有工序页")?;
    let page_url = format!("/api/projects/{id}/pages/{}/recipe", page.id);
    let generate_url = format!("/api/projects/{id}/generate");
    let recipe = |step| {
        json!({
            "by": "示例工程师", "basis": "合成工序依据", "kind": "assembly",
            "hsf": false, "esd": false, "noNewMaterial": true,
            "steps": [step], "materials": [], "parameters": []
        })
    };
    let (status, saved) = h
        .http(Method::POST, &page_url, Some(recipe("复核首轮装配")))
        .await?;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let turn = h.side.start_turn(
        &h.cid,
        message("出 SOP 后以这次生成的编号核对"),
        ChatMode::Dispatch,
        model("m"),
    )?;
    let token = h.state.open_seat(&h.cid, "main", SeatRole::Main)?;
    let generated = h.mcp(&token, "generate", json!({})).await?;
    assert!(h.side.workbook_or_question(&turn.id)?);
    let first = h.side.latest_revision(id)?.ok_or("没有 R1")?;
    assert_eq!(generated["revision"], first.number);
    assert_eq!(generated["sha256"], first.file.sha256);
    assert_eq!(first.number, 1);
    assert!(h.events()?.iter().any(|event| {
        event.turn_id.as_deref() == Some(turn.id.as_str())
            && matches!(
                &event.body,
                EventBody::ToolResult { workbook: Some(workbook), .. }
                    if workbook.project_id == *id && workbook.revision == first.number
                        && workbook.sha256 == first.file.sha256
            )
    }));
    let live = h
        .mcp(&token, "review", json!({"revision":first.number}))
        .await?;
    assert_eq!(live["revision"], first.number, "{live}");
    assert_eq!(live["current"], true, "{live}");

    // 工程师从正常界面更新工序并另存。Agent 仍在核验自己刚交的 R1。
    let (status, saved) = h
        .http(Method::POST, &page_url, Some(recipe("校正第二轮装配")))
        .await?;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(!h.side.workbook_or_question(&turn.id)?);
    let (status, generated_by_engineer) = h.http(Method::POST, &generate_url, None).await?;
    assert_eq!(status, StatusCode::OK, "{generated_by_engineer}");
    let second: Revision = serde_json::from_value(generated_by_engineer)?;
    assert_eq!(second.parent, Some(first.number));
    assert!(!h.side.workbook_or_question(&turn.id)?);
    assert_ne!(second.file.sha256, first.file.sha256);

    let pinned = h
        .mcp(&token, "review", json!({"revision":first.number}))
        .await?;
    assert_eq!(pinned["revision"], first.number, "{pinned}");
    assert_eq!(pinned["latestRevision"], second.number, "{pinned}");
    assert_eq!(pinned["historical"], true, "{pinned}");
    assert_eq!(pinned["current"], false, "{pinned}");
    assert_eq!(pinned["sha256"], first.file.sha256, "{pinned}");
    assert_eq!(pinned["verdict"], generated["verdict"], "{pinned}");
    assert_eq!(pinned["gate"], Value::Null, "{pinned}");
    assert!(
        pinned["items"]["items"]
            .as_array()
            .is_some_and(|items| !items.iter().any(|item| item["kind"] == "change")),
        "{pinned}"
    );
    let latest = h.mcp(&token, "review", json!({})).await?;
    assert_eq!(latest["revision"], second.number, "{latest}");
    assert_eq!(latest["historical"], false, "{latest}");
    assert_eq!(latest["sha256"], second.file.sha256, "{latest}");
    assert_eq!(latest["current"], true, "{latest}");
    assert!(
        latest["items"]["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item["kind"] == "change")),
        "{latest}"
    );
    let missing = h
        .mcp_result(&token, "review", json!({"revision":99}))
        .await?;
    assert_eq!(missing["isError"], true, "{missing}");
    let missing_message = missing["content"][0]["text"]
        .as_str()
        .ok_or("没有缺失提示")?;
    assert!(missing_message.contains("修订 99"), "{missing}");
    let archive = h.side.revision_bytes(id, first.number)?;
    assert_eq!(sha256_hex(&archive.1), first.file.sha256);
    assert_eq!(h.side.latest_revision(id)?, Some(second));
    Ok(())
}

impl Harness {
    // Tool content belongs to the live MCP response, not the saved conversation log.
    async fn mcp_result(
        &self,
        token: &str,
        name: &str,
        arguments: Value,
    ) -> Result<Value, Box<dyn Error>> {
        let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":name,"arguments":arguments}});
        let request = Request::post(format!("/mcp/{}/main", self.cid))
            .header(header::HOST, "127.0.0.1:5180")
            .header(header::CONTENT_TYPE, "application/json")
            .header(TOKEN_HEADER, token)
            .body(Body::from(serde_json::to_vec(&body)?))?;
        let (status, response) = respond(&self.state.router(), request).await?;
        assert_eq!(status, StatusCode::OK, "{name}: {response}");
        Ok(response["result"].clone())
    }

    async fn mcp(
        &self,
        token: &str,
        name: &str,
        arguments: Value,
    ) -> Result<Value, Box<dyn Error>> {
        let result = self.mcp_result(token, name, arguments).await?;
        let text = result["content"][0]["text"]
            .as_str()
            .ok_or_else(|| format!("{name}: {result}"))?;
        assert_ne!(result["isError"], true, "{name}: {text}");
        Ok(serde_json::from_str(text)?)
    }
    async fn send(&self, text: &str) -> Result<Turn, Box<dyn Error>> {
        self.send_with(text, "m", false).await
    }

    async fn send_with(
        &self,
        text: &str,
        model_id: &str,
        interrupt: bool,
    ) -> Result<Turn, Box<dyn Error>> {
        api(self
            .state
            .send_message(
                &self.cid,
                message(text),
                ChatMode::Dispatch,
                model(model_id),
                interrupt,
            )
            .await)
    }

    /// 等这一轮结束，最多 10 秒。
    async fn outcome(&self, turn: &Turn) -> Result<TurnOutcome, Box<dyn Error>> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(outcome) = self.side.turn(&turn.id)?.outcome {
                return Ok(outcome);
            }
            if Instant::now() > deadline {
                return Err(format!("第 {} 轮 10 秒内没有结束", turn.seq).into());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// 等事件里出现 `what`，最多 10 秒。
    async fn until(
        &self,
        what: &str,
        found: impl Fn(&[ChatEvent]) -> bool,
    ) -> Result<Vec<ChatEvent>, Box<dyn Error>> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let events = self.side.events(&self.cid, 0)?;
            if found(&events) {
                return Ok(events);
            }
            if Instant::now() > deadline {
                return Err(format!("10 秒内没有等到{what}").into());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn events(&self) -> Result<Vec<ChatEvent>, Box<dyn Error>> {
        Ok(self.side.events(&self.cid, 0)?)
    }

    /// 经 `/api` 发一个请求，返回状态码和 JSON 答复（没有正文时为 null）。
    async fn http(
        &self,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), Box<dyn Error>> {
        call(&self.state.router(), method, uri, body).await
    }

    /// 经 `/api` 往对话 `cid` 里传一份附件。
    async fn attach(
        &self,
        cid: &str,
        name: &str,
        content: Vec<u8>,
    ) -> Result<(StatusCode, Value), Box<dyn Error>> {
        let uri = format!("/api/conversations/{cid}/attachments");
        respond(
            &self.state.router(),
            form(&uri, &[("file", Some(name), content)])?,
        )
        .await
    }

    fn task(&mut self, title: &str) -> Result<String, Box<dyn Error>> {
        let task = self.side.add_task(
            &self.cid,
            None,
            &Actor::Engineer { name: None },
            NewTask {
                title: title.into(),
                done_when: "用量与 BOM 一致".into(),
                step: FlowStep::Draft,
                depends_on: Vec::new(),
                operation_ids: vec!["OP2".into()],
            },
        )?;
        Ok(task.id)
    }
}

async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, "127.0.0.1:5180")
        .header(header::CONTENT_TYPE, "application/json");
    let request = match body {
        Some(body) => request.body(Body::from(serde_json::to_vec(&body)?))?,
        None => request.body(Body::empty())?,
    };
    respond(app, request).await
}

/// 发出请求，返回状态码和 JSON 答复（没有正文时为 null）。
async fn respond(
    app: &Router,
    request: Request<Body>,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    let response = app.clone().oneshot(request).await?;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await?;
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)?
    };
    Ok((status, json))
}

/// 读事件流，直到读到的原文里出现 `until`，最多 10 秒。
async fn stream(
    app: &Router,
    uri: &str,
    last: Option<u64>,
    until: &str,
) -> Result<String, Box<dyn Error>> {
    let mut request = Request::get(uri).header(header::HOST, "127.0.0.1:5180");
    if let Some(last) = last {
        request = request.header("last-event-id", last.to_string());
    }
    let response = app.clone().oneshot(request.body(Body::empty())?).await?;
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body().into_data_stream();
    let mut text = String::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !text.contains(until) {
        let chunk = tokio::time::timeout_at(deadline, body.next())
            .await
            .map_err(|_| format!("10 秒内事件流里没有 {until}：{text}"))?
            .ok_or("事件流提前结束")??;
        text.push_str(&String::from_utf8_lossy(&chunk));
    }
    Ok(text)
}

/// 事件流里各条事件的序号。
fn ids(text: &str) -> Vec<u64> {
    text.lines()
        .filter_map(|l| l.strip_prefix("id:"))
        .filter_map(|id| id.trim().parse().ok())
        .collect()
}

/// 假的模型服务：`/v1/models` 认得测试密钥时列两个模型，`/bad/models` 一律拒绝并回显收到的密钥。
async fn model_service() -> Result<String, Box<dyn Error>> {
    async fn models(headers: HeaderMap) -> (StatusCode, String) {
        let auth = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if auth == format!("Bearer {KEY}") {
            (
                StatusCode::OK,
                json!({"data": [{"id": "a"}, {"id": "b"}]}).to_string(),
            )
        } else {
            (StatusCode::UNAUTHORIZED, format!("bad key {auth}"))
        }
    }
    async fn refuse(headers: HeaderMap) -> (StatusCode, String) {
        let auth = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        (StatusCode::UNAUTHORIZED, format!("invalid key: {auth}"))
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    let app = Router::new()
        .route("/v1/models", get(models))
        .route("/bad/models", get(refuse));
    tokio::spawn(sop_server::serve(listener, app));
    Ok(url)
}

fn provider_draft(base_url: &str) -> Value {
    json!({"id": "local", "name": "本机", "baseUrl": base_url, "models": [
        {"id": "m", "contextWindow": 128000, "maxOutputTokens": 8192, "vision": false},
        {"id": "m2", "contextWindow": 64000, "maxOutputTokens": 4096, "vision": false}]})
}

/// 某类发出者的回复正文，按顺序拼起来。
fn replies(events: &[ChatEvent], by: impl Fn(&Actor) -> bool) -> String {
    events
        .iter()
        .filter(|e| by(&e.actor))
        .filter_map(|e| match &e.body {
            EventBody::Reply { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn agent(actor: &Actor) -> bool {
    matches!(actor, Actor::Agent { .. })
}

fn said(text: &'static str) -> impl Fn(&[ChatEvent]) -> bool {
    move |events| replies(events, agent).contains(text)
}

#[tokio::test]
async fn turn_completes_and_the_process_stays_for_the_next() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let turn = h
        .send("!think 先看看\n!title 补齐用量\n!say 看完了")
        .await?;
    assert_eq!(turn.seq, 1);
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let events = h.events()?;
    assert!(events.iter().any(|e| matches!(
        &e.body,
        EventBody::Activity {
            stage: ActivityStage::ModelWorking
        }
    )));
    assert_eq!(replies(&events, agent), "看完了");
    // Rebon 起的标题换掉默认标题。
    assert_eq!(h.side.conversation(&h.cid)?.title, "补齐用量");

    let next = h.send("再看一遍").await?;
    assert_eq!(next.seq, 2);
    assert_eq!(h.outcome(&next).await?, TurnOutcome::Completed);
    assert_eq!(replies(&h.events()?, agent), "看完了好的。");
    assert_eq!(h.fake.launches(), 1, "下一轮沿用同一个进程");

    let err = h
        .state
        .stop_turn(&h.cid)
        .await
        .err()
        .ok_or("没有进行中的一轮也能停止")?;
    assert_eq!(err.status, StatusCode::CONFLICT);
    Ok(())
}

#[tokio::test]
async fn message_during_a_turn_is_steered_in() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let turn = h.send("!say 开始\n!wait").await?;
    h.until("开始", said("开始")).await?;
    let same = h.send("顺便核对用量").await?;
    assert_eq!(same.id, turn.id, "运行中的消息并入同一轮");
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let events = h.events()?;
    assert!(events.iter().any(|e| matches!(
        &e.body, EventBody::Steer { message } if message.text == "顺便核对用量"
    )));
    assert!(replies(&events, agent).contains("收到：顺便核对用量"));
    Ok(())
}

#[tokio::test]
async fn interrupt_cancels_and_hands_over_the_message() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let turn = h.send("!say 开始\n!hang").await?;
    h.until("开始", said("开始")).await?;
    h.send_with("改做工序二", "m", true).await?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    // 被打断的一段停下后，主 Agent 以插话接着答。
    assert_eq!(replies(&h.events()?, agent), "开始好的。");
    Ok(())
}

#[tokio::test]
async fn back_to_back_interrupts_keep_their_order() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let turn = h.send("!say 开始\n!hang").await?;
    h.until("开始", said("开始")).await?;
    // 前一条答得慢，后一条一定落在同一轮里。
    h.send_with("!sleep 300\n!say 甲", "m", true).await?;
    let same = h.send_with("!say 乙", "m", true).await?;
    assert_eq!(same.id, turn.id);
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let replies = replies(&h.events()?, agent);
    let second = replies
        .find('乙')
        .ok_or(format!("后一条插话没交出去：{replies}"))?;
    // 前一条可能被后一条打断，也可能和后一条一起交；都不能排到后一条之后。
    assert!(
        replies.find('甲').is_none_or(|first| first < second),
        "{replies}"
    );
    Ok(())
}

#[tokio::test]
async fn stop_ends_the_turn() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let turn = h.send("!say 开始\n!hang").await?;
    h.until("开始", said("开始")).await?;
    api(h.state.stop_turn(&h.cid).await)?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Stopped);
    // 停下后能接着开新的一轮。
    let next = h.send("继续").await?;
    assert_eq!(h.outcome(&next).await?, TurnOutcome::Completed);
    Ok(())
}

#[tokio::test]
async fn stop_also_ends_what_an_undelivered_steer_would_start() -> TestResult {
    let h = harness(LONG, LONG).await?;
    // `!sleep` 不收插话，插话停在 Rebon 里；这一段停下时 Rebon 会拿它另起一段。
    let turn = h.send("!say 开始\n!sleep 5000").await?;
    h.until("开始", said("开始")).await?;
    let same = h.send("!hang").await?;
    assert_eq!(same.id, turn.id);
    api(h.state.stop_turn(&h.cid).await)?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Stopped);
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.fake.active() > 0 {
        if Instant::now() > deadline {
            return Err("停止后 Rebon 还在跑没送达的插话另起的一段".into());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Ok(())
}

#[tokio::test]
async fn replay_keeps_order_but_never_exposes_legacy_trace_contents() -> TestResult {
    let mut h = harness(LONG, LONG).await?;
    let user = message("查看公开进度");
    let turn = h
        .side
        .start_turn(&h.cid, user, ChatMode::Dispatch, model("m"))?;
    let secret = "private-trace-key";
    let actor = Actor::Agent { model: model("m") };
    let thought = h.side.append_event(
        &h.cid,
        Some(&turn.id),
        &actor,
        EventBody::Thought {
            text: secret.into(),
        },
    )?;
    h.side.append_event(
        &h.cid,
        Some(&turn.id),
        &actor,
        EventBody::ToolCall {
            call_id: secret.into(),
            tool: "open_folder".into(),
            title: format!("打开 /home/{secret}"),
            input: secret.into(),
        },
    )?;
    h.side.append_event(
        &h.cid,
        Some(&turn.id),
        &actor,
        EventBody::ToolResult {
            call_id: secret.into(),
            outcome: ToolOutcome::Failed {
                message: secret.into(),
            },
            output: secret.into(),
            pages: vec![],
            workbook: None,
            render_job_id: None,
            cad_question: None,
        },
    )?;
    h.side.finish_turn(
        &turn.id,
        TurnOutcome::Failed {
            message: secret.into(),
        },
    )?;
    let path = format!("/api/conversations/{}/events", h.cid);
    let text = stream(
        &h.state.router(),
        &path,
        Some(thought.seq - 1),
        "turnFinished",
    )
    .await?;
    assert_eq!(
        ids(&text),
        [
            thought.seq,
            thought.seq + 1,
            thought.seq + 2,
            thought.seq + 3
        ]
    );
    assert!(
        text.contains("modelWorking") && text.contains("打开文件夹") && text.contains("toolResult")
    );
    assert!(!text.contains(secret) && !text.contains("/home/") && !text.contains("\"thought\""));
    let (status, overview) = h
        .http(Method::GET, &format!("/api/conversations/{}", h.cid), None)
        .await?;
    assert_eq!(status, StatusCode::OK);
    assert!(!overview.to_string().contains(secret));
    Ok(())
}

#[tokio::test]
async fn provider_error_fails_the_turn_with_its_message() -> TestResult {
    let h = harness(LONG, LONG).await?;
    // 有的网关会在报错里回显密钥。
    let turn = h.send(&format!("!fail 额度用完 key={KEY}")).await?;
    let TurnOutcome::Failed { message } = h.outcome(&turn).await? else {
        return Err("模型服务出错时这一轮应失败".into());
    };
    assert!(message.contains("额度用完 key=***"), "{message}");
    let events = h.events()?;
    assert!(events.iter().any(|e| matches!(
        &e.body,
        EventBody::Error { message, provider } if message.contains("额度用完")
            && provider.as_deref() == Some("本机")
    )));
    // 测试里密钥是工程师自己打进消息的，只查 Studio 和 Agent 记下的部分。
    let recorded: Vec<&ChatEvent> = events
        .iter()
        .filter(|e| !matches!(e.body, EventBody::TurnStarted { .. }))
        .collect();
    assert!(
        !serde_json::to_string(&recorded)?.contains(KEY),
        "密钥进了对话记录"
    );
    Ok(())
}

#[tokio::test]
async fn workbook_goal_survives_steering_and_answering_a_question() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let ask = json!({"question":"选哪个方向", "options":[{"label":"左"},{"label":"右"}]});
    let uri = format!("/api/conversations/{}/messages", h.cid);
    let (status, result) = h
        .http(
            Method::POST,
            &uri,
            Some(json!({
                "message":message(&format!("!tool ask {ask}\n!say 已提问\n!wait")),
                "mode":"dispatch","model":model("m"),"expectWorkbook":true
            })),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{result}");
    let turn: Turn = serde_json::from_value(result)?;
    h.until("已提问", said("已提问")).await?;
    let same = h.send("同时核对物料").await?;
    assert_eq!(same.id, turn.id);
    assert_eq!(same.expect_workbook, Some(true));
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    assert!(h.side.workbook_or_question(&turn.id)?);
    let qid = h
        .events()?
        .into_iter()
        .find_map(|e| match e.body {
            EventBody::Ask { question_id, .. } => Some(question_id),
            _ => None,
        })
        .ok_or("没有记下提问")?;
    let uri = format!("/api/conversations/{}/questions/{qid}/answer", h.cid);
    let (status, result) = h
        .http(
            Method::POST,
            &uri,
            Some(json!({"answer":{"kind":"choice","index":0}})),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{result}");
    let next: Turn = serde_json::from_value(result)?;
    assert_eq!(next.expect_workbook, Some(true));
    assert!(!h.side.workbook_or_question(&turn.id)?);
    assert!(matches!(
        h.outcome(&next).await?,
        TurnOutcome::Failed { .. }
    ));
    Ok(())
}

#[tokio::test]
async fn agent_planned_workbook_requires_delivery_only_in_the_responsible_turn() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let task = json!({"title":"生成整本","doneWhen":"交付修订","step":"generate"});
    let turn = h
        .send(&format!("!tool add_task {task}\n!say 已完成"))
        .await?;
    assert!(matches!(
        h.outcome(&turn).await?,
        TurnOutcome::Failed { .. }
    ));
    assert!(h.side.expects_workbook(&turn.id)?);
    let next = h.send("!say 查看资料").await?;
    assert_eq!(h.outcome(&next).await?, TurnOutcome::Completed);
    let cancel = json!({"taskId":"t2"});
    let cancelled = h
        .send(&format!(
            "!tool add_task {task}\n!tool cancel_task {cancel}"
        ))
        .await?;
    assert_eq!(h.outcome(&cancelled).await?, TurnOutcome::Completed);
    assert!(!h.side.expects_workbook(&cancelled.id)?);
    Ok(())
}

#[tokio::test]
async fn cancelling_agent_generation_after_an_answer_releases_the_goal() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let task = json!({"title":"生成整本","doneWhen":"交付修订","step":"generate"});
    let ask =
        json!({"question":"选择方向","options":[{"label":"左"},{"label":"右"}],"taskId":"t1"});
    let turn = h
        .send(&format!("!tool add_task {task}\n!tool ask {ask}"))
        .await?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let qid = h
        .events()?
        .into_iter()
        .find_map(|e| match e.body {
            EventBody::Ask { question_id, .. } => Some(question_id),
            _ => None,
        })
        .ok_or("缺少问题")?;
    let uri = format!("/api/conversations/{}/questions/{qid}/answer", h.cid);
    let (status, result) = h
        .http(
            Method::POST,
            &uri,
            Some(json!({"answer":{"kind":"other","text":"左\n!say 继续\n!wait"}})),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{result}");
    let next: Turn = serde_json::from_value(result)?;
    h.until("继续", said("继续")).await?;
    assert!(h.side.expects_workbook(&next.id)?);
    let uri = format!("/api/conversations/{}/tasks/t1/cancel", h.cid);
    let (status, result) = h.http(Method::POST, &uri, None).await?;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(!h.side.expects_workbook(&next.id)?);
    h.send("只核对物料").await?;
    assert_eq!(h.outcome(&next).await?, TurnOutcome::Completed);
    Ok(())
}

#[tokio::test]
async fn immediate_steering_keeps_the_workbook_goal() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let uri = format!("/api/conversations/{}/messages", h.cid);
    let (status, result) = h.http(Method::POST, &uri, Some(json!({
        "message":message("!say 开始\n!hang"), "mode":"dispatch", "model":model("m"), "expectWorkbook":true
    }))).await?;
    assert_eq!(status, StatusCode::OK, "{result}");
    let turn: Turn = serde_json::from_value(result)?;
    h.until("开始", said("开始")).await?;
    let same = h.send_with("顺便核对用量", "m", true).await?;
    assert_eq!(same.id, turn.id);
    assert_eq!(same.expect_workbook, Some(true));
    assert!(matches!(
        h.outcome(&turn).await?,
        TurnOutcome::Failed { .. }
    ));
    Ok(())
}

#[tokio::test]
async fn steering_can_request_a_workbook_during_an_open_turn() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let turn = h.send("!say 开始\n!wait").await?;
    h.until("开始", said("开始")).await?;
    let uri = format!("/api/conversations/{}/messages", h.cid);
    let (status, result) = h.http(Method::POST, &uri, Some(json!({
        "message":message("编制整本"), "mode":"dispatch", "model":model("m"), "expectWorkbook":true
    }))).await?;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["id"], turn.id);
    assert!(matches!(
        h.outcome(&turn).await?,
        TurnOutcome::Failed { .. }
    ));
    Ok(())
}

#[tokio::test]
async fn workbook_request_retries_once_and_rejects_a_standalone_draft_as_delivery() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let export = json!({"title":"装配清单","sources":[{"kind":"cad","reference":"装配树"}],
        "sheets":[{"name":"零件","rows":[["名称","数量"],["垫片",2]]}]});
    let (status, result) = h.http(Method::POST, &format!("/api/conversations/{}/messages", h.cid),
        Some(json!({"message":message(&format!("!tool export_xlsx {export}")),"mode":"dispatch","model":model("m"),"expectWorkbook":true}))).await?;
    assert_eq!(status, StatusCode::OK);
    let turn: Turn = serde_json::from_value(result)?;
    assert!(matches!(
        h.outcome(&turn).await?,
        TurnOutcome::Failed { .. }
    ));
    assert_eq!(replies(&h.events()?, agent), "好的。");
    assert_eq!(h.side.artifacts(ID)?.len(), 1);
    assert!(h.side.latest_revision(ID)?.is_none());
    Ok(())
}

#[tokio::test]
async fn office_draft_is_downloadable_from_its_project_and_readable_as_a_source() -> TestResult {
    let mut h = harness(LONG, LONG).await?;
    let root = h.dir.path().join("装配资料");
    fs::create_dir(&root)?;
    let project = h.side.open_folder(root.to_str().ok_or("路径")?)?;
    h.cid = h
        .side
        .create_conversation("交接", Some(&project.id), ChatMode::Dispatch, model("m"))?
        .id;
    let args = json!({"title":"核对记录","paragraphs":["检查方向"],"tables":[[["部件","数量"],["支架","2"]]],
        "sources":[{"kind":"cad","reference":"2/4"}]});
    let turn = h.send(&format!("!tool export_docx {args}")).await?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let files = h.side.artifacts(&project.id)?;
    assert_eq!(files.len(), 1);
    let sha = &files[0].sha256;
    let uri = format!("/api/projects/{}/artifacts/{sha}", project.id);
    let request = Request::get(uri)
        .header(header::HOST, "127.0.0.1:5180")
        .body(Body::empty())?;
    let response = h.state.router().oneshot(request).await?;
    assert_eq!(response.status(), StatusCode::OK);
    let data = to_bytes(response.into_body(), usize::MAX).await?;
    assert_eq!(sha256_hex(&data), *sha);
    assert!(matches!(
        h.side.artifact_bytes(ID, sha),
        Err(StoreError::NotFound(_))
    ));
    fs::write(root.join("记录.docx"), data)?;
    let next = h
        .side
        .start_turn(&h.cid, message("读取记录"), ChatMode::Dispatch, model("m"))?;
    let token = h.state.open_seat(&h.cid, "main", SeatRole::Main)?;
    let read = h
        .mcp(&token, "read_docx", json!({"path":"记录.docx"}))
        .await?;
    assert_eq!(read["sha256"], sha.as_str());
    assert_eq!(read["rows"][4]["cells"], json!(["支架", "2"]));
    assert!(h.side.pages(&project.id)?.is_empty());
    assert!(!h.side.workbook_or_question(&next.id)?);
    Ok(())
}

#[tokio::test]
async fn repeated_calls_pause_until_resumed() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let call = "!tool tasks {}";
    let turn = h.send(&[call; 4].join("\n")).await?;
    let events = h
        .until("空转暂停", |events| {
            events
                .iter()
                .any(|e| matches!(e.body, EventBody::Stalled { .. }))
        })
        .await?;
    let repeat = events.iter().find_map(|e| match &e.body {
        EventBody::Stalled { repeat, .. } => repeat.clone(),
        _ => None,
    });
    assert_eq!(repeat.map(|r| r.count), Some(4));
    assert!(h.side.turn(&turn.id)?.outcome.is_none(), "暂停不结束这一轮");

    api(h.state.resume_turn(&h.cid).await)?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let events = h.events()?;
    assert!(events.iter().any(|e| e.body == EventBody::Resumed));
    assert!(replies(&events, agent).ends_with("好的。"));

    let err = h
        .state
        .resume_turn(&h.cid)
        .await
        .err()
        .ok_or("没有暂停也能继续")?;
    assert_eq!(err.status, StatusCode::CONFLICT);
    Ok(())
}

#[tokio::test]
async fn silence_pauses_and_stop_ends() -> TestResult {
    let h = harness(LONG, Duration::from_millis(300)).await?;
    let turn = h.send("!hang").await?;
    h.until("空转暂停", |events| {
        events
            .iter()
            .any(|e| matches!(e.body, EventBody::Stalled { repeat: None, .. }))
    })
    .await?;
    api(h.state.stop_turn(&h.cid).await)?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Stopped);
    Ok(())
}

#[tokio::test]
async fn dispatched_sub_agent_reports_back() -> TestResult {
    let mut h = harness(LONG, LONG).await?;
    let task = h.task("补齐用量")?;
    let args = json!({"taskId": task, "scope": "draft", "operationIds": ["OP2"],
                      "brief": "!say 起草完了"});
    let turn = h.send(&format!("!tool dispatch {args}")).await?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);

    let events = h.events()?;
    let states: Vec<&SubAgentState> = events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::SubAgent { agent } if agent.id == "sa1" => Some(&agent.state),
            _ => None,
        })
        .collect();
    assert!(matches!(states.first(), Some(SubAgentState::Running)));
    let Some(SubAgentState::Completed { summary, .. }) = states.last() else {
        return Err(format!("子 Agent 没有交差：{states:?}").into());
    };
    assert_eq!(summary, "起草完了");
    let sub = |a: &Actor| matches!(a, Actor::SubAgent { agent_id } if agent_id == "sa1");
    assert_eq!(replies(&events, sub), "起草完了");
    // 主 Agent 收到交差通知后又答了一段。
    assert_eq!(replies(&events, agent), "好的。");

    let allow = h.fake.allow_lists();
    assert_eq!(allow.len(), 2);
    assert!(allow[0].contains("dispatch"));
    assert!(!allow[1].contains("dispatch"), "子 Agent 不能再派活");
    Ok(())
}

#[tokio::test]
async fn model_change_restarts_and_resumes_the_session() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let first = h.send("你好").await?;
    assert_eq!(h.outcome(&first).await?, TurnOutcome::Completed);
    let second = h.send_with("换个模型", "m2", false).await?;
    assert_eq!(h.outcome(&second).await?, TurnOutcome::Completed);
    assert_eq!((h.fake.launches(), h.fake.loads()), (2, 1));
    assert_eq!(h.side.conversation(&h.cid)?.model, model("m2"));
    Ok(())
}

#[tokio::test]
async fn idle_process_is_reclaimed_and_resumed() -> TestResult {
    let h = harness(Duration::from_millis(200), LONG).await?;
    let first = h.send("你好").await?;
    assert_eq!(h.outcome(&first).await?, TurnOutcome::Completed);
    tokio::time::sleep(Duration::from_millis(600)).await;
    let second = h.send("还在吗").await?;
    assert_eq!(h.outcome(&second).await?, TurnOutcome::Completed);
    assert_eq!((h.fake.launches(), h.fake.loads()), (2, 1));
    Ok(())
}

#[tokio::test]
async fn unknown_model_is_refused_before_the_turn_starts() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let err = h
        .send_with("你好", "missing", false)
        .await
        .err()
        .ok_or("不存在的模型也能开始")?;
    assert!(err.to_string().contains("missing"), "{err}");
    assert!(h.side.turns(&h.cid)?.is_empty());
    Ok(())
}

#[test]
fn restart_fails_unfinished_turns() -> TestResult {
    let dir = TempDir::new()?;
    let store = Store::open(dir.path().join("data"))?;
    let cid = store
        .create_conversation("新对话", None, ChatMode::Ask, model("m"))?
        .id;
    let mut side = Store::open(dir.path().join("data"))?;
    let turn = side.start_turn(&cid, message("你好"), ChatMode::Ask, model("m"))?;
    AppState::new(store, None, None)?;
    assert!(matches!(
        side.turn(&turn.id)?.outcome,
        Some(TurnOutcome::Failed { .. })
    ));
    Ok(())
}

#[tokio::test]
async fn restart_reconciles_render_events_without_claiming_an_outcome() -> TestResult {
    let dir = TempDir::new()?;
    let data = dir.path().join("studio");
    let mut store = Store::open(&data)?;
    let cid = store
        .create_conversation("出图", None, ChatMode::Dispatch, model("m"))?
        .id;
    let turn = store.start_turn(&cid, message("出图"), ChatMode::Dispatch, model("m"))?;
    let did_finish = "render-valid-1";
    let did_cancel = "render-cancelled-2";
    let uncertain = "render-lost-3";
    let another = "import-pending-4";
    let record = |id: &str, state, done| {
        store.append_event(
            &cid,
            Some(&turn.id),
            &Actor::Studio,
            EventBody::Job {
                job_id: id.into(),
                title: "工序出图".into(),
                done,
                total: 2,
                state,
            },
        )
    };
    record(did_finish, JobState::Running, 0)?;
    record(did_finish, JobState::Completed, 2)?;
    record(did_cancel, JobState::Running, 0)?;
    record(did_cancel, JobState::Cancelled, 0)?;
    record(uncertain, JobState::Running, 0)?;
    record(uncertain, JobState::Running, 1)?;
    record(another, JobState::Running, 0)?;
    // 停止后的内核作业可能还没上报终态；不能只检查仍在运行的轮次。
    store.finish_turn(&turn.id, TurnOutcome::Stopped)?;
    let next = store.start_turn(&cid, message("等进度"), ChatMode::Dispatch, model("m"))?;
    let seen = store.events(&cid, 0)?.last().ok_or("events")?.seq;
    drop(store);

    let app = AppState::new(Store::open(&data)?, None, None)?.router();
    let side = Store::open(&data)?;
    let new_events = side.events(&cid, seen)?;
    assert_eq!(new_events.len(), 2, "{new_events:?}");
    let recovery = &new_events[0];
    assert_eq!(recovery.turn_id.as_deref(), Some(turn.id.as_str()));
    let EventBody::Job {
        job_id,
        state,
        done,
        total,
        ..
    } = &recovery.body
    else {
        return Err(format!("先补齐出图状态：{recovery:?}").into());
    };
    assert_eq!(job_id, uncertain);
    assert_eq!((*done, *total), (1, 2));
    let JobState::Failed { message } = state else {
        return Err(format!("未确认的出图不能成功：{state:?}").into());
    };
    assert!(message.contains("无法确认出图结果"), "{message}");
    assert_eq!(new_events[1].turn_id.as_deref(), Some(next.id.as_str()));
    assert_eq!(side.turn(&turn.id)?.outcome, Some(TurnOutcome::Stopped));
    let feed = format!("/api/conversations/{cid}/events");
    let replay = stream(&app, &feed, Some(seen), "turnFinished").await?;
    assert_eq!(ids(&replay), [seen + 1, seen + 2]);
    assert!(replay.contains(message), "{replay}");
    assert!(replay.contains(uncertain), "{replay}");
    for method in [Method::GET, Method::DELETE] {
        let (status, _) = call(&app, method, &format!("/api/renders/{uncertain}"), None).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    drop(app);
    AppState::new(Store::open(&data)?, None, None)?;
    assert_eq!(side.events(&cid, seen)?.len(), 2, "再次启动不能重复补记");
    Ok(())
}

#[tokio::test]
async fn settings_hide_the_key_and_test_the_connection() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let (status, settings) = h.http(Method::GET, "/api/chat/settings", None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(settings["providers"][0]["keySet"], true);
    assert!(!settings.to_string().contains(KEY), "密钥进了设置答复");

    // 改接口地址不填密钥，沿用已保存的。
    let service = model_service().await?;
    let draft = provider_draft(&format!("{service}/v1"));
    let (status, settings) = h
        .http(Method::POST, "/api/chat/providers", Some(draft))
        .await?;
    assert_eq!(status, StatusCode::OK, "{settings}");
    assert_eq!(settings["providers"][0]["keySet"], true);
    let (status, test) = h
        .http(Method::POST, "/api/chat/providers/local/test", None)
        .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (&test["kind"], &test["models"]),
        (&json!("ok"), &json!(2)),
        "{test}"
    );
    let (_, settings) = h.http(Method::GET, "/api/chat/settings", None).await?;
    assert_eq!(settings["providers"][0]["lastTest"], test);

    // 服务拒绝时写明原因，回显的密钥换成 ***。
    let draft = provider_draft(&format!("{service}/bad"));
    h.http(Method::POST, "/api/chat/providers", Some(draft))
        .await?;
    let (_, test) = h
        .http(Method::POST, "/api/chat/providers/local/test", None)
        .await?;
    let message = test["message"]
        .as_str()
        .ok_or(format!("没有失败原因：{test}"))?;
    assert!(
        message.starts_with("401") && message.contains("***"),
        "{message}"
    );
    assert!(!message.contains(KEY), "密钥进了测试结果");

    let (status, _) = h
        .http(Method::POST, "/api/chat/providers/missing/test", None)
        .await?;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let wrong = json!({"defaultModel": {"providerId": "local", "model": "nope"}});
    let (status, _) = h
        .http(Method::PATCH, "/api/chat/settings", Some(wrong))
        .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let patch = json!({"defaultModel": {"providerId": "local", "model": "m2"}, "subAgents": 2});
    let (status, settings) = h
        .http(Method::PATCH, "/api/chat/settings", Some(patch))
        .await?;
    assert_eq!(status, StatusCode::OK, "{settings}");
    assert_eq!(settings["subAgents"], 2);
    let (_, created) = h
        .http(Method::POST, "/api/conversations", Some(json!({})))
        .await?;
    assert_eq!(created["model"]["model"], "m2", "新对话用默认模型");
    Ok(())
}

#[tokio::test]
async fn conversation_over_http_streams_its_events() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let (status, created) = h
        .http(Method::POST, "/api/conversations", Some(json!({})))
        .await?;
    assert_eq!(status, StatusCode::OK, "{created}");
    // 没设默认模型时用第一个填了密钥的服务的第一个模型。
    assert_eq!(
        created["model"],
        json!({"providerId": "local", "model": "m"})
    );
    assert_eq!(
        (&created["title"], &created["mode"]),
        (&json!("新对话"), &json!("dispatch"))
    );
    let cid = created["id"].as_str().ok_or("新对话没有编号")?;

    let send = json!({"message": {"text": "!say 你好", "mentions": [], "attachments": []},
                      "mode": "dispatch", "model": {"providerId": "local", "model": "m"}});
    let (status, turn) = h
        .http(
            Method::POST,
            &format!("/api/conversations/{cid}/messages"),
            Some(send),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{turn}");
    let tid = turn["id"].as_str().ok_or("没有轮次编号")?;

    let app = h.state.router();
    let feed = format!("/api/conversations/{cid}/events");
    let text = stream(&app, &feed, None, "\"turnFinished\"").await?;
    assert!(text.contains("你好"), "{text}");
    let seen = ids(&text);
    assert_eq!(seen.first(), Some(&1));
    assert!(seen.windows(2).all(|w| w[1] == w[0] + 1), "{seen:?}");
    // 断线重连按 Last-Event-ID 续接，不重发已收到的。
    let last = seen.last().copied().ok_or("事件流里没有序号")?;
    let again = stream(&app, &feed, Some(last - 1), "\"turnFinished\"").await?;
    assert_eq!(ids(&again), [last]);

    let (_, view) = h
        .http(Method::GET, &format!("/api/conversations/{cid}"), None)
        .await?;
    assert_eq!(view["turns"].as_array().map(Vec::len), Some(1));
    assert_eq!(view["turns"][0]["outcome"]["kind"], "completed");
    let (_, writes) = h
        .http(Method::GET, &format!("/api/turns/{tid}/writes"), None)
        .await?;
    assert_eq!(writes, json!([]));
    let (status, _) = h
        .http(
            Method::POST,
            &format!("/api/turns/{tid}/revert"),
            Some(json!({"by": "张工"})),
        )
        .await?;
    assert_eq!(status, StatusCode::CONFLICT, "没有草稿可撤回");

    let rename = json!({"title": "核对用量"});
    let (_, renamed) = h
        .http(
            Method::PATCH,
            &format!("/api/conversations/{cid}"),
            Some(rename),
        )
        .await?;
    assert_eq!(renamed["title"], "核对用量");
    let (_, list) = h.http(Method::GET, "/api/conversations", None).await?;
    assert!(
        list.as_array()
            .is_some_and(|l| l.iter().any(|c| c["id"] == cid))
    );
    let (status, _) = h
        .http(Method::GET, "/api/conversations/missing/events", None)
        .await?;
    assert_eq!(status, StatusCode::NOT_FOUND);
    Ok(())
}

#[tokio::test]
async fn answer_goes_to_the_agent_as_the_next_message() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let ask = json!({"question": "用哪种螺钉", "options": [{"label": "M3"}, {"label": "M4"}]});
    let turn = h.send(&format!("!tool ask {ask}")).await?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let qid = h
        .events()?
        .iter()
        .find_map(|e| match &e.body {
            EventBody::Ask { question_id, .. } => Some(question_id.clone()),
            _ => None,
        })
        .ok_or("没有记下提问")?;

    let uri = format!("/api/conversations/{}/questions/{qid}/answer", h.cid);
    let wrong = json!({"answer": {"kind": "choice", "index": 5}});
    let (status, _) = h.http(Method::POST, &uri, Some(wrong)).await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, next) = h
        .http(
            Method::POST,
            &uri,
            Some(json!({"answer": {"kind": "choice", "index": 1}})),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{next}");
    assert_eq!(next["seq"], 2);
    let next: Turn = serde_json::from_value(next)?;
    assert_eq!(h.outcome(&next).await?, TurnOutcome::Completed);
    let events = h.events()?;
    assert!(events.iter().any(|e| matches!(
        &e.body, EventBody::Answer { question_id, .. } if *question_id == qid
    )));
    assert!(events.iter().any(|e| matches!(
        &e.body, EventBody::TurnStarted { message, .. } if message.text.contains("选「M4」")
    )));

    let (status, _) = h
        .http(
            Method::POST,
            &uri,
            Some(json!({"answer": {"kind": "skipped"}})),
        )
        .await?;
    assert_eq!(status, StatusCode::CONFLICT, "同一问题不能答两次");
    Ok(())
}

#[tokio::test]
async fn approving_the_plan_starts_the_work() -> TestResult {
    let mut h = harness(LONG, LONG).await?;
    let approve = format!("/api/conversations/{}/plan/approve", h.cid);
    let (status, _) = h.http(Method::POST, &approve, None).await?;
    assert_eq!(status, StatusCode::CONFLICT, "没交计划也能确认");

    let task = h.task("补齐用量")?;
    let plan = json!({"taskIds": [task]});
    let turn = api(h
        .state
        .send_message(
            &h.cid,
            message(&format!("!tool propose_plan {plan}")),
            ChatMode::Plan,
            model("m"),
            false,
        )
        .await)?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let (status, next) = h.http(Method::POST, &approve, None).await?;
    assert_eq!(status, StatusCode::OK, "{next}");
    assert_eq!(next["mode"], "plan");
    let next: Turn = serde_json::from_value(next)?;
    assert_eq!(h.outcome(&next).await?, TurnOutcome::Completed);
    assert!(
        h.events()?
            .iter()
            .any(|e| e.body == EventBody::PlanApproved)
    );

    let (status, _) = h.http(Method::POST, &approve, None).await?;
    assert_eq!(status, StatusCode::CONFLICT, "同一份计划不能确认两次");

    let cancel = format!("/api/conversations/{}/tasks/{task}/cancel", h.cid);
    let (status, cancelled) = h.http(Method::POST, &cancel, None).await?;
    assert_eq!(status, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["state"]["kind"], "cancelled");
    let (status, _) = h.http(Method::POST, &cancel, None).await?;
    assert_eq!(status, StatusCode::CONFLICT, "已取消的任务不能再取消");
    Ok(())
}

#[tokio::test]
async fn without_the_runtime_only_chat_says_unavailable() -> TestResult {
    let dir = TempDir::new()?;
    let store = Store::open(dir.path().join("data"))?;
    let app = AppState::new(store, None, None)?.router();
    let (status, body) = call(&app, Method::GET, "/api/chat/settings", None).await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    let (status, _) = call(&app, Method::POST, "/api/conversations", Some(json!({}))).await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let (status, list) = call(&app, Method::GET, "/api/conversations", None).await?;
    assert_eq!((status, list), (StatusCode::OK, json!([])));
    let attach = form(
        "/api/conversations/c1/attachments",
        &[("file", Some("路线.csv"), ROUTE.as_bytes().to_vec())],
    )?;
    let (status, _) = respond(&app, attach).await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let (status, _) = call(&app, Method::GET, "/api/projects", None).await?;
    assert_eq!(status, StatusCode::OK, "其余功能照常");
    let (status, caps) = call(&app, Method::GET, "/api/chat/capabilities", None).await?;
    assert_eq!(status, StatusCode::OK, "{caps}");
    assert!(
        caps["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty())
    );
    let (status, storage) = call(&app, Method::GET, "/api/system/storage", None).await?;
    assert_eq!(status, StatusCode::OK, "{storage}");
    let (status, report) = call(&app, Method::GET, "/api/system/diagnostics", None).await?;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["chatEnabled"], false);
    Ok(())
}

#[tokio::test]
async fn attachment_is_stored_and_described() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let (status, attached) = h
        .attach(&h.cid, "资料/路线.csv", ROUTE.as_bytes().to_vec())
        .await?;
    assert_eq!(status, StatusCode::OK, "{attached}");
    assert_eq!(
        (
            &attached["name"],
            &attached["mediaType"],
            &attached["bytes"]
        ),
        (
            &json!("路线.csv"),
            &json!("application/octet-stream"),
            &json!(ROUTE.len())
        )
    );
    let id = attached["id"].as_str().ok_or("附件没有编号")?;
    let stored = h
        .dir
        .path()
        .join("chat/attachments")
        .join(&h.cid)
        .join(id)
        .join("路线.csv");
    assert_eq!(fs::read(stored)?, ROUTE.as_bytes());

    let (status, body) = h
        .attach("none", "路线.csv", ROUTE.as_bytes().to_vec())
        .await?;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    Ok(())
}

#[tokio::test]
async fn open_folder_from_sent_attachments_imports_without_a_local_path() -> TestResult {
    let mut h = harness(LONG, LONG).await?;
    h.cid = h
        .side
        .create_conversation("编制作业指导书", None, ChatMode::Dispatch, model("m"))?
        .id;
    let mut input = message("用这些附件生成 SOP 草稿");
    for (name, content) in [
        ("路线.csv", ROUTE.as_bytes().to_vec()),
        ("bom.xlsx", bom_xlsx()?),
        ("实例.json", serde_json::to_vec(&assembly())?),
    ] {
        let (status, attached) = h.attach(&h.cid, name, content).await?;
        assert_eq!(status, StatusCode::OK, "{attached}");
        input.attachments.push(serde_json::from_value(attached)?);
    }
    let ids: Vec<_> = input.attachments.iter().map(|a| a.id.as_str()).collect();
    let call = format!("!tool open_folder {}", json!({"attachments": ids}));
    // 仅上传、还没发到对话的附件不能被代为建项目。
    let unsent = h.send(&call).await?;
    assert_eq!(h.outcome(&unsent).await?, TurnOutcome::Completed);
    assert!(h.side.conversation(&h.cid)?.project_id.is_none());
    input.text.push_str(&format!("\n{call}"));
    let turn = api(h
        .state
        .send_message(&h.cid, input, ChatMode::Dispatch, model("m"), false)
        .await)?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let pid = h
        .side
        .conversation(&h.cid)?
        .project_id
        .ok_or("没有绑定附件项目")?;
    let folder = h.side.project_folder(&pid)?;
    assert_eq!(folder.parent(), Some(h.dir.path().join("chat").as_path()));
    assert_eq!(h.side.project(&pid)?.route.len(), 2);
    for name in ["路线.csv", "bom.xlsx", "实例.json"] {
        assert!(folder.join(name).is_file(), "{name}");
    }
    assert_eq!(replies(&h.events()?, agent), "好的。");
    Ok(())
}

#[tokio::test]
async fn open_folder_copies_attachments_imports_and_binds_the_conversation() -> TestResult {
    let mut h = harness(LONG, LONG).await?;
    h.cid = h
        .side
        .create_conversation("新产品", None, ChatMode::Dispatch, model("m"))?
        .id;
    let mut ids = Vec::new();
    for (name, content) in [
        ("路线.csv", ROUTE.as_bytes().to_vec()),
        ("bom.xlsx", bom_xlsx()?),
        ("实例.json", serde_json::to_vec(&assembly())?),
    ] {
        let (status, attached) = h.attach(&h.cid, name, content).await?;
        assert_eq!(status, StatusCode::OK, "{attached}");
        ids.push(attached["id"].as_str().ok_or("附件没有编号")?.to_owned());
    }
    let folder = h.dir.path().join("新产品");
    let args = |attachments: &[String]| json!({"path": folder, "attachments": attachments});
    // 路径要在工程师的消息里出现，Agent 照抄。
    let turn = h
        .send(&format!(
            "项目放在 {}\n!tool open_folder {}",
            folder.display(),
            args(&["nope".to_owned()])
        ))
        .await?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    assert!(
        h.side.projects()?.iter().all(|p| p.folder.is_none()) && !folder.exists(),
        "附件不对时不建项目"
    );
    let turn = h.send(&format!("!tool open_folder {}", args(&ids))).await?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);

    let events = h.events()?;
    let results: Vec<_> = events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::ToolResult {
                outcome, output, ..
            } => Some((outcome, output.as_str())),
            _ => None,
        })
        .collect();
    assert!(
        matches!(results.first(), Some((ToolOutcome::Blocked { .. }, ""))),
        "{results:?}"
    );
    assert!(
        matches!(results.get(1), Some((ToolOutcome::Ok, ""))),
        "{results:?}"
    );
    // 从真实归属与导入结果验收，不从工具追踪里的私有 payload 解析路径。
    assert_eq!(replies(&events, agent), "好的。");
    let conversation = h.side.conversation(&h.cid)?;
    let pid = conversation.project_id.as_deref().ok_or("没有项目编号")?;
    assert_eq!(h.side.project(pid)?.name, "新产品");
    assert_eq!(h.side.project(pid)?.route.len(), 2);
    for name in ["路线.csv", "bom.xlsx", "实例.json"] {
        assert!(folder.join(name).is_file(), "{name} 没复制进文件夹");
    }

    // 已归属的对话不能换到别的文件夹。
    let other = h.dir.path().join("另一个");
    let turn = h
        .send(&format!(
            "换到 {}\n!tool open_folder {}",
            other.display(),
            json!({"path": other})
        ))
        .await?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    assert!(matches!(
        h.events()?.iter().rev().find_map(|e| match &e.body {
            EventBody::ToolResult { outcome, .. } => Some(outcome.clone()),
            _ => None,
        }),
        Some(ToolOutcome::Blocked { .. })
    ));
    assert!(!other.exists());
    Ok(())
}

#[tokio::test]
async fn a_read_only_turn_neither_imports_nor_waits_for_an_import() -> TestResult {
    let mut h = harness(LONG, LONG).await?;
    let folder = h.dir.path().join("新产品");
    fs::create_dir_all(&folder)?;
    fs::write(folder.join("路线.csv"), ROUTE)?;
    fs::write(folder.join("bom.xlsx"), bom_xlsx()?)?;
    fs::write(folder.join("实例.json"), serde_json::to_vec(&assembly())?)?;
    let pid = h.side.open_folder(&folder.to_string_lossy())?.id;
    h.cid = h
        .side
        .create_conversation("问", Some(&pid), ChatMode::Ask, model("m"))?
        .id;
    let ask = |text: &str| {
        h.state
            .send_message(&h.cid, message(text), ChatMode::Ask, model("m"), false)
    };

    let turn = api(ask("!tool files {}").await)?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let (_, jobs) = h.http(Method::GET, "/api/imports", None).await?;
    assert_eq!(jobs, json!([]), "问答模式读文件夹不导入");

    // 工程师在界面上读文件夹排上导入：问答的这一轮不等它，也不收导入的通知。
    let turn = api(ask("!sleep 1000\n!say 看完了").await)?;
    let uri = format!("/api/projects/{pid}/folder");
    let (_, mut state) = h.http(Method::GET, &uri, None).await?;
    assert_eq!(state["import"]["kind"], "running", "{state}");
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    for _ in 0..500 {
        if state["import"]["kind"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        state = h.http(Method::GET, &uri, None).await?.1;
    }
    assert_eq!(state["import"]["kind"], "imported", "{state}");
    let events: Vec<ChatEvent> = h
        .events()?
        .into_iter()
        .filter(|e| e.turn_id.as_deref() == Some(turn.id.as_str()))
        .collect();
    assert_eq!(replies(&events, agent), "看完了");
    Ok(())
}

#[tokio::test]
async fn drafting_sub_agent_cannot_open_a_folder() -> TestResult {
    let mut h = harness(LONG, LONG).await?;
    let task = h.task("补齐用量")?;
    let open = json!({"path": h.dir.path().join("新产品")});
    let args = json!({"taskId": task, "scope": "draft", "operationIds": ["OP2"],
                      "brief": format!("!tool open_folder {open}\n!say 开不了")});
    let turn = h.send(&format!("!tool dispatch {args}")).await?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);

    let allow = h.fake.allow_lists();
    assert!(allow[0].contains("open_folder"));
    assert!(
        !allow[1].contains("open_folder"),
        "起草的子 Agent 不能打开文件夹"
    );
    let events = h.events()?;
    assert!(
        !events
            .iter()
            .any(|e| matches!(&e.body, EventBody::ToolCall { tool, .. } if tool == "open_folder")),
        "许可被拒，没有调到 Studio"
    );
    let sub = |a: &Actor| matches!(a, Actor::SubAgent { .. });
    assert_eq!(replies(&events, sub), "开不了");
    Ok(())
}

#[tokio::test]
async fn conversations_overview_reports_activity() -> TestResult {
    let mut h = harness(LONG, LONG).await?;
    h.task("补齐用量")?;
    let (status, list) = h
        .http(Method::GET, "/api/conversations/overview", None)
        .await?;
    assert_eq!(status, StatusCode::OK, "{list}");
    let row = list
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|r| r["conversation"]["id"] == h.cid.as_str())
        })
        .ok_or("概况里没有对话")?;
    assert_eq!(row["conversation"]["title"], "新对话");
    assert_eq!(row["running"], false);
    assert_eq!(row["pendingQuestions"], 0);
    assert_eq!(row["runningSubAgents"], 0);
    assert_eq!(row["tasksTotal"], 1);
    assert_eq!(row["tasksDone"], 0);
    assert_eq!(row["tasksActive"], 1);
    assert_eq!(row["activeTasks"].as_array().map(Vec::len), Some(1));

    let turn = h.send("!say 好").await?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let (_, list) = h
        .http(Method::GET, "/api/conversations/overview", None)
        .await?;
    let row = list
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|r| r["conversation"]["id"] == h.cid.as_str())
        })
        .ok_or("概况里没有对话")?;
    assert_eq!(row["lastOutcome"]["kind"], "completed");
    Ok(())
}

#[tokio::test]
async fn runtime_settings_apply_to_new_conversations_and_guides() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let patch = json!({
        "defaultMode": "plan",
        "subAgentModel": {"providerId": "local", "model": "m2"},
        "customInstructions": "  先核对用量  ",
        "stallTimeoutSecs": 120,
        "proxyUrl": "http://127.0.0.1:7890"
    });
    let (status, updated) = h
        .http(Method::PATCH, "/api/chat/settings", Some(patch))
        .await?;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["defaultMode"], "plan");
    assert_eq!(
        updated["subAgentModel"],
        json!({"providerId": "local", "model": "m2"})
    );
    assert_eq!(updated["customInstructions"], "先核对用量");
    assert_eq!(updated["stallTimeoutSecs"], 120);
    assert_eq!(updated["proxyUrl"], "http://127.0.0.1:7890");

    let (_, created) = h
        .http(Method::POST, "/api/conversations", Some(json!({})))
        .await?;
    assert_eq!(created["mode"], "plan", "新对话继承默认模式");

    let turn = h.send("!say 好").await?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let guide = fs::read_to_string(
        h.dir
            .path()
            .join("chat/conversations")
            .join(&h.cid)
            .join("agents/main/config/REBON.md"),
    )?;
    assert!(guide.contains("工程师附加要求"), "{guide}");
    assert!(guide.contains("先核对用量"), "{guide}");

    let (status, updated) = h
        .http(
            Method::PATCH,
            "/api/chat/settings",
            Some(json!({"clearSubAgentModel": true})),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert!(updated["subAgentModel"].is_null(), "{updated}");
    let (status, _) = h
        .http(
            Method::PATCH,
            "/api/chat/settings",
            Some(json!({"proxyUrl": "ftp://proxy"})),
        )
        .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    Ok(())
}

#[tokio::test]
async fn provider_models_are_fetched_from_the_service() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let service = model_service().await?;
    let draft = provider_draft(&format!("{service}/v1"));
    let (status, _) = h
        .http(Method::POST, "/api/chat/providers", Some(draft))
        .await?;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = h
        .http(Method::GET, "/api/chat/providers/local/models", None)
        .await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["models"], json!(["a", "b"]));

    let draft = provider_draft(&format!("{service}/bad"));
    h.http(Method::POST, "/api/chat/providers", Some(draft))
        .await?;
    let (status, failed) = h
        .http(Method::GET, "/api/chat/providers/local/models", None)
        .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{failed}");
    let message = failed["error"].as_str().ok_or("没有失败原因")?;
    assert!(
        message.contains("***") && !message.contains(KEY),
        "{message}"
    );

    let (status, _) = h
        .http(Method::GET, "/api/chat/providers/missing/models", None)
        .await?;
    assert_eq!(status, StatusCode::NOT_FOUND);
    Ok(())
}

#[tokio::test]
async fn agent_loop_settings_apply_and_validate() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let patch = json!({"idleTimeoutSecs": 900, "repeatLimit": 6});
    let (status, updated) = h
        .http(Method::PATCH, "/api/chat/settings", Some(patch))
        .await?;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["idleTimeoutSecs"], 900);
    assert_eq!(updated["repeatLimit"], 6);
    let limits = &updated["limits"];
    assert_eq!(
        (
            &limits["idleTimeoutMin"],
            &limits["idleTimeoutMax"],
            &limits["idleTimeoutDefault"]
        ),
        (&json!(60), &json!(3600), &json!(600))
    );
    assert_eq!(
        (
            &limits["repeatLimitMin"],
            &limits["repeatLimitMax"],
            &limits["repeatLimitDefault"]
        ),
        (&json!(2), &json!(20), &json!(4))
    );
    for bad in [json!({"idleTimeoutSecs": 30}), json!({"repeatLimit": 30})] {
        let (status, _) = h
            .http(Method::PATCH, "/api/chat/settings", Some(bad.clone()))
            .await?;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }

    let draft = json!({"id": "local", "name": "本机", "baseUrl": "http://127.0.0.1:1", "models": [
        {"id": "m", "contextWindow": 128000, "maxOutputTokens": 8192, "vision": false, "topP": 0.9},
        {"id": "m2", "contextWindow": 64000, "maxOutputTokens": 4096, "vision": false}]});
    let (status, saved) = h
        .http(Method::POST, "/api/chat/providers", Some(draft))
        .await?;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(
        saved["providers"][0]["models"][0]["topP"].as_f64(),
        Some(0.9)
    );
    let bad = json!({"id": "local", "name": "本机", "baseUrl": "http://127.0.0.1:1", "models": [
        {"id": "m", "contextWindow": 128000, "maxOutputTokens": 8192, "vision": false, "topP": 1.5}]});
    let (status, _) = h
        .http(Method::POST, "/api/chat/providers", Some(bad))
        .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let turn = h.send("你好").await?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let config = fs::read_to_string(
        h.dir
            .path()
            .join("chat/conversations")
            .join(&h.cid)
            .join("agents/main/config/config.json"),
    )?;
    assert!(config.contains("\"topP\": 0.9"), "{config}");
    Ok(())
}

#[tokio::test]
async fn capabilities_list_tools_and_skills() -> TestResult {
    let dir = TempDir::new()?;
    let store = Store::open(dir.path().join("data"))?;
    let app = AppState::new(store, None, None)?.router();
    let (status, body) = call(&app, Method::GET, "/api/chat/capabilities", None).await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    let tools = body["tools"].as_array().ok_or("没有工具清单")?;
    assert!(!tools.is_empty());
    for tool in tools {
        let name = tool["name"].as_str().ok_or("工具没有名字")?;
        assert!(!name.is_empty());
        let access = tool["access"].as_str().ok_or("工具没有权限范围")?;
        assert!(["main", "drafter", "all"].contains(&access), "{access}");
        let description = tool["description"].as_str().ok_or("工具没有说明")?;
        assert!(
            !description.is_empty() && !description.contains('\n'),
            "{description}"
        );
    }
    let skills = body["skills"].as_array().ok_or("没有技能清单")?;
    assert_eq!(skills.len(), 4);
    let names: Vec<&str> = skills
        .iter()
        .filter_map(|skill| skill["name"].as_str())
        .collect();
    for name in [
        "bom-allocation",
        "sop-writing",
        "cad-illustration",
        "review-rework",
    ] {
        assert!(names.contains(&name), "缺少技能 {name}：{names:?}");
    }
    for skill in skills {
        let title = skill["title"].as_str().ok_or("技能没有标题")?;
        assert!(!title.is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn storage_overview_reports_and_cleans_only_cache() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let data = h.dir.path().join("data");
    let cache = data.join("cache/solidcraft/render");
    fs::create_dir_all(&cache)?;
    fs::write(cache.join("part.png"), b"0123456789")?;
    let project_file = data.join("projects/demo/notes.txt");
    fs::create_dir_all(project_file.parent().ok_or("项目文件没有父目录")?)?;
    fs::write(&project_file, b"keep")?;
    let db = data.join("studio.sqlite");
    assert!(db.is_file());

    let (status, overview) = h.http(Method::GET, "/api/system/storage", None).await?;
    assert_eq!(status, StatusCode::OK, "{overview}");
    assert_eq!(overview["storeDir"], data.to_string_lossy().as_ref());
    let segments = overview["segments"].as_array().ok_or("没有存储分区")?;
    let cache_segment = segments
        .iter()
        .find(|segment| segment["id"] == "solidcraft_cache")
        .ok_or("没有出图缓存分区")?;
    assert_eq!(cache_segment["cleanable"], true);
    assert_eq!(cache_segment["bytes"], 10);
    let project_segment = segments
        .iter()
        .find(|segment| segment["id"] == "projects")
        .ok_or("没有项目分区")?;
    assert_eq!(project_segment["cleanable"], false);
    assert!(
        overview["cleanableBytes"]
            .as_u64()
            .is_some_and(|bytes| bytes >= 10)
    );
    assert!(
        overview["totalBytes"]
            .as_u64()
            .is_some_and(|bytes| bytes >= 10)
    );

    let (status, bad) = h
        .http(
            Method::POST,
            "/api/system/storage/clean",
            Some(json!({"targets": ["projects"]})),
        )
        .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");

    let (status, report) = h
        .http(
            Method::POST,
            "/api/system/storage/clean",
            Some(json!({"targets": ["solidcraft_cache"]})),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["freedBytes"], 10);
    assert_eq!(report["removedFiles"], 1);
    assert!(!cache.join("part.png").exists());
    assert!(!data.join("cache/solidcraft").exists());
    assert!(project_file.is_file());
    assert_eq!(fs::read(&project_file)?, b"keep".to_vec());
    assert!(db.is_file());
    let after = report["overview"]["segments"]
        .as_array()
        .and_then(|segments| {
            segments
                .iter()
                .find(|segment| segment["id"] == "solidcraft_cache")
        })
        .ok_or("没有刷新后的出图缓存分区")?;
    assert_eq!(after["bytes"], 0);
    Ok(())
}

#[tokio::test]
async fn diagnostics_omit_secrets_and_report_counts() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let secret = "proxy-pass-9f3a";
    let proxy = format!("http://proxyuser:{secret}@127.0.0.1:7890");
    let patch = json!({
        "proxyUrl": proxy,
        "subAgents": 2,
        "stallTimeoutSecs": 120,
        "idleTimeoutSecs": 900,
        "repeatLimit": 6
    });
    let (status, updated) = h
        .http(Method::PATCH, "/api/chat/settings", Some(patch))
        .await?;
    assert_eq!(status, StatusCode::OK, "{updated}");

    let (status, report) = h.http(Method::GET, "/api/system/diagnostics", None).await?;
    assert_eq!(status, StatusCode::OK, "{report}");
    let text = report.to_string();
    assert!(!text.contains(KEY), "诊断带出了模型密钥：{text}");
    assert!(!text.contains(secret), "诊断带出了代理凭据：{text}");
    assert!(!text.contains("proxyuser"), "诊断带出了代理用户名：{text}");
    assert!(!text.contains("http://"), "诊断带出了代理地址：{text}");
    assert_eq!(report["chatEnabled"], true);
    assert_eq!(report["solidcraftEnabled"], false);
    assert_eq!(report["providerCount"], 1);
    assert_eq!(report["enabledProviderCount"], 1);
    assert_eq!(report["modelCount"], 2);
    assert_eq!(report["projectCount"], 1);
    assert_eq!(report["conversationCount"], 1);
    assert_eq!(report["proxyConfigured"], true);
    assert_eq!(report["subAgents"], 2);
    assert_eq!(report["stallTimeoutSecs"], 120);
    assert_eq!(report["idleTimeoutSecs"], 900);
    assert_eq!(report["repeatLimit"], 6);
    assert!(
        report["generatedAt"]
            .as_str()
            .is_some_and(|at| at.contains('T'))
    );
    assert!(!report["appVersion"].as_str().unwrap_or("").is_empty());
    assert!(!report["os"].as_str().unwrap_or("").is_empty());
    assert!(!report["arch"].as_str().unwrap_or("").is_empty());
    assert!(
        report["storage"]["segments"]
            .as_array()
            .is_some_and(|segments| !segments.is_empty())
    );
    Ok(())
}

/// 查询参数按 UTF-8 字节做百分号编码。
fn query_escape(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[tokio::test]
async fn archiving_a_conversation_updates_lists_and_refuses_running() -> TestResult {
    let mut h = harness(LONG, LONG).await?;
    let uri = format!("/api/conversations/{}", h.cid);
    let (status, archived) = h
        .http(Method::PATCH, &uri, Some(json!({"archived": true})))
        .await?;
    assert_eq!(status, StatusCode::OK, "{archived}");
    assert_eq!(archived["archived"], true);
    assert!(h.side.conversation(&h.cid)?.archived);

    let (_, list) = h.http(Method::GET, "/api/conversations", None).await?;
    let row = list
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == h.cid.as_str()))
        .ok_or("对话列表缺少归档对话")?;
    assert_eq!(row["archived"], true);
    let (_, overview) = h
        .http(Method::GET, "/api/conversations/overview", None)
        .await?;
    let row = overview
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|row| row["conversation"]["id"] == h.cid.as_str())
        })
        .ok_or("概况缺少归档对话")?;
    assert_eq!(row["conversation"]["archived"], true);

    let turn = h
        .side
        .start_turn(&h.cid, message("运行中"), ChatMode::Dispatch, model("m"))?;
    let (status, refused) = h
        .http(Method::PATCH, &uri, Some(json!({"archived": true})))
        .await?;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    h.side.finish_turn(&turn.id, TurnOutcome::Completed)?;

    let (status, restored) = h
        .http(Method::PATCH, &uri, Some(json!({"archived": false})))
        .await?;
    assert_eq!(status, StatusCode::OK, "{restored}");
    assert!(!h.side.conversation(&h.cid)?.archived);
    assert_ne!(restored["archived"], json!(true));
    let (_, list) = h.http(Method::GET, "/api/conversations", None).await?;
    let row = list
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == h.cid.as_str()))
        .ok_or("对话列表缺少对话")?;
    assert_ne!(row["archived"], json!(true));
    Ok(())
}

#[tokio::test]
async fn conversation_search_matches_titles_and_messages_with_snippets() -> TestResult {
    let mut h = harness(LONG, LONG).await?;
    let title_uri = format!("/api/conversations/{}", h.cid);
    let (status, renamed) = h
        .http(
            Method::PATCH,
            &title_uri,
            Some(json!({"title": "用量核对清单"})),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    let other = h
        .side
        .create_conversation("装配检查", Some(ID), ChatMode::Dispatch, model("m"))?
        .id;
    let turn = h.side.start_turn(
        &other,
        message("请检查支架的装配间隙 Check Tolerance Value"),
        ChatMode::Dispatch,
        model("m"),
    )?;
    let reply = format!(
        "{}特殊确认词{}",
        "前面的说明".repeat(20),
        "后面的补充".repeat(20)
    );
    let reply_event = h.side.append_event(
        &other,
        Some(&turn.id),
        &Actor::Agent { model: model("m") },
        EventBody::Reply { text: reply },
    )?;
    h.side.finish_turn(&turn.id, TurnOutcome::Completed)?;
    let third = h
        .side
        .create_conversation("临时记录", None, ChatMode::Ask, model("m"))?
        .id;
    let third_turn =
        h.side
            .start_turn(&third, message("核对检查资料"), ChatMode::Ask, model("m"))?;
    h.side.finish_turn(&third_turn.id, TurnOutcome::Completed)?;

    let search =
        |q: &str, extra: &str| format!("/api/conversations/search?q={}{extra}", query_escape(q));

    // 标题命中优先，不再看消息。
    let (status, hits) = h.http(Method::GET, &search("核对清单", ""), None).await?;
    assert_eq!(status, StatusCode::OK, "{hits}");
    let rows = hits.as_array().ok_or("搜索答复不是数组")?;
    let row = rows
        .iter()
        .find(|row| row["conversationId"] == h.cid.as_str())
        .ok_or("没有标题命中")?;
    assert_eq!(row["matchedIn"], "title");
    assert_eq!(row["snippet"], "用量核对清单");
    assert_eq!(row["archived"], false);
    assert!(row["eventSeq"].is_null(), "{row}");
    assert!(row["updatedAt"].as_str().is_some_and(|at| at.contains('T')));

    // 用户消息命中，摘要在 UTF-8 字界以内。
    let (_, hits) = h.http(Method::GET, &search("支架", ""), None).await?;
    let rows = hits.as_array().ok_or("搜索答复不是数组")?;
    let row = rows
        .iter()
        .find(|row| row["conversationId"] == other.as_str())
        .ok_or("没有用户消息命中")?;
    assert_eq!(row["matchedIn"], "user");
    assert_eq!(row["eventSeq"], 1);
    let snippet = row["snippet"].as_str().ok_or("没有摘要")?;
    assert!(snippet.contains("支架"), "{snippet}");
    assert!(snippet.chars().count() <= 120, "{snippet}");

    // ASCII 不区分大小写。
    let (_, hits) = h.http(Method::GET, &search("tolerance", ""), None).await?;
    let rows = hits.as_array().ok_or("搜索答复不是数组")?;
    let row = rows
        .iter()
        .find(|row| row["conversationId"] == other.as_str())
        .ok_or("没有大小写无关命中")?;
    assert_eq!(row["matchedIn"], "user");
    let snippet = row["snippet"].as_str().ok_or("没有摘要")?;
    assert!(snippet.contains("Tolerance"), "{snippet}");

    // 助手回复命中，长文本两端加省略号。
    let (_, hits) = h.http(Method::GET, &search("特殊确认词", ""), None).await?;
    let rows = hits.as_array().ok_or("搜索答复不是数组")?;
    let row = rows
        .iter()
        .find(|row| row["conversationId"] == other.as_str())
        .ok_or("没有回复命中")?;
    assert_eq!(row["matchedIn"], "assistant");
    assert_eq!(row["eventSeq"], reply_event.seq);
    let snippet = row["snippet"].as_str().ok_or("没有摘要")?;
    assert!(snippet.contains("特殊确认词"), "{snippet}");
    assert!(snippet.chars().count() <= 120, "{snippet}");
    assert!(
        snippet.starts_with('…') && snippet.ends_with('…'),
        "{snippet}"
    );

    // limit 夹在 1 到 50；空查询返回空数组。
    let (_, one) = h
        .http(Method::GET, &search("检查", "&limit=1"), None)
        .await?;
    assert_eq!(one.as_array().map(Vec::len), Some(1));
    let (_, zero) = h
        .http(Method::GET, &search("检查", "&limit=0"), None)
        .await?;
    assert_eq!(zero.as_array().map(Vec::len), Some(1));
    let (_, many) = h
        .http(Method::GET, &search("检查", "&limit=500"), None)
        .await?;
    assert!(
        many.as_array().is_some_and(|rows| rows.len() >= 2),
        "{many}"
    );
    let (_, empty) = h.http(Method::GET, &search("   ", ""), None).await?;
    assert_eq!(empty, json!([]));
    let (status, empty) = h
        .http(Method::GET, "/api/conversations/search", None)
        .await?;
    assert_eq!((status, empty), (StatusCode::OK, json!([])));
    Ok(())
}

#[tokio::test]
async fn usage_summary_aggregates_turns_tools_and_models() -> TestResult {
    let mut h = harness(LONG, LONG).await?;
    let (status, usage) = h.http(Method::GET, "/api/system/usage", None).await?;
    assert_eq!(status, StatusCode::OK, "{usage}");
    assert_eq!(usage["conversations"], 1);
    assert_eq!(usage["archivedConversations"], 0);
    assert_eq!(usage["turns"], 0);
    assert_eq!(usage["toolCalls"], 0);
    assert_eq!(usage["subAgents"], 0);
    assert_eq!(usage["pageWrites"], 0);
    assert_eq!(usage["byModel"], json!([]));

    let first = h
        .side
        .start_turn(&h.cid, message("第一轮"), ChatMode::Dispatch, model("m"))?;
    for call_id in ["call-a", "call-b"] {
        h.side.append_event(
            &h.cid,
            Some(&first.id),
            &Actor::Agent { model: model("m") },
            EventBody::ToolCall {
                call_id: call_id.into(),
                tool: "tasks".into(),
                title: "查看任务".into(),
                input: "{}".into(),
            },
        )?;
    }
    let mut sub = SubAgentInfo {
        id: "sa1".into(),
        turn_id: first.id.clone(),
        task_id: "t1".into(),
        scope: SubAgentScope::Draft {
            operation_ids: vec!["OP2".into()],
        },
        brief: "起草".into(),
        state: SubAgentState::Running,
    };
    let sub_actor = Actor::SubAgent {
        agent_id: "sa1".into(),
    };
    h.side.append_event(
        &h.cid,
        Some(&first.id),
        &sub_actor,
        EventBody::SubAgent { agent: sub.clone() },
    )?;
    sub.state = SubAgentState::Completed {
        summary: "完成".into(),
        pages: Vec::new(),
        cells: 0,
    };
    h.side.append_event(
        &h.cid,
        Some(&first.id),
        &sub_actor,
        EventBody::SubAgent { agent: sub },
    )?;
    h.side.finish_turn(&first.id, TurnOutcome::Completed)?;

    let second = h
        .side
        .start_turn(&h.cid, message("第二轮"), ChatMode::Dispatch, model("m2"))?;
    h.side.finish_turn(
        &second.id,
        TurnOutcome::Failed {
            message: "出错".into(),
        },
    )?;
    let third = h
        .side
        .start_turn(&h.cid, message("第三轮"), ChatMode::Dispatch, model("m2"))?;
    h.side.finish_turn(&third.id, TurnOutcome::Stopped)?;

    let archived = h
        .side
        .create_conversation("旧对话", None, ChatMode::Ask, model("m2"))?
        .id;
    let archived_sub = SubAgentInfo {
        id: "sa1".into(),
        turn_id: String::new(),
        task_id: "t1".into(),
        scope: SubAgentScope::Review {
            operation_ids: Vec::new(),
        },
        brief: "复核".into(),
        state: SubAgentState::Running,
    };
    h.side.append_event(
        &archived,
        None,
        &sub_actor,
        EventBody::SubAgent {
            agent: archived_sub,
        },
    )?;
    let patch_uri = format!("/api/conversations/{archived}");
    let (status, patched) = h
        .http(Method::PATCH, &patch_uri, Some(json!({"archived": true})))
        .await?;
    assert_eq!(status, StatusCode::OK, "{patched}");

    let (status, usage) = h.http(Method::GET, "/api/system/usage", None).await?;
    assert_eq!(status, StatusCode::OK, "{usage}");
    assert_eq!(usage["conversations"], 2);
    assert_eq!(usage["archivedConversations"], 1);
    assert_eq!(usage["turns"], 3);
    assert_eq!(usage["completedTurns"], 1);
    assert_eq!(usage["failedTurns"], 1);
    assert_eq!(usage["stoppedTurns"], 1);
    assert_eq!(usage["toolCalls"], 2);
    assert_eq!(usage["subAgents"], 2);
    assert_eq!(usage["pageWrites"], 0);
    assert_eq!(
        usage["byModel"],
        json!([
            {"providerId": "local", "model": "m2", "turns": 2, "completedTurns": 0, "failedTurns": 1},
            {"providerId": "local", "model": "m", "turns": 1, "completedTurns": 1, "failedTurns": 0}
        ])
    );
    Ok(())
}
