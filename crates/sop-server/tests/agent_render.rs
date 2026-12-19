//! Agent 工具 → SolidCraft JSON-RPC → 可撤回的工序配图 → 下载的 XLSX。
//! 常规测试只替换 SolidCraft 子进程；真实双实例样本另有明确标记的可选测试。

#[allow(dead_code, reason = "这里只复用合成 BOM")]
mod sample;

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use serde_json::{Value, json};
use sop_agent::fake::FakeLauncher;
use sop_ingest::{ProjectMeta, SolidCraft, import_project};
use sop_model::{
    Actor, AnswerChoice, ChatEvent, ChatMode, DRAFT_LABEL, EventBody, FileRole, JobState, ModelRef,
    Quantity, ToolOutcome, UserMessage,
};
use sop_server::{AppState, ChatConfig, SeatRole, TOKEN_HEADER};
use sop_store::{FolderCache, SourceFile, Store, scan_folder, sha256_hex};
use sop_writer::{
    BookView, CellRef, Package, SourceBook, drawing::Drawing, grid::Grid, package, sheet::SheetXml,
};
use tempfile::TempDir;
use tower::ServiceExt;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;
const PROJECT: &str = "render-demo";
const TARGET: &str = "A02";
const OTHER: &str = "A01";
const SLOT: usize = 1;
const PANEL: &str = "Panel_A02_1";
const INTENT: &str = "核对两处支架的安装位置";
const PEER_LOG: &str = "SOP_TEST_SOLIDCRAFT_PEER_LOG";
const DIAGNOSTIC_ORIGIN_FIXTURE: &str = "synthetic-geometry-diagnostic-location";
const DIAGNOSTIC_DETAIL_FIXTURE: &str = "synthetic-geometry-diagnostic-detail";
const LEGACY_BOM: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../scripts/fixtures/legacy-production-bom.xls"
);

fn peer_screenshot(args: &Value) -> Result<Vec<u8>> {
    let dimension = |key: &str| -> Result<u32> {
        args[key]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| (1..=4096).contains(n))
            .ok_or_else(|| format!("invalid screenshot {key}").into())
    };
    let (width, height) = (dimension("width")?, dimension("height")?);
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Grayscale);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&vec![0xad; usize::try_from(width * height)?])?;
    writer.finish()?;
    Ok(bytes)
}

fn last_screenshot_request(dir: &Path) -> Result<Value> {
    let trace = fs::read_to_string(dir.join("rpc.jsonl"))?;
    for line in trace.lines().rev() {
        let call: Value = serde_json::from_str(line)?;
        if call["params"]["name"] == "screenshot" {
            return Ok(call["params"]["arguments"].clone());
        }
    }
    Err("missing screenshot call".into())
}

fn repeated_assembly() -> Value {
    json!([{"components":[
        {"id":0,"parent":null,"name":"Root","bodies":[],"children":[
            {"id":2,"component":80,"name":"Group:1"},{"id":3,"component":80,"name":"Group:2"}]},
        {"id":80,"parent":0,"name":"Group","bodies":[],"children":[
            {"id":6,"component":90,"name":"BR-1200:1"}]},
        {"id":90,"parent":80,"name":"BR-1200","bodies":["Bracket"],"children":[]}
    ]},{"rows":[]}])
}

/// 用真实 CAD 配图的已归档小工作簿复现误改标签，修正后原样收回。
#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI、Vulkan 和公开双圆柱测试原件"]
async fn native_excel_return_preserves_archive_after_wrong_sheet_names() -> Result {
    async fn upload(studio: &Studio, bytes: Vec<u8>) -> Result<(StatusCode, Value)> {
        let req = Request::post(format!(
            "/api/projects/{PROJECT}/revisions?fileName=returned.xlsx"
        ))
        .header(header::HOST, "127.0.0.1")
        .header(
            header::CONTENT_TYPE,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        )
        .body(Body::from(bytes))?;
        let res = studio.app.clone().oneshot(req).await?;
        let status = res.status();
        let body = to_bytes(res.into_body(), 64 * 1024).await?;
        Ok((status, serde_json::from_slice(&body)?))
    }

    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    let studio = Studio::new(Some((&exe, &step)))?;
    studio.recipe(TARGET, 2).await?;
    studio.recipe(OTHER, 0).await?;
    let targets = studio.targets(TARGET).await?;
    let rect = expected_slot_rect(&studio, &targets)?;
    studio.confirm_focus(TARGET, "2/4").await?;
    let queued = studio.tool("render", order(TARGET, &["2/4"]), true).await?;
    let done = studio.finish(&queued["jobId"], 120).await?;
    assert_eq!(done["state"]["kind"], "done", "{done}");
    let target = studio.api(&format!("pages/{TARGET}"), None).await?;
    let image = target["panels"][0]["image"].as_str().ok_or("工序图")?;
    let image_url = format!("/api/projects/{PROJECT}/files/{image}");
    let (status, png) = studio.request(Method::GET, &image_url, None, false).await?;
    assert_eq!(status, StatusCode::OK);
    let first = studio.api("generate", Some(&json!({}))).await?;
    let workbook = studio.download(&first["number"]).await?;
    assert_workbook(&workbook, &png, &rect, true)?;
    let review = studio.api("review", None).await?;
    let mut package = Package::read(io::Cursor::new(&workbook))?;
    let book_xml = package.text("xl/workbook.xml")?;
    let wrong = book_xml
        .replace(&format!("name=\"{TARGET}\""), "name=\"Sheet2\"")
        .replace(&format!("name=\"{OTHER}\""), "name=\"Sheet1\"");
    package.set("xl/workbook.xml", wrong.into_bytes());
    let renamed = package.to_bytes()?;
    assert_eq!(
        BookView::open(&renamed)?.sheet_names(),
        ["Sheet1", "Sheet2"]
    );
    let (status, error) = upload(&studio, renamed).await?;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["code"], "excelReturnNoMatchingSheets");
    assert_eq!(studio.api("review", None).await?, review);
    assert_eq!(studio.download(&first["number"]).await?, workbook);
    assert_eq!(
        studio
            .request(Method::GET, &image_url, None, false)
            .await?
            .1,
        png
    );

    package.set("xl/workbook.xml", format!("{book_xml}\n").into_bytes());
    let fixed_book = package.to_bytes()?;
    assert!(fixed_book != workbook, "另存的工作簿必须有不同归档字节");
    let (status, second) = upload(&studio, fixed_book.clone()).await?;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(second["number"], 2);
    assert_eq!(second["parent"], 1);
    let returned = studio.download(&second["number"]).await?;
    assert_eq!(returned, fixed_book);
    assert_workbook(&returned, &png, &rect, true)?;
    assert_eq!(studio.download(&first["number"]).await?, workbook);
    assert_eq!(
        studio.api("review", None).await?["gates"][1]["gate"],
        "draft"
    );

    // 只缺一张工序页仍进入原复审，并不会被新的范围检查误挡。
    let missing_one = book_xml.replace(&format!("name=\"{OTHER}\""), "name=\"Sheet1\"");
    package.set("xl/workbook.xml", missing_one.into_bytes());
    let (status, third) = upload(&studio, package.to_bytes()?).await?;
    assert_eq!(status, StatusCode::OK, "{third}");
    let review = studio.api("review", None).await?;
    let audit = review["history"]["audits"]
        .as_array()
        .ok_or("历史复审")?
        .iter()
        .find(|audit| audit["revision"] == third["number"])
        .ok_or("缺页应仍进入复审")?;
    assert!(
        audit["findings"]
            .as_array()
            .ok_or("复审发现")?
            .iter()
            .any(|finding| finding["pageId"] == OTHER
                && finding["severity"] == "blocking"
                && finding["message"]
                    .as_str()
                    .is_some_and(|text| text.contains("缺少工序页")))
    );
    Ok(())
}

/// The same engine fixture must render through ordinary Agent MCP seats. A
/// single 15-pt row cannot hold the fixed 7-mm callout.
#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI 与公开 cylinder_twice STEP"]
async fn native_agent_rejects_short_annotated_slot_without_changing_previous_figure() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870",
    );
    let studio = Studio::new(Some((&exe, &step)))?;
    studio.recipe(TARGET, 2).await?;
    studio.recipe(OTHER, 0).await?;
    let targets = studio.targets(TARGET).await?;
    let material = &targets["materials"]["items"][0];
    assert_eq!(material["bomRow"], 2);
    assert_eq!(material["candidateCount"], 2);
    let candidates = studio
        .tool(
            "render_targets",
            json!({"pageId": TARGET, "materialSeq": material["seq"]}),
            true,
        )
        .await?;
    let selected = "2/5"; // explicitly selected by the fixture's engineer
    assert!(
        candidates["candidates"]["items"]
            .as_array()
            .ok_or("没有已归档候选")?
            .iter()
            .any(|candidate| candidate["occurrence"] == selected
                && candidate["basis"] == "exactDrawing"
                && candidate["contested"] == false),
        "{candidates}",
    );
    let other = studio.api(&format!("pages/{OTHER}"), None).await?;
    studio.confirm_focus(TARGET, selected).await?;
    let order = order(TARGET, &[selected]);
    let queued = studio.tool("render", order.clone(), true).await?;
    assert_eq!(
        studio.finish(&queued["jobId"], 40).await?["state"]["kind"],
        "done"
    );
    let before = studio.api(&format!("pages/{TARGET}"), None).await?;
    assert_eq!(before["panels"][0]["id"], PANEL);
    let image = before["panels"][0]["image"].as_str().ok_or("工序图")?;
    let image_url = format!("/api/projects/{PROJECT}/files/{image}");
    let original = studio.request(Method::GET, &image_url, None, false).await?;
    assert_eq!(original.0, StatusCode::OK);
    assert!(original.1.starts_with(b"\x89PNG\r\n\x1a\n"));
    let proof = studio
        .tool(
            "render_targets",
            json!({"pageId": TARGET, "slot": SLOT}),
            true,
        )
        .await?;
    assert_eq!(proof["slot"]["image"], image);
    assert_eq!(proof["slot"]["draft"], true);
    assert_eq!(
        proof["cad"]["selectors"]["items"][0]["occurrence"],
        selected
    );

    let store = Store::open(studio.dir.path().join("studio"))?;
    let mut library = store.library()?;
    let layout = &mut library.layouts[0];
    layout.map.grid.rows_emu[14] = 190_500;
    layout.map.panel_slots[SLOT] = "O15:AD15".into();
    store.put_library(&library)?;
    drop(store);
    let refusal = studio.tool("render", order, false).await?;
    let text = refusal.as_str().ok_or("没有出图错误反馈")?;
    assert!(text.contains("图位太矮") && text.contains("更高"), "{text}");
    assert!(studio.events()?.iter().any(|event| matches!(
        &event.body,
        EventBody::ToolResult {
            outcome: ToolOutcome::Blocked { .. },
            render_job_id: None,
            pages,
            ..
        } if pages.is_empty(),
    )));
    assert_eq!(
        studio.api(&format!("pages/{TARGET}"), None).await?["panels"],
        before["panels"]
    );
    assert_eq!(
        studio.request(Method::GET, &image_url, None, false).await?,
        original
    );
    assert_eq!(studio.api(&format!("pages/{OTHER}"), None).await?, other);

    // The same 15-pt slot is legal when no callout has to fit in it.
    let overview = json!({"pageId":TARGET,"order":{
        "purpose":"overview","focus":[],"slot":SLOT,"intent":"只显示外形","side":"front"
    }});
    let queued = studio.tool("render", overview, true).await?;
    assert_eq!(
        studio.finish(&queued["jobId"], 40).await?["state"]["kind"],
        "done"
    );
    let after = studio.api(&format!("pages/{TARGET}"), None).await?;
    assert_eq!(after["callouts"], json!([]));
    assert_eq!(after["panels"][0]["rect"]["cy"], 190_500);
    Ok(())
}

/// 复用 Rust 测试二进制收发 JSON，不要求安装 SolidCraft、GPU、Node 或 Python。
fn peer_launcher(dir: &Path) -> Result<PathBuf> {
    let test = std::env::current_exe()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let quote = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\'', "'\\''"));
        let launcher = dir.join("solidcraft-test");
        fs::write(
            &launcher,
            format!(
                "#!/bin/sh\nexport {PEER_LOG}={}\nexec {} --ignored --exact solidcraft_stdio_peer --nocapture --quiet\n",
                quote(&dir.join("rpc.jsonl")),
                quote(&test)
            ),
        )?;
        fs::set_permissions(&launcher, fs::Permissions::from_mode(0o700))?;
        Ok(launcher)
    }
    #[cfg(windows)]
    {
        let launcher = dir.join("solidcraft-test.cmd");
        fs::write(
            &launcher,
            format!(
                "@echo off\r\nset \"{PEER_LOG}=%~dp0rpc.jsonl\"\r\n\"{}\" --ignored --exact solidcraft_stdio_peer --nocapture --quiet\r\n",
                test.display()
            ),
        )?;
        Ok(launcher)
    }
}

