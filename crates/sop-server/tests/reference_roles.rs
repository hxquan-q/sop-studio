//! 参考工作表的人工作业独立于工序工作簿的生成、回收和签审。

#[path = "../../sop-writer/tests/finished/mod.rs"]
#[allow(dead_code, reason = "两项验收复用合成参考工作簿")]
mod finished;
#[allow(dead_code, reason = "这里只有合成上传表单")]
mod sample;
#[path = "../../sop-writer/tests/support/mod.rs"]
#[allow(dead_code, reason = "参照同一份合成公司版式做对比")]
mod support;

use std::error::Error;
use std::fs;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use sample::form;
use serde_json::{Value, json};
use sop_model::{CompanyLibrary, LayoutDraft, LayoutDraftUpdate};
use sop_server::router;
use sop_store::Store;
use tempfile::TempDir;
use tower::ServiceExt;

type TestResult = Result<(), Box<dyn Error>>;

fn app() -> Result<(TempDir, Router), Box<dyn Error>> {
    let dir = TempDir::new()?;
    let store = Store::open(dir.path().join("data"))?;
    let mut library: CompanyLibrary = serde_json::from_value(json!({
        "layouts": [], "standards": [], "tools": [], "stepPhrases": [],
        "standardParts": [], "consumables": []
    }))?;
    library.layouts.push(support::layout()?);
    store.put_library(&library)?;
    Ok((dir, router(store, None, None)?))
}

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Result<Value, Box<dyn Error>> {
        Ok(serde_json::from_slice(&self.body)?)
    }
}

async fn send(app: &Router, request: Request<Body>) -> Result<Reply, Box<dyn Error>> {
    let response = app.clone().oneshot(request).await?;
    Ok(Reply {
        status: response.status(),
        body: to_bytes(response.into_body(), 1024 * 1024).await?.to_vec(),
    })
}

fn get(uri: &str) -> Result<Request<Body>, Box<dyn Error>> {
    Ok(Request::get(uri)
        .header(header::HOST, "127.0.0.1")
        .body(Body::empty())?)
}

fn json_request(method: Method, uri: &str, body: &Value) -> Result<Request<Body>, Box<dyn Error>> {
    Ok(Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, "127.0.0.1")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(body)?))?)
}

fn post_json(uri: &str, body: &Value) -> Result<Request<Body>, Box<dyn Error>> {
    json_request(Method::POST, uri, body)
}

fn put_json(uri: &str, body: &Value) -> Result<Request<Body>, Box<dyn Error>> {
    json_request(Method::PUT, uri, body)
}

