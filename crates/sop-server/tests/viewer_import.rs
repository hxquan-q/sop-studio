//! 从工程师 HTTP 接口写入，再从真实 MCP 工具通道查询同一份装配。

use std::{error::Error, fs};

use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use serde_json::{Value, json};
use sop_model::{ChatMode, ModelRef, SubAgentInfo, SubAgentScope, SubAgentState, UserMessage};
use sop_server::{AppState, SeatRole, TOKEN_HEADER};
use sop_store::{Store, sha256_hex};
use tower::ServiceExt;

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

struct Fixture {
    _dir: tempfile::TempDir,
    state: AppState,
    project: String,
    cid: String,
    turn: String,
}

impl Fixture {
    fn open() -> TestResult<Self> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("studio");
        let mut store = Store::open(&root)?;
        let project = store
            .open_folder(&dir.path().join("input").to_string_lossy())?
            .id;
        let archive = store.project_dir(&project)?;
        fs::create_dir_all(archive.join("sources"))?;
        fs::write(archive.join("sources/test.step"), b"step")?;
        fs::write(archive.join("sources/test.xls"), b"bom")?;
        let data = json!({
            "geometry":{"kind":"step","index":0},
            "sources":[{"path":"sources/test.step","sha256":sha256_hex(b"step"),"size":4},
                {"path":"sources/test.xls","sha256":sha256_hex(b"bom"),"size":3}],
            "bomSource":{"path":"test.xls","sha256":sha256_hex(b"bom"),"declarations":{}},
            "bom":[{"row":4,"sequence":"1","partNo":"A","name":"座","unit":"件","keyMaterial":false,
                "source":{"kind":"bom","reference":"第 4 行"}}],
            "allocations":[],"findings":[],
            "matches":{"lines":[],"unmatchedOccurrences":[
                {"occurrenceId":"1/2","componentName":"单元","path":[],"bodies":[],"subtreeBodyCount":1},
                {"occurrenceId":"1/2/3","componentName":"甲","path":[],"bodies":["件"]},
                {"occurrenceId":"1/20","componentName":"乙","path":[],"bodies":["件"]}
            ]}
        });
        fs::write(archive.join("ingest.json"), serde_json::to_vec(&data)?)?;
        let state = AppState::new(store, None, None)?;
        let mut side = Store::open(&root)?;
        let model = ModelRef {
            provider_id: "test".into(),
            model: "test".into(),
        };
        let cid = side
            .create_conversation("核对", Some(&project), ChatMode::Dispatch, model.clone())?
            .id;
        let turn = side
            .start_turn(
                &cid,
                UserMessage {
                    text: "看模块".into(),
                    mentions: vec![],
                    focus: None,
                    attachments: vec![],
                },
                ChatMode::Dispatch,
                model,
            )?
            .id;
        Ok(Self {
            _dir: dir,
            state,
            project,
            cid,
            turn,
        })
    }

    async fn request(
        &self,
        path: &str,
        body: Option<&Value>,
        token: Option<&str>,
    ) -> TestResult<(StatusCode, Vec<u8>)> {
        let method = if body.is_some() {
            Method::POST
        } else {
            Method::GET
        };
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "127.0.0.1")
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(token) = token {
            req = req.header(TOKEN_HEADER, token);
        }
        let body = match body {
            Some(v) => Body::from(serde_json::to_vec(v)?),
            None => Body::empty(),
        };
        let response = self.state.router().oneshot(req.body(body)?).await?;
        Ok((
            response.status(),
            to_bytes(response.into_body(), 1 << 20).await?.to_vec(),
        ))
    }

    async fn api(
        &self,
        resource: &str,
        body: Option<&Value>,
        status: StatusCode,
    ) -> TestResult<Value> {
        let path = format!("/api/projects/{}/{resource}", self.project);
        let (actual, bytes) = self.request(&path, body, None).await?;
        assert_eq!(actual, status, "{}", String::from_utf8_lossy(&bytes));
        Ok(serde_json::from_slice(&bytes)?)
    }

    async fn call(
        &self,
        seat: &str,
        token: &str,
        tool: &str,
        args: Value,
        success: bool,
    ) -> TestResult<Value> {
        let path = format!("/mcp/{}/{seat}", self.cid);
        let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":tool,"arguments":args}});
        let (status, bytes) = self.request(&path, Some(&request), Some(token)).await?;
        assert_eq!(status, StatusCode::OK);
        let reply: Value = serde_json::from_slice(&bytes)?;
        let result = &reply["result"];
        let text = result["content"][0]["text"]
            .as_str()
            .ok_or("没有工具结果")?;
        assert_eq!(result["isError"] == true, !success, "{text}");
        if success {
            Ok(serde_json::from_str(text)?)
        } else {
            Ok(json!(text))
        }
    }
}