#[test]
#[ignore = "协议对端，由集成测试作为子进程启动"]
fn solidcraft_stdio_peer() -> Result {
    let Some(log) = std::env::var_os(PEER_LOG) else {
        return Ok(());
    };
    let trace_path = PathBuf::from(log);
    let mut trace = fs::File::create(&trace_path)?;
    let mut isolated = Vec::new();
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let msg: Value = serde_json::from_str(&line?)?;
        let Some(id) = msg.get("id") else { continue };
        writeln!(trace, "{msg}")?;
        let args = &msg["params"]["arguments"];
        let content = match (msg["method"].as_str(), msg["params"]["name"].as_str()) {
            (Some("initialize"), _) => json!({}),
            (Some("tools/call"), Some("version")) => json!({"version":"test-protocol-peer"}),
            (Some("tools/call"), Some("open")) => {
                assert!(Path::new(args["path"].as_str().ok_or("open path")?).is_file());
                json!({})
            }
            (Some("tools/call"), Some("call_command")) => {
                let params = &args["params"];
                match args["id"].as_str() {
                    Some("component.list") => {
                        let scene_file = trace_path.with_extension("scene");
                        if scene_file.is_file() {
                            let scene: Value = serde_json::from_slice(&fs::read(scene_file)?)?;
                            scene["components"].clone()
                        } else {
                            repeated_assembly()
                        }
                    }
                    Some("occurrence.properties") => {
                        let scene_file = trace_path.with_extension("scene");
                        if scene_file.is_file() {
                            let scene: Value = serde_json::from_slice(&fs::read(scene_file)?)?;
                            let key = params["path"]
                                .as_array()
                                .ok_or("path")?
                                .iter()
                                .map(|n| n.as_u64().unwrap_or_default().to_string())
                                .collect::<Vec<_>>()
                                .join("/");
                            scene["properties"][&key].clone()
                        } else {
                            let x = if params["path"] == json!([2, 6]) {
                                0
                            } else {
                                20
                            };
                            let occ = params["path"]
                                .as_array()
                                .and_then(|steps| steps.last())
                                .and_then(Value::as_u64)
                                .unwrap_or_default();
                            json!({
                                "name": "BR-1200",
                                "coordinate_frame": "world",
                                "occurrence": occ,
                                "path": params["path"],
                                "body_count": 1,
                                "bodies": [{"name":"Bracket","component":90,"path":params["path"],"bbox":{"min":[x,0,0],"max":[x+4,4,4]}}]
                            })
                        }
                    }
                    Some("inspect.clearance") => {
                        let hold = trace_path.with_extension("hold");
                        if hold.exists() {
                            fs::write(trace_path.with_extension("entered"), b"")?;
                            let deadline = std::time::Instant::now() + Duration::from_secs(10);
                            while hold.exists() {
                                if std::time::Instant::now() >= deadline {
                                    return Err("test clearance timed out".into());
                                }
                                std::thread::sleep(Duration::from_millis(10));
                            }
                        }
                        let scene_file = trace_path.with_extension("scene");
                        if scene_file.is_file() {
                            let scene: Value = serde_json::from_slice(&fs::read(scene_file)?)?;
                            // 按真实 SolidCraft 契约过滤：
                            // - 仅 bodies：只返回两端都在 bodies 内的内部接触对
                            // - 仅 against：只返回至少一端在 against 内、另一端不在 against 内的世界邻居对
                            // - bodies + against：只返回一端在 bodies、另一端在 against 内的跨集接触对
                            let bodies_set: Option<std::collections::HashSet<&str>> = params
                                .get("bodies")
                                .and_then(Value::as_array)
                                .map(|a| a.iter().filter_map(Value::as_str).collect());
                            let against_set: Option<std::collections::HashSet<&str>> = params
                                .get("against")
                                .and_then(Value::as_array)
                                .map(|a| a.iter().filter_map(Value::as_str).collect());
                            let matches = |entry: &Value| -> bool {
                                let a = entry
                                    .get("body_a")
                                    .or_else(|| entry.get("a"))
                                    .and_then(Value::as_str)
                                    .unwrap_or_default();
                                let b = entry
                                    .get("body_b")
                                    .or_else(|| entry.get("b"))
                                    .and_then(Value::as_str)
                                    .unwrap_or_default();
                                match (&bodies_set, &against_set) {
                                    (Some(bs), None) => bs.contains(a) && bs.contains(b),
                                    (None, Some(ag)) => {
                                        (ag.contains(a) && !ag.contains(b))
                                            || (ag.contains(b) && !ag.contains(a))
                                    }
                                    (Some(bs), Some(ag)) => {
                                        (bs.contains(a) && ag.contains(b))
                                            || (bs.contains(b) && ag.contains(a))
                                    }
                                    (None, None) => true,
                                }
                            };
                            let filter_arr = |key: &str| -> Vec<Value> {
                                scene["clearance"]
                                    .get(key)
                                    .and_then(Value::as_array)
                                    .into_iter()
                                    .flatten()
                                    .filter(|e| matches(e))
                                    .cloned()
                                    .collect()
                            };
                            json!({
                                "overlaps": filter_arr("overlaps"),
                                "near": filter_arr("near"),
                                "pairs": filter_arr("pairs"),
                            })
                        } else {
                            json!({"pairs":[]})
                        }
                    }
                    Some("inspect.hole_stacks") => {
                        let scene_file = trace_path.with_extension("scene");
                        if scene_file.is_file() {
                            let scene: Value = serde_json::from_slice(&fs::read(scene_file)?)?;
                            if scene["hole_stacks_error"].as_bool() == Some(true) {
                                return Err("simulated hole_stacks failure".into());
                            }
                            scene["hole_stacks"].clone()
                        } else {
                            json!({"stacks":[],"lone":[],"unchecked":[]})
                        }
                    }
                    Some("browser.visibility") => {
                        if params["isolate"] == true {
                            isolated = params["paths"].as_array().ok_or("isolate paths")?.clone();
                        }
                        json!({})
                    }
                    Some("appearance.assign") => {
                        let scene_file = trace_path.with_extension("scene");
                        if !scene_file.is_file() {
                            assert_eq!(params["components"], json!(["90"]));
                        }
                        json!({})
                    }
                    Some("view.pick") => {
                        let count = params["rays"].as_array().ok_or("pick rays")?.len();
                        assert!(!isolated.is_empty() && count.is_multiple_of(isolated.len()));
                        let scene_file = trace_path.with_extension("scene");
                        let props = if scene_file.is_file() {
                            let scene: Value = serde_json::from_slice(&fs::read(scene_file)?)?;
                            Some(scene["properties"].clone())
                        } else {
                            None
                        };
                        let hits: Vec<_> = (0..count)
                            .map(|i| {
                                let k = i / (count / isolated.len());
                                if let Some(ref props) = props {
                                    let key = isolated[k]
                                        .as_array()
                                        .into_iter()
                                        .flatten()
                                        .map(|n| n.as_u64().unwrap_or_default().to_string())
                                        .collect::<Vec<_>>()
                                        .join("/");
                                    let bbox = &props[&key]["bodies"][0]["bbox"];
                                    let cx = (bbox["min"][0].as_f64().unwrap_or(0.0)
                                        + bbox["max"][0].as_f64().unwrap_or(4.0))
                                        * 0.5;
                                    let cy = (bbox["min"][1].as_f64().unwrap_or(0.0)
                                        + bbox["max"][1].as_f64().unwrap_or(4.0))
                                        * 0.5;
                                    let cz = bbox["max"][2].as_f64().unwrap_or(4.0);
                                    json!([{"point":[cx,cy,cz],"occurrence":isolated[k]}])
                                } else {
                                    // 同名件重排或只画第二件时，命中仍在上面声明的实例包围盒中。
                                    let x = if isolated[k] == json!([2, 6]) { 2 } else { 22 };
                                    json!([{"point":[x,2,4],"occurrence":isolated[k]}])
                                }
                            })
                            .collect();
                        json!({"hits":hits})
                    }
                    other => return Err(format!("unexpected CAD command: {other:?}").into()),
                }
            }
            (Some("tools/call"), Some("screenshot")) => {
                let path = args["path"].as_str().ok_or("screenshot path")?;
                if trace_path.with_extension("partial").exists() {
                    fs::write(path, peer_screenshot(args)?)?;
                    return Ok(());
                }
                if trace_path.with_extension("reject").exists() {
                    writeln!(
                        out,
                        "{}",
                        json!({"jsonrpc":"2.0","id":id,
                        "error":{"code":-32000,"message":format!("{DIAGNOSTIC_ORIGIN_FIXTURE} {DIAGNOSTIC_DETAIL_FIXTURE}")}})
                    )?;
                    out.flush()?;
                    continue;
                }
                let hold = trace_path.with_extension("hold");
                if hold.exists() {
                    fs::write(trace_path.with_extension("entered"), b"")?;
                    let deadline = std::time::Instant::now() + Duration::from_secs(10);
                    while hold.exists() {
                        if std::time::Instant::now() >= deadline {
                            return Err("test screenshot timed out".into());
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
                if !trace_path.with_extension("empty").exists() {
                    let mut png = peer_screenshot(args)?;
                    let damage = trace_path.with_extension("damage");
                    if damage.is_file() {
                        match fs::read_to_string(damage)?.as_str() {
                            "truncated" => png.truncate(png.len() - 6),
                            "crc" => png[42] ^= 1,
                            other => return Err(format!("unknown damage: {other}").into()),
                        }
                    }
                    fs::write(path, png)?;
                }
                json!({})
            }
            other => return Err(format!("unexpected RPC: {other:?}").into()),
        };
        writeln!(
            out,
            "{}",
            json!({"jsonrpc":"2.0","id":id,"result":{"structuredContent":content}})
        )?;
        out.flush()?;
    }
    Ok(())
}

struct Studio {
    app: Router,
    token: String,
    conversation: String,
    turn: String,
    exe: PathBuf,
    dir: TempDir,
}

async fn check_revision_receipt(
    studio: &Studio,
    n: u64,
    xlsx: &[u8],
    image: &[u8],
) -> Result<Vec<u8>> {
    let path = format!("/api/projects/{PROJECT}/revisions/{n}/receipt");
    let file = format!("/api/projects/{PROJECT}/revisions/{n}/file");
    let req = Request::builder()
        .method(Method::GET)
        .uri(&path)
        .header(header::HOST, "127.0.0.1")
        .body(Body::empty())?;
    let response = studio.app.clone().oneshot(req).await?;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "修订应有单独可下载的回执"
    );
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
    assert_eq!(
        response.headers()[header::CONTENT_DISPOSITION],
        format!("attachment; filename=\"revision-{n}-receipt.json\"").as_str()
    );
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = to_bytes(response.into_body(), 1024 * 1024).await?;
    let receipt: Value = serde_json::from_slice(&body)?;
    assert_eq!(receipt["schemaVersion"], 1);
    assert_eq!(receipt["projectId"], PROJECT);
    assert_eq!(receipt["revision"], n);
    assert_eq!(receipt["xlsxSha256"], sop_store::sha256_hex(xlsx));
    assert_eq!(receipt["size"], xlsx.len());
    assert_eq!(receipt["sourceBinding"], "notRecorded");
    assert_eq!(receipt["workbook"]["kind"], "observed");
    assert_eq!(receipt["workbook"]["sheetNames"], json!([OTHER, TARGET]));
    let pictures = receipt["workbook"]["embeddedPictures"]
        .as_array()
        .ok_or("图片锚点")?;
    let picture = pictures
        .iter()
        .find(|p| p["drawingName"] == PANEL)
        .ok_or("准确图位")?;
    assert_eq!(picture["sheetName"], TARGET);
    assert_eq!(picture["sha256"], sop_store::sha256_hex(image));
    let target_sheet = BookView::open(xlsx)?.sheet(TARGET)?;
    let shape = target_sheet.shape(PANEL).ok_or("归档绘图")?;
    let a1 = |m: sop_writer::grid::Marker| {
        sop_writer::CellRef {
            row: m.row + 1,
            col: m.col,
        }
        .to_string()
    };
    assert_eq!(picture["fromCell"], a1(shape.from.ok_or("图片起点")?));
    assert_eq!(picture["toCell"], a1(shape.to.ok_or("图片终点")?));
    assert!(
        pictures
            .iter()
            .all(|p| p["sheetName"] != OTHER || p["drawingName"] != PANEL)
    );
    let store = Store::open(studio.dir.path().join("studio"))?;
    let revision = store.revision(PROJECT, u32::try_from(n)?)?;
    let archive = store.project_file(PROJECT, &revision.file.path)?;
    let read = || studio.request(Method::GET, &path, None, false);
    fs::remove_file(&archive)?;
    let (status, _) = read().await?;
    assert_eq!(
        status,
        studio.request(Method::GET, &file, None, false).await?.0
    );
    assert_ne!(status, StatusCode::OK);
    assert!(!archive.exists(), "读取不得重建归档");
    fs::write(&archive, &xlsx[..xlsx.len() / 2])?;
    let (status, _) = read().await?;
    assert_eq!(
        status,
        studio.request(Method::GET, &file, None, false).await?.0
    );
    assert_ne!(status, StatusCode::OK);
    assert_eq!(fs::read(&archive)?, &xlsx[..xlsx.len() / 2]);
    fs::write(&archive, xlsx)?;
    assert_eq!(read().await?, (StatusCode::OK, body.to_vec()));
    assert_eq!(studio.download(&json!(n)).await?, xlsx);
    assert_eq!(store.revision(PROJECT, u32::try_from(n)?)?, revision);
    Ok(body.to_vec())
}

impl Studio {
    fn new(native: Option<(&Path, &Path)>) -> Result<Self> {
        let dir = TempDir::new()?;
        let step = dir.path().join("controlled.step");
        let (exe, drawing, tree) = if let Some((exe, source)) = native {
            sample::assert_solidcraft_pin(exe)?;
            fs::copy(source, &step)?;
            let tree = SolidCraft::new(exe).assembly(&step, &dir.path().join("cad-cache"))?;
            (exe.to_owned(), "cylinder_twice", tree)
        } else {
            // 协议替身不解析几何；这个原件仅用于走归档、哈希和会话打开。
            fs::write(&step, b"ISO-10303-21;\nEND-ISO-10303-21;\n")?;
            (
                peer_launcher(dir.path())?,
                "BR-1200",
                serde_json::to_vec(&repeated_assembly())?,
            )
        };
        let route = dir.path().join("route.csv");
        let bom = dir.path().join("bom.xlsx");
        fs::write(
            &route,
            "工序路线表\n工序号,工序名称,关键工序\nA01,来料检验,否\nA02,装配支架,是\n",
        )?;
        let mut pkg = Package::from_bytes(&sample::bom_xlsx()?)?;
        let part = "xl/worksheets/sheet1.xml";
        let mut sheet = SheetXml::parse(&pkg.text(part)?)?;
        sheet.set_text(CellRef::parse("G1")?, None, "图号");
        sheet.set_text(CellRef::parse("G2")?, None, drawing);
        pkg.set(part, sheet.to_xml().into_bytes());
        fs::write(&bom, pkg.to_bytes()?)?;
        let draft = import_project(
            ProjectMeta {
                id: PROJECT.into(),
                name: "合成装配".into(),
                model: String::new(),
                revision: "1".into(),
            },
            &route,
            &bom,
            &tree,
            &[],
        )?;
        let files = [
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
                path: &step,
            },
        ];
        let data = dir.path().join("studio");
        let mut store = Store::open(&data)?;
        store.create_project(draft, &files, Some(2), None)?;
        // 同一打印区上下各一处图位，避免误写第一页或第一个图位也能通过。
        let mut library = store.library()?;
        library.layouts[0].map.panel_slots = vec!["O4:AD14".into(), "O15:AD26".into()];
        store.put_library(&library)?;
        drop(store);
        Self::open(dir, exe, None)
    }

    fn open(dir: TempDir, exe: PathBuf, conversation: Option<String>) -> Result<Self> {
        let data = dir.path().join("studio");
        let state = AppState::new(Store::open(&data)?, None, Some(exe.clone()))?.with_chat(
            ChatConfig::new(
                Arc::new(FakeLauncher::default()),
                dir.path().join("chat"),
                "http://127.0.0.1:1".into(),
            ),
        )?;
        let mut side = Store::open(&data)?;
        let model = ModelRef {
            provider_id: "test".into(),
            model: "test-agent".into(),
        };
        let mode = ChatMode::Dispatch;
        let conversation = if let Some(id) = conversation {
            id
        } else {
            side.create_conversation("工序配图", Some(PROJECT), mode, model.clone())?
                .id
        };
        let turn = side.start_turn(
            &conversation,
            UserMessage {
                text: INTENT.into(),
                mentions: vec![],
                focus: None,
                attachments: vec![],
            },
            mode,
            model,
        )?;
        let token = state.open_seat(&conversation, "main", SeatRole::Main)?;
        Ok(Self {
            app: state.router(),
            token,
            conversation,
            turn: turn.id,
            exe,
            dir,
        })
    }

    fn reopen(self) -> Result<Self> {
        let Self {
            app,
            conversation,
            exe,
            dir,
            ..
        } = self;
        drop(app);
        Self::open(dir, exe, Some(conversation))
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        token: bool,
    ) -> Result<(StatusCode, Vec<u8>)> {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "127.0.0.1");
        if token {
            req = req.header(TOKEN_HEADER, &self.token);
        }
        let body = if let Some(v) = body {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(serde_json::to_vec(v)?)
        } else {
            Body::empty()
        };
        let response = self.app.clone().oneshot(req.body(body)?).await?;
        let status = response.status();
        Ok((
            status,
            to_bytes(response.into_body(), usize::MAX).await?.to_vec(),
        ))
    }

    async fn api(&self, path: &str, body: Option<&Value>) -> Result<Value> {
        let uri = format!("/api/projects/{PROJECT}/{path}");
        let (status, bytes) = self
            .request(
                if body.is_some() {
                    Method::POST
                } else {
                    Method::GET
                },
                &uri,
                body,
                false,
            )
            .await?;
        assert!(
            status.is_success(),
            "{path}: {status}: {}",
            String::from_utf8_lossy(&bytes)
        );
        Ok(serde_json::from_slice(&bytes)?)
    }

    async fn tool(&self, name: &str, arguments: Value, ok: bool) -> Result<Value> {
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}});
        let (status, bytes) = self
            .request(
                Method::POST,
                &format!("/mcp/{}/main", self.conversation),
                Some(&call),
                true,
            )
            .await?;
        assert_eq!(status, StatusCode::OK);
        let response: Value = serde_json::from_slice(&bytes)?;
        let result = &response["result"];
        let text = result["content"][0]["text"]
            .as_str()
            .ok_or_else(|| format!("{name}: {response}"))?;
        assert_eq!(result["isError"] == true, !ok, "{name}: {text}");
        if ok {
            Ok(serde_json::from_str(text)?)
        } else {
            Ok(Value::from(text))
        }
    }

    /// 再现测试工程师选择已有 Studio 卡片；实际答复 API 在 native_source_recovery 另验。
    async fn confirm_focus(&self, page: &str, occurrence: &str) -> Result {
        let asked = self
            .tool(
                "ask",
                json!({"cadSelection":{"pageId":page,"materialSeq":1}}),
                true,
            )
            .await?;
        let id = asked["questionId"].as_str().ok_or("工序选件问题")?;
        let store = Store::open(self.dir.path().join("studio"))?;
        let index = store
            .events(&self.conversation, 0)?
            .into_iter()
            .find_map(|event| match event.body {
                EventBody::Ask {
                    question_id,
                    cad_selection: Some(scope),
                    ..
                } if question_id == id => {
                    scope.occurrences.iter().position(|path| path == occurrence)
                }
                _ => None,
            })
            .ok_or("欲确认的实例不在 Studio 卡片里")?;
        store.append_event(
            &self.conversation,
            None,
            &Actor::Engineer { name: None },
            EventBody::Answer {
                question_id: id.to_owned(),
                answer: AnswerChoice::Choice {
                    index: u32::try_from(index)?,
                },
            },
        )?;
        Ok(())
    }

    async fn recipe(&self, page: &str, count: u32) -> Result {
        let materials = if count > 0 {
            json!([{"kind":"bom","bomRow":2,"quantity":{"kind":"count","value":count},
                "basis":{"kind":"routing","reference":"合成工艺路线 工序 A02 用量栏"}}])
        } else {
            json!([])
        };
        self.api(&format!("pages/{page}/recipe"), Some(&json!({
            "by":"测试工程师","basis":"合成工艺路线","kind": if count > 0 {"assembly"} else {"inspection"},
            "hsf":false,"esd":false,"noNewMaterial":count==0,"steps":["按工艺路线核对"],"materials":materials,"parameters":[]
        }))).await?;
        Ok(())
    }

    async fn finish(&self, job_id: &Value, seconds: u64) -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(seconds), async {
            loop {
                let job = self
                    .tool("render_status", json!({"jobId":job_id}), true)
                    .await?;
                if job["state"]["kind"] != "running" {
                    return Result::Ok(job);
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await?
    }

    async fn job_events(&self, id: &str) -> Result<Vec<(u32, u32, JobState)>> {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let events: Vec<_> = self
                    .events()?
                    .into_iter()
                    .filter_map(|event| match event.body {
                        EventBody::Job {
                            job_id,
                            done,
                            total,
                            state,
                            ..
                        } if job_id == id => Some((done, total, state)),
                        _ => None,
                    })
                    .collect();
                if events
                    .last()
                    .is_some_and(|(_, _, state)| *state != JobState::Running)
                {
                    return Result::Ok(events);
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?
    }

    async fn targets(&self, page: &str) -> Result<Value> {
        self.tool("render_targets", json!({"pageId":page}), true)
            .await
    }

    fn events(&self) -> Result<Vec<ChatEvent>> {
        Ok(Store::open(self.dir.path().join("studio"))?.events(&self.conversation, 0)?)
    }

    async fn download(&self, revision: &Value) -> Result<Vec<u8>> {
        let path = &format!("/api/projects/{PROJECT}/revisions/{revision}/file");
        let (status, workbook) = self.request(Method::GET, path, None, false).await?;
        assert_eq!(status, StatusCode::OK, "{path}");
        Ok(workbook)
    }
}

fn order(page: &str, paths: &[&str]) -> Value {
    let focus: Vec<_> = paths.iter().map(|p| json!({"occurrence":p})).collect();
    json!({"pageId":page,"order":{
        "purpose":"localAssembly","focus":focus,"slot":SLOT,"intent":INTENT,"side":"front"
    }})
}

#[tokio::test]
async fn split_bom_focus_does_not_call_the_renderer_without_an_engineer_choice() -> Result {
    let studio = Studio::new(None)?;
    studio.recipe(TARGET, 1).await?;
    let page = studio.api(&format!("pages/{TARGET}"), None).await?;
    let rejected = studio
        .tool("render", order(TARGET, &["2/06"]), false)
        .await?;
    assert!(
        rejected
            .as_str()
            .is_some_and(|reason| reason.contains("cadSelection"))
    );
    let (status, jobs) = studio
        .request(
            Method::GET,
            &format!("/api/renders?projectId={PROJECT}"),
            None,
            false,
        )
        .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(serde_json::from_slice::<Value>(&jobs)?, json!([]));
    assert!(!studio.dir.path().join("rpc.jsonl").exists());
    assert_eq!(studio.api(&format!("pages/{TARGET}"), None).await?, page);
    assert_eq!(
        studio.api(&format!("pages/{TARGET}/drafts"), None).await?,
        json!([])
    );
    Ok(())
}

#[tokio::test]
async fn generation_waits_for_an_agent_render_in_flight() -> Result {
    let studio = Studio::new(None)?;
    studio.recipe(TARGET, 2).await?;
    let hold = studio.dir.path().join("rpc.hold");
    fs::write(&hold, b"")?;
    let queued = studio
        .tool("render", order(TARGET, &["2/6", "3/6"]), true)
        .await?;
    tokio::time::timeout(Duration::from_secs(8), async {
        while !studio.dir.path().join("rpc.entered").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    let refused = studio.tool("generate", json!({}), false).await?;
    assert!(
        refused.as_str().unwrap_or_default().contains("出图"),
        "{refused}"
    );
    assert!(studio.events()?.iter().any(|e| matches!(
        &e.body,
        EventBody::ToolResult {
            outcome: ToolOutcome::Blocked { .. },
            workbook: None,
            ..
        }
    )));
    assert!(!studio.events()?.iter().any(|e| matches!(
        &e.body,
        EventBody::ToolResult {
            workbook: Some(_),
            ..
        }
    )));
    let (status, body) = studio
        .request(
            Method::POST,
            &format!("/api/projects/{PROJECT}/generate"),
            Some(&json!({})),
            false,
        )
        .await?;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(String::from_utf8_lossy(&body).contains("出图"));
    fs::remove_file(hold)?;
    let job = studio.finish(&queued["jobId"], 10).await?;
    assert_eq!(job["state"]["kind"], "done", "{job}");
    let drafts = studio.api(&format!("pages/{TARGET}/drafts"), None).await?;
    assert_eq!(drafts.as_array().ok_or("drafts")?.len(), 1);
    studio.tool("generate", json!({}), true).await?;
    Ok(())
}

#[tokio::test]
async fn aborted_cad_clearance_releases_solidcraft_lock_for_next_query() -> Result {
    let studio = Studio::new(None)?;
    let hold = studio.dir.path().join("rpc.hold");
    fs::write(&hold, b"")?;

    // 先启动会卡在 inspect.clearance 的请求，进入引擎后直接丢弃请求 Future（模拟 MCP 客户端超时断连）。
    let entered = studio.dir.path().join("rpc.entered");
    let aborted = tokio::select! {
        res = studio.tool(
            "cad_clearance",
            json!({"occurrences": ["2/6"], "against": ["3/6"], "clearance": 10.0}),
            true,
        ) => {
            return Err(format!("阻塞中的 cad_clearance 不应提前返回：{res:?}").into());
        }
        res = tokio::time::timeout(Duration::from_secs(8), async {
            while !entered.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }) => {
            res?;
            true
        }
    };
    assert!(aborted);

    // hold 仍在磁盘上（未取消的对端会再占锁 10 秒）；取消传播应尽快杀掉对端并释放锁。
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
            "name":"cad_properties","arguments":{"occurrence":"2/6"}
        }});
        let (status, bytes) = studio
            .request(
                Method::POST,
                &format!("/mcp/{}/main", studio.conversation),
                Some(&call),
                true,
            )
            .await?;
        assert_eq!(status, StatusCode::OK);
        let response: Value = serde_json::from_slice(&bytes)?;
        let result = &response["result"];
        if result["isError"] != true {
            let body: Value = serde_json::from_str(
                result["content"][0]["text"]
                    .as_str()
                    .ok_or("cad_properties")?,
            )?;
            assert_eq!(body["occurrence"], "2/6");
            break;
        }
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        if tokio::time::Instant::now() >= deadline {
            return Err(format!("断连后会话锁未释放：{text}").into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    fs::remove_file(hold)?;
    Ok(())
}

#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI、Vulkan 和公开双圆柱测试原件"]
async fn native_workbook_rejects_oversized_steps_and_keeps_the_previous_xlsx() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    let studio = Studio::new(Some((&exe, &step)))?;
    studio.recipe(TARGET, 2).await?;
    let rendered = studio
        .tool("render", order(TARGET, &["2/4", "2/5"]), true)
        .await?;
    assert_eq!(
        studio.finish(&rendered["jobId"], 60).await?["state"]["kind"],
        "done"
    );
    let page = studio.api(&format!("pages/{TARGET}"), None).await?;
    let store = Store::open(studio.dir.path().join("studio"))?;
    let png = fs::read(
        store.project_file(PROJECT, page["panels"][0]["image"].as_str().ok_or("panel")?)?,
    )?;
    let generated = studio.tool("generate", json!({}), true).await?;
    let xlsx = studio.download(&generated["revision"]).await?;
    assert_workbook(&xlsx, &png, &page["panels"][0]["rect"], true)?;

    studio.api(&format!("pages/{TARGET}/recipe"), Some(&json!({
        "by":"测试工程师","basis":"合成工艺路线","kind":"assembly", "hsf":false,"esd":false,"noNewMaterial":false,
        "steps":["核对".repeat(16_384)],"materials":[{"kind":"bom","bomRow":2,"quantity":{"kind":"count","value":2},"basis":{"kind":"routing","reference":"合成工艺路线 工序 A02 用量栏"}}],"parameters":[]
    }))).await?;
    let (status, output) = studio
        .request(
            Method::POST,
            &format!("/api/projects/{PROJECT}/generate"),
            Some(&json!({})),
            false,
        )
        .await?;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "{}",
        String::from_utf8_lossy(&output)
    );
    let msg: Value = serde_json::from_slice(&output)?;
    let error = msg["error"].as_str().ok_or("message")?;
    assert!(
        error.contains(TARGET) && error.contains("A5") && error.contains("32767"),
        "{error}"
    );
    assert_eq!(store.revisions(PROJECT)?.len(), 1);
    assert_eq!(studio.download(&generated["revision"]).await?, xlsx);
    Ok(())
}

fn engineer_order(slot: usize, occurrence: &str) -> Value {
    json!({"slot": slot, "side":"front", "purpose":"localAssembly", "intent":"人工核对装配面",
        "focus":[{"occurrence":occurrence}]})
}

async fn engineer_render(studio: &Studio, slot: usize) -> Result {
    let path = format!("/api/projects/{PROJECT}/pages/{TARGET}/views");
    let order = engineer_order(slot, "2/6");
    let (status, body) = studio
        .request(Method::POST, &path, Some(&order), false)
        .await?;
    assert_eq!(
        status,
        StatusCode::ACCEPTED,
        "{}",
        String::from_utf8_lossy(&body)
    );
    let queued: Value = serde_json::from_slice(&body)?;
    let job = studio.finish(&queued["id"], 10).await?;
    assert_eq!(job["state"]["kind"], "done", "{job}");
    Ok(())
}

#[tokio::test]
async fn engineer_renders_beside_a_pending_agent_panel_and_supersedes_it_on_the_same_slot() -> Result
{
    let studio = Studio::new(None)?;
    studio.recipe(TARGET, 2).await?;
    studio.confirm_focus(TARGET, "2/6").await?;
    let queued = studio.tool("render", order(TARGET, &["2/6"]), true).await?;
    assert_eq!(
        studio.finish(&queued["jobId"], 10).await?["state"]["kind"],
        "done"
    );
    let before = studio.api(&format!("pages/{TARGET}"), None).await?;
    let drafts_path = format!("pages/{TARGET}/drafts");
    let pending = studio.api(&drafts_path, None).await?;
    assert_eq!(pending.as_array().ok_or("drafts")?.len(), 1);

    engineer_render(&studio, 0).await?;
    let beside = studio.api(&format!("pages/{TARGET}"), None).await?;
    let panels = beside["panels"].as_array().ok_or("panels")?;
    assert_eq!(panels.len(), 2);
    assert!(panels.contains(&before["panels"][0]));
    assert_eq!(studio.api(&drafts_path, None).await?, pending);
    let generated = studio.tool("generate", json!({}), true).await?;
    assert_eq!(generated["gate"], "draft");

    // 人工在同一图位重出后，Agent 的图不在页上了，确认时记为撤回。
    engineer_render(&studio, SLOT).await?;
    let replaced = studio.api(&format!("pages/{TARGET}"), None).await?;
    let confirmed = studio
        .api(
            &format!("{drafts_path}/confirm"),
            Some(&json!({"by":"测试工程师"})),
        )
        .await?;
    assert_eq!(confirmed[0]["state"]["kind"], "reverted", "{confirmed}");
    assert_eq!(
        studio.api(&format!("pages/{TARGET}"), None).await?,
        replaced
    );
    assert_eq!(studio.api(&drafts_path, None).await?, json!([]));
    Ok(())
}

#[tokio::test]
async fn rejected_render_reports_a_safe_action_in_rest_and_mcp() -> Result {
    let studio = Studio::new(None)?;
    studio.recipe(TARGET, 2).await?;
    studio.confirm_focus(TARGET, "2/6").await?;
    fs::write(studio.dir.path().join("rpc.reject"), b"")?;
    let queued = studio.tool("render", order(TARGET, &["2/6"]), true).await?;
    let mcp = studio.finish(&queued["jobId"], 10).await?;
    assert_eq!(mcp["state"]["kind"], "failed");
    assert_eq!(mcp["state"]["code"], "engineRejected");
    assert!(mcp["state"]["reason"].to_string().contains("选件与视角"));
    let job_id = queued["jobId"].as_str().ok_or("job id")?;
    let (status, bytes) = studio
        .request(Method::GET, &format!("/api/renders/{job_id}"), None, false)
        .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(serde_json::from_slice::<Value>(&bytes)?, mcp);
    let content = bytes
        .iter()
        .copied()
        .chain(serde_json::to_vec(&studio.events()?)?)
        .collect::<Vec<_>>();
    let observed = String::from_utf8_lossy(&content);
    assert!(
        !observed.contains(DIAGNOSTIC_ORIGIN_FIXTURE)
            && !observed.contains(DIAGNOSTIC_DETAIL_FIXTURE)
    );
    assert_eq!(
        studio.api(&format!("pages/{TARGET}/drafts"), None).await?,
        json!([])
    );
    assert_eq!(
        studio.api(&format!("pages/{TARGET}"), None).await?["panels"],
        json!([])
    );
    Ok(())
}

#[tokio::test]
async fn retry_cannot_publish_a_png_from_a_disconnected_renderer() -> Result {
    let studio = Studio::new(None)?;
    studio.recipe(TARGET, 2).await?;
    studio.confirm_focus(TARGET, "2/6").await?;
    let args = order(TARGET, &["2/6"]);
    let first_page = studio.api(&format!("pages/{TARGET}"), None).await?;
    let shot_path = || -> Result<PathBuf> {
        let args = last_screenshot_request(studio.dir.path())?;
        Ok(PathBuf::from(args["path"].as_str().ok_or("path")?))
    };
    let interrupted = studio.dir.path().join("rpc.partial");
    fs::write(&interrupted, b"")?;
    let first = studio.tool("render", args.clone(), true).await?;
    assert_eq!(
        studio.finish(&first["jobId"], 10).await?["state"]["code"],
        "engineUnavailable"
    );
    let interrupted_output = shot_path()?;
    fs::remove_file(interrupted)?;

    // 新会话确认了截图调用，但尚未写新图片；绝不能借用上次留下的文件。
    let missing = studio.dir.path().join("rpc.empty");
    fs::write(&missing, b"")?;
    let mut retry = args.clone();
    retry["order"]["direction"] = json!("right");
    let second = studio.tool("render", retry.clone(), true).await?;
    assert_ne!(first["jobId"], second["jobId"]);
    let outcome = studio.finish(&second["jobId"], 10).await?;
    assert_eq!(outcome["state"]["kind"], "failed", "{outcome}");
    assert_eq!(outcome["state"]["code"], "engineRejected", "{outcome}");
    let missing_output = shot_path()?;
    assert_ne!(interrupted_output, missing_output);
    assert!(!interrupted_output.exists());
    assert!(!missing_output.exists());
    assert_eq!(
        studio.api(&format!("pages/{TARGET}"), None).await?,
        first_page
    );
    assert_eq!(
        studio.api(&format!("pages/{TARGET}/drafts"), None).await?,
        json!([])
    );
    let uri = format!("/api/renders/{}", second["jobId"].as_str().ok_or("job ID")?);
    let (status, bytes) = studio.request(Method::GET, &uri, None, false).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(serde_json::from_slice::<Value>(&bytes)?, outcome);

    fs::remove_file(missing)?;
    let fresh = studio.tool("render", retry, true).await?;
    assert_ne!(fresh["jobId"], second["jobId"]);
    assert_eq!(
        studio.finish(&fresh["jobId"], 10).await?["state"]["kind"],
        "done"
    );
    let fresh_output = shot_path()?;
    assert_ne!(missing_output, fresh_output);
    assert!(!fresh_output.exists());
    let page = studio.api(&format!("pages/{TARGET}"), None).await?;
    assert_eq!(page["panels"][0]["id"], PANEL);
    let generated = studio.tool("generate", json!({}), true).await?;
    assert_eq!(generated["gate"], "draft");
    let workbook = studio.download(&generated["revision"]).await?;
    assert_workbook(
        &workbook,
        &peer_screenshot(&last_screenshot_request(studio.dir.path())?)?,
        &page["panels"][0]["rect"],
        true,
    )?;
    Ok(())
}

#[tokio::test]
async fn corrupt_cad_screenshot_cannot_be_published_or_embedded() -> Result {
    let studio = Studio::new(None)?;
    studio.recipe(TARGET, 2).await?;
    studio.confirm_focus(TARGET, "2/6").await?;
    let args = order(TARGET, &["2/6"]);
    let page = format!("pages/{TARGET}");
    let before = studio.api(&page, None).await?;
    let damage = studio.dir.path().join("rpc.damage");
    for kind in ["truncated", "crc"] {
        fs::write(&damage, kind)?;
        let queued = studio.tool("render", args.clone(), true).await?;
        let outcome = studio.finish(&queued["jobId"], 10).await?;
        if kind == "truncated" && outcome["state"]["kind"] == "done" {
            let bad = peer_screenshot(&last_screenshot_request(studio.dir.path())?)?;
            let generated = studio.tool("generate", json!({}), true).await?;
            let xlsx = studio.download(&generated["revision"]).await?;
            let rect = &studio.api(&page, None).await?["panels"][0]["rect"];
            // 基线应能复现真正写入了坏 PNG，而不只是作业标签错误。
            assert_workbook(&xlsx, &bad[..bad.len() - 6], rect, true)?;
        }
        assert_eq!(
            outcome["state"]["code"], "engineRejected",
            "{kind}: {outcome}"
        );
        assert_eq!(studio.api(&page, None).await?, before);
        assert_eq!(
            studio.api(&format!("{page}/drafts"), None).await?,
            json!([])
        );
    }
    fs::remove_file(damage)?;
    let queued = studio.tool("render", args, true).await?;
    assert_eq!(
        studio.finish(&queued["jobId"], 10).await?["state"]["kind"],
        "done"
    );
    let generated = studio.tool("generate", json!({}), true).await?;
    let workbook = studio.download(&generated["revision"]).await?;
    let rect = &studio.api(&page, None).await?["panels"][0]["rect"];
    let png = peer_screenshot(&last_screenshot_request(studio.dir.path())?)?;
    assert_workbook(&workbook, &png, rect, true)?;
    assert_eq!(generated["gate"], "draft");
    Ok(())
}

#[tokio::test]
async fn cancelled_render_leaves_no_panel_and_records_a_terminal_job() -> Result {
    let studio = Studio::new(None)?;
    studio.recipe(TARGET, 2).await?;
    studio.confirm_focus(TARGET, "2/6").await?;
    let hold = studio.dir.path().join("rpc.hold");
    fs::write(&hold, b"")?;
    let queued = studio.tool("render", order(TARGET, &["2/6"]), true).await?;
    tokio::time::timeout(Duration::from_secs(8), async {
        while !studio.dir.path().join("rpc.entered").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    let id = queued["jobId"].as_str().ok_or("job id")?;
    let (status, _) = studio
        .request(Method::DELETE, &format!("/api/renders/{id}"), None, false)
        .await?;
    assert_eq!(status, StatusCode::OK);
    fs::remove_file(hold)?;
    assert_eq!(
        studio.job_events(id).await?,
        [(0, 1, JobState::Running), (0, 1, JobState::Cancelled)]
    );
    assert_eq!(
        studio.api(&format!("pages/{TARGET}"), None).await?["panels"],
        json!([])
    );
    let studio = studio.reopen()?;
    let fresh = studio.tool("render", order(TARGET, &["2/6"]), true).await?;
    assert_ne!(fresh["jobId"], id);
    let (status, _) = studio
        .request(Method::DELETE, &format!("/api/renders/{id}"), None, false)
        .await?;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        studio.finish(&fresh["jobId"], 10).await?["state"]["kind"],
        "done"
    );
    Ok(())
}

#[tokio::test]
async fn cad_group_clusters_multi_bom_composite_copies_and_isolated_preview_renders_without_context()
-> Result {
    let studio = Studio::new(None)?;
    // 构造一个拍平装配：底板(1/1) 上装有两套同款复合结构（各含支架 + 衬套 + 螺钉），
    // 其中第二套的螺钉(1/7)在 STEP 中未匹配 BOM，用来验证 extraNeighbors 发现未匹配件。
    let components = json!({"components": [
        {"id": 1, "name": "Root", "parent": null, "bodies": [], "children": [
            {"id": 1, "component": 10, "name": "Chassis:1"},
            {"id": 2, "component": 20, "name": "BracketA:1"},
            {"id": 3, "component": 30, "name": "BushingA:1"},
            {"id": 4, "component": 40, "name": "ScrewA:1"},
            {"id": 5, "component": 20, "name": "BracketB:2"},
            {"id": 6, "component": 30, "name": "BushingB:2"},
            {"id": 7, "component": 50, "name": "UnknownPart:1"}
        ]},
        {"id": 10, "name": "CHASSIS", "parent": 1, "bodies": ["ChassisBody"], "children": []},
        {"id": 20, "name": "BR-200", "parent": 1, "bodies": ["BracketBody"], "children": []},
        {"id": 30, "name": "BS-300", "parent": 1, "bodies": ["BushingBody"], "children": []},
        {"id": 40, "name": "SC-400", "parent": 1, "bodies": ["ScrewBody"], "children": []},
        {"id": 50, "name": "PART_99", "parent": 1, "bodies": ["ExtraScrewBody"], "children": []}
    ]});
    let prop = |path: Value, name: &str, body: &str, comp: u64, x: f64| {
        let occ = path
            .as_array()
            .and_then(|a| a.last())
            .and_then(Value::as_u64)
            .unwrap_or_default();
        json!({
            "name": name,
            "coordinate_frame": "world",
            "occurrence": occ,
            "path": path,
            "body_count": 1,
            "bodies": [{"name": body, "component": comp, "path": path, "bbox": {"min": [x, 0.0, 0.0], "max": [x + 4.0, 4.0, 4.0]}}]
        })
    };
    let scene = json!({
        "components": components,
        "properties": {
            "1": prop(json!([1]), "Chassis:1", "ChassisBody", 10, -50.0),
            "2": prop(json!([2]), "BracketA:1", "BracketBody", 20, 0.0),
            "3": prop(json!([3]), "BushingA:1", "BushingBody", 30, 2.0),
            "4": prop(json!([4]), "ScrewA:1", "ScrewBody", 40, 2.0),
            "5": prop(json!([5]), "BracketB:2", "BracketBody (BracketB:2)", 20, 100.0),
            "6": prop(json!([6]), "BushingB:2", "BushingBody (BushingB:2)", 30, 102.0),
            "7": prop(json!([7]), "UnknownPart:1", "ExtraScrewBody", 50, 102.0)
        },
        "clearance": {
            "overlaps": [
                {"body_a": "BracketBody", "body_b": "BushingBody"},
                {"body_a": "BracketBody (BracketB:2)", "body_b": "BushingBody (BushingB:2)"},
                {"body_a": "BracketBody", "body_b": "ChassisBody"},
                {"body_a": "BracketBody (BracketB:2)", "body_b": "ChassisBody"}
            ],
            "near": [
                {"body_a": "BushingBody (BushingB:2)", "body_b": "ExtraScrewBody", "distance": 0.2}
            ],
            "pairs": [
                {"a": "BracketBody", "b": "BushingBody", "distance_mm": 0.0},
                {"a": "BushingBody (BushingB:2)", "b": "ExtraScrewBody", "distance_mm": 0.2}
            ]
        },
        "hole_stacks": {
            "stacks": [
                {
                    "axis": [0.0, 0.0, 1.0],
                    "start": [2.0, 2.0, 0.0],
                    "end": [2.0, 2.0, 4.0],
                    "grip_mm": 4.0,
                    "layers": [
                        {"body": "BracketBody", "d_mm": 3.2, "t": [0.0, 2.0]},
                        {"body": "ScrewBody", "d_mm": 3.0, "t": [0.0, 4.0]}
                    ]
                },
                {
                    "axis": [1.0, 0.0, 0.0],
                    "start": [0.0, 2.0, 2.0],
                    "end": [104.0, 2.0, 2.0],
                    "grip_mm": 104.0,
                    "layers": [
                        {"body": "BracketBody", "d_mm": 5.0, "t": [0.0, 4.0]},
                        {"body": "ChassisBody", "d_mm": 5.0, "t": [4.0, 100.0]},
                        {"body": "BracketBody (BracketB:2)", "d_mm": 5.0, "t": [100.0, 104.0]}
                    ]
                }
            ],
            "lone": [],
            "unchecked": []
        }
    });
    fs::write(
        studio.dir.path().join("rpc.scene"),
        serde_json::to_vec(&scene)?,
    )?;

    // 改写归档 ingest.json 里的 BOM 行与匹配结果
    let store = Store::open(studio.dir.path().join("studio"))?;
    let ingest_path = store.project_file(PROJECT, "ingest.json")?;
    let mut archive: Value = serde_json::from_slice(&fs::read(&ingest_path)?)?;
    let bom_line = |row: u32, seq: &str, parent: Option<&str>, name: &str, dwg: &str| {
        json!({
            "row": row,
            "sequence": seq,
            "parentSequence": parent,
            "partNo": format!("P-{row}"),
            "drawingNo": dwg,
            "name": name,
            "quantity": {"kind": "count", "value": 2},
            "qtyProduct": {"kind": "count", "value": 2},
            "unit": "件",
            "keyMaterial": false,
            "source": {"kind": "bom", "reference": format!("第 {row} 行")}
        })
    };
    let cand = |occ: &str, name: &str, dwg: &str| {
        json!({
            "occurrenceId": occ,
            "path": [name],
            "component": dwg,
            "bodyCount": 1,
            "subtreeBodyCount": 1,
            "basis": {"kind": "drawing", "drawingNo": dwg, "needsConfirmation": false},
            "rank": 1
        })
    };
    archive["bom"] = json!([
        bom_line(10, "1", None, "支架组件", "ASM-100"),
        bom_line(11, "1.1", Some("1"), "支架", "BR-200"),
        bom_line(12, "1.2", Some("1"), "衬套", "BS-300"),
        bom_line(13, "1.3", Some("1"), "螺钉", "SC-400")
    ]);
    archive["matches"] = json!({
        "lines": [
            {"row": 10, "candidates": []},
            {"row": 11, "candidates": [cand("2", "BracketA:1", "BR-200"), cand("5", "BracketB:2", "BR-200")]},
            {"row": 12, "candidates": [cand("3", "BushingA:1", "BS-300"), cand("6", "BushingB:2", "BS-300")]},
            {"row": 13, "candidates": [cand("4", "ScrewA:1", "SC-400")]}
        ],
        "unmatchedOccurrences": [
            {"occurrenceId": "1", "path": ["Chassis:1"], "componentName": "CHASSIS", "bodies": ["ChassisBody"], "subtreeBodyCount": 1},
            {"occurrenceId": "7", "path": ["UnknownPart:1"], "componentName": "PART_99", "bodies": ["ExtraScrewBody"], "subtreeBodyCount": 1}
        ]
    });
    fs::write(&ingest_path, serde_json::to_vec(&archive)?)?;

    // 传入父 BOM 行 10 并排除底板 "1"：自动展开子行 11/12/13，并聚出两套独立复合结构副本
    let grouped = studio
        .tool(
            "cad_group",
            json!({"bomRows": [10], "exclude": ["1"], "contactTolMm": 0.5}),
            true,
        )
        .await?;
    assert_eq!(grouped["mode"], "bomRows");
    assert_eq!(grouped["resolvedBomRows"], json!([10, 11, 12, 13]));
    assert_eq!(grouped["expandedParentRows"], json!([10]));
    let items = grouped["items"].as_array().ok_or("groups")?;
    assert_eq!(
        items.len(),
        2,
        "排除底板后两套同款复合结构应拆成 2 个独立组: {grouped}"
    );

    // 第一套（3 件：支架+衬套+螺钉，其中螺钉经 hole_stacks 连入）排在前面；
    // 已展开为子行的父容器行 10 不再计为缺失行。
    assert_eq!(items[0]["memberCount"], 3);
    assert_eq!(items[0]["coverage"]["missingRows"], json!([]));
    assert_eq!(items[0]["coverage"]["complete"], true);

    // 第二套（2 件：支架+衬套）缺螺钉行 13，但在 extraNeighbors 里抓出未匹配件 "7"
    assert_eq!(items[1]["memberCount"], 2);
    assert_eq!(items[1]["coverage"]["missingRows"], json!([13]));
    assert_eq!(items[1]["coverage"]["complete"], false);
    assert_eq!(items[1]["extraNeighbors"][0]["occurrence"], "7");
    assert_eq!(items[1]["extraNeighbors"][0]["matchBasis"], "unmatched");

    // 直接原样复用第一套的 isolatedPreviewReuse 调 cad_preview（不手动补字段），验证纯隔离无背景渲染
    let preview = studio
        .tool(
            "cad_preview",
            items[0]["isolatedPreviewReuse"].clone(),
            true,
        )
        .await?;
    assert_eq!(preview["isolated"], true);
    assert_eq!(preview["hasContext"], false);
    assert_eq!(preview["reuse"]["context"], json!([]));
    assert_eq!(preview["focus"].as_array().map(Vec::len), Some(3));

    // 同时验证去重后的成员 links 没有因 SolidCraft 同时返回 overlaps 与 pairs 而重复
    let bracket_member = items[0]["members"]
        .as_array()
        .ok_or("members")?
        .iter()
        .find(|m| m["occurrence"] == "2")
        .ok_or("member 2")?;
    let bracket_links = bracket_member["links"].as_array().ok_or("links")?;
    assert_eq!(
        bracket_links.len(),
        2,
        "BracketA 应只连 BushingA(overlap) 与 ScrewA(holeStack)，不出现重复边: {bracket_links:?}"
    );

    // 验证 seed 模式按 against 契约做 2 跳物理扩展（5 -> 6 -> 7），且不越过被排除的底板 1
    let seeded = studio
        .tool(
            "cad_group",
            json!({"seed": "5", "hops": 2, "exclude": ["1"], "contactTolMm": 0.5}),
            true,
        )
        .await?;
    assert_eq!(seeded["mode"], "seed");
    let seed_items = seeded["items"].as_array().ok_or("seed items")?;
    assert_eq!(seed_items.len(), 1);
    let seed_occs: Vec<&str> = seed_items[0]["members"]
        .as_array()
        .ok_or("seed members")?
        .iter()
        .filter_map(|m| m["occurrence"].as_str())
        .collect();
    assert_eq!(
        seed_occs,
        vec!["5", "6", "7"],
        "从 5 出发 2 跳应纳入 6 与未匹配件 7，且排除底板 1: {seeded}"
    );
    Ok(())
}

#[tokio::test]
async fn reordered_same_name_focus_keeps_callouts_on_each_occurrence() -> Result {
    check_stable_occurrence_callouts(Studio::new(None)?, ["2/6", "3/6"]).await
}

#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI、Vulkan 和公开双圆柱测试原件"]
async fn native_occurrences_keep_callouts_when_reordered_or_selected_alone() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    check_stable_occurrence_callouts(Studio::new(Some((&exe, &step)))?, ["2/4", "2/5"]).await
}

async fn check_stable_occurrence_callouts(studio: Studio, [a, b]: [&str; 2]) -> Result {
    studio.recipe(TARGET, 2).await?;
    let store = Store::open(studio.dir.path().join("studio"))?;
    let (_, input) = store.step_source(PROJECT)?;
    let redundant = [a.to_owned(), format!("0{a}")];
    let mut manual = json!({"slot": SLOT, "side":"front", "purpose":"localAssembly",
        "intent":"人工核对装配面"});
    manual["focus"] = json!(
        redundant
            .iter()
            .map(|path| json!({"occurrence":path}))
            .collect::<Vec<_>>()
    );
    let (status, body) = studio
        .request(
            Method::POST,
            &format!("/api/projects/{PROJECT}/pages/{TARGET}/views"),
            Some(&manual),
            false,
        )
        .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(String::from_utf8_lossy(&body).contains("标注一次"));
    let render = async |focus: &[&str]| -> Result<BTreeMap<String, String>> {
        if let [occurrence] = focus {
            studio.confirm_focus(TARGET, occurrence).await?;
        }
        let mut request = order(TARGET, &[]);
        request["order"]["focus"] = json!(
            focus
                .iter()
                .map(|path| json!({
                    "occurrence": path, "label": "同名零件"
                }))
                .collect::<Vec<_>>()
        );
        request["order"]["direction"] = json!("top");
        let receipt = studio.tool("render", request, true).await?;
        assert_eq!(
            studio.finish(&receipt["jobId"], 60).await?["state"]["kind"],
            "done"
        );
        let (status, project) = studio
            .request(
                Method::GET,
                &format!("/api/projects/{PROJECT}"),
                None,
                false,
            )
            .await?;
        assert_eq!(status, StatusCode::OK);
        let project: Value = serde_json::from_slice(&project)?;
        let anchors = project["views"][0]["anchors"].as_array().ok_or("anchors")?;
        let got: BTreeMap<String, String> = anchors
            .iter()
            .map(|anchor| -> Result<_> {
                Ok((
                    anchor["occurrencePath"]
                        .as_str()
                        .ok_or("occurrence path")?
                        .into(),
                    anchor["id"].as_str().ok_or("anchor ID")?.into(),
                ))
            })
            .collect::<Result<_>>()?;
        let page = studio.api(&format!("pages/{TARGET}"), None).await?;
        let callouts = page["callouts"].as_array().ok_or("callouts")?;
        assert_eq!(callouts.len(), focus.len());
        let saved = studio
            .tool(
                "render_targets",
                json!({"pageId": TARGET, "slot": SLOT}),
                true,
            )
            .await?;
        let cad = &saved["cad"];
        assert_eq!(cad["image"], page["panels"][0]["image"]);
        assert_eq!(cad["direction"], "top");
        let recipe = &project["views"][0]["source"]["recipe"];
        assert_eq!(cad["resolution"], recipe["resolution"]);
        let camera = serde_json::from_value(recipe["camera"].clone())?;
        let size = serde_json::from_value(recipe["resolution"].clone())?;
        let items = cad["selectors"]["items"].as_array().ok_or("selectors")?;
        assert_eq!(items.len(), focus.len());
        for path in focus {
            let id = got.get(*path).ok_or("missing exact occurrence")?;
            let label = callouts
                .iter()
                .find(|c| c["id"] == id.as_str() && c["anchorId"] == id.as_str())
                .ok_or("missing anchored callout")?;
            let item = items
                .iter()
                .find(|s| s["occurrence"] == *path)
                .ok_or("missing selector")?;
            let anchor = anchors
                .iter()
                .find(|a| a["id"] == id.as_str())
                .ok_or("missing anchor")?;
            let point = serde_json::from_value(anchor["point"].clone())?;
            let pixel = sop_render::projected_pixel(&camera, size, point);
            assert!(pixel.is_some(), "标注锚点必须在画面内：{path}");
            assert_eq!(
                item["surfaceHit"],
                json!({"anchorId":id, "label":label["text"], "pixel":pixel})
            );
        }
        Ok(got)
    };
    let first = render(&[a, b]).await?;
    assert_ne!(first[a], first[b]);
    assert!(first.values().all(|id| id.contains(&input.sha256[..32])));
    let reversed = render(&[b, a]).await?;
    assert_eq!(reversed, first, "输入顺序不能交换同名件的标注身份");
    let only_b = render(&[b]).await?;
    assert_eq!(only_b[b], first[b], "子集不能把另一件的标注身份借来");
    let rev = studio.tool("generate", json!({}), true).await?;
    let xlsx = studio.download(&rev["revision"]).await?;
    let book = BookView::open(&xlsx)?;
    assert!(book.sheet(TARGET)?.shape(&first[b]).is_some());
    assert!(book.sheet(TARGET)?.shape(&first[a]).is_none());
    assert!(book.sheet(OTHER)?.shape(&first[b]).is_none());
    Ok(())
}

#[tokio::test]
async fn repeated_instances_reach_page_slot_draft_and_downloadable_workbook() -> Result {
    check_workflow(Studio::new(None)?, &["2/6", "3/6"], false, DraftEnd::Revert).await
}

#[tokio::test]
async fn reopened_studio_accepts_the_panel_without_rewriting_the_draft_revision() -> Result {
    check_workflow(
        Studio::new(None)?,
        &["2/6", "3/6"],
        false,
        DraftEnd::ConfirmAfterRestart,
    )
    .await
}

enum DraftEnd {
    Revert,
    ConfirmAfterRestart,
}

/// v0.53.0 上游 tests/step-conformance/cylinder_twice.step；不读取任意生产模型。
#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI、Vulkan 和公开双圆柱测试原件"]
async fn native_repeat_fixture_reaches_downloadable_workbook() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    check_workflow(
        Studio::new(Some((&exe, &step)))?,
        &["2/4", "2/5"],
        true,
        DraftEnd::ConfirmAfterRestart,
    )
    .await
}

