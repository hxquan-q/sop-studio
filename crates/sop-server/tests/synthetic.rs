//! 不依赖真实资料的接口检查：只放行本机 Host 和 Origin、错误码映射、新建项目作业、
//! 生成→Excel 回收→署名的主路径，以及界面文件托管。
//!
//! 运行：`cargo test -p sop-server --test synthetic`

#[path = "../../sop-writer/tests/support/mod.rs"]
#[allow(dead_code, reason = "共用辅助里的 FixedMedia、source_book 这里用不到")]
mod support;

use std::error::Error;
use std::fs;
use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use sop_model::{CompanyLibrary, Page, Project, Quantity, Revision};
use sop_server::{DirAssets, router};
use sop_store::{Store, StoreError};
use sop_writer::{BookSheetInput, DirMedia, write_book};
use support::{layout, page, template, tools};
use tempfile::TempDir;
use tower::ServiceExt;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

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
    Ok((
        dir,
        router(store, Some(Arc::new(DirAssets(web))), None, None)?,
    ))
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
async fn foreign_origin_is_refused() -> TestResult {
    let (_dir, app) = app()?;
    let from = |origin: &str| -> Result<Request<Body>, Box<dyn Error>> {
        Ok(Request::get("/api/projects")
            .header(header::HOST, "127.0.0.1:5180")
            .header(header::ORIGIN, origin)
            .body(Body::empty())?)
    };
    assert_eq!(
        send(&app, from("https://evil.example")?).await?.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, from("null")?).await?.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, from("http://localhost:5179")?).await?.status,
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

/// 只有表头和一行料的 BOM 工作簿。
fn bom_xlsx() -> Result<Vec<u8>, Box<dyn Error>> {
    let cell = |r: &str, v: &str| format!(r#"<c r="{r}" t="inlineStr"><is><t>{v}</t></is></c>"#);
    let header = [
        "SAP新物料编码",
        "序号",
        "物料描述（名称＋规格）",
        "数量",
        "单位",
    ];
    let line = ["PART-1", "1", "支架", "2", "PC"];
    let row = |n: u32, values: &[&str]| {
        let cells: String = values
            .iter()
            .zip(["B", "C", "D", "E", "F"])
            .map(|(v, col)| cell(&format!("{col}{n}"), v))
            .collect();
        format!(r#"<row r="{n}">{cells}</row>"#)
    };
    let sheet = format!(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{}{}</sheetData></worksheet>"#,
        row(1, &header),
        row(2, &line)
    );
    let parts = [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#.to_owned(),
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_owned(),
        ),
        (
            "xl/workbook.xml",
            r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="生产物料清单" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_owned(),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#.to_owned(),
        ),
        ("xl/worksheets/sheet1.xml", sheet),
    ];
    let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, content) in parts {
        zip.start_file(name, SimpleFileOptions::default())?;
        zip.write_all(content.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}

/// 新建项目的表单：`(字段, 文件名, 内容)`，文件名为空的是普通字段。
fn new_project_form(
    parts: &[(&str, Option<&str>, Vec<u8>)],
) -> Result<Request<Body>, Box<dyn Error>> {
    const BOUNDARY: &str = "sop-test-boundary";
    let mut body = Vec::new();
    for (name, file, content) in parts {
        let disposition = match file {
            Some(file) => format!(r#"form-data; name="{name}"; filename="{file}""#),
            None => format!(r#"form-data; name="{name}""#),
        };
        body.extend_from_slice(
            format!("--{BOUNDARY}\r\nContent-Disposition: {disposition}\r\n\r\n").as_bytes(),
        );
        body.extend_from_slice(content);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    Ok(Request::post("/api/projects/new")
        .header(header::HOST, "127.0.0.1:5180")
        .header(header::ORIGIN, "http://localhost:5179")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(body))?)
}

#[tokio::test]
async fn new_project_runs_as_job() -> TestResult {
    let (dir, app) = app()?;
    let meta = json!({"id": "new-1", "name": "新产品", "model": "N-2", "revision": "V1"});
    let route = "工序路线表\n工序号,工序名称,关键工序\nA01,装配支架,是\nA02,检验,否\n";
    let assembly = json!([{"components": [
        {"id": 0, "parent": null, "name": "Root", "bodies": [], "children": [
            {"id": 2, "component": 90, "name": "PART-1:1"}
        ]},
        {"id": 90, "parent": 0, "name": "PART-1", "bodies": ["solid"], "children": []}
    ]}, {"rows": []}]);
    let parts = |geometry: (&'static str, &'static str, Vec<u8>)| -> Result<_, Box<dyn Error>> {
        Ok(vec![
            ("meta", None, serde_json::to_vec(&meta)?),
            ("route", Some("路线.csv"), route.as_bytes().to_vec()),
            ("bom", Some("bom.xlsx"), bom_xlsx()?),
            (geometry.0, Some(geometry.1), geometry.2),
        ])
    };

    let no_cad = send(
        &app,
        new_project_form(&parts(("step", "整机.step", b"ISO-10303-21;".to_vec()))?)?,
    )
    .await?;
    assert_eq!(
        no_cad.status,
        StatusCode::BAD_REQUEST,
        "未配置 SolidCraft 时不收 STEP"
    );

    // 几何角色由上传字段决定，实例清单即使叫 .step 也不是三维原件。
    let assembly_parts = parts(("assembly", "实例.step", serde_json::to_vec(&assembly)?))?;
    let accepted = send(&app, new_project_form(&assembly_parts)?).await?;
    assert_eq!(
        accepted.status,
        StatusCode::ACCEPTED,
        "{}",
        String::from_utf8_lossy(&accepted.body)
    );
    let job = accepted.json()?["id"]
        .as_str()
        .ok_or("没有作业号")?
        .to_owned();
    let mut state = Value::Null;
    for _ in 0..500 {
        state = send(&app, get(&format!("/api/imports/{job}"))?)
            .await?
            .json()?["state"]
            .clone();
        if state["kind"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(state["kind"], "done", "{state}");

    let project = send(&app, get("/api/projects/new-1")?).await?.json()?;
    assert_eq!(project["route"].as_array().map(Vec::len), Some(2));
    let record = send(&app, get("/api/projects/new-1/ingest")?)
        .await?
        .json()?;
    assert_eq!(record["bom"].as_array().map(Vec::len), Some(1));
    assert_eq!(record["sources"][0]["path"], "sources/路线.csv");
    assert_eq!(record["sources"][2]["path"], "sources/实例.step");
    assert!(record.get("geometry").is_none());
    let store = Store::open(dir.path().join("data"))?;
    assert!(matches!(
        store.step_source("new-1"),
        Err(StoreError::NotFound(_))
    ));
    assert!(record["allocations"].as_array().is_some_and(Vec::is_empty));
    let pages = send(&app, get("/api/projects/new-1/pages")?)
        .await?
        .json()?;
    assert!(
        pages.as_array().is_some_and(|p| p.len() == 2
            && p.iter()
                .all(|page| page["materials"].as_array().is_some_and(Vec::is_empty))),
        "候选不应写进页面物料"
    );

    let again = send(&app, new_project_form(&assembly_parts)?).await?;
    assert_eq!(again.status, StatusCode::CONFLICT, "同一编号不能再建");
    let list = send(&app, get("/api/imports")?).await?.json()?;
    assert_eq!(list.as_array().map(Vec::len), Some(1));
    Ok(())
}