#[tokio::test]
async fn registers_legacy_reference_role_for_exact_previewed_workbook_and_sheet() -> TestResult {
    let (dir, app) = app()?;
    let parts = [(
        "file",
        Some("legacy.xlsx"),
        finished::mixed_reference(&[
            ("legacy-chart", None),
            ("legacy-detail", None),
            ("legacy-work", None),
        ])?,
    )];
    let draft: LayoutDraft =
        serde_json::from_slice(&send(&app, form("/api/library/drafts", &parts)?).await?.body)?;
    let base = format!("/api/library/drafts/{}", draft.id);
    let registry = format!("{base}/reference-roles");
    let preview = send(
        &app,
        get(&format!("{base}/reference-sheet?sheet=legacy-detail"))?,
    )
    .await?;
    assert_eq!(preview.status, StatusCode::OK);
    assert_eq!(preview.json()?["sheet"], "legacy-detail");
    let initial = send(&app, get(&registry)?).await?;
    assert_eq!(initial.status, StatusCode::OK);
    let initial = initial.json()?;
    assert_eq!(initial["workbookSha256"], draft.source.sha256);
    assert_eq!(
        initial["sheets"][1]["sourceClassification"]["basis"],
        "notDeclared"
    );
    assert!(initial["sheets"][1]["decision"].is_null());
    let key = initial["sheets"][1]["identity"].clone();
    assert_eq!(
        key,
        json!({"workbookSha256":draft.source.sha256,"sheetIndex":1,"sheetName":"legacy-detail"})
    );

    let input = json!({"identity":key,"sheetKind":"contents","by":"测试工程师"});
    let mut wrong = input.clone();
    wrong["identity"]["sheetIndex"] = json!(2);
    assert_eq!(
        send(&app, post_json(&registry, &wrong)?).await?.status,
        StatusCode::CONFLICT
    );
    let registered = send(&app, post_json(&registry, &input)?).await?;
    assert_eq!(registered.status, StatusCode::CREATED);
    let recorded = registered.json()?;
    assert_eq!(recorded["identity"], key);
    assert_eq!(recorded["sheetKind"], "contents");
    assert_eq!(recorded["by"], "测试工程师");
    assert!(recorded["at"].as_str().is_some());
    assert_eq!(
        send(&app, post_json(&registry, &input)?).await?.status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        serde_json::from_slice::<LayoutDraft>(&send(&app, get(&base)?).await?.body)?,
        draft
    );
    let reference = send(&app, get(&format!("{base}/reference"))?).await?;
    assert_eq!(reference.body, parts[0].2);

    let reopened = router(Store::open(dir.path().join("data"))?, None, None)?;
    let read_back = send(&reopened, get(&registry)?).await?.json()?;
    assert_eq!(read_back["sheets"][1]["decision"], recorded);
    assert_eq!(
        read_back["sheets"][1]["sourceClassification"]["basis"],
        "notDeclared"
    );
    assert!(read_back["sheets"][0]["decision"].is_null());
    assert!(read_back["sheets"][2]["decision"].is_null());

    let mut changed = sop_writer::Package::from_bytes(&parts[0].2)?;
    let part = "xl/worksheets/sheet11.xml";
    changed.set(
        part,
        changed
            .text(part)?
            .replace("装配", "装配（合成修订）")
            .into_bytes(),
    );
    let changed = [("file", Some("legacy.xlsx"), changed.to_bytes()?)];
    let new: LayoutDraft = serde_json::from_slice(
        &send(&reopened, form("/api/library/drafts", &changed)?)
            .await?
            .body,
    )?;
    assert_ne!(draft.source.sha256, new.source.sha256);
    let new_registry = format!("/api/library/drafts/{}/reference-roles", new.id);
    assert_eq!(
        send(&reopened, post_json(&new_registry, &input)?)
            .await?
            .status,
        StatusCode::CONFLICT
    );
    assert!(send(&reopened, get(&new_registry)?).await?.json()?["sheets"][1]["decision"].is_null());
    let original = dir.path().join("data/library").join(&draft.source.path);
    fs::write(&original, &changed[0].2)?;
    assert_eq!(
        send(&reopened, get(&registry)?).await?.status,
        StatusCode::INTERNAL_SERVER_ERROR,
    );
    fs::write(&original, &parts[0].2)?;
    assert_eq!(
        send(&reopened, get(&registry)?).await?.json()?["sheets"][1]["decision"],
        recorded,
    );
    Ok(())
}

