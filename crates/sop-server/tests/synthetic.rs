//! 不依赖真实资料的接口检查：只放行本机 Host 和 Origin、错误码映射、新建项目作业、
//! 生成→Excel 回收→署名的主路径、界面文件托管，以及内置 Agent 的 MCP 通道。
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
use sop_model::{
    Actor, ChatMode, CompanyLibrary, EventBody, FieldRef, MaterialAttr, ModelRef, Page, Project,
    Quantity, Revision, SubAgentInfo, SubAgentScope, SubAgentState, TaskState, ToolOutcome,
    UserMessage,
};
use sop_server::{AppState, DirAssets, SeatRole, TOKEN_HEADER, router};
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
    let (dir, store) = seeded()?;
    let web = dir.path().join("web");
    fs::create_dir_all(web.join("assets"))?;
    fs::write(web.join("index.html"), "<!doctype html><title>SOP</title>")?;
    fs::write(web.join("assets").join("app.js"), "console.log(1)")?;
    Ok((
        dir,
        router(store, Some(Arc::new(DirAssets(web))), None, None)?,
    ))
}

/// 带公司库、模板、配图和一道工序的存储。
fn seeded() -> Result<(TempDir, Store), Box<dyn Error>> {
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
    Ok((dir, store))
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

/// 一条 MCP 通道：Agent 带着令牌向 `/mcp/{对话}/{agent}` 发 JSON-RPC。
struct Seat {
    app: Router,
    uri: String,
    token: String,
}

impl Seat {
    async fn rpc(&self, method: &str, params: Value) -> Result<Value, Box<dyn Error>> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let reply = send(&self.app, mcp_request(&self.uri, &self.token, &body)?).await?;
        assert_eq!(reply.status, StatusCode::OK);
        reply.json()
    }

    /// 调一个工具，返回是否出错和文字结果。
    async fn call(&self, name: &str, args: Value) -> Result<(bool, String), Box<dyn Error>> {
        let reply = self
            .rpc("tools/call", json!({"name": name, "arguments": args}))
            .await?;
        let result = &reply["result"];
        let text = result["content"]
            .as_array()
            .and_then(|c| c.last())
            .and_then(|c| c["text"].as_str())
            .unwrap_or_default()
            .to_owned();
        Ok((result["isError"] == true, text))
    }

    async fn ok(&self, name: &str, args: Value) -> Result<Value, Box<dyn Error>> {
        let (failed, text) = self.call(name, args).await?;
        assert!(!failed, "{name} 不该失败：{text}");
        Ok(serde_json::from_str(&text)?)
    }

    async fn blocked(&self, name: &str, args: Value) -> Result<String, Box<dyn Error>> {
        let (failed, text) = self.call(name, args).await?;
        assert!(failed, "{name} 应被挡下：{text}");
        Ok(text)
    }

    async fn tool_names(&self) -> Result<Vec<String>, Box<dyn Error>> {
        let list = self.rpc("tools/list", json!({})).await?;
        Ok(list["result"]["tools"]
            .as_array()
            .map(|tools| {
                tools
                    .iter()
                    .filter_map(|t| t["name"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default())
    }
}

fn mcp_request(uri: &str, token: &str, body: &Value) -> Result<Request<Body>, Box<dyn Error>> {
    Ok(Request::post(uri)
        .header(header::HOST, "127.0.0.1:5180")
        .header(header::CONTENT_TYPE, "application/json")
        .header(TOKEN_HEADER, token)
        .body(Body::from(serde_json::to_vec(body)?))?)
}

/// 对话里正在进行的一轮和主 Agent 的通道。`side` 是同一份数据的另一个连接，
/// 用来布置对话、代工程师确认计划和核对事件。
struct Chat {
    _dir: TempDir,
    side: Store,
    state: AppState,
    main: Seat,
    cid: String,
    turn: String,
}

impl Chat {
    fn seat(&self, agent: &str, role: SeatRole) -> Result<Seat, Box<dyn Error>> {
        Ok(Seat {
            app: self.state.router(),
            uri: format!("/mcp/{}/{agent}", self.cid),
            token: self.state.open_seat(&self.cid, agent, role)?,
        })
    }

    fn sub(&self, scope: SubAgentScope) -> SeatRole {
        SeatRole::Sub(SubAgentInfo {
            id: "sub-1".into(),
            turn_id: self.turn.clone(),
            task_id: "t1".into(),
            scope,
            brief: "补齐工序二".into(),
            state: SubAgentState::Running,
        })
    }

    fn events(&self) -> Result<Vec<EventBody>, Box<dyn Error>> {
        Ok(self
            .side
            .events(&self.cid, 0)?
            .into_iter()
            .map(|e| e.body)
            .collect())
    }

    /// 最近一张工具卡片的结果。
    fn last_outcome(&self) -> Result<Option<ToolOutcome>, Box<dyn Error>> {
        Ok(self.events()?.into_iter().rev().find_map(|b| match b {
            EventBody::ToolResult { outcome, .. } => Some(outcome),
            _ => None,
        }))
    }
}

fn chat(mode: ChatMode, project: Option<&str>) -> Result<Chat, Box<dyn Error>> {
    let (dir, store) = seeded()?;
    let state = AppState::new(store, None, None, None)?;
    let mut side = Store::open(dir.path().join("data"))?;
    let model = ModelRef {
        provider_id: "local".into(),
        model: "test-model".into(),
    };
    let conversation = side.create_conversation("补齐工序二", project, mode, model.clone())?;
    let message = UserMessage {
        text: "按 BOM 补齐用量".into(),
        mentions: Vec::new(),
        focus: None,
        attachments: Vec::new(),
    };
    let turn = side.start_turn(&conversation.id, message, mode, model)?;
    let main = Seat {
        app: state.router(),
        uri: format!("/mcp/{}/main", conversation.id),
        token: state.open_seat(&conversation.id, "main", SeatRole::Main)?,
    };
    Ok(Chat {
        _dir: dir,
        side,
        state,
        main,
        cid: conversation.id,
        turn: turn.id,
    })
}

fn qty_target() -> Result<Value, Box<dyn Error>> {
    Ok(serde_json::to_value(FieldRef::Material {
        part_no: "M-002".into(),
        attr: MaterialAttr::QtyPage,
    })?)
}

/// 把 M-002 的用量写成 `value`，`with_source` 决定附不附 BOM 出处。
fn qty_write(base: &Value, value: &str, with_source: bool) -> Result<Value, Box<dyn Error>> {
    let sources = if with_source {
        json!([{"kind": "bom", "reference": "BOM 第 3 行"}])
    } else {
        json!([])
    };
    Ok(json!({
        "pageId": "OP2",
        "baseVersion": base,
        "cells": [{"target": qty_target()?, "value": value, "rationale": "BOM 每台用 5 件", "sources": sources}],
    }))
}

fn field<'a>(page: &'a Value, target: &Value) -> Option<&'a Value> {
    page["fields"]["items"]
        .as_array()?
        .iter()
        .find(|f| f["target"] == *target)
}

#[tokio::test]
async fn mcp_seat_needs_its_token() -> TestResult {
    let chat = chat(ChatMode::Dispatch, Some(ID))?;
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
    let app = &chat.main.app;
    let wrong = send(app, mcp_request(&chat.main.uri, "nope", &ping)?).await?;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    let elsewhere = format!("/mcp/{}/sub-1", chat.cid);
    let unopened = send(app, mcp_request(&elsewhere, &chat.main.token, &ping)?).await?;
    assert_eq!(unopened.status, StatusCode::UNAUTHORIZED);

    let fresh = chat.state.open_seat(&chat.cid, "main", SeatRole::Main)?;
    let stale = send(app, mcp_request(&chat.main.uri, &chat.main.token, &ping)?).await?;
    assert_eq!(
        stale.status,
        StatusCode::UNAUTHORIZED,
        "重开通道后旧令牌作废"
    );
    let ok = send(app, mcp_request(&chat.main.uri, &fresh, &ping)?).await?;
    assert_eq!(ok.status, StatusCode::OK);
    assert_eq!(ok.json()?["result"], json!({}));
    Ok(())
}

#[tokio::test]
async fn mcp_handshake_and_tools_by_role() -> TestResult {
    let chat = chat(ChatMode::Dispatch, Some(ID))?;
    let init = chat
        .main
        .rpc("initialize", json!({"protocolVersion": "2025-03-26"}))
        .await?;
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(init["result"]["serverInfo"]["name"], "studio");
    let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    let reply = send(
        &chat.main.app,
        mcp_request(&chat.main.uri, &chat.main.token, &note)?,
    )
    .await?;
    assert_eq!(reply.status, StatusCode::ACCEPTED);
    let unknown = chat.main.rpc("resources/list", json!({})).await?;
    assert_eq!(unknown["error"]["code"], -32601);

    let main = chat.main.tool_names().await?;
    for name in ["page", "write_page", "generate", "ask", "propose_plan"] {
        assert!(main.iter().any(|n| n == name), "主 Agent 缺 {name}");
    }

    let drafter = chat.seat(
        "sub-1",
        chat.sub(SubAgentScope::Draft {
            operation_ids: vec!["OP9".into()],
        }),
    )?;
    let names = drafter.tool_names().await?;
    assert!(names.iter().any(|n| n == "write_page"));
    assert!(!names.iter().any(|n| n == "generate" || n == "ask"));
    let refused = drafter.blocked("generate", json!({})).await?;
    assert!(refused.contains("没有工具"), "{refused}");
    let base = chat.main.ok("page", json!({"pageId": "OP2"})).await?["version"].clone();
    let out_of_scope = drafter
        .blocked("write_page", qty_write(&base, "5", true)?)
        .await?;
    assert!(out_of_scope.contains("OP9"), "{out_of_scope}");

    let reviewer = chat.seat(
        "sub-2",
        chat.sub(SubAgentScope::Review {
            operation_ids: vec!["OP2".into()],
        }),
    )?;
    let names = reviewer.tool_names().await?;
    assert!(!names.iter().any(|n| n == "write_page" || n == "render"));
    assert!(names.iter().any(|n| n == "page"));
    Ok(())
}

#[tokio::test]
async fn mcp_agent_writes_drafts_through_the_gates() -> TestResult {
    let chat = chat(ChatMode::Dispatch, Some(ID))?;
    let page = chat.main.ok("page", json!({"pageId": "OP2"})).await?;
    let base = page["version"].clone();
    assert_eq!(
        field(&page, &qty_target()?).map(|f| f["value"].clone()),
        Some(json!("4"))
    );

    chat.main
        .blocked("write_page", qty_write(&base, "5", false)?)
        .await?;
    assert!(matches!(
        chat.last_outcome()?,
        Some(ToolOutcome::Blocked { .. })
    ));

    let written = chat
        .main
        .ok("write_page", qty_write(&base, "5", true)?)
        .await?;
    assert_eq!(written["written"][0]["before"], "4");
    assert_eq!(written["written"][0]["after"], "5");
    assert_ne!(written["version"], base);
    let events = chat.events()?;
    assert!(events.iter().any(|b| matches!(b,
        EventBody::ToolCall { tool, title, .. } if tool == "write_page" && title == "写 OP2 的草稿")));
    assert!(events.iter().any(|b| matches!(b,
        EventBody::ToolResult { outcome: ToolOutcome::Ok, pages, .. } if pages == &["OP2".to_owned()])));

    let stale = chat
        .main
        .blocked("write_page", qty_write(&base, "6", true)?)
        .await?;
    assert!(!stale.is_empty());
    let page = chat.main.ok("page", json!({"pageId": "OP2"})).await?;
    let qty = field(&page, &qty_target()?).ok_or("页面上没有 M-002 用量")?;
    assert_eq!(qty["value"], "5");
    assert_eq!(qty["draft"]["before"], "4");
    Ok(())
}

#[tokio::test]
async fn mcp_ask_mode_reads_but_does_not_write() -> TestResult {
    let chat = chat(ChatMode::Ask, Some(ID))?;
    let base = chat.main.ok("page", json!({"pageId": "OP2"})).await?["version"].clone();
    let reason = chat
        .main
        .blocked("write_page", qty_write(&base, "5", true)?)
        .await?;
    assert!(reason.contains("问答模式"), "{reason}");
    let task = json!({"title": "补齐用量", "doneWhen": "用量与 BOM 一致", "step": "draft", "operationIds": ["OP2"]});
    chat.main.blocked("add_task", task).await?;
    assert!(chat.side.tasks(&chat.cid)?.is_empty());
    // 能提问，但不能借提问推进任务。
    chat.main
        .ok("ask", json!({"question": "M-002 每台用几件？"}))
        .await?;
    let reason = chat
        .main
        .blocked("ask", json!({"question": "还是 4 件？", "taskId": "k1"}))
        .await?;
    assert!(reason.contains("问答模式"), "{reason}");
    Ok(())
}

#[tokio::test]
async fn mcp_plan_mode_waits_for_approval() -> TestResult {
    let chat = chat(ChatMode::Plan, Some(ID))?;
    let base = chat.main.ok("page", json!({"pageId": "OP2"})).await?["version"].clone();
    let reason = chat
        .main
        .blocked("write_page", qty_write(&base, "5", true)?)
        .await?;
    assert!(reason.contains("计划还没确认"), "{reason}");

    let task = chat
        .main
        .ok(
            "add_task",
            json!({"title": "补齐用量", "doneWhen": "用量与 BOM 一致", "step": "draft", "operationIds": ["OP2"]}),
        )
        .await?;
    let task_id = task["id"].as_str().ok_or("任务没有编号")?.to_owned();
    chat.main
        .ok("propose_plan", json!({"taskIds": [task_id]}))
        .await?;
    assert!(
        chat.events()?
            .iter()
            .any(|b| matches!(b, EventBody::Plan { task_ids } if *task_ids == [task_id.as_str()]))
    );
    chat.main
        .blocked("write_page", qty_write(&base, "5", true)?)
        .await?;

    chat.side.append_event(
        &chat.cid,
        Some(&chat.turn),
        &Actor::Engineer { name: None },
        EventBody::PlanApproved,
    )?;
    chat.main
        .ok("write_page", qty_write(&base, "5", true)?)
        .await?;
    chat.main
        .ok("start_task", json!({"taskId": task_id}))
        .await?;
    // 确认之后才加的任务不在确认过的计划里。
    let late = chat
        .main
        .ok(
            "add_task",
            json!({"title": "核对间隙", "doneWhen": "间隙合格", "step": "draft", "operationIds": ["OP2"]}),
        )
        .await?;
    let late = late["id"].as_str().ok_or("任务没有编号")?.to_owned();
    let reason = chat
        .main
        .blocked("start_task", json!({"taskId": late}))
        .await?;
    assert!(reason.contains("不在确认过的计划里"), "{reason}");
    Ok(())
}

#[tokio::test]
async fn mcp_ledger_and_questions() -> TestResult {
    let chat = chat(ChatMode::Dispatch, Some(ID))?;
    let add = |title: &str| json!({"title": title, "doneWhen": "用量与 BOM 一致", "step": "draft", "operationIds": ["OP2"]});
    let first = chat.main.ok("add_task", add("补齐用量")).await?;
    let first = first["id"].as_str().ok_or("任务没有编号")?.to_owned();
    chat.main.ok("start_task", json!({"taskId": first})).await?;
    // 还没有修订：停在核验中，生成修订后 Studio 核验。
    let early = chat
        .main
        .ok("submit_task", json!({"taskId": first}))
        .await?;
    assert_eq!(early["task"]["state"], json!({"kind": "verifying"}));
    let generated = chat.main.ok("generate", json!({})).await?;
    assert_eq!(generated["revision"], 1);
    assert_eq!(generated["verified"][0]["task"], first.as_str());
    let verdict = chat
        .side
        .tasks(&chat.cid)?
        .into_iter()
        .find(|t| t.id == first)
        .map(|t| t.state)
        .ok_or("账本里没有第一项")?;
    assert!(
        matches!(verdict, TaskState::Done | TaskState::InProgress),
        "{verdict:?}"
    );

    let second = chat.main.ok("add_task", add("核对间隙")).await?;
    let second = second["id"].as_str().ok_or("任务没有编号")?.to_owned();
    chat.main
        .ok("start_task", json!({"taskId": second}))
        .await?;
    let asked = chat
        .main
        .ok(
            "ask",
            json!({
                "question": "M-002 每台用几件？",
                "options": [{"label": "5 件", "sources": [{"kind": "bom", "reference": "BOM 第 3 行"}]}, {"label": "4 件"}],
                "taskId": second,
            }),
        )
        .await?;
    assert_eq!(asked["questionId"], "q1");
    let waiting = chat
        .side
        .tasks(&chat.cid)?
        .into_iter()
        .find(|t| t.id == second)
        .map(|t| t.state);
    assert_eq!(
        waiting,
        Some(TaskState::AwaitingAnswer {
            question_id: "q1".into()
        })
    );
    assert!(chat.events()?.iter().any(|b| matches!(b,
        EventBody::Ask { question_id, prompt, options, .. } if question_id == "q1"
            && prompt == "M-002 每台用几件？" && options.len() == 2)));
    // 没有导入记录的项目里没有可裁定的待核项。
    chat.main
        .blocked(
            "ask",
            json!({"question": "第 3 行按哪个实例？", "findings": ["bom:3:count"]}),
        )
        .await?;
    Ok(())
}

#[tokio::test]
async fn mcp_unbound_conversation_opens_a_project() -> TestResult {
    let chat = chat(ChatMode::Dispatch, None)?;
    let reason = chat.main.blocked("project", json!({})).await?;
    assert!(reason.contains("open_project"), "{reason}");
    let listed = chat.main.ok("list_projects", json!({})).await?;
    assert_eq!(listed["projects"]["items"][0]["id"], ID);
    let opened = chat
        .main
        .ok("open_project", json!({"projectId": ID}))
        .await?;
    assert_eq!(
        opened["operations"]["items"][0]["pages"][0]["pageId"],
        "OP2"
    );
    assert_eq!(
        chat.side.conversation(&chat.cid)?.project_id.as_deref(),
        Some(ID)
    );
    let image = chat
        .main
        .rpc(
            "tools/call",
            json!({"name": "view_image", "arguments": {"path": "media/a.png"}}),
        )
        .await?;
    assert_eq!(image["result"]["content"][0]["type"], "image");
    assert_eq!(image["result"]["content"][0]["mimeType"], "image/png");
    Ok(())
}
