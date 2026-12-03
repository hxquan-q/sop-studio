//! 用真实 Rebon 走一遍 Agent 建议：本机接口收到提问 → 隔离启动 `rebon --acp` →
//! 模型（这里是按脚本应答的本地假提供方）先试调子 Agent、再调 lookup、最后给出建议
//! → 登记为待处理建议。
//!
//! 判据：提供给模型的工具只有 lookup；子 Agent 调用被拒且从未执行；lookup 返回本页
//! 事实；配图随提问送达；接口返回作者为 Agent 的待处理建议。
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
const AFTER: &str = "按对角顺序拧紧螺钉";

type Log = Arc<Mutex<Vec<Value>>>;

/// 按已收到的工具结果条数决定下一步：先试调子 Agent，再查 lookup，最后给建议。
fn decide(body: &Value) -> Value {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let asked = messages
        .iter()
        .any(|m| m["role"] == "user" && m["content"].to_string().contains(QUESTION));
    let has_tools = body["tools"].as_array().is_some_and(|t| !t.is_empty());
    if !asked || !has_tools {
        return json!({"text": "标题"});
    }
    let results = messages.iter().filter(|m| m["role"] == "tool").count();
    match results {
        0 => json!({"tool": "Agent", "args": {
            "prompt": "SUBAGENT-PROBE", "subagent_type": "general-purpose", "description": "probe"}}),
        1 => json!({"tool": "mcp__studio__lookup", "args": {"query": "螺钉"}}),
        _ => {
            let reply = json!({
                "target": {"kind": "text", "section": "steps", "index": 0},
                "after": AFTER,
                "rationale": "多颗螺钉应对角拧紧，避免支架偏斜。",
                "sources": [{"kind": "engineer", "reference": "测试脚本"}]
            });
            json!({"text": format!("依据本页的螺钉参数。\n```json\n{reply}\n```")})
        }
    }
}

async fn completions(State(log): State<Log>, body: axum::Json<Value>) -> Response {
    let body = body.0;
    let decision = decide(&body);
    if let Ok(mut log) = log.lock() {
        log.push(body.clone());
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

#[tokio::test(flavor = "multi_thread")]
#[ignore = "需要本机 Rebon 可执行文件（SOP_REBON_EXE）"]
async fn agent_proposes_through_rebon() -> TestResult {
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
    let app = router(store(dir.path())?, None, Some(Arc::new(agent)), None);

    let (status, available) = call(
        &app,
        Request::get("/api/agent")
            .header(header::HOST, "127.0.0.1:5180")
            .body(Body::empty())?,
    )
    .await?;
    let (status_ask, proposal) = call(
        &app,
        Request::post(format!("/api/projects/{ID}/agent/ask"))
            .header(header::HOST, "127.0.0.1:5180")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"pageId": "OP2", "question": QUESTION}).to_string(),
            ))?,
    )
    .await?;

    let mut problems = Vec::new();
    if status != StatusCode::OK || available["available"] != true {
        problems.push(format!("/api/agent 应报可用：{status} {available}"));
    }
    if status_ask != StatusCode::OK {
        problems.push(format!("提问失败：{status_ask} {proposal}"));
    }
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

    let requests = log.lock().map_err(|_| "请求记录不可用")?.clone();
    let main: Vec<&Value> = requests
        .iter()
        .filter(|b| b["tools"].as_array().is_some_and(|t| !t.is_empty()))
        .collect();
    for body in &main {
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
        .any(|b| b["messages"].to_string().contains("SUBAGENT-PROBE") && !main.contains(&b))
    {
        problems.push("子 Agent 被启动了".to_owned());
    }
    let tool_results: Vec<String> = main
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
        other => problems.push(format!("应有两条工具结果，实为 {other:?}")),
    }
    let first = main
        .first()
        .map(|b| b["messages"].to_string())
        .unwrap_or_default();
    if !first.contains("image") {
        problems.push("配图没有随提问送达".to_owned());
    }

    assert!(problems.is_empty(), "{}", problems.join("\n"));
    Ok(())
}