#[tokio::test]
async fn reference_role_correction_and_revocation_retain_evidence_and_guard_parent_binding()
-> TestResult {
    let (_dir, app) = app()?;
    let parts = [(
        "file",
        Some("legacy.xlsx"),
        finished::mixed_reference(&[
            ("legacy-flow", None),
            ("legacy-annex", None),
            ("legacy-operation", None),
        ])?,
    )];
    let draft: LayoutDraft =
        serde_json::from_slice(&send(&app, form("/api/library/drafts", &parts)?).await?.body)?;
    let base = format!("/api/library/drafts/{}", draft.id);
    let registry = format!("{base}/reference-roles");
    let mut configured = draft.layout.clone();
    finished::assign(&mut configured);
    let update = serde_json::to_value(LayoutDraftUpdate {
        sheet: draft.sheet.clone(),
        layout: configured,
        checkboxes: finished::checkboxes(),
    })?;
    assert_eq!(
        send(&app, put_json(&base, &update)?).await?.status,
        StatusCode::OK
    );
    let members = send(&app, get(&registry)?).await?.json()?;
    let key = |n: usize| members["sheets"][n]["identity"].clone();
    let chosen =
        |n: usize, role: &str| json!({"identity":key(n), "sheetKind":role, "by":"工程师甲"});
    let promote = |n: usize, id: &Value, role: &str, parent: Option<Value>| {
        let mut change = json!({"kind":"set", "sheetKind":role});
        if let Some(parent) = parent {
            change["parentSheet"] = parent;
        }
        json!({"identity":key(n), "expectedDecisionId":id, "change":change, "by":"工程师乙"})
    };
    let revoke = |n: usize, id: &Value| {
        json!({"identity":key(n), "expectedDecisionId":id,
        "change":{"kind":"revoke"}, "by":"工程师乙"})
    };
    let request = |body: &Value| {
        Ok::<_, Box<dyn Error>>(
            Request::builder()
                .method("PATCH")
                .uri(&registry)
                .header(header::HOST, "127.0.0.1")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(body)?))?,
        )
    };
    let first = send(&app, post_json(&registry, &chosen(0, "flowChart"))?)
        .await?
        .json()?;
    let child = send(&app, post_json(&registry, &chosen(1, "continuation"))?)
        .await?
        .json()?;
    let main = send(&app, post_json(&registry, &chosen(2, "operation"))?)
        .await?
        .json()?;
    assert!(child["parentSheet"].is_null());
    let denied = send(&app, post_json(&format!("{base}/check"), &json!({}))?)
        .await?
        .json()?;
    assert!(
        denied["issues"][0]["message"]
            .as_str()
            .ok_or("issue")?
            .contains("不能作为工序母版")
    );
    let choose_operation = serde_json::to_value(LayoutDraftUpdate {
        sheet: "legacy-operation".into(),
        layout: draft.layout.clone(),
        checkboxes: Vec::new(),
    })?;
    let selected = send(&app, put_json(&base, &choose_operation)?).await?;
    assert_eq!(selected.status, StatusCode::OK);
    let mut work = serde_json::from_slice::<LayoutDraft>(&selected.body)?.layout;
    finished::assign(&mut work);
    let choose_operation = serde_json::to_value(LayoutDraftUpdate {
        sheet: "legacy-operation".into(),
        layout: work,
        checkboxes: finished::checkboxes(),
    })?;
    assert_eq!(
        send(&app, put_json(&base, &choose_operation)?)
            .await?
            .status,
        StatusCode::OK
    );
    let usable = send(&app, post_json(&format!("{base}/check"), &json!({}))?)
        .await?
        .json()?;
    assert_eq!(usable["issues"], json!([]));
    assert!(usable["template"].is_object());

    let invalid = promote(1, &child["decisionId"], "continuation", Some(key(0)));
    assert_eq!(
        send(&app, request(&invalid)?).await?.status,
        StatusCode::BAD_REQUEST
    );
    let mut foreign_parent = key(2);
    foreign_parent["workbookSha256"] = json!("a".repeat(64));
    let foreign = promote(
        1,
        &child["decisionId"],
        "continuation",
        Some(foreign_parent),
    );
    assert_eq!(
        send(&app, request(&foreign)?).await?.status,
        StatusCode::CONFLICT
    );
    let set_flow = promote(0, &first["decisionId"], "repairFlow", None);
    let correct = send(&app, request(&set_flow)?).await?;
    assert_eq!(correct.status, StatusCode::OK);
    let correct = correct.json()?;
    assert_eq!(correct["sheetKind"], "repairFlow");
    assert_eq!(
        send(&app, request(&set_flow)?).await?.status,
        StatusCode::CONFLICT
    );

    let checked_child = send(
        &app,
        request(&promote(
            1,
            &child["decisionId"],
            "continuation",
            Some(key(2)),
        ))?,
    )
    .await?
    .json()?;
    assert_eq!(checked_child["parentSheet"], key(2));
    assert_eq!(
        send(&app, request(&revoke(2, &main["decisionId"]))?)
            .await?
            .status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        send(&app, request(&revoke(1, &checked_child["decisionId"]))?)
            .await?
            .status,
        StatusCode::OK
    );
    assert_eq!(
        send(&app, request(&revoke(2, &main["decisionId"]))?)
            .await?
            .status,
        StatusCode::OK
    );
    let undone = send(&app, request(&revoke(0, &correct["decisionId"]))?)
        .await?
        .json()?;
    assert!(undone["sheetKind"].is_null());
    let history = send(&app, get(&format!("{registry}/history?sheetIndex=0"))?)
        .await?
        .json()?;
    assert_eq!(history, json!([first, correct, undone]));
    let current = send(&app, get(&registry)?).await?.json()?;
    assert_eq!(
        current["sheets"][0]["sourceClassification"]["basis"],
        "notDeclared"
    );
    assert!(current["sheets"][0]["decision"]["sheetKind"].is_null());
    let unavailable = send(&app, post_json(&format!("{base}/check"), &json!({}))?)
        .await?
        .json()?;
    assert!(
        unavailable["issues"][0]["message"]
            .as_str()
            .ok_or("review after revocation")?
            .contains("不能作为工序母版")
    );
    assert_eq!(
        send(&app, get(&format!("{base}/reference"))?).await?.body,
        parts[0].2
    );
    Ok(())
}