#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI 与公开 cylinder_twice STEP"]
async fn native_agent_auto_callouts_distinguish_reviewed_same_name_paths() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870",
    );
    let studio = Studio::new(Some((&exe, &step)))?;
    studio.recipe(TARGET, 2).await?;
    studio.recipe(OTHER, 0).await?;
    let material = studio.targets(TARGET).await?["materials"]["items"][0].clone();
    assert_eq!(material["candidateCount"], 2);
    let candidates = studio
        .tool(
            "render_targets",
            json!({"pageId":TARGET,"materialSeq":material["seq"]}),
            true,
        )
        .await?;
    let paths = ["2/4", "2/5"]; // explicitly chosen; neither guess nor list index
    for path in paths {
        assert!(
            candidates["candidates"]["items"]
                .as_array()
                .ok_or("候选")?
                .iter()
                .any(|candidate| candidate["occurrence"] == path
                    && candidate["basis"] == "exactDrawing"),
            "{candidates}",
        );
    }
    let named = studio
        .tool("render", order(TARGET, &["cylinder_twice"]), false)
        .await?;
    assert!(
        named
            .as_str()
            .is_some_and(|message| message.contains("实例路径")),
        "{named}"
    );
    assert_eq!(
        studio.api(&format!("pages/{TARGET}"), None).await?["panels"],
        json!([])
    );
    let other = studio.api(&format!("pages/{OTHER}"), None).await?;
    for (paths, manual) in [
        (paths, false),
        (["2/5", "2/4"], false),
        (["2/5", "2/4"], true),
    ] {
        let mut render = order(TARGET, &paths);
        if manual {
            render["order"]["focus"][0]["label"] = json!("cylinder_twice");
        }
        let queued = studio.tool("render", render, true).await?;
        assert_eq!(
            studio.finish(&queued["jobId"], 40).await?["state"]["kind"],
            "done"
        );
        let page = studio.api(&format!("pages/{TARGET}"), None).await?;
        let (status, bytes) = studio
            .request(
                Method::GET,
                &format!("/api/projects/{PROJECT}"),
                None,
                false,
            )
            .await?;
        assert_eq!(status, StatusCode::OK);
        let project: Value = serde_json::from_slice(&bytes)?;
        let view = project["views"]
            .as_array()
            .ok_or("项目视图")?
            .iter()
            .find(|view| view["id"] == PANEL)
            .ok_or("工序视图")?;
        let callouts = page["callouts"].as_array().ok_or("工序标注")?;
        assert_eq!(callouts.len(), 2);
        for path in paths {
            let anchor = view["anchors"]
                .as_array()
                .ok_or("原生锚点")?
                .iter()
                .find(|anchor| anchor["occurrencePath"] == path)
                .ok_or("未拾取选定实例")?;
            let label = callouts
                .iter()
                .find(|callout| callout["anchorId"] == anchor["id"])
                .ok_or("标注未连接到原生锚点")?;
            let expected = match (path, manual) {
                ("2/4", false) | ("2/5", true) => "cylinder_twice",
                ("2/5", false) => "cylinder_twice (2)",
                ("2/4", true) => "[2/4] cylinder_twice",
                _ => return Err("未预期的实例路径".into()),
            };
            assert_eq!(label["panelId"], PANEL);
            assert_eq!(label["text"], expected);
        }
        let image = page["panels"][0]["image"].as_str().ok_or("图片")?;
        let (status, png) = studio
            .request(
                Method::GET,
                &format!("/api/projects/{PROJECT}/files/{image}"),
                None,
                false,
            )
            .await?;
        assert_eq!(status, StatusCode::OK);
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(studio.api(&format!("pages/{OTHER}"), None).await?, other);
    }
    Ok(())
}

