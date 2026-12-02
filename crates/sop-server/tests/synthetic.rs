//! 不依赖真实资料的接口检查：只放行本机 Host、错误码映射、生成→Excel 回收→署名
//! 的主路径，以及界面文件托管。
//!
//! 运行：`cargo test -p sop-server --test synthetic`

#[path = "../../sop-writer/tests/support/mod.rs"]
#[allow(dead_code, reason = "共用辅助里的 FixedMedia、source_book 这里用不到")]
mod support;

use std::error::Error;
use std::fs;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use sop_model::{CompanyLibrary, Page, Project, Quantity, Revision};
use sop_server::{DirAssets, router};
use sop_store::Store;
use sop_writer::{BookSheetInput, DirMedia, write_book};
use support::{layout, page, template, tools};
use tempfile::TempDir;
use tower::ServiceExt;

type TestResult = Result<(), Box<dyn Error>>;

const ID: &str = "demo";
const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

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

/// 带公司库、模板、配图和一道工序的存储，以及另放的界面文件目录。
fn app() -> Result<(TempDir, Router), Box<dyn Error>> {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let layout = layout()?;
    store.put_library(&library()?)?;
    let templates = store.root().join("library").join("templates");
    fs::create_dir_all(&templates)?;
    fs::write(
        templates.join("test.xlsx"),
        template(&layout)?.to_package("模板", &layout)?.to_bytes()?,
    )?;
    store.put_project(&project()?, &[recipe()?])?;
    let media = store.project_file(ID, "media")?;
    fs::create_dir_all(&media)?;
    fs::write(media.join("a.png"), b"panel-image")?;

    let web = dir.path().join("web");
    fs::create_dir_all(web.join("assets"))?;
    fs::write(web.join("index.html"), "<!doctype html><title>SOP</title>")?;
    fs::write(web.join("assets").join("app.js"), "console.log(1)")?;
    Ok((dir, router(store, Some(Arc::new(DirAssets(web))), None)))
}

/// 模拟在 Excel 里改过的文件：按改过的页面重写一本。
fn edited_file(project_dir: &std::path::Path, page: &Page) -> Result<Vec<u8>, Box<dyn Error>> {
    let layout = layout()?;
    let pkg = write_book(
        &template(&layout)?,
        &layout,
        &[BookSheetInput {
            page,
            hidden: false,
        }],
        &DirMedia(project_dir.to_path_buf()),
    )?;
    Ok(pkg.to_bytes()?)
}

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Result<Value, Box<dyn Error>> {
        Ok(serde_json::from_slice(&self.body)?)
    }
}

async fn send(app: &Router, request: Request<Body>) -> Result<Reply, Box<dyn Error>> {
    let response = app.clone().oneshot(request).await?;
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), usize::MAX).await?.to_vec();
    Ok(Reply {
        status,
        headers,
        body,
    })
}

fn get(uri: &str) -> Result<Request<Body>, Box<dyn Error>> {
    Ok(Request::get(uri)
        .header(header::HOST, "127.0.0.1:5180")
        .body(Body::empty())?)
}

fn post_json(uri: &str, body: &Value) -> Result<Request<Body>, Box<dyn Error>> {
    Ok(Request::post(uri)
        .header(header::HOST, "localhost:5180")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(body)?))?)
}

fn post_xlsx(uri: &str, bytes: Vec<u8>) -> Result<Request<Body>, Box<dyn Error>> {
    Ok(Request::post(uri)
        .header(header::HOST, "[::1]:5180")
        .header(header::CONTENT_TYPE, XLSX)
        .body(Body::from(bytes))?)
}

#[tokio::test]
async fn foreign_host_is_refused() -> TestResult {
    let (_dir, app) = app()?;
    let request = Request::get("/api/projects")
        .header(header::HOST, "evil.example:5180")
        .body(Body::empty())?;
    assert_eq!(send(&app, request).await?.status, StatusCode::FORBIDDEN);
    let request = Request::get("/api/projects")
        .header(header::HOST, "127.0.0.1.evil.example")
        .body(Body::empty())?;
    assert_eq!(send(&app, request).await?.status, StatusCode::FORBIDDEN);
    assert_eq!(
        send(&app, get("/api/projects")?).await?.status,
        StatusCode::OK
    );
    Ok(())
}

#[tokio::test]
async fn store_errors_map_to_status_codes() -> TestResult {
    let (_dir, app) = app()?;
    let missing = send(&app, get("/api/projects/none")?).await?;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert!(
        missing.json()?["error"]
            .as_str()
            .is_some_and(|e| e.contains("找不到"))
    );
    assert_eq!(
        send(&app, get("/api/nothing")?).await?.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(
            &app,
            get(&format!("/api/projects/{ID}/files/../../studio.sqlite"))?
        )
        .await?
        .status,
        StatusCode::BAD_REQUEST
    );

    let plain = Request::post(format!("/api/projects/{ID}/revisions?fileName=a.xlsx"))
        .header(header::HOST, "127.0.0.1")
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from("x"))?;
    assert_eq!(
        send(&app, plain).await?.status,
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "跨站表单能发的类型不应被收下"
    );
    let form = Request::post(format!("/api/projects/{ID}/revisions/1/sign"))
        .header(header::HOST, "127.0.0.1")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("name=x"))?;
    assert_eq!(
        send(&app, form).await?.status,
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    Ok(())
}