fn blocks() -> Value {
    json!({"by":"甲","file":{"version":1,"stepSha256":sha256_hex(b"step"),"next":2,"blocks":[
        {"id":"b1","name":"先装","paths":["1/2"]},
        {"id":"b0","name":"后装","paths":["1/20"]}
    ]}})
}

fn review() -> Value {
    json!({"by":"乙","file":{"version":1,"step_sha256":sha256_hex(b"step"),"bom_sha256":sha256_hex(b"bom"),
        "decisions":[{"bom_row":4,"part_no":"A","verdict":"claimed","occurrences":["1/2/3"],"note":null,"updated_at_ms":42}]}})
}

#[tokio::test]
async fn engineer_import_reaches_project_bound_read_only_tools_for_all_seats() -> TestResult {
    let app = Fixture::open()?;
    let main = app.state.open_seat(&app.cid, "main", SeatRole::Main)?;
    let tool = "cad_viewer_blocks";
    let empty = app.call("main", &main, tool, json!({}), true).await?;
    assert_eq!(empty["imported"], false);
    assert_eq!(empty["blocks"], json!([]));
    let before = app
        .api("viewer-blocks", Some(&blocks()), StatusCode::OK)
        .await?;
    assert_eq!(before["blocks"][0]["bomRows"], json!([]));
    let receipt = app
        .api("bom-reviews/import-viewer", Some(&review()), StatusCode::OK)
        .await?;
    assert_eq!(receipt["claimed"], 1);
    assert_eq!(receipt["report"]["rows"][0]["state"], "confirmed");
    assert_eq!(receipt["report"]["rows"][0]["decisions"][0]["by"], "乙");
    assert_eq!(
        receipt["report"],
        app.api("bom-reviews", None, StatusCode::OK).await?
    );
    let saved = app.api("viewer-blocks", None, StatusCode::OK).await?;
    assert_eq!(saved["by"], "甲");
    assert_eq!(saved["blocks"][0]["bomRows"], json!([4]));
    assert_eq!(saved["blocks"][1]["bomRows"], json!([]));
    let sub = |id: &str, scope| {
        SeatRole::Sub(SubAgentInfo {
            id: id.into(),
            turn_id: app.turn.clone(),
            task_id: "task".into(),
            scope,
            brief: "看模块".into(),
            state: SubAgentState::Running,
        })
    };
    for (seat, role) in [
        ("main", SeatRole::Main),
        (
            "draft",
            sub(
                "draft",
                SubAgentScope::Draft {
                    operation_ids: vec![],
                },
            ),
        ),
        (
            "review",
            sub(
                "review",
                SubAgentScope::Review {
                    operation_ids: vec![],
                },
            ),
        ),
    ] {
        let token = app.state.open_seat(&app.cid, seat, role)?;
        let result = app.call(seat, &token, tool, json!({}), true).await?;
        assert_eq!(result["blockCount"], 2);
        assert_eq!(result["blocks"][0]["id"], "b1");
        assert_eq!(result["blocks"][0]["paths"], json!(["1/2"]));
        assert_eq!(result["blocks"][0]["bomRows"], json!([4]));
        assert_eq!(result["blocks"][1]["id"], "b0");
        assert!(result.get("by").is_none());
        app.call(seat, &token, tool, json!({"projectId":"other"}), false)
            .await?;
        app.call(seat, &token, tool, blocks(), false).await?;
        app.call(seat, &token, "import_viewer_reviews", review(), false)
            .await?;
        app.call(seat, &token, "import_viewer_blocks", blocks(), false)
            .await?;
    }
    assert_eq!(app.api("viewer-blocks", None, StatusCode::OK).await?, saved);
    Ok(())
}