#[test]
fn legacy_bom_reads_other_material_sheets_apart_from_the_production_sheet() -> Result {
    let legacy = Path::new(LEGACY_BOM);
    let legacy_bytes = fs::read(legacy)?;
    assert!(legacy_bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"));
    let book = sop_ingest::read_bom(legacy)?;
    let [line] = book.lines.as_slice() else {
        return Err("生产物料清单只有一条物料，其他物料表不能并入".into());
    };
    let others: Vec<_> = book
        .sheets
        .iter()
        .map(|sheet| {
            let parts: Vec<_> = sheet
                .lines
                .iter()
                .map(|line| (line.part_no.as_str(), line.source.reference.as_str()))
                .collect();
            (sheet.name.as_str(), parts, sheet.error.as_deref())
        })
        .collect();
    assert_eq!(
        others,
        [
            ("PCBA", vec![("PCB-TEST", "PCBA第2行")], None),
            ("调试物料", vec![("TUNE-TEST", "调试物料第2行")], None),
        ],
        "封面和修订记录没有物料表头，PCBA 与调试物料单独读出"
    );
    assert_eq!(line.part_no, "PART-1");
    assert_eq!(line.drawing_no.as_deref(), Some("cylinder_twice"));
    assert_eq!(line.position.as_deref(), Some("P01,P02"));
    assert_eq!(line.quantity, Some(Quantity::Count { value: 2 }));
    assert_eq!(line.row, 2);

    let dir = TempDir::new()?;
    let scan_dir = dir.path().join("scan");
    fs::create_dir(&scan_dir)?;
    fs::copy(legacy, scan_dir.join("legacy-bom.xls"))?;
    let mut scan_db = Store::open(dir.path().join("scan-state"))?;
    let folder = scan_db.open_folder(scan_dir.to_str().ok_or("scan folder")?)?;
    let scanned = scan_folder(
        &scan_db.folder_snapshot(&folder.id)?,
        &FolderCache::default(),
    )?;
    let source = scanned
        .files
        .iter()
        .find(|file| file.path == "legacy-bom.xls")
        .ok_or("缺少旧版 BOM 原件")?;
    assert_eq!(source.recognized, [FileRole::Bom]);
    Ok(())
}

fn studio_with_legacy_bom(exe: &Path, source: &Path) -> Result<Studio> {
    sample::assert_solidcraft_pin(exe)?;
    let dir = TempDir::new()?;
    let step = dir.path().join("controlled.step");
    let route = dir.path().join("route.csv");
    let bom = Path::new(LEGACY_BOM);
    fs::copy(source, &step)?;
    fs::write(
        &route,
        "工序路线表\n工序号,工序名称,关键工序\nA01,来料检验,否\nA02,装配支架,是\n",
    )?;
    let tree = SolidCraft::new(exe).assembly(&step, &dir.path().join("cad-cache"))?;
    let draft = import_project(
        ProjectMeta {
            id: PROJECT.into(),
            name: "合成装配".into(),
            model: String::new(),
            revision: "1".into(),
        },
        &route,
        bom,
        &tree,
        &[],
    )?;
    let files = [
        SourceFile {
            name: "route.csv",
            path: &route,
        },
        SourceFile {
            name: "legacy-bom.xls",
            path: bom,
        },
        SourceFile {
            name: "controlled.step",
            path: &step,
        },
    ];
    let mut store = Store::open(dir.path().join("studio"))?;
    store.create_project(draft, &files, Some(2), None)?;
    let mut library = store.library()?;
    library.layouts[0].map.panel_slots = vec!["O4:AD14".into(), "O15:AD26".into()];
    store.put_library(&library)?;
    drop(store);
    Studio::open(dir, exe.to_owned(), None)
}

/// 双圆柱公开样本、合成工序和真实 BIFF8 物料工作簿；不依赖私有生产资料。
#[tokio::test]
#[ignore = "由 scripts/check-cad-workbook.mjs 提供固定版本 SolidCraft 和公开 STEP"]
async fn native_legacy_bom_reaches_its_exact_operation_and_workbook_slot() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    let legacy = Path::new(LEGACY_BOM);
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    let studio = studio_with_legacy_bom(&exe, &step)?;
    let store = Store::open(studio.dir.path().join("studio"))?;
    let archived = store.ingest_record(PROJECT)?;
    let book = sop_ingest::read_bom(legacy)?;
    assert_eq!(archived.bom, book.lines);
    assert_eq!(archived.bom_sheets, book.sheets);
    let bom_hash = sop_ingest::file_sha256(legacy)?;
    assert!(archived.sources.iter().any(|file| file.sha256 == bom_hash));
    assert_eq!(
        studio.targets(TARGET).await?["materials"]["total"],
        0,
        "不自动分料"
    );
    studio.recipe(TARGET, 2).await?;
    studio.confirm_focus(TARGET, "2/5").await?;
    let untouched = studio.api(&format!("pages/{OTHER}"), None).await?;
    assert_eq!(
        studio.api(&format!("pages/{TARGET}/drafts"), None).await?,
        json!([])
    );
    let mut detail = order(TARGET, &["2/5"]);
    detail["order"]["style"] = json!("whiteModel");
    detail["order"]["direction"] = json!("top");
    let queued = studio.tool("render", detail, true).await?;
    let job = studio.finish(&queued["jobId"], 120).await?;
    assert_eq!(job["state"]["kind"], "done", "{job}");

    let page = studio.api(&format!("pages/{TARGET}"), None).await?;
    let panels = page["panels"].as_array().ok_or("工序图位")?;
    assert_eq!(panels.len(), 1);
    assert_eq!(panels[0]["id"], PANEL);
    let (status, project) = studio
        .request(
            Method::GET,
            &format!("/api/projects/{PROJECT}"),
            None,
            false,
        )
        .await?;
    assert_eq!(status, StatusCode::OK);
    let project: Value = serde_json::from_slice(&project)?;
    let views = project["views"].as_array().ok_or("工序视图")?;
    assert_eq!(views.len(), 1);
    assert_eq!(
        views[0]["source"]["recipe"]["selectors"],
        json!([{"occurrencePath":"2/5","role":"focus"}])
    );
    assert_eq!(views[0]["anchors"][0]["occurrencePath"], "2/5");

    let image = panels[0]["image"].as_str().ok_or("工序配图")?;
    let (status, png) = studio
        .request(
            Method::GET,
            &format!("/api/projects/{PROJECT}/files/{image}"),
            None,
            false,
        )
        .await?;
    assert_eq!(status, StatusCode::OK);
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n") && png.len() > 1024);
    assert_eq!(
        studio.api(&format!("pages/{OTHER}"), None).await?,
        untouched
    );

    let generated = studio.tool("generate", json!({}), true).await?;
    assert_eq!(generated["gate"], "draft");
    let workbook = studio.download(&generated["revision"]).await?;
    assert_workbook(&workbook, &png, &panels[0]["rect"], true)?;
    let number = u32::try_from(generated["revision"].as_u64().ok_or("修订号")?)?;
    assert_eq!(
        store.revision(PROJECT, number)?.file.sha256,
        sha256_hex(&workbook)
    );
    Ok(())
}