#[tokio::test]
async fn generate_return_and_sign() -> TestResult {
    let (dir, app) = app()?;
    let reply = send(
        &app,
        post_json(&format!("/api/projects/{ID}/generate"), &json!({}))?,
    )
    .await?;
    assert_eq!(reply.status, StatusCode::OK);
    let rev1: Revision = serde_json::from_slice(&reply.body)?;
    assert_eq!(rev1.number, 1);

    let file = send(&app, get(&format!("/api/projects/{ID}/revisions/1/file"))?).await?;
    assert_eq!(file.status, StatusCode::OK);
    let disposition = file
        .headers
        .get(header::CONTENT_DISPOSITION)
        .ok_or("没有下载文件名")?
        .to_str()?;
    assert!(disposition.contains("filename*=UTF-8''demo_V1.00_%E4%BF%AE%E8%AE%A21.xlsx"));
    assert_eq!(file.body.len() as u32, rev1.file.size);

    let image = send(&app, get(&format!("/api/projects/{ID}/files/media/a.png"))?).await?;
    assert_eq!(image.status, StatusCode::OK);
    assert_eq!(image.body, b"panel-image");

    let mut edited = recipe()?;
    edited.materials[1].qty_page = Quantity::Count { value: 5 };
    let project_dir = dir.path().join("data").join("projects").join(ID);
    let bytes = edited_file(&project_dir, &edited)?;
    let reply = send(
        &app,
        post_xlsx(
            &format!("/api/projects/{ID}/revisions?fileName=%E6%94%B9%E8%BF%87.xlsx"),
            bytes,
        )?,
    )
    .await?;
    assert_eq!(reply.status, StatusCode::OK);
    let rev2: Revision = serde_json::from_slice(&reply.body)?;
    assert_eq!((rev2.number, rev2.parent), (2, Some(1)));

    let review = send(&app, get(&format!("/api/projects/{ID}/review"))?)
        .await?
        .json()?;
    assert_eq!(review["gates"][1]["gate"], "blocked");

    let stale = send(
        &app,
        post_json(
            &format!("/api/projects/{ID}/revisions/1/sign"),
            &json!({"sha256": rev1.file.sha256, "name": "编制人", "role": "drafter"}),
        )?,
    )
    .await?;
    assert_eq!(stale.status, StatusCode::CONFLICT, "只能签最新修订");
    let blocked = send(
        &app,
        post_json(
            &format!("/api/projects/{ID}/revisions/2/sign"),
            &json!({"sha256": rev2.file.sha256, "name": "编制人", "role": "drafter"}),
        )?,
    )
    .await?;
    assert_eq!(blocked.status, StatusCode::CONFLICT, "被拦下的修订不能署名");

    let reply = send(
        &app,
        post_json(&format!("/api/projects/{ID}/generate"), &json!({}))?,
    )
    .await?;
    let rev3: Revision = serde_json::from_slice(&reply.body)?;
    assert_eq!(rev3.number, 3);
    let signed = send(
        &app,
        post_json(
            &format!("/api/projects/{ID}/revisions/3/sign"),
            &json!({"sha256": rev3.file.sha256, "name": "编制人", "role": "drafter"}),
        )?,
    )
    .await?;
    assert_eq!(signed.status, StatusCode::OK);
    assert_eq!(signed.json()?["role"], "drafter");
    Ok(())
}

#[tokio::test]
async fn proposal_round_trip() -> TestResult {
    let (_dir, app) = app()?;
    let draft = json!({
        "pageId": "OP2",
        "target": {"kind": "text", "section": "steps", "index": 0},
        "after": "先预紧再拧紧",
        "rationale": "按标准步骤句",
        "sources": [],
        "author": "工程师"
    });
    let reply = send(
        &app,
        post_json(&format!("/api/projects/{ID}/proposals"), &draft)?,
    )
    .await?;
    assert_eq!(
        reply.status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    let pid = reply.json()?["id"]
        .as_str()
        .ok_or("建议没有编号")?
        .to_owned();

    let reply = send(
        &app,
        post_json(
            &format!("/api/projects/{ID}/proposals/{pid}/accept"),
            &json!({"by": "审核人"}),
        )?,
    )
    .await?;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()?["state"]["kind"], "accepted");
    let page = send(&app, get(&format!("/api/projects/{ID}/pages/OP2"))?)
        .await?
        .json()?;
    assert_eq!(page["steps"][0], "先预紧再拧紧");

    let again = send(
        &app,
        post_json(
            &format!("/api/projects/{ID}/proposals/{pid}/reject"),
            &json!({"by": "审核人"}),
        )?,
    )
    .await?;
    assert_eq!(again.status, StatusCode::CONFLICT);
    Ok(())
}

#[tokio::test]
async fn web_assets_fall_back_to_index() -> TestResult {
    let (_dir, app) = app()?;
    let index = send(&app, get("/")?).await?;
    assert_eq!(index.status, StatusCode::OK);
    assert!(String::from_utf8(index.body)?.contains("<title>SOP</title>"));
    let script = send(&app, get("/assets/app.js")?).await?;
    assert_eq!(
        script
            .headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("text/javascript; charset=utf-8")
    );
    let deep = send(&app, get("/projects/demo/operations/OP2")?).await?;
    assert!(String::from_utf8(deep.body)?.contains("<title>SOP</title>"));
    assert_eq!(
        send(&app, get("/assets/none.js")?).await?.status,
        StatusCode::NOT_FOUND
    );
    Ok(())
}
