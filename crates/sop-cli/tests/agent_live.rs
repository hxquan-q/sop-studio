//! 用真实 Rebon 走一遍逐页问答：本机接口登记问题 → 后台隔离启动 `rebon --acp` →
//! 模型（这里是按脚本应答的本地假提供方）作答 → 结果记到这一轮上。
//!
//! 三轮问答：
//! 1. 先试调子 Agent、再调 lookup、最后给单字段建议 → 登记为待处理建议；
//! 2. 带着第 1 轮的问答起草整页配方 → 草案留在问答记录里，不写配方；
//! 3. 提供方一直不回复 → 同页再问被拒，取消后 Rebon 退出、这一轮记为已取消。
//!
//! 判据：提供给模型的工具只有 lookup；子 Agent 调用被拒且从未执行；lookup 返回本页
//! 事实；配图随提问送达；后一轮的提问带着前一轮的问答。
//!
//! 运行（Windows 本机）：
//! `$env:SOP_REBON_EXE='<已验证的 rebon.exe>'; cargo test -p sop-cli --test agent_live -- --ignored`

#[path = "../../sop-writer/tests/support/mod.rs"]
#[allow(dead_code, reason = "共用辅助里的 FixedMedia、source_book 这里用不到")]
mod support;

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::State;
use axum::http::{Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};
use sop_model::{CompanyLibrary, Project};
use sop_server::{AgentConfig, router};
use sop_store::Store;
use support::{layout, page, template, tools};
use tempfile::TempDir;
use tower::ServiceExt;

type TestResult = Result<(), Box<dyn Error>>;

const ID: &str = "demo";
const QUESTION: &str = "第一步的写法要不要补充拧紧顺序？";
const RECIPE_QUESTION: &str = "请按受控原件起草本页配方。";
const HANG_QUESTION: &str = "这一问的提供方不会回复。";
const AFTER: &str = "按对角顺序拧紧螺钉";
const DRAFT_STEPS: [&str; 2] = ["放置支架", "按对角顺序拧紧螺钉"];

type Log = Arc<Mutex<Vec<Value>>>;

/// 带工具的请求属于哪一轮问答。后一轮的提问里含前几轮的问题，所以从最后一轮往前认。
fn current(body: &Value) -> Option<&'static str> {
    if !body["tools"].as_array().is_some_and(|t| !t.is_empty()) {
        return None;
    }
    let users = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["role"] == "user")
        .map(|m| m["content"].to_string())
        .collect::<String>();
    [HANG_QUESTION, RECIPE_QUESTION, QUESTION]
        .into_iter()
        .find(|q| users.contains(q))
}

/// 按本轮已收到的工具结果条数决定下一步。
fn decide(body: &Value) -> Value {
    let results = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["role"] == "tool")
        .count();
    match (current(body), results) {
        (None, _) => json!({"text": "标题"}),
        (Some(HANG_QUESTION), _) => json!({"hang": true}),
        (Some(QUESTION), 0) => json!({"tool": "Agent", "args": {
            "prompt": "SUBAGENT-PROBE", "subagent_type": "general-purpose", "description": "probe"}}),
        (Some(QUESTION), 1) | (Some(_), 0) => {
            json!({"tool": "mcp__studio__lookup", "args": {"query": "螺钉"}})
        }
        (Some(QUESTION), _) => {
            let reply = json!({
                "target": {"kind": "text", "section": "steps", "index": 0},
                "after": AFTER,
                "rationale": "多颗螺钉应对角拧紧，避免支架偏斜。",
                "sources": [{"kind": "engineer", "reference": "测试脚本"}]
            });
            json!({"text": format!("依据本页的螺钉参数。\n```json\n{reply}\n```")})
        }
        (Some(_), _) => {
            let reply = json!({"recipe": {
                "basis": "测试脚本",
                "kind": "assembly",
                "noNewMaterial": true,
                "steps": DRAFT_STEPS,
                "parameters": [{"name": "扭矩", "value": "1.2±0.1", "unit": "N·m",
                    "sources": [{"kind": "engineer", "reference": "测试脚本"}]}]
            }});
            json!({"text": format!("按本页事实起草。\n```json\n{reply}\n```")})
        }
    }
}