#[tokio::test]
async fn white_model_fixed_view_isolates_the_chosen_occurrence() -> Result {
    let studio = Studio::new(None)?;
    studio.recipe(TARGET, 2).await?;
    let mut detail = order(TARGET, &["3/6"]);
    detail["order"]["style"] = json!("whiteModel");
    detail["order"]["direction"] = json!("top");
    // 白模和固定机位只用于局部图，整机概览在排队前就被拒。
    let mut overview = detail.clone();
    overview["order"]["purpose"] = json!("overview");
    studio.confirm_focus(TARGET, "3/6").await?;
    let rejected = studio.tool("render", overview, false).await?;
    assert!(
        rejected
            .as_str()
            .is_some_and(|message| message.contains("仅适用于局部图"))
    );
    assert!(!studio.dir.path().join("rpc.jsonl").exists());
    assert_eq!(
        studio.api(&format!("pages/{TARGET}/drafts"), None).await?,
        json!([])
    );
    let queued = studio.tool("render", detail, true).await?;
    let job = studio.finish(&queued["jobId"], 10).await?;
    assert_eq!(job["state"]["kind"], "done", "{job}");
    let trace = fs::read_to_string(studio.dir.path().join("rpc.jsonl"))?;
    let calls: Vec<Value> = trace
        .lines()
        .map(serde_json::from_str)
        .collect::<std::result::Result<_, _>>()?;
    let change = |i: &'static str| {
        calls
            .iter()
            .filter(move |v| v["params"]["arguments"]["id"] == i)
    };
    let isolate = change("browser.visibility")
        .find(|v| v["params"]["arguments"]["params"]["isolate"] == true)
        .ok_or("isolate step")?;
    assert_eq!(
        isolate["params"]["arguments"]["params"]["paths"],
        json!([[3, 6]])
    );
    let applied = change("appearance.assign")
        .find(|v| v["params"]["arguments"]["params"]["color"].is_string())
        .ok_or("neutral color")?;
    assert_eq!(applied["params"]["arguments"]["params"]["color"], "#ECEFF3");
    assert!(
        change("appearance.assign").any(|v| v["params"]["arguments"]["params"]["color"].is_null())
    );
    let pick = change("view.pick").next().ok_or("probe")?;
    assert_eq!(
        pick["params"]["arguments"]["params"]["rays"][0]["dir"][2],
        -1.0
    );
    Ok(())
}