#[tokio::test]
async fn continuation_is_bound_to_the_same_sequence_and_rulings() -> TestResult {
    let app = Fixture::open()?;
    let token = app.state.open_seat(&app.cid, "main", SeatRole::Main)?;
    let tool = "cad_viewer_blocks";
    let mut payload = blocks();
    payload["file"]["next"] = json!(100);
    payload["file"]["blocks"] = json!(
        (0..100)
            .map(|id| json!({
                "id": format!("b{id}"), "name":"模块".repeat(100), "paths":["1/2"]
            }))
            .collect::<Vec<_>>()
    );
    app.api("viewer-blocks", Some(&payload), StatusCode::OK)
        .await?;
    let cursor =
        |p: &Value| json!({"offset":p["next"],"part":p["nextPart"],"snapshot":p["snapshot"]});
    let first = app.call("main", &token, tool, json!({}), true).await?;
    let next = first["next"].as_u64().ok_or("缺少续读位置")?;
    let second = app.call("main", &token, tool, cursor(&first), true).await?;
    assert_eq!(second["blocks"][0]["id"], format!("b{next}"));
    assert_eq!(second["snapshot"], first["snapshot"]);
    app.api("bom-reviews/import-viewer", Some(&review()), StatusCode::OK)
        .await?;
    app.call("main", &token, tool, cursor(&first), false)
        .await?;
    let current = app.call("main", &token, tool, json!({}), true).await?;
    assert_eq!(current["blocks"][0]["bomRows"], json!([4]));
    payload["file"]["blocks"]
        .as_array_mut()
        .ok_or("缺少模块")?
        .reverse();
    app.api("viewer-blocks", Some(&payload), StatusCode::OK)
        .await?;
    app.call("main", &token, tool, cursor(&current), false)
        .await?;
    let newest = app.call("main", &token, tool, json!({}), true).await?;
    assert_eq!(newest["blocks"][0]["id"], "b99");
    Ok(())
}

#[tokio::test]
async fn invalid_signature_shape_and_original_never_write() -> TestResult {
    let app = Fixture::open()?;
    let endpoint = "bom-reviews/import-viewer";
    let mut bad = review();
    bad["by"] = json!("  ");
    app.api(endpoint, Some(&bad), StatusCode::BAD_REQUEST)
        .await?;
    let mut bad = review();
    bad["file"]["step_sha256"] = json!("0".repeat(64));
    app.api(endpoint, Some(&bad), StatusCode::CONFLICT).await?;
    let mut bad = blocks();
    bad["by"] = json!("");
    app.api("viewer-blocks", Some(&bad), StatusCode::BAD_REQUEST)
        .await?;
    for mut payload in [review(), blocks()] {
        let path = if payload["file"].get("blocks").is_some() {
            "viewer-blocks"
        } else {
            endpoint
        };
        payload["file"]["unknown"] = json!(true);
        let (status, _) = app
            .request(
                &format!("/api/projects/{}/{path}", app.project),
                Some(&payload),
                None,
            )
            .await?;
        assert!(status.is_client_error());
    }
    assert_eq!(
        app.api("viewer-blocks", None, StatusCode::OK).await?["imported"],
        false
    );
    assert_eq!(
        app.api("bom-reviews", None, StatusCode::OK).await?["rows"][0]["decisions"],
        json!([])
    );
    Ok(())
}