async fn completions(State(log): State<Log>, body: axum::Json<Value>) -> Response {
    let body = body.0;
    let decision = decide(&body);
    if let Ok(mut log) = log.lock() {
        log.push(body.clone());
    }
    if decision["hang"] == true {
        tokio::time::sleep(Duration::from_secs(600)).await;
    }
    let model = body["model"].as_str().unwrap_or("mock-model");
    let chunk = |delta: Value, finish: Value| {
        let c = json!({"id": "c", "object": "chat.completion.chunk", "created": 0, "model": model,
            "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]});
        format!("data: {c}\n\n")
    };
    let mut sse = String::new();
    if let Some(tool) = decision["tool"].as_str() {
        let id = format!("call_{}", tool.replace(|c: char| !c.is_alphanumeric(), "_"));
        sse += &chunk(
            json!({"role": "assistant", "content": null, "tool_calls": [{"index": 0, "id": id,
                "type": "function", "function": {"name": tool, "arguments": ""}}]}),
            Value::Null,
        );
        sse += &chunk(
            json!({"tool_calls": [{"index": 0, "function": {"arguments": decision["args"].to_string()}}]}),
            Value::Null,
        );
        sse += &chunk(json!({}), json!("tool_calls"));
    } else {
        sse += &chunk(
            json!({"role": "assistant", "content": decision["text"]}),
            Value::Null,
        );
        sse += &chunk(json!({}), json!("stop"));
    }
    let usage = json!({"id": "c", "object": "chat.completion.chunk", "created": 0, "model": model,
        "choices": [], "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}});
    sse += &format!("data: {usage}\n\ndata: [DONE]\n\n");
    ([(header::CONTENT_TYPE, "text/event-stream")], sse).into_response()
}

async fn models() -> axum::Json<Value> {
    axum::Json(json!({"object": "list", "data": [{"id": "mock-model", "object": "model"}]}))
}

/// 本地假提供方，返回端口和请求记录。
async fn provider() -> Result<(u16, Log), Box<dyn Error>> {
    let log = Log::default();
    let app = Router::new()
        .route("/v1/chat/completions", post(completions))
        .route("/v1/models", get(models))
        .with_state(Arc::clone(&log));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok((port, log))
}

fn store(root: &Path) -> Result<Store, Box<dyn Error>> {
    let mut store = Store::open(root.join("data"))?;
    let layout = layout()?;
    let mut lib: CompanyLibrary = serde_json::from_value(json!({
        "layouts": [], "standards": [], "tools": [], "stepPhrases": [],
        "standardParts": [], "consumables": []
    }))?;
    lib.layouts.push(layout.clone());
    store.put_library(&lib)?;
    let templates = store.root().join("library").join("templates");
    fs::create_dir_all(&templates)?;
    fs::write(
        templates.join("test.xlsx"),
        template(&layout)?.to_package("模板", &layout)?.to_bytes()?,
    )?;
    let project: Project = serde_json::from_value(json!({
        "id": ID, "name": "示例产品", "model": "M-1", "revision": "V1.00",
        "route": [{"id": "OP2", "code": "OP2", "name": "装配支架", "kind": "assembly",
                   "keyStation": false, "noNewMaterial": false, "state": {"kind": "draft"}}],
        "book": [{"sheetName": "工序二", "kind": "operation", "operationId": "OP2", "hidden": false}],
        "views": [], "datums": [], "substitutions": []
    }))?;
    store.put_project(&project, &[page("OP2", "工序二", 1, tools())?])?;
    let media = store.project_file(ID, "media")?;
    fs::create_dir_all(&media)?;
    fs::write(media.join("a.png"), b"panel-image")?;
    Ok(store)
}

/// Agent 专属档案：只写模型提供方，其余由应用在每次提问前整理。
fn profile(root: &Path, port: u16) -> Result<PathBuf, Box<dyn Error>> {
    let dir = root.join("agent");
    fs::create_dir_all(dir.join("rebon-config"))?;
    let config = json!({
        "activeCustomProvider": "mock",
        "customProviders": [{"name": "mock", "format": "openai",
            "baseUrl": format!("http://127.0.0.1:{port}/v1"),
            "apiKey": "test-not-a-secret", "model": "mock-model", "models": [{"id": "mock-model", "contextWindow": 128000, "maxOutputTokens": 8192}]}]
    });
    fs::write(
        dir.join("rebon-config").join("config.json"),
        serde_json::to_vec_pretty(&config)?,
    )?;
    Ok(dir)
}

async fn call(app: &Router, request: Request<Body>) -> Result<(StatusCode, Value), Box<dyn Error>> {
    let response = app.clone().oneshot(request).await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    Ok((status, serde_json::from_slice(&body)?))
}

async fn get_json(app: &Router, uri: &str) -> Result<(StatusCode, Value), Box<dyn Error>> {
    call(
        app,
        Request::get(uri)
            .header(header::HOST, "127.0.0.1:5180")
            .body(Body::empty())?,
    )
    .await
}

async fn post_json(
    app: &Router,
    uri: &str,
    body: Value,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    call(
        app,
        Request::post(uri)
            .header(header::HOST, "127.0.0.1:5180")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))?,
    )
    .await
}

/// 提问并等这一轮结束，返回结束时的记录。
async fn ask(app: &Router, question: &str) -> Result<Value, Box<dyn Error>> {
    let (status, turn) = post_json(
        app,
        &format!("/api/projects/{ID}/agent/turns"),
        json!({"pageId": "OP2", "question": question}),
    )
    .await?;
    if status != StatusCode::ACCEPTED || turn["status"]["kind"] != "running" {
        return Err(format!("提问应受理为进行中：{status} {turn}").into());
    }
    settled(app, &turn).await
}

async fn settled(app: &Router, turn: &Value) -> Result<Value, Box<dyn Error>> {
    let id = turn["id"].as_str().ok_or("问答记录缺少 id")?;
    for _ in 0..600 {
        let (_, now) = get_json(app, &format!("/api/projects/{ID}/agent/turns/{id}")).await?;
        if now["status"]["kind"] != "running" {
            return Ok(now);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Err(format!("问答 {id} 两分钟未结束").into())
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "需要本机 Rebon 可执行文件（SOP_REBON_EXE）"]
async fn agent_turns_through_rebon() -> TestResult {
    let rebon = std::env::var("SOP_REBON_EXE")
        .map_err(|_| "设置 SOP_REBON_EXE 为已验证的 rebon.exe 路径")?;
    let dir = TempDir::new()?;
    let (port, log) = provider().await?;
    let agent = AgentConfig {
        rebon_exe: rebon.into(),
        profile_dir: profile(dir.path(), port)?,
        lookup_command: env!("CARGO_BIN_EXE_sop").into(),
        lookup_args: vec!["mcp-lookup".to_owned()],
        timeout: Duration::from_secs(120),
    };
    let app = router(store(dir.path())?, None, Some(Arc::new(agent)), None)?;
    let mut problems = Vec::new();

    let (status, available) = get_json(&app, "/api/agent").await?;
    if status != StatusCode::OK || available["available"] != true {
        problems.push(format!("/api/agent 应报可用：{status} {available}"));
    }

    // 第 1 轮：单字段建议登记为待处理。
    let first = ask(&app, QUESTION).await?;
    if first["status"]["kind"] != "proposal" {
        problems.push(format!("第 1 轮应得到建议，实为 {}", first["status"]));
    }
    let (_, proposals) = get_json(&app, &format!("/api/projects/{ID}/proposals")).await?;
    let proposal = proposals
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["id"] == first["status"]["proposalId"])
        .cloned()
        .unwrap_or(Value::Null);
    for (key, want) in [
        ("author", json!("Agent")),
        ("after", json!(AFTER)),
        ("before", json!("拧紧螺钉")),
        ("pageId", json!("OP2")),
    ] {
        if proposal[key] != want {
            problems.push(format!("建议的 {key} 应为 {want}，实为 {}", proposal[key]));
        }
    }
    if proposal["state"]["kind"] != "open" {
        problems.push(format!("建议应待处理，实为 {}", proposal["state"]));
    }
    if first["allowed"].as_array().is_none_or(|a| a.is_empty()) {
        problems.push(format!(
            "第 1 轮应记下放行的 lookup，实为 {}",
            first["allowed"]
        ));
    }

    // 第 2 轮：配方草案留在问答记录里，页面配方不动。
    let second = ask(&app, RECIPE_QUESTION).await?;
    if second["status"]["kind"] != "recipeDraft"
        || second["status"]["draft"]["by"] != "Agent"
        || second["status"]["draft"]["steps"] != json!(DRAFT_STEPS)
    {
        problems.push(format!("第 2 轮应得到配方草案，实为 {}", second["status"]));
    }
    let (_, page) = get_json(&app, &format!("/api/projects/{ID}/pages/OP2")).await?;
    if page.to_string().contains(DRAFT_STEPS[0]) {
        problems.push("配方草案不应直接写进页面".to_owned());
    }

    // 第 3 轮：提供方不回复时，同页再问被拒；取消后记为已取消。
    let (status, hanging) = post_json(
        &app,
        &format!("/api/projects/{ID}/agent/turns"),
        json!({"pageId": "OP2", "question": HANG_QUESTION}),
    )
    .await?;
    if status != StatusCode::ACCEPTED {
        problems.push(format!("第 3 轮应受理：{status} {hanging}"));
    }
    let (busy, _) = post_json(
        &app,
        &format!("/api/projects/{ID}/agent/turns"),
        json!({"pageId": "OP2", "question": QUESTION}),
    )
    .await?;
    if busy != StatusCode::CONFLICT {
        problems.push(format!("同页有进行中的问答时再问应 409，实为 {busy}"));
    }
    let hang_id = hanging["id"].as_str().unwrap_or_default();
    for _ in 0..300 {
        let waiting = log
            .lock()
            .map_err(|_| "请求记录不可用")?
            .iter()
            .any(|b| current(b) == Some(HANG_QUESTION));
        if waiting {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let (status, _) = post_json(
        &app,
        &format!("/api/projects/{ID}/agent/turns/{hang_id}/cancel"),
        json!({}),
    )
    .await?;
    if status != StatusCode::ACCEPTED {
        problems.push(format!("取消应受理，实为 {status}"));
    }
    let third = settled(&app, &hanging).await?;
    if third["status"]["kind"] != "cancelled" {
        problems.push(format!("第 3 轮应记为已取消，实为 {}", third["status"]));
    }
    let (_, turns) = get_json(&app, &format!("/api/projects/{ID}/agent/turns")).await?;
    if turns.as_array().map(Vec::len) != Some(3) {
        problems.push(format!("应有 3 轮问答记录，实为 {turns}"));
    }

    // 发给模型的内容：工具、子 Agent、lookup、配图和历史。
    let requests = log.lock().map_err(|_| "请求记录不可用")?.clone();
    for body in requests.iter().filter(|b| current(b).is_some()) {
        let names: Vec<&str> = body["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["function"]["name"].as_str())
            .collect();
        if names != ["mcp__studio__lookup"] {
            problems.push(format!("提供给模型的工具应只有 lookup，实为 {names:?}"));
        }
    }
    if requests
        .iter()
        .any(|b| b["messages"].to_string().contains("SUBAGENT-PROBE") && current(b).is_none())
    {
        problems.push("子 Agent 被启动了".to_owned());
    }
    let first_round: Vec<&Value> = requests
        .iter()
        .filter(|b| current(b) == Some(QUESTION))
        .collect();
    let tool_results: Vec<String> = first_round
        .last()
        .and_then(|b| b["messages"].as_array())
        .into_iter()
        .flatten()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].to_string())
        .collect();
    match tool_results.as_slice() {
        [denied, lookup] => {
            if denied.contains("sub-ok") || !denied.to_lowercase().contains("not available") {
                problems.push(format!("子 Agent 调用应被拒绝，实为 {denied}"));
            }
            if !lookup.contains("M-002") {
                problems.push(format!("lookup 应返回本页的螺钉物料，实为 {lookup}"));
            }
        }
        other => problems.push(format!("第 1 轮应有两条工具结果，实为 {other:?}")),
    }
    if !first_round
        .first()
        .is_some_and(|b| b["messages"].to_string().contains("image"))
    {
        problems.push("配图没有随提问送达".to_owned());
    }
    let recipe_prompt = requests
        .iter()
        .find(|b| current(b) == Some(RECIPE_QUESTION))
        .map(|b| b["messages"].to_string())
        .unwrap_or_default();
    if !recipe_prompt.contains(QUESTION) || !recipe_prompt.contains(AFTER) {
        problems.push("第 2 轮的提问应带着第 1 轮的问答".to_owned());
    }

    assert!(problems.is_empty(), "{}", problems.join("\n"));
    Ok(())
}