#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI、Vulkan 和公开双圆柱测试原件"]
async fn native_white_model_presets_isolate_one_repeat_and_export_exact_slot() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    let controlled_hash = "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870";
    assert_eq!(sop_ingest::file_sha256(&step)?, controlled_hash);
    let studio = Studio::new(Some((&exe, &step)))?;
    studio.recipe(TARGET, 2).await?;
    studio.confirm_focus(TARGET, "2/5").await?;
    let untouched = studio.api(&format!("pages/{OTHER}"), None).await?;
    let mut photos: Vec<Vec<u8>> = Vec::new();
    let presets = [
        ("isometric", "front", [-1.0, -1.0, 1.0]),
        ("front", "front", [0.0, -1.0, 0.0]),
        ("top", "front", [0.0, 0.0, 1.0]),
        ("right", "front", [1.0, 0.0, 0.0]),
        ("top", "back", [0.0, 0.0, -1.0]),
    ];
    for (direction, opposite, eye_delta) in presets {
        let mut detail = order(TARGET, &["2/5"]);
        detail["order"]["style"] = json!("whiteModel");
        detail["order"]["direction"] = json!(direction);
        detail["order"]["side"] = json!(opposite);
        let queued = studio.tool("render", detail, true).await?;
        let job = studio.finish(&queued["jobId"], 120).await?;
        assert_eq!(job["state"]["kind"], "done", "{job}");
        let page = studio.api(&format!("pages/{TARGET}"), None).await?;
        assert_eq!(page["panels"].as_array().ok_or("panels")?.len(), 1);
        let panel = &page["panels"][0];
        assert_eq!(panel["id"], PANEL);
        let (status, bytes) = studio
            .request(
                Method::GET,
                &format!("/api/projects/{PROJECT}"),
                None,
                false,
            )
            .await?;
        assert_eq!(status, StatusCode::OK);
        let project: Value = serde_json::from_slice(&bytes)?;
        let view = &project["views"][0];
        let recipe = &view["source"]["recipe"];
        assert_eq!(recipe["style"], "whiteModel");
        assert_eq!(recipe["direction"], direction);
        assert_eq!(recipe["side"], opposite);
        assert_eq!(
            recipe["selectors"],
            json!([{"occurrencePath":"2/5","role":"focus"}])
        );
        assert_eq!(
            view["anchors"].as_array().ok_or("anchors")?.len(),
            1,
            "{job}"
        );
        assert_eq!(view["anchors"][0]["occurrencePath"], "2/5");
        let saved = studio
            .tool(
                "render_targets",
                json!({"pageId": TARGET, "slot": SLOT}),
                true,
            )
            .await?;
        let cad = &saved["cad"];
        assert_eq!(cad["image"], panel["image"]);
        assert_eq!(cad["resolution"], recipe["resolution"]);
        assert_eq!(cad["style"], "whiteModel");
        assert_eq!(cad["direction"], direction);
        assert_eq!(cad["side"], opposite);
        let selected = &cad["selectors"]["items"][0];
        assert_eq!(selected["occurrence"], "2/5");
        assert_eq!(selected["surfaceHit"]["anchorId"], view["anchors"][0]["id"]);
        assert_eq!(selected["surfaceHit"]["label"], "cylinder_twice (2)");
        let camera = &recipe["camera"];
        assert_eq!(camera["projection"], "orthographic");
        for (i, axis) in eye_delta.into_iter().enumerate() {
            let d = camera["eye"][i].as_f64().ok_or("eye")?
                - camera["target"][i].as_f64().ok_or("target")?;
            assert!(
                if axis == 0.0 {
                    d.abs() < 1e-7
                } else {
                    d * axis > 0.0
                },
                "{camera}"
            );
        }
        if direction == "top" {
            assert_eq!(camera["up"][1], 1.0);
        }
        let path = panel["image"].as_str().ok_or("panel image")?;
        let (status, image) = studio
            .request(
                Method::GET,
                &format!("/api/projects/{PROJECT}/files/{path}"),
                None,
                false,
            )
            .await?;
        assert_eq!(status, StatusCode::OK);
        assert!(image.starts_with(b"\x89PNG\r\n\x1a\n") && image.len() > 1024);
        if let Some(dir) = std::env::var_os("SOP_TEST_WHITE_PREVIEWS") {
            fs::write(
                PathBuf::from(dir).join(format!("{direction}-{opposite}.png")),
                &image,
            )?;
        }
        if direction == "right" {
            let generated = studio.tool("generate", json!({}), true).await?;
            let workbook = studio.download(&generated["revision"]).await?;
            assert_workbook(&workbook, &image, &panel["rect"], true)?;
            assert_eq!(generated["gate"], "draft");
        }
        photos.push(image);
    }
    assert_ne!(
        photos[2], photos[3],
        "top/right cannot be the same screenshot"
    );
    assert_eq!(
        studio.api(&format!("pages/{OTHER}"), None).await?,
        untouched
    );
    assert_eq!(sop_ingest::file_sha256(&step)?, controlled_hash);
    Ok(())
}

#[tokio::test]
async fn stopping_live_turn_unblocks_export_before_its_worker_returns() -> Result {
    check_stop_boundary(Studio::new(None)?, false).await
}

#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI、Vulkan 和公开双圆柱测试原件"]
async fn stopping_live_turn_cancels_a_native_solidcraft_job() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    check_stop_boundary(Studio::new(Some((&exe, &step)))?, true).await
}

