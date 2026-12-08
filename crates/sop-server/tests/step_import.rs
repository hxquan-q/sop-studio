//! 文件夹导入的 STEP 作业通过真实 REST 和 MCP 测试；协议失败替身不模拟几何。
#![cfg(unix)]

#[allow(dead_code, reason = "这里只使用合成原件")]
mod sample;

use std::error::Error;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use serde_json::{Value, json};
use sop_model::{ChatMode, ModelRef, UserMessage};
use sop_server::{AppState, SeatRole, TOKEN_HEADER};
use sop_store::Store;
use tempfile::TempDir;
use tower::ServiceExt;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

async fn request(
    app: &Router,
    method: Method,
    path: &str,
    body: Option<Value>,
    token: Option<&str>,
) -> Result<(StatusCode, Value)> {
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "127.0.0.1");
    if let Some(token) = token {
        req = req.header(TOKEN_HEADER, token);
    }
    let body = if let Some(body) = body {
        req = req.header(header::CONTENT_TYPE, "application/json");
        Body::from(serde_json::to_vec(&body)?)
    } else {
        Body::empty()
    };
    let res = app.clone().oneshot(req.body(body)?).await?;
    let status = res.status();
    let bytes = to_bytes(res.into_body(), 1024 * 1024).await?;
    Ok((status, serde_json::from_slice(&bytes)?))
}

fn executable(path: &Path, script: &str) -> Result {
    fs::write(path, script)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

struct Rig {
    app: Router,
    id: String,
    seat: String,
    token: String,
}

impl Rig {
    async fn open(dir: &TempDir, script: &str, step: &[u8]) -> Result<Self> {
        let source = dir.path().join("project");
        fs::create_dir(&source)?;
        fs::write(source.join("route.csv"), sample::ROUTE)?;
        fs::write(source.join("bom.xlsx"), sample::bom_xlsx()?)?;
        fs::write(source.join("assembly.step"), step)?;
        let engine = dir.path().join("engine-fixture");
        executable(&engine, script)?;
        let db = dir.path().join("db");
        let state = AppState::new(Store::open(&db)?, None, Some(engine))?;
        let app = state.router();
        let (status, opened) = request(
            &app,
            Method::POST,
            "/api/folders/open",
            Some(json!({"path":source})),
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        let id = opened["id"].as_str().ok_or("project ID")?.to_owned();
        let mut store = Store::open(db)?;
        let model = ModelRef {
            provider_id: "test".into(),
            model: "synthetic".into(),
        };
        let mode = ChatMode::Dispatch;
        let conversation =
            store.create_conversation("STEP 导入检查", Some(&id), mode, model.clone())?;
        store.start_turn(
            &conversation.id,
            UserMessage {
                text: "查看导入状态".into(),
                mentions: vec![],
                focus: None,
                attachments: vec![],
            },
            mode,
            model,
        )?;
        let token = state.open_seat(&conversation.id, "main", SeatRole::Main)?;
        Ok(Self {
            app,
            id,
            seat: format!("/mcp/{}/main", conversation.id),
            token,
        })
    }

    async fn folder(&self) -> Result<Value> {
        let (status, folder) = request(
            &self.app,
            Method::GET,
            &format!("/api/projects/{}/folder", self.id),
            None,
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        Ok(folder)
    }

    async fn finish(&self, job: &str) -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let (status, res) = request(
                    &self.app,
                    Method::GET,
                    &format!("/api/imports/{job}"),
                    None,
                    None,
                )
                .await?;
                assert_eq!(status, StatusCode::OK);
                if res["state"]["kind"] != "running" {
                    return Ok(res);
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await?
    }

    async fn mcp_files(&self) -> Result<Value> {
        let (status, result) = request(
            &self.app,
            Method::POST,
            &self.seat,
            Some(json!({
                "jsonrpc":"2.0", "id":1, "method":"tools/call",
                "params":{"name":"files","arguments":{}}
            })),
            Some(&self.token),
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_ne!(result["result"]["isError"], true, "{result}");
        let body = result["result"]["content"][0]["text"]
            .as_str()
            .ok_or("MCP files content")?;
        Ok(serde_json::from_str(body)?)
    }
}

const STUB_STEP: &[u8] = b"ISO-10303-21;\nHEADER;\nENDSEC;\nEND-ISO-10303-21;\n";
const SENTINEL: &str = "fixture-stderr-private-token";

#[tokio::test]
async fn step_failure_has_the_same_sanitized_diagnostic_in_rest_folder_and_mcp() -> Result {
    for (suffix, code) in [
        (
            "printf '%s' '/inside/cli fixture-stderr-private-token' >&2; exit 7",
            "engineExited",
        ),
        ("exit 0", "missingResult"),
        (
            "while [ \"$1\" != --json-out ]; do shift; done; printf '%s' '{\"error\":\"fixture-stderr-private-token\"}' > \"$2\"",
            "requestRejected",
        ),
    ] {
        let dir = TempDir::new()?;
        let script = format!(
            "#!/bin/sh\nset -eu\nif [ \"$1\" = --version ]; then printf 'solidcraft 0.53.0-fixture\\n'; exit 0; fi\ncat >/dev/null\n{suffix}\n"
        );
        let rig = Rig::open(&dir, &script, STUB_STEP).await?;
        let first = rig.folder().await?;
        let job = first["import"]["jobId"].as_str().ok_or("missing job")?;
        let done = rig.finish(job).await?;
        let job_state = &done["state"];
        let folder = rig.folder().await?;
        let mcp = rig.mcp_files().await?;
        for view in [job_state, &folder["import"], &mcp["import"]] {
            assert_eq!(view["kind"], "failed", "{view}");
            let rendered = view.to_string();
            assert!(
                !rendered.contains(SENTINEL),
                "引擎原文泄露到应用或 MCP：{rendered}"
            );
            assert!(!rendered.contains("engine-fixture"));
            assert!(!rendered.contains("/inside/cli"));
            assert!(!rendered.contains("内存不足"));
            assert_eq!(view["diagnostic"]["stage"], "readStepAssembly");
            assert_eq!(view["diagnostic"]["code"], code);
            assert_eq!(
                view["diagnostic"]["exitCode"],
                if code == "engineExited" {
                    json!(7)
                } else {
                    Value::Null
                }
            );
            assert!(
                view["diagnostic"]["nextAction"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
            );
            assert_eq!(view["reason"], job_state["reason"]);
            assert_eq!(view["diagnostic"], job_state["diagnostic"]);
        }
    }
    Ok(())
}