async fn check_stop_boundary(studio: Studio, native: bool) -> Result {
    studio.recipe(TARGET, 2).await?;
    let Studio { app, exe, dir, .. } = studio;
    drop(app);

    let data = dir.path().join("studio");
    let root = dir.path().join("live-chat");
    fs::create_dir_all(&root)?;
    fs::write(
        root.join("chat-settings.json"),
        serde_json::to_vec(&json!({
            "providers":[{"id":"local","name":"合成测试","baseUrl":"http://127.0.0.1:1","apiKey":"fixture",
                "models":[{"id":"m","contextWindow":128000,"maxOutputTokens":8192,"vision":false}]}],
            "subAgents":0
        }))?,
    )?;
    let state =
        AppState::new(Store::open(&data)?, None, Some(exe.clone()))?.with_chat(ChatConfig::new(
            Arc::new(FakeLauncher::default()),
            root,
            "http://127.0.0.1:1".into(),
        ))?;
    let side = Store::open(&data)?;
    let model = ModelRef {
        provider_id: "local".into(),
        model: "m".into(),
    };
    let cid = side
        .create_conversation("停止出图", Some(PROJECT), ChatMode::Dispatch, model.clone())?
        .id;
    let hold = dir.path().join("rpc.hold");
    if !native {
        fs::write(&hold, b"")?;
    }
    let send = |message: String| UserMessage {
        text: message,
        mentions: vec![],
        focus: None,
        attachments: vec![],
    };
    let turn = state
        .send_message(
            &cid,
            send("!say 开始\n!hang".into()),
            ChatMode::Dispatch,
            model.clone(),
            false,
        )
        .await
        .map_err(|e| e.message)?;
    let mut live = Studio {
        app: state.router(),
        token: String::new(),
        conversation: cid.clone(),
        turn: turn.id.clone(),
        exe,
        dir,
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if live
                .events()?
                .iter()
                .any(|e| matches!(&e.body, EventBody::Reply { text } if text == "开始"))
            {
                return Result::Ok(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await??;
    // 通过实际 MCP 路由提交工作，模型替身负责 ACP 的停止确认。
    live.token = state.open_seat(&cid, "main", SeatRole::Main)?;
    let occurrence = if native { "2/5" } else { "2/6" };
    live.confirm_focus(TARGET, occurrence).await?;
    let queued = live
        .tool("render", order(TARGET, &[occurrence]), true)
        .await?;
    let id = queued["jobId"].as_str().ok_or("missing job id")?.to_owned();
    if native {
        // 进入这个阶段意味着真实 SolidCraft 已完成初始化、打开归档 STEP。
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let (code, bytes) = live
                    .request(Method::GET, &format!("/api/renders/{id}"), None, false)
                    .await?;
                assert_eq!(code, StatusCode::OK);
                let job: Value = serde_json::from_slice(&bytes)?;
                assert_eq!(job["state"]["kind"], "running", "{job}");
                if job["state"]["stage"] == "生成视图" {
                    return Result::Ok(());
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await??;
    } else {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !live.dir.path().join("rpc.entered").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
    }
    let blocked = live
        .request(
            Method::POST,
            &format!("/api/projects/{PROJECT}/generate"),
            Some(&json!({})),
            false,
        )
        .await?;
    assert_eq!(blocked.0, StatusCode::CONFLICT);
    state.stop_turn(&cid).await.map_err(|e| e.message)?;
    assert!(side.turn_stop_requested(&turn.id)?);
    let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"tasks","arguments":{}}});
    assert_eq!(
        live.request(Method::POST, &format!("/mcp/{cid}/main"), Some(&body), true)
            .await?
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (code, bytes) = live
        .request(Method::GET, &format!("/api/renders/{id}"), None, false)
        .await?;
    assert_eq!(code, StatusCode::OK);
    let cancelled: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(cancelled["state"]["code"], "turnStopped");
    // 导出不等 SolidCraft 的截图请求返回，也不会带入后来才计算完的新图。
    let revision = live.api("generate", Some(&json!({}))).await?;
    let page = live.api(&format!("pages/{TARGET}"), None).await?;
    let book = BookView::open(&live.download(&revision["number"]).await?)?;
    assert!(
        book.sheet(page["sheetName"].as_str().ok_or("missing sheet")?)?
            .shape(PANEL)
            .is_none()
    );
    if !native {
        fs::remove_file(hold)?;
    }
    assert_eq!(
        live.job_events(&id).await?,
        [(0, 1, JobState::Running), (0, 1, JobState::Cancelled)]
    );
    assert_eq!(
        live.api(&format!("pages/{TARGET}/drafts"), None).await?,
        json!([])
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if side.turn(&turn.id)?.outcome == Some(sop_model::TurnOutcome::Stopped) {
                return Result::Ok(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await??;
    let next = state
        .send_message(
            &cid,
            send("!say 可以继续".into()),
            ChatMode::Dispatch,
            model,
            false,
        )
        .await
        .map_err(|e| e.message)?;
    assert_ne!(next.id, turn.id);
    assert_eq!(
        live.request(Method::POST, &format!("/mcp/{cid}/main"), Some(&body), true)
            .await?
            .0,
        StatusCode::UNAUTHORIZED
    );
    Ok(())
}

async fn check_workflow(studio: Studio, paths: &[&str], native: bool, end: DraftEnd) -> Result {
    studio.recipe(TARGET, 2).await?;
    studio.recipe(OTHER, 0).await?;
    let original = studio.api(&format!("pages/{TARGET}"), None).await?;
    let untouched = studio.api(&format!("pages/{OTHER}"), None).await?;
    let t = studio.targets(TARGET).await?;
    assert_eq!(t["pageId"], TARGET);
    assert_eq!(t["stepAvailable"], true);
    let slot = &t["slots"][SLOT];
    assert_eq!(slot["slot"], SLOT);
    assert_eq!(slot["range"], "O15:AD26");
    assert_eq!(slot["draft"], false);
    let material = &t["materials"]["items"][0];
    assert_eq!(material["bomRow"], 2, "{t}");
    assert_eq!(material["candidateCount"], paths.len(), "{t}");
    // 同图号的两处实例都是这一行 BOM 的完整图号候选，没有被别的行争用。
    let found = studio
        .tool(
            "render_targets",
            json!({"pageId":TARGET,"materialSeq":material["seq"]}),
            true,
        )
        .await?;
    let candidates = found["candidates"]["items"]
        .as_array()
        .ok_or("candidates")?;
    assert!(
        candidates
            .iter()
            .all(|c| c["basis"] == "exactDrawing" && c["contested"] == false),
        "{found}"
    );
    let occurrences: Vec<_> = candidates
        .iter()
        .map(|c| c["occurrence"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(occurrences, paths, "{found}");
    let version = &t["version"];
    // 不存在的图位和空用途都不能排入后台。
    let mut bad_slot = order(TARGET, paths);
    bad_slot["order"]["slot"] = json!(usize::MAX);
    let mut no_intent = order(TARGET, paths);
    no_intent["order"]["intent"] = json!(" ");
    for bad in [bad_slot, no_intent] {
        studio.tool("render", bad, false).await?;
    }
    assert!(
        !studio.dir.path().join("rpc.jsonl").exists(),
        "不该调用 SolidCraft"
    );

    let queued = studio.tool("render", order(TARGET, paths), true).await?;
    let job = studio
        .finish(&queued["jobId"], if native { 120 } else { 15 })
        .await?;
    assert_eq!(job["state"]["kind"], "done", "{job}");
    assert_eq!(job["pageId"], TARGET);
    let id = queued["jobId"].as_str().ok_or("job id")?;
    assert_eq!(
        studio.job_events(id).await?,
        [(0, 1, JobState::Running), (1, 1, JobState::Completed)]
    );
    assert!(studio.events()?.iter().any(|event| matches!(&event.body,
        EventBody::ToolResult { render_job_id: Some(reported), outcome: ToolOutcome::Ok, output, .. }
            if reported == id && output.is_empty()
    )));
    let page = studio.api(&format!("pages/{TARGET}"), None).await?;
    let panel = &page["panels"][0];
    assert_eq!(panel["id"], PANEL);
    assert_eq!(
        page["callouts"].as_array().ok_or("callouts")?.len(),
        paths.len()
    );
    assert!(
        page["callouts"]
            .as_array()
            .ok_or("callouts")?
            .iter()
            .all(|c| c["panelId"] == PANEL)
    );
    assert_eq!(
        studio.api(&format!("pages/{OTHER}"), None).await?,
        untouched
    );
    let project_uri = format!("/api/projects/{PROJECT}");
    let (status, data) = studio
        .request(Method::GET, &project_uri, None, false)
        .await?;
    assert_eq!(status, StatusCode::OK);
    let project: Value = serde_json::from_slice(&data)?;
    let view = project["views"]
        .as_array()
        .ok_or("views")?
        .iter()
        .find(|v| v["id"] == PANEL)
        .ok_or("stored view")?;
    let recipe = &view["source"]["recipe"];
    assert_eq!(recipe["intent"], INTENT);
    let selectors: Vec<_> = recipe["selectors"]
        .as_array()
        .ok_or("selectors")?
        .iter()
        .filter(|s| s["role"] == "focus")
        .map(|s| s["occurrencePath"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(selectors, paths);
    for path in paths {
        assert!(
            view["anchors"]
                .as_array()
                .ok_or("anchors")?
                .iter()
                .any(|a| a["occurrencePath"] == *path),
            "{view}"
        );
    }

    let drafts = studio.api(&format!("pages/{TARGET}/drafts"), None).await?;
    assert_eq!(drafts.as_array().ok_or("drafts")?.len(), 1);
    let write = &drafts[0];
    assert!(studio.events()?.iter().any(|e| {
        e.turn_id.as_deref() == Some(&studio.turn)
            && matches!(&e.body, EventBody::Write { write: w }
            if w.project_id == PROJECT && w.page_id == TARGET && w.after == panel["image"] &&
               serde_json::to_value(&w.target).ok().as_ref() == Some(&write["target"]))
    }));
    assert_eq!(write["target"], json!({"kind":"panel","id":PANEL}));
    assert_eq!(write["turnId"], studio.turn);
    assert_eq!(write["actor"]["kind"], "agent");
    assert_eq!(write["state"]["kind"], "draft");
    assert_eq!(write["baseVersion"], *version);
    assert_eq!(write["rationale"], INTENT);
    assert_eq!(write["after"], panel["image"]);
    // 依据从出图用的 STEP 原件记起，再列焦点实例。
    let sources = write["sources"].as_array().ok_or("sources")?;
    assert!(sources.iter().all(|s| s["kind"] == "cad"), "{sources:?}");
    assert!(
        sources[0]["note"]
            .as_str()
            .unwrap_or_default()
            .starts_with("SHA-256 "),
        "{sources:?}"
    );
    let cited: Vec<_> = sources[1..]
        .iter()
        .map(|s| s["reference"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(cited, paths);
    assert_eq!(studio.targets(TARGET).await?["slots"][SLOT]["draft"], true);
    let image_uri = format!(
        "/api/projects/{PROJECT}/files/{}",
        panel["image"].as_str().ok_or("panel image")?
    );
    let (status, image) = studio.request(Method::GET, &image_uri, None, false).await?;
    assert_eq!(status, StatusCode::OK);
    assert!(image.starts_with(b"\x89PNG\r\n\x1a\n"));
    if native {
        let dim = |start| -> Result<u32> {
            Ok(u32::from_be_bytes(
                image.get(start..start + 4).ok_or("PNG IHDR")?.try_into()?,
            ))
        };
        assert_eq!(recipe["resolution"], json!([dim(16)?, dim(20)?]));
    } else {
        assert_eq!(
            image,
            peer_screenshot(&last_screenshot_request(studio.dir.path())?)?
        );
        assert_kernel_trace(&studio.dir.path().join("rpc.jsonl"))?;
    }

    let rev = studio.api("generate", Some(&json!({}))).await?;
    let fresh = studio.api("review", None).await?;
    assert_eq!(
        fresh["workbookFreshness"],
        json!([{"revision":rev["number"],"state":"current"}])
    );
    let n = rev["number"].as_u64().ok_or("revision")?;
    let xlsx = studio.download(&rev["number"]).await?;
    assert_workbook(&xlsx, &image, &panel["rect"], true)?;
    let receipt = check_revision_receipt(&studio, n, &xlsx, &image).await?;
    let review = studio
        .tool("review", json!({"operationId":TARGET}), true)
        .await?;
    assert_eq!(review["gate"], "draft");
    assert!(
        review["items"]["items"]
            .as_array()
            .ok_or("review items")?
            .iter()
            .any(|i| {
                let f = &i["finding"];
                f["pageId"] == TARGET
                    && f["target"] == write["target"]
                    && f["severity"] == "blocking"
            }),
        "{review}"
    );
    let (status, body) = studio
        .request(
            Method::POST,
            &format!("/api/projects/{PROJECT}/revisions/{n}/sign"),
            Some(&json!({"sha256":rev["file"]["sha256"],"name":"测试工程师","role":"drafter"})),
            false,
        )
        .await?;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "{}",
        String::from_utf8_lossy(&body)
    );
    assert!(
        String::from_utf8_lossy(&body).contains("草稿"),
        "{}",
        String::from_utf8_lossy(&body)
    );

    if matches!(end, DraftEnd::ConfirmAfterRestart) {
        return confirm_after_restart(studio, &rev, &xlsx, &image, &panel["rect"]).await;
    }

    let reverted = studio
        .api(
            &format!("pages/{TARGET}/drafts/revert"),
            Some(&json!({"by":"测试工程师"})),
        )
        .await?;
    assert_eq!(reverted[0]["state"]["kind"], "reverted");
    assert_eq!(
        studio.api(&format!("pages/{TARGET}"), None).await?,
        original
    );
    assert_eq!(
        studio.api(&format!("pages/{OTHER}"), None).await?,
        untouched
    );
    let (_, bytes) = studio
        .request(Method::GET, &project_uri, None, false)
        .await?;
    let after_undo: Value = serde_json::from_slice(&bytes)?;
    assert!(
        !after_undo["views"]
            .as_array()
            .ok_or("views")?
            .iter()
            .any(|v| v["id"] == PANEL)
    );
    // 当前页面的视图已撤回，回执仍只认归档 XLSX 中的图。
    assert_eq!(
        studio
            .request(
                Method::GET,
                &format!("/api/projects/{PROJECT}/revisions/{n}/receipt"),
                None,
                false
            )
            .await?,
        (StatusCode::OK, receipt)
    );
    // 旧修订不可变：撤回页面草稿不改动工程师已经下载的 XLSX。
    assert_eq!(studio.download(&rev["number"]).await?, xlsx);
    assert_eq!(
        studio.api("review", None).await?["workbookFreshness"],
        json!([{"revision":rev["number"],"state":"stale"}])
    );
    Ok(())
}

async fn confirm_after_restart(
    studio: Studio,
    preview: &Value,
    preview_bytes: &[u8],
    image: &[u8],
    rect: &Value,
) -> Result {
    let drafts_path = format!("pages/{TARGET}/drafts");
    let pending = studio.api(&drafts_path, None).await?;
    let comment = studio
        .api(
            "comments",
            Some(&json!({
                "pageId": TARGET, "target": {"kind":"slot","slot":SLOT},
                "text": "核对现场作业面后再放行", "by": "测试工程师",
            })),
        )
        .await?;
    let comment_id = comment["id"].as_str().ok_or("comment id")?;
    let previous_turn = studio.turn.clone();
    let studio = studio.reopen()?;
    assert_ne!(studio.turn, previous_turn);
    assert_eq!(studio.api(&drafts_path, None).await?, pending);
    let confirmed = studio
        .api(
            &format!("{drafts_path}/confirm"),
            Some(&json!({"by":"测试工程师"})),
        )
        .await?;
    assert_eq!(confirmed[0]["id"], pending[0]["id"]);
    assert_eq!(confirmed[0]["after"], pending[0]["after"]);
    assert_eq!(confirmed[0]["turnId"], previous_turn);
    assert_eq!(confirmed[0]["state"]["kind"], "confirmed");
    assert_eq!(confirmed[0]["state"]["by"], "测试工程师");
    assert_eq!(studio.api(&drafts_path, None).await?, json!([]));
    assert_eq!(
        studio.api("review", None).await?["workbookFreshness"],
        json!([{"revision":preview["number"],"state":"stale"}])
    );
    let before = studio.tool("review", json!({}), true).await?;
    assert_eq!(before["revision"], preview["number"]);
    assert_eq!(before["gate"], "draft");
    assert_eq!(before["current"], false);

    let accepted = studio.api("generate", Some(&json!({}))).await?;
    assert_eq!(
        accepted["number"].as_u64(),
        preview["number"].as_u64().map(|n| n + 1)
    );
    assert_eq!(accepted["parent"], preview["number"]);
    assert_ne!(accepted["file"]["sha256"], preview["file"]["sha256"]);
    assert_eq!(
        studio.api("review", None).await?["workbookFreshness"],
        json!([
            {"revision":preview["number"],"state":"stale"}, {"revision":accepted["number"],"state":"current"}
        ])
    );
    let accepted_bytes = studio.download(&accepted["number"]).await?;
    assert_workbook(&accepted_bytes, image, rect, false)?;
    assert_eq!(studio.download(&preview["number"]).await?, preview_bytes);

    // 相同内容再次出表不建新修订，仍然保留独立的人工复核门禁。
    let repeat = studio.tool("generate", json!({}), true).await?;
    assert_eq!(repeat["revision"], accepted["number"]);
    assert_eq!(repeat["verdict"], "pass", "{repeat}");
    assert_eq!(repeat["gate"], "openComments", "{repeat}");
    let events = studio.events()?;
    let (call, archived) = events
        .iter()
        .rev()
        .find_map(|e| match &e.body {
            EventBody::ToolResult {
                call_id,
                outcome: ToolOutcome::Ok,
                workbook: Some(w),
                ..
            } if e.turn_id.as_deref() == Some(&studio.turn) => Some((call_id, w)),
            _ => None,
        })
        .ok_or("missing workbook artifact")?;
    assert!(events.iter().any(|e| matches!(&e.body,
        EventBody::ToolCall { call_id, tool, .. } if call_id == call && tool == "generate")));
    assert_eq!(archived.project_id, PROJECT);
    assert_eq!(
        archived.revision,
        u32::try_from(accepted["number"].as_u64().ok_or("revision")?)?
    );
    let output = studio.dir.path().join("downloaded.xlsx");
    fs::write(&output, &accepted_bytes)?;
    assert_eq!(archived.sha256, sop_ingest::file_sha256(&output)?);

    let sign = json!({"sha256":accepted["file"]["sha256"],"name":"测试工程师","role":"drafter"});
    let sign_path = format!("revisions/{}/sign", accepted["number"]);
    let (status, body) = studio
        .request(
            Method::POST,
            &format!("/api/projects/{PROJECT}/{sign_path}"),
            Some(&sign),
            false,
        )
        .await?;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(String::from_utf8_lossy(&body).contains("未解决的评论"));

    let settled = studio
        .api(
            &format!("comments/{comment_id}/resolve"),
            Some(&json!({"by":"测试工程师"})),
        )
        .await?;
    assert_eq!(settled["state"], "resolved");
    let signature = studio.api(&sign_path, Some(&sign)).await?;
    assert_eq!(signature["revision"], accepted["number"]);
    assert_eq!(signature["sha256"], accepted["file"]["sha256"]);
    assert_eq!(studio.download(&accepted["number"]).await?, accepted_bytes);
    assert_eq!(studio.download(&preview["number"]).await?, preview_bytes);
    Ok(())
}

fn assert_kernel_trace(file: &Path) -> Result {
    let calls: Vec<Value> = fs::read_to_string(file)?
        .lines()
        .map(serde_json::from_str)
        .collect::<std::result::Result<_, _>>()?;
    let commands: Vec<_> = calls
        .iter()
        .filter(|m| m["params"]["name"] == "call_command")
        .map(|m| &m["params"]["arguments"])
        .collect();
    let queried: Vec<_> = commands
        .iter()
        .filter(|a| a["id"] == "occurrence.properties")
        .map(|a| &a["params"]["path"])
        .collect();
    assert_eq!(queried, [&json!([2, 6]), &json!([3, 6])]);
    assert!(commands.iter().any(|a| a["id"] == "browser.visibility"
        && a["params"]["isolate"] == true
        && a["params"]["paths"] == json!([[2, 6], [3, 6]])));
    assert!(calls.iter().any(|m| m["params"]["name"] == "screenshot"));
    Ok(())
}

fn expected_slot_rect(studio: &Studio, targets: &Value) -> Result<Value> {
    let slot = &targets["slots"][SLOT];
    assert_eq!(slot["slot"], SLOT);
    let range = slot["range"].as_str().ok_or("slot range")?;
    assert_eq!(range, "O15:AD26");
    let store = Store::open(studio.dir.path().join("studio"))?;
    let library = store.library()?;
    let layout = library.layouts.first().ok_or("layout")?;
    Ok(serde_json::to_value(
        Grid::new(&layout.map.grid)?.area(range)?,
    )?)
}

fn assert_workbook(xlsx: &[u8], png: &[u8], rect: &Value, draft: bool) -> Result {
    let view = BookView::open(xlsx)?;
    assert_eq!(view.sheet_names(), [OTHER, TARGET]);
    let target = view.sheet(TARGET)?;
    assert_eq!(
        target
            .text("I2")?
            .ok_or("操作名称")?
            .starts_with(DRAFT_LABEL),
        draft,
    );
    assert_eq!(target.text("B28")?.as_deref(), Some("PART-1"));
    let other = view.sheet(OTHER)?;
    assert!(other.shape(PANEL).is_none());
    let shape = target.shape(PANEL).ok_or("工序工作表缺少面板")?;
    assert_eq!(
        shape.off,
        Some((
            rect["x"].as_i64().ok_or("slot x")?,
            rect["y"].as_i64().ok_or("slot y")?
        ))
    );
    assert_eq!(
        shape.ext,
        Some((
            rect["cx"].as_i64().ok_or("slot width")?,
            rect["cy"].as_i64().ok_or("slot height")?
        ))
    );

    // 沿工作表关系 → 工序绘图 → 该面板的 r:embed → 实际图片。ZIP 里孤立的 PNG 不算。
    let book = SourceBook::open(xlsx)?;
    let pkg = book.package();
    let sheet = book
        .sheets()
        .iter()
        .find(|s| s.name == TARGET)
        .ok_or("工作表")?;
    let relations = |part: &str| package::parse_rels(&pkg.text(&package::rels_path(part))?);
    let drawing = relations(&sheet.part)?
        .into_iter()
        .find(|r| r.kind() == "drawing" && !r.external)
        .ok_or("drawing relationship")?;
    let drawing = package::resolve_target(&sheet.part, &drawing.target);
    let anchor = Drawing::parse(&pkg.text(&drawing)?)?
        .anchors()?
        .into_iter()
        .find(|a| a.name == PANEL)
        .ok_or("image anchor")?;
    assert_eq!(anchor.embeds.len(), 1);
    let media = relations(&drawing)?
        .into_iter()
        .find(|r| r.id == anchor.embeds[0] && r.kind() == "image" && !r.external)
        .ok_or("image relationship")?;
    assert_eq!(
        pkg.get(&package::resolve_target(&drawing, &media.target)),
        Some(png)
    );
    Ok(())
}

#[tokio::test]
async fn review_does_not_call_an_unavailable_workbook_current() -> Result {
    check_current_workbook_archive(Studio::new(None)?, "2/6").await
}

#[tokio::test]
#[ignore = "需要清单固定的 SolidCraft CLI、Vulkan 和公开双圆柱测试原件"]
async fn native_workbook_review_recovers_after_restoring_the_archived_excel() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    check_current_workbook_archive(Studio::new(Some((&exe, &step)))?, "2/4").await
}

async fn check_current_workbook_archive(studio: Studio, focus: &str) -> Result {
    studio.recipe(TARGET, 2).await?;
    let t = studio.targets(TARGET).await?;
    let rect = expected_slot_rect(&studio, &t)?;
    let manual = engineer_order(SLOT, focus);
    let (status, job) = studio
        .request(
            Method::POST,
            &format!("/api/projects/{PROJECT}/pages/{TARGET}/views"),
            Some(&manual),
            false,
        )
        .await?;
    assert_eq!(status, StatusCode::ACCEPTED);
    let job: Value = serde_json::from_slice(&job)?;
    assert_eq!(
        studio.finish(&job["id"], 60).await?["state"]["kind"],
        "done"
    );
    let store = Store::open(studio.dir.path().join("studio"))?;
    let page = studio.api(&format!("pages/{TARGET}"), None).await?;
    let picture = page["panels"][0]["image"].as_str().ok_or("picture")?;
    let image = fs::read(store.project_file(PROJECT, picture)?)?;
    let generated = studio.api("generate", Some(&json!({}))).await?;
    let number = &generated["number"];
    let xlsx = studio.download(number).await?;
    let draft = BookView::open(&xlsx)?
        .sheet(TARGET)?
        .text("I2")?
        .is_some_and(|name| name.starts_with(DRAFT_LABEL));
    assert_workbook(&xlsx, &image, &rect, draft)?;
    let healthy = studio.tool("review", json!({}), true).await?;
    assert_eq!(healthy["current"], true, "{healthy}");
    assert!(healthy["archiveWarning"].is_null());
    let rel = generated["file"]["path"].as_str().ok_or("file path")?;
    let path = store.project_file(PROJECT, rel)?;
    fs::remove_file(&path)?;
    for damaged in [false, true] {
        if damaged {
            fs::write(&path, &xlsx[..xlsx.len() / 2])?;
        }
        let check = studio.tool("review", json!({}), true).await?;
        assert_eq!(check["current"], false, "{check}");
        assert_eq!(check["revision"], *number);
        assert_eq!(
            check["workbookFreshness"], "current",
            "编制输入快照不是归档可用性"
        );
        let warning = check["archiveWarning"].as_str().ok_or("archive warning")?;
        assert!(
            warning.contains("备份") && warning.contains("原件") && !warning.contains(rel),
            "{warning}"
        );
        let fail = studio.tool("generate", json!({}), false).await?;
        assert!(fail.to_string().contains("恢复"), "{fail}");
        assert_eq!(store.revisions(PROJECT)?.len(), 1);
    }
    assert_eq!(fs::read(&path)?, xlsx[..xlsx.len() / 2]);
    fs::write(path, &xlsx)?;
    let retry = studio.tool("generate", json!({}), true).await?;
    assert_eq!(retry["revision"], *number);
    let check = studio.tool("review", json!({}), true).await?;
    assert_eq!(check["current"], true, "{check}");
    assert!(check["archiveWarning"].is_null());
    let retry_bytes = studio.download(number).await?;
    assert_eq!(retry_bytes, xlsx);
    assert_workbook(&retry_bytes, &image, &rect, draft)?;
    Ok(())
}

#[tokio::test]
async fn reference_directory_chat_starts_only_a_sourced_draft() -> Result {
    let dir = TempDir::new()?;
    let folder = dir.path().join("folder");
    fs::create_dir(&folder)?;
    fs::write(folder.join("bom.xlsx"), sample::bom_xlsx()?)?;
    fs::write(
        folder.join("assembly.json"),
        serde_json::to_vec(&sample::assembly())?,
    )?;
    let source = folder.join("reference.xlsx");
    let mut pkg = Package::from_bytes(&sample::bom_xlsx()?)?;
    let book = "xl/workbook.xml";
    pkg.set(
        book,
        pkg.text(book)?
            .replace("生产物料清单", "工序目录")
            .into_bytes(),
    );
    let part = "xl/worksheets/sheet1.xml";
    let mut sheet = SheetXml::parse(&pkg.text(part)?)?;
    for (row, values) in [
        ["工序号", "工序名称", "工序号", "工序名称", "历史参数"],
        ["A01", "装配", "A03", "包装", "旧扭矩"],
        ["A02", "检验", "A03", "包装续页", "旧署名"],
    ]
    .iter()
    .enumerate()
    {
        for (col, value) in ["B", "C", "D", "E", "F"].iter().zip(values) {
            sheet.set_text(CellRef::parse(&format!("{col}{}", row + 1))?, None, value);
        }
    }
    for (at, value) in [("B5", "注：关键工位字体加粗"), ("C7", "更改说明")] {
        sheet.set_text(CellRef::parse(at)?, None, value);
    }
    pkg.set(part, sheet.to_xml().into_bytes());
    fs::write(&source, pkg.to_bytes()?)?;
    let data = dir.path().join("studio");
    let mut store = Store::open(&data)?;
    let project = store.open_folder(folder.to_str().ok_or("path")?)?;
    let cid = store
        .create_conversation(
            "参考目录",
            Some(&project.id),
            ChatMode::Dispatch,
            ModelRef {
                provider_id: "test".into(),
                model: "test-agent".into(),
            },
        )?
        .id;
    let studio = Studio::open(dir, PathBuf::new(), Some(cid.clone()))?;
    let inspect = "inspect_reference_route";
    let start = "start_reference_route";
    let path = "reference.xlsx";
    studio
        .tool(inspect, json!({"path":"../reference.xlsx"}), false)
        .await?;
    studio
        .tool(inspect, json!({"path":"bom.xlsx"}), false)
        .await?;
    let preview = studio.tool(inspect, json!({"path":path}), true).await?;
    assert_eq!(
        preview["operations"].as_array().ok_or("operations")?.len(),
        3
    );
    assert_eq!(preview["count"], 3);
    assert_eq!(
        preview["operations"][2],
        json!({"code":"A03","name":"包装","row":2,"block":2})
    );
    studio
        .tool(start, json!({"path":path,"sha256":"stale"}), false)
        .await?;
    let dest = folder.join("参考目录路线草稿.csv");
    assert!(!dest.exists());
    let args = json!({"path":path,"sha256":preview["sha256"]});
    let answer = |question: &Value, index: u32| -> Result {
        let id = question["questionId"].as_str().ok_or("确认卡")?;
        store.append_event(
            &cid,
            None,
            &Actor::Engineer { name: None },
            EventBody::Answer {
                question_id: id.to_owned(),
                answer: AnswerChoice::Choice { index },
            },
        )?;
        Ok(())
    };
    // Agent 自己发的问题不算：第一次调用只由 Studio 发确认卡，不写草稿。
    let asked = studio.tool(start, args.clone(), true).await?;
    assert_eq!(asked["count"], 3);
    assert!(!dest.exists());
    let mut forged = store
        .events(&cid, 0)?
        .into_iter()
        .rev()
        .find(|event| matches!(event.body, EventBody::Ask { .. }))
        .ok_or("确认卡")?
        .body;
    if let EventBody::Ask { question_id, .. } = &mut forged {
        *question_id = "forged".into();
    }
    store.append_event(
        &cid,
        None,
        &Actor::Agent {
            model: ModelRef {
                provider_id: "test".into(),
                model: "test-agent".into(),
            },
        },
        forged,
    )?;
    answer(&json!({"questionId":"forged"}), 0)?;
    assert_eq!(
        studio.tool(start, args.clone(), true).await?["questionId"],
        asked["questionId"]
    );
    assert!(!dest.exists());
    assert_eq!(
        studio.tool(start, args.clone(), true).await?["questionId"],
        asked["questionId"]
    );
    answer(&asked, 1)?;
    let again = studio.tool(start, args.clone(), true).await?;
    assert_ne!(again["questionId"], asked["questionId"]);
    assert!(!dest.exists());
    answer(&again, 0)?;
    let started = studio.tool(start, args.clone(), true).await?;
    assert_eq!(started["count"], 3);
    assert!(started.get("questionId").is_none());
    let draft = fs::read_to_string(&dest)?;
    assert!(draft.contains(&sha256_hex(&fs::read(source)?)));
    assert!(!draft.contains("旧扭矩") && !draft.contains("旧署名"));
    studio
        .tool(inspect, json!({"path":"参考目录路线草稿.csv"}), false)
        .await?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while store.project(&project.id)?.route.is_empty() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        Result::Ok(())
    })
    .await??;
    studio.tool(start, args, true).await?;
    assert_eq!(draft, fs::read_to_string(&dest)?);
    let route = store.project(&project.id)?.route;
    assert_eq!(
        route.iter().map(|o| o.code.as_str()).collect::<Vec<_>>(),
        ["A01", "A02", "A03"]
    );
    assert_eq!(
        store
            .ingest_record(&project.id)?
            .reference_assessment
            .ok_or("参考原件核对记录")?
            .decision,
        sop_model::ReferenceImportDecision::RouteDirectory
    );
    for page in store.pages(&project.id)? {
        assert!(page.steps.is_empty() && page.parameters.is_empty());
        assert_eq!(page.signoff, Default::default());
    }
    Ok(())
}
