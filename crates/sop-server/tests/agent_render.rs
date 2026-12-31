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
use sop_server::{AppState, ChatConfig, NearTarget, SeatRole, TOKEN_HEADER};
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

/// 按真实相机把场景里正在显示的件画成矩形，近的盖住远的。
fn scene_screenshot(args: &Value, scene: &Value, shown: &[Value]) -> Result<Vec<u8>> {
    let side = |key: &str| {
        args[key]
            .as_u64()
            .map(|n| n as usize)
            .ok_or("screenshot size")
    };
    let (width, height) = (side("width")?, side("height")?);
    let camera = &args["camera"];
    let number = |key: &str| camera[key].as_f64().ok_or("camera");
    let target: [f64; 3] = serde_json::from_value(camera["target"].clone())?;
    let ((sy, cy), (sp, cp)) = (number("yaw")?.sin_cos(), number("pitch")?.sin_cos());
    let axes = [
        [cy, -sy, 0.0],
        [sy * sp, cy * sp, cp],
        [sy * cp, cy * cp, -sp],
    ];
    let density = height as f64 / (0.8 * number("distance")?);
    let mut boxes = Vec::new();
    for part in scene["properties"]
        .as_object()
        .ok_or("properties")?
        .values()
    {
        if !shown.contains(&part["path"]) {
            continue;
        }
        let bbox = &part["bodies"][0]["bbox"];
        let mut span = [[f64::MAX, f64::MIN]; 3];
        for corner in 0..8 {
            let mut offset = [0.0; 3];
            for (i, value) in offset.iter_mut().enumerate() {
                let end = if corner >> i & 1 == 0 { "min" } else { "max" };
                *value = bbox[end][i].as_f64().ok_or("bbox")? - target[i];
            }
            for (axis, [low, high]) in axes.iter().zip(&mut span) {
                let along: f64 = (0..3).map(|i| axis[i] * offset[i]).sum();
                *low = low.min(along);
                *high = high.max(along);
            }
        }
        boxes.push((span, part["occurrence"].as_u64().ok_or("occurrence")?));
    }
    boxes.sort_by(|a, b| b.0[2][0].total_cmp(&a.0[2][0]));
    // 背景和真实引擎一样是竖直渐变。
    let mut pixels: Vec<u8> = (0..height)
        .flat_map(|row| std::iter::repeat_n(240 - (row * 36 / height) as u8, width * 3))
        .collect();
    for ([across, up, _], id) in boxes {
        let edge = |v: f64, end: usize| v.clamp(0.0, end as f64) as usize;
        let x = |v: f64| edge(width as f64 / 2.0 + v * density, width);
        let y = |v: f64| edge(height as f64 / 2.0 - v * density, height);
        for row in y(up[1])..y(up[0]) {
            let line = &mut pixels[row * width * 3..][..width * 3];
            line[x(across[0]) * 3..x(across[1]) * 3].fill(20 * id as u8);
        }
    }
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&pixels)?;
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

fn peer_manifest(parts: &[(&str, &str)]) -> Value {
    let leaves=parts.iter().map(|(path,name)|json!({
        "world_name":name, "definition_name":name.split(" (").next(), "path_ids":path.split('/').collect::<Vec<_>>()
    })).collect::<Vec<_>>();
    json!({"version":"sc/v1","units":"mm","warnings":[],"leaves":leaves})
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
            (Some("tools/call"), Some("version")) => {
                json!({"version":sop_render::solidcraft_pin()?.version})
            }
            (Some("tools/call"), Some("open")) => {
                assert!(Path::new(args["path"].as_str().ok_or("open path")?).is_file());
                json!({})
            }
            (Some("tools/call"), Some("body_topology"))
                if args["body"] == "Bracket" && trace_path.with_extension("tube").exists() =>
            {
                json!({"body":"Bracket","cylinders":[
                    {"radius":3.5,"origin":[10,2,3],"axis":[0.6,0.8,0],"extent":[0,50]},
                    {"radius":3.25,"origin":[10,2,3],"axis":[0.6,0.8,0],"extent":[0,50]}]})
            }
            (Some("tools/call"), Some("body_topology"))
                if args["body"] == "Bracket" && trace_path.with_extension("parts").exists() =>
            {
                assert_eq!(args["faces"], "cylinders");
                json!({"body":"Bracket","cylinders":[
                    {"radius":2.,"origin":[1,2,0],"axis":[0,0,1],"extent":[1,3],"names":["outer"]},
                    {"radius":2.,"origin":[13,2,0],"axis":[0,0,1],"extent":[1,3],"names":["other"]},
                    {"radius":2.,"origin":[25,2,0],"axis":[0,0,1],"extent":[-1,0],"names":["endOnly"]}]})
            }
            (Some("tools/call"), Some("body_topology")) if args["body"] == "Ring" => {
                json!({"body":"Ring","cylinders":[]})
            }
            (Some("tools/call"), Some("body_topology"))
                if args["body"] == "Base" && trace_path.with_extension("joint").exists() =>
            {
                json!({"body":"Base","faces":[
                    {"index":1,"name":"adjacent","surface_type":"plane","exact":true,"point":[30,2,0],"plane_normal":[0,0,1]},
                    {"index":3,"name":"floor","surface_type":"plane","exact":true,"point":[1,2,0],"plane_normal":[0,0,1]}]})
            }
            (Some("tools/call"), Some("body_topology")) => {
                assert_eq!(args["body"], "Rod");
                if args["faces"] == "cylinders" {
                    json!({"body":"Rod","cylinders":[
                        {"radius":2.5,"origin":[1,2,0],"axis":[0,0,1],"extent":[0,10],"names":["outer"]},
                        {"radius":3,"origin":[1,2,0],"axis":[0,0,1],"extent":[10,12],"names":["head"]}
                    ]})
                } else {
                    let mut topology = json!({"body":"Rod","faces":[
                        {"name":"outer","surface_type":"cylinder","point":[3.5,2,5]},
                        {"name":"head","surface_type":"cylinder","point":[4,2,11]}
                    ]});
                    if trace_path.with_extension("joint").exists() {
                        topology["faces"].as_array_mut().ok_or("faces")?.extend([
                            json!({"index":2,"name":"seat","surface_type":"plane","exact":true,"point":[1,2,10],"plane_normal":[0,0,-1]}),
                            json!({"index":0,"name":"tip","surface_type":"plane","exact":true,"point":[1,2,0],"plane_normal":[0,0,-1]})]);
                    }
                    topology
                }
            }
            (Some("tools/call"), Some("call_command"))
                if args["id"] == "view.pick" && trace_path.with_extension("nopick").exists() =>
            {
                writeln!(
                    out,
                    "{}",
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":"refused"}})
                )?;
                out.flush()?;
                continue;
            }
            (Some("tools/call"), Some("call_command")) => {
                let params = &args["params"];
                if matches!(
                    args["id"].as_str(),
                    Some("inspect.clearance" | "inspect.interference")
                ) {
                    let hold = trace_path.with_extension("hold");
                    if hold.exists() {
                        fs::write(trace_path.with_extension("entered"), b"")?;
                        let deadline = std::time::Instant::now() + Duration::from_secs(10);
                        while hold.exists() {
                            if std::time::Instant::now() >= deadline {
                                return Err("test inspection timed out".into());
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    }
                }
                match args["id"].as_str() {
                    Some("component.list") if trace_path.with_extension("scene").is_file() => {
                        let scene_file = trace_path.with_extension("scene");
                        let scene: Value = serde_json::from_slice(&fs::read(scene_file)?)?;
                        scene["components"].clone()
                    }
                    Some("sop.manifest") if trace_path.with_extension("scene").is_file() => {
                        let scene: Value =
                            serde_json::from_slice(&fs::read(trace_path.with_extension("scene"))?)?;
                        let mut leaves = Vec::new();
                        for (path, part) in scene["properties"].as_object().ok_or("scene")? {
                            for body in part["bodies"].as_array().ok_or("bodies")? {
                                let name = body["name"].as_str().ok_or("name")?;
                                leaves.push(json!({"world_name":name,"definition_name":name.split(" (").next(),"path_ids":path.split('/').collect::<Vec<_>>() }));
                            }
                        }
                        json!({"version":"sc/v1","units":"mm","warnings":[],"leaves":leaves})
                    }
                    Some("inspect.measure")
                        if trace_path.with_extension("scene").is_file()
                            && params["within"].is_object() =>
                    {
                        let scene_file = trace_path.with_extension("scene");
                        let scene: Value = serde_json::from_slice(&fs::read(scene_file)?)?;
                        let mut bodies = Vec::new();
                        for part in scene["properties"].as_object().ok_or("scene")?.values() {
                            let body = &part["bodies"][0];
                            let name = body["name"].as_str().ok_or("body")?;
                            let inside = (0..3).all(|i| {
                                let at = |v: &Value, end: &str| v[end][i].as_f64();
                                let within = &params["within"];
                                within.is_null()
                                    || (at(&body["bbox"], "min") <= at(within, "max")
                                        && at(within, "min") <= at(&body["bbox"], "max"))
                            });
                            if inside {
                                bodies.push(json!({
                                    "name": name, "definition": name.split(" (").next(),
                                    "closed": true, "bbox": body["bbox"],
                                }));
                            }
                        }
                        json!({"body_count": bodies.len(), "bodies": bodies})
                    }
                    Some("component.set_color" | "inspect.colored_components") => json!({}),
                    Some("occurrence.properties")
                        if trace_path.with_extension("parts").exists()
                            && (params["path"] == json!([2]) || params["path"] == json!([3])) =>
                    {
                        let id = params["path"][0].as_u64().ok_or("id")?;
                        let x = if id == 2 { 0 } else { 4 };
                        json!({"name":"Bracket","coordinate_frame":"world","occurrence":id,"path":[id],"body_count":1,"bodies":[{"name":"Bracket","component":90,"path":[id],"bbox":{"min":[-2,-1,x],"max":[54,5,x+3]}}]})
                    }
                    Some("occurrence.properties")
                        if trace_path.with_extension("graph").exists()
                            && (params["path"] == json!([7]) || params["path"] == json!([8])) =>
                    {
                        let id = params["path"][0].as_u64().ok_or("id")?;
                        let (x, z) = if trace_path.with_extension("dense").exists() {
                            (40, -2) // 7、8 的外界不包含轴线，5 与 7 同组。
                        } else if id == 7 {
                            (13, 0)
                        } else {
                            (25, -2)
                        };
                        json!({"name":"Screw","coordinate_frame":"world","occurrence":id,"path":[id],"body_count":1,
                            "bodies":[{"name":"Rod","component":92,"path":[id],"bbox":{"min":[x-3,-1,z],"max":[x+3,5,z+12]}}]})
                    }
                    Some("occurrence.properties")
                        if params["path"] == json!([5])
                            && trace_path.with_extension("access").exists() =>
                    {
                        json!({
                        "name":"Screw:1","coordinate_frame":"world","occurrence":5,"path":[5],"body_count":2,
                        "bodies":[{"name":"Rod","component":92,"path":[5],"bbox":{"min":[-2,-1,0],"max":[4,5,12]}},
                         {"name":"Child","component":93,"path":[5,2],"bbox":{"min":[-2,-1,13],"max":[4,5,20]}}]})
                    }
                    Some("occurrence.properties")
                        if !trace_path.with_extension("scene").is_file()
                            && params["path"] == json!([5]) =>
                    {
                        json!({
                        "name":"Screw:1","coordinate_frame":"world","occurrence":5,"path":[5],"body_count":2,
                        "bodies":[{"name":"Rod","component":92,"path":[5],"bbox":{"min":[-2,-1,0],"max":[4,5,12]}},
                          {"name":"Ring","component":92,"path":[5],"bbox":{"min":[-2,-1,8],"max":[4,5,10]}}]})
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
                    Some("component.list") if trace_path.with_extension("pattern").exists() => {
                        let placed = |x: i32| {
                            json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [x, 0, 0, 1]])
                        };
                        json!({"components":[
                            {"id":0,"name":"Root","children":[
                                {"id":2,"component":90,"name":"Left","transform":placed(0)},
                                {"id":3,"component":90,"name":"Right","transform":placed(0)},
                                {"id":5,"component":92,"name":"Screw:1","transform":placed(0)},
                                {"id":7,"component":92,"name":"Screw:2","transform":placed(12)},
                                {"id":8,"component":92,"name":"Screw:3","transform":[[1,0,0,0],[0,-1,0,0],[0,0,-1,0],[24,4,10,1]]},
                                {"id":9,"component":93,"name":"Ring:1","transform":placed(0)},
                                {"id":10,"component":93,"name":"Ring:2","transform":placed(12)},
                                {"id":11,"component":93,"name":"Ring:3","transform":placed(24)}]},
                            {"id":90,"name":"Bracket","bodies":["Bracket"],"occurrences":[{"id":2,"parent":0},{"id":3,"parent":0}]},
                            {"id":92,"name":if trace_path.with_extension("headconflict").exists(){"沉头"}else if trace_path.with_extension("unnamed").exists(){"Part"}else{"螺钉"},"bodies":["Rod"],"occurrences":[{"id":5,"parent":0},{"id":7,"parent":0},{"id":8,"parent":0}]},
                            {"id":93,"name":"垫圈","bodies":["Ring"],"occurrences":[{"id":9,"parent":0},{"id":10,"parent":0},{"id":11,"parent":0}]}]})
                    }
                    Some("inspect.measure") if params["bodies"].is_array() => {
                        let bodies = params["bodies"].as_array().ok_or("bodies")?;
                        json!({"bodies":bodies.iter().map(|name| json!({"name":name,"kernel":{"faces":1}})).collect::<Vec<_>>()})
                    }
                    Some("model.faces") => json!({"faces":[{"name":"F1:face:0","point":[0,0,0]}]}),
                    Some("inspect.measure") if params["within"].is_object() => {
                        assert_eq!(params["mode"], "intersects");
                        assert!(params["within"]["max"][2].as_f64().ok_or("max")? >= 14.);
                        assert!(params["within"]["min"][2].as_f64().ok_or("min")? <= -7.);
                        json!({"body_count":5,"bodies":[
                            {"name":"Rod","closed":true,"bbox":{"min":[0,0,1],"max":[1,1,2]}},
                            {"name":"Bracket","closed":true,"bbox":{"min":[-2,-1,0],"max":[54,5,3]}},
                            {"name":"Bracket (Right)","closed":true,"bbox":{"min":[-2,-1,4],"max":[54,5,7]}},
                            {"name":"Rod (Screw:2)","closed":true,"bbox":{"min":[-2,-1,8],"max":[54,5,11]}},
                            {"name":"Ring","closed":true,"bbox":{"min":[-2,-1,-4],"max":[54,5,-1]}}
                        ]})
                    }
                    Some("sop.manifest") if trace_path.with_extension("pattern").exists() => {
                        peer_manifest(&[
                            ("2", "Bracket"),
                            ("3", "Bracket (Right)"),
                            ("5", "Rod"),
                            ("7", "Rod (Screw:2)"),
                            ("8", "Rod (Screw:3)"),
                            ("9", "Ring"),
                            ("10", "Ring (Ring:2)"),
                            ("11", "Ring (Ring:3)"),
                        ])
                    }
                    Some("component.list") => {
                        assert_ne!(params["compact"], true);
                        let identity =
                            json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]);
                        json!({"components":[
                            {"id":0,"name":"Root","children":[
                                {"id":3,"component":80,"name":"Right","transform":identity},
                                {"id":2,"component":80,"name":"Left","transform":identity},
                                {"id":4,"component":91,"name":"Base","transform":identity},
                                {"id":5,"component":92,"name":"Screw:1","transform":identity},
                                {"id":7,"component":92,"name":"Screw:2","transform":[[1,0,0,0],[0,1,0,0],[0,0,1,0],[12,0,0,1]]}
                            ]},
                            {"id":80,"name":"Assembly","occurrences":[{"id":2,"parent":0},{"id":3,"parent":0}],
                             "children":[{"id":6,"component":90,"name":"Part","transform":identity}]},
                            {"id":90,"name":"Bracket","bodies":["Bracket"],"occurrences":[{"id":6,"parent":80}]},
                            {"id":91,"name":"Washer","bodies":["Base","Pad"],"occurrences":[{"id":4,"parent":0}]},
                            {"id":92,"name":"组合螺钉","bodies":["Rod","Ring"],"occurrences":[{"id":5,"parent":0},{"id":7,"parent":0}]}
                        ]})
                    }
                    Some("sop.manifest") => {
                        assert_eq!(params, &json!({}));
                        peer_manifest(&[
                            ("4", "Pad"),
                            ("2/6", "Bracket"),
                            ("3/6", "Bracket (Right/Part)"),
                            ("4", "Base"),
                            ("5", "Ring"),
                            ("7", "Ring (Screw:2)"),
                            ("5", "Rod"),
                            ("7", "Rod (Screw:2)"),
                        ])
                    }
                    Some("inspect.classify_points")
                        if trace_path.with_extension("motion").exists() =>
                    {
                        let low = match params["body"].as_str() {
                            Some("Bracket") => 0.,
                            Some("Rod") => 20., // 该邻体与试移件的原位交集不在采样线上。
                            Some("Rod (Screw:2)") => 8.,
                            Some("Ring") => -4.,
                            _ => 4.,
                        };
                        let points = params["points"].as_array().ok_or("samples")?;
                        assert!(points.len() <= 256);
                        let samples = points
                            .iter()
                            .map(|p| {
                                let z = p[2].as_f64().unwrap_or_default();
                                let class = if z > low && z < low + 3. {
                                    "inside"
                                } else {
                                    "on"
                                };
                                json!({"class":class})
                            })
                            .collect::<Vec<_>>();
                        json!({"body":params["body"],"results":samples})
                    }
                    Some("inspect.classify_points")
                        if trace_path.with_extension("parts").exists()
                            && params["body"] != "Rod" =>
                    {
                        let first = params["body"] == "Bracket";
                        let mut samples = Vec::new();
                        for p in params["points"].as_array().ok_or("points")? {
                            let [x, y, z]: [f64; 3] = serde_json::from_value(p.clone())?;
                            let i = ((x - 1.) / 12.).round();
                            let dx = x - 1. - 12. * i;
                            if z == 5. && i == 0. && dx.hypot(y - 2.) > 2.7 {
                                samples.push(json!({"class":"outside"}));
                                continue;
                            }
                            let normal = if z == 5. {
                                [
                                    0.,
                                    0.,
                                    if first || (i == 4. && y > 2.) {
                                        1.
                                    } else {
                                        -1.
                                    },
                                ]
                            } else {
                                assert_eq!(z, 2.);
                                let sign = if first || (i == 1. && y > 2.) {
                                    -1.
                                } else {
                                    1.
                                };
                                [sign * dx, sign * (y - 2.), 0.]
                            };
                            samples.push(json!({"class":"on","face":"wall","normal":normal}));
                        }
                        json!({"body":params["body"],"results":samples})
                    }
                    Some("inspect.classify_points")
                        if params["points"].as_array().map(Vec::len) == Some(5) =>
                    {
                        let mut samples = Vec::new();
                        for point in params["points"].as_array().ok_or("points")? {
                            let (face, sign) = match (params["body"].as_str(), point[2].as_f64()) {
                                (Some("Rod"), Some(10.)) => ("seat", -1),
                                (Some("Rod"), Some(0.)) => ("tip", -1),
                                (Some("Base"), Some(0.))
                                    if trace_path.with_extension("plain").exists() =>
                                {
                                    ("other", 1)
                                }
                                (Some("Base"), Some(0.)) => ("floor", 1),
                                _ => return Err("unexpected end point".into()),
                            };
                            samples.push(json!({"class":"on","face":face,"normal":[0,0,sign]}));
                        }
                        json!({"body":params["body"],"results":samples})
                    }
                    Some("inspect.classify_points")
                        if params["points"].as_array().map(Vec::len) == Some(4) =>
                    {
                        assert!(trace_path.with_extension("joint").exists());
                        let z = params["points"][0][2].as_f64().ok_or("z")?;
                        let sign = match params["body"].as_str() {
                            Some("Rod") if z == 10. => -1,
                            Some("Bracket") if z == 10. => 1,
                            Some("Bracket") if z == 8. => -1,
                            Some("Base") if z == 8. => 1,
                            _ => return Err("unexpected support point".into()),
                        };
                        let samples =
                            vec![json!({"class":"on","face":"bearing","normal":[0,0,sign]}); 4];
                        json!({"body":params["body"],"results":samples})
                    }
                    Some("inspect.classify_points") => {
                        assert_eq!(params["body"], "Rod");
                        json!({"body":"Rod","results":[
                            {"class":"on","face":"outer","normal":[1,0,0]},
                            {"class":"on","face":"head","normal":[1,0,0]}
                        ]})
                    }
                    Some("inspect.holes") if trace_path.with_extension("joint").exists() => {
                        let mut hole = if params["body"] == "Base" {
                            json!({"body":"Base","center":[1,2,8],"axis":[0,0,-1],"depth":8,"diameter":4.2,"through":false,
                             "thread":{"designation":"M5","hand":"right","modeled":false}})
                        } else {
                            json!({"body":"Bracket","center":[1,2,10],"axis":[0,0,-1],"depth":2,"diameter":5.3,"through":true})
                        };
                        if trace_path.with_extension("plain").exists() {
                            hole["thread"] = Value::Null;
                        } else if params["body"] == "Base"
                            && trace_path.with_extension("mismatch").exists()
                        {
                            hole["thread"]["designation"] = json!("M6");
                        }
                        json!({"holes":[hole],"unchecked":[]})
                    }
                    Some("inspect.holes") if params["body"] == "Base" => json!({
                        "unchecked":[],"holes":[
                            {"body":"Base","center":[1,2,8],"axis":[0,0,1],"depth":2,"diameter":5,"through":true,
                             "thread":{"designation":"M6","hand":"right","modeled":false}},
                            {"body":"Base","center":[1,2,3],"axis":[0,0,-1],"depth":3,"diameter":4,"through":false,
                             "counterbore":{"diameter":7,"depth":1}}
                        ]
                    }),
                    Some("inspect.holes") => json!({"holes":[{"body":params["body"]}]}),
                    Some("inspect.interference")
                        if trace_path.with_extension("motion").exists() =>
                    {
                        assert!(matches!(
                            params["bodies"][0].as_str(),
                            Some("Bracket" | "Bracket (Right)")
                        ));
                        assert!(matches!(
                            params["against"][0].as_str(),
                            Some("Bracket (Right)" | "Rod (Screw:2)" | "Ring" | "Rod")
                        ));
                        if params["bodies"][0] == "Bracket" && params["against"][0] == "Rod" {
                            json!({"checked":1,"count":1,"interferences":[{"a":"Bracket","b":"Rod","volume_mm3":0.1}],"unchecked":[],"truncated":false,"budget_exceeded":false,"skipped_pairs":0,"pairs_candidate":1,"pairs_cleared":0,"pairs_intersected":1,"pairs_not_checked":0,"pairs_excluded":0})
                        } else {
                            json!({"checked":1,"count":0,"interferences":[],"unchecked":[],"truncated":false,"budget_exceeded":false,"skipped_pairs":0,"pairs_candidate":1,"pairs_cleared":1,"pairs_intersected":0,"pairs_not_checked":0,"pairs_excluded":0})
                        }
                    }
                    Some("inspect.interference") => {
                        assert_eq!(params["bodies"], json!(["Rod"]));
                        assert_eq!(params["ignore_thread_engagement"], false);
                        let host = &params["against"][0];
                        let mut reply = json!({"checked":1,"count":0,"interferences":[],"unchecked":[],"truncated":false,
                            "budget_exceeded":false,"skipped_pairs":0,"pairs_candidate":1,"pairs_cleared":0,
                            "pairs_intersected":1,"pairs_not_checked":0,"pairs_excluded":0});
                        if host == "Base" {
                            reply["count"] = json!(1);
                            reply["interferences"] = json!([{"a":"Base","b":"Rod","volume_mm3":2.3,"center":[1,2,1],
                                "bbox":{"min":[0,1,0],"max":[2,3,2]},"intent":"unintended"}]);
                            if trace_path.with_extension("joint").exists() {
                                reply["thread_engagements"] = json!([{"a":"Rod","b":"Base","designation":"M5","engagement_length_mm":7.5}]);
                            }
                        } else if host == "Bracket" && trace_path.with_extension("joint").exists() {
                            reply["pairs_intersected"] = json!(0);
                            reply["pairs_cleared"] = json!(1);
                        } else {
                            assert_eq!(host, "Bracket (Right/Part)");
                            reply["unchecked"] = json!([{"a":"Rod","b":host,"reason":"open body"}]);
                        }
                        reply
                    }
                    Some("inspect.hole_stacks")
                        if trace_path.with_extension("pattern").exists() =>
                    {
                        if trace_path.with_extension("loose").exists() {
                            json!({"stacks":[],"unchecked":[],"lone":[{"body":"Ring","at":[100,2,0],"axis":[0,0,1],"depth_mm":1,"d_mm":5.2}]})
                        } else if trace_path.with_extension("single").exists() {
                            let lone=(0..4).map(|i|json!({"body":"Bracket","at":[1+i*12,2,0],"axis":[0,0,1],"depth_mm":9,"d_mm":if trace_path.with_extension("small").exists(){4.2}else{5.3}})).collect::<Vec<_>>();
                            json!({"stacks":[],"unchecked":[],"lone":lone})
                        } else {
                            let mut stacks = Vec::new();
                            for i in 0..5 {
                                let x = 1 + i * 12;
                                let mut layers = vec![
                                    json!({"body":"Bracket","d_mm":5.3,"t":[0,5]}),
                                    json!({"body":"Bracket (Right)","d_mm":if i==4 {6.}else{5.3},"t":[5,9]}),
                                ];
                                let ring = i < 2
                                    || (i == 2 && trace_path.with_extension("mixed").exists());
                                if ring {
                                    let body = ["Ring", "Ring (Ring:2)", "Ring (Ring:3)"][i];
                                    layers.push(json!({"body":body,"d_mm":5.2,"t":[9,10]}));
                                }
                                if i == 1 {
                                    layers.reverse();
                                    for l in &mut layers {
                                        let t = &l["t"];
                                        l["t"] = json!([
                                            10 - t[1].as_i64().ok_or("end")?,
                                            10 - t[0].as_i64().ok_or("start")?
                                        ]);
                                    }
                                    stacks.push(json!({"start":[x,2,10],"end":[x,2,0],"axis":[0,0,-1],"grip_mm":10,"layers":layers}));
                                } else {
                                    let end = if ring { 10 } else { 9 };
                                    stacks.push(json!({"start":[x,2,0],"end":[x,2,end],"axis":[0,0,1],"grip_mm":end,"layers":layers}));
                                }
                            }
                            let mut lone = Vec::new();
                            if trace_path.with_extension("beyond").exists() {
                                // 杆从 z=0 到 z=10，垫圈在杆端之外，不能仅凭同串归给这根杆。
                                stacks[0]["layers"][2]["t"] = json!([10, 11]);
                                stacks[0]["layers"][1]["t"] = json!([5, 10]);
                                stacks[0]["end"] = json!([1, 2, 11]);
                                stacks[0]["grip_mm"] = json!(11);
                            }
                            if trace_path.with_extension("split").exists() {
                                stacks[0]["start"] = json!([1, 2, 1]);
                                for l in stacks[0]["layers"].as_array_mut().ok_or("layers")? {
                                    let t = &l["t"];
                                    l["t"] = json!([
                                        (t[0].as_i64().ok_or("start")? - 1).max(0),
                                        t[1].as_i64().ok_or("end")? - 1
                                    ]);
                                }
                                stacks[0]["grip_mm"] = json!(9);
                                lone.push(json!({"body":"Bracket","at":[1,2,0],"axis":[0,0,1],"depth_mm":1,"d_mm":5.3}));
                            }
                            json!({"stacks":stacks,"unchecked":[],"lone":lone})
                        }
                    }
                    Some("inspect.hole_stacks") if trace_path.with_extension("joint").exists() => {
                        json!({
                        "stacks":[{"axis":[0,0,-1],"start":[1,2,10],"end":[1,2,0],"grip_mm":10,
                        "layers":[{"body":"Bracket","d_mm":5.3,"t":[0,2]},{"body":"Base","d_mm":4.2,"t":[2,10]}]}],
                        "unchecked":[],"lone":[]})
                    }
                    Some("inspect.hole_stacks") if trace_path.with_extension("scene").is_file() => {
                        let scene_file = trace_path.with_extension("scene");
                        let scene: Value = serde_json::from_slice(&fs::read(scene_file)?)?;
                        if scene["hole_stacks_error"].as_bool() == Some(true) {
                            return Err("simulated hole_stacks failure".into());
                        }
                        scene["hole_stacks"].clone()
                    }
                    Some("inspect.hole_stacks") => {
                        assert_eq!(params, &json!({}));
                        let stack = |body: &str| {
                            json!({
                                "axis":[0,0,-1],"start":[1,2,10],"end":[1,2,0],"grip_mm":10,
                                "layers":[
                                    {"body":"Base","d_mm":5,"t":[0,2]},
                                    {"body":body,"d_mm":6,"t":[2,7],"slot":{"length_mm":9,"along":[1,0,0]}},
                                    {"body":"Base","d_mm":4,"t":[7,10],"slot":null}
                                ]
                            })
                        };
                        let mut combined = stack("Ring");
                        combined["layers"][0]["body"] = json!("Ring");
                        combined["layers"][1]["body"] = json!("Bracket");
                        combined["layers"][2]["body"] = json!("Bracket");
                        let mut unrelated = stack("Root body");
                        unrelated["start"] = json!([100, 0, 0]);
                        unrelated["layers"][0]["body"] = json!("Other root body");
                        unrelated["layers"][2]["body"] = json!("Other root body");
                        json!({"stacks":[stack("Bracket"),stack("Bracket (Right/Part)"),combined,unrelated],"lone":[],
                            "unchecked":[{"body":"Pad","reason":"mesh"}]})
                    }
                    Some("inspect.clearance") => {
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
                            assert_eq!(params["bodies"], json!(["Bracket"]));
                            assert_eq!(params["against"], json!(["Bracket (Right/Part)"]));
                            json!({"pairs":[]})
                        }
                    }
                    Some("browser.visibility") => {
                        if params["isolate"] == true {
                            isolated = params["paths"].as_array().ok_or("isolate paths")?.clone();
                        }
                        json!({})
                    }
                    Some("appearance.assign") if params["faces"].is_array() => {
                        assert!(params["faces"][0]["body"].is_string());
                        json!({})
                    }
                    Some("appearance.assign") => {
                        if trace_path.with_extension("pattern").exists() {
                            let components = params["components"].as_array().ok_or("components")?;
                            assert!(
                                !components.is_empty()
                                    && components.iter().all(|v| v == "90" || v == "92")
                            );
                        } else if !trace_path.with_extension("scene").is_file() {
                            assert_eq!(params["components"], json!(["90"]));
                        }
                        json!({})
                    }
                    Some("view.pick")
                        if trace_path.with_extension("parts").exists()
                            && !trace_path.with_extension("sequence").exists()
                            && params["rays"][0]["dir"][2] == 0. =>
                    {
                        let rays = params["rays"].as_array().ok_or("rays")?;
                        assert_eq!(rays.len(), 4);
                        let hits=rays.iter().map(|ray| {
                            let point=|t:f64|[0,1,2].map(|i|ray["origin"][i].as_f64().unwrap_or_default()+t*ray["dir"][i].as_f64().unwrap_or_default());
                            json!([{"occurrence":[11],"point":point(0.3)},{"occurrence":[12],"point":point(0.)},{"occurrence":[13],"point":point(0.65)},{"occurrence":[2],"point":point(0.65)}])
                        }).collect::<Vec<_>>();
                        json!({"hits":hits})
                    }
                    Some("view.pick") if trace_path.with_extension("sequence").exists() => {
                        assert_eq!(params["all"], true);
                        let mut hits = Vec::new();
                        for r in params["rays"].as_array().ok_or("rays")? {
                            let origin: [f64; 3] = serde_json::from_value(r["origin"].clone())?;
                            let dir: [f64; 3] = serde_json::from_value(r["dir"].clone())?;
                            let [x, y, _] = origin;
                            let up = dir.iter().sum::<f64>() > 0.;
                            if trace_path.with_extension("tube").exists() {
                                // 斜放的套管 3 套在方截面的 2 上，棱角穿过管壁。其他方向上 2 前后包住 3。
                                let offset = [x - 10., y - 2., origin[2] - 3.];
                                let dot =
                                    |d: [f64; 3]| (0..3).map(|i| offset[i] * d[i]).sum::<f64>();
                                let (u, v, t) = (dot([-0.8, 0.6, 0.]), offset[2], dot(dir));
                                let r = u.hypot(v);
                                let held = u.abs() <= 3.2 && v.abs() <= 3.2 && r <= 4.;
                                let found = if (dir[0] * 0.8 - dir[1] * 0.6).abs() > 1e-6
                                    || dir[2] != 0.
                                {
                                    vec![(3, -1.), (2, -2.)]
                                } else {
                                    [(3, 0., (3.25..=3.5).contains(&r)), (2, -7., held)]
                                        .into_iter()
                                        .filter(|(.., hit)| *hit)
                                        .map(|(id, end, _)| (id, if up { end } else { -50. + end }))
                                        .collect()
                                };
                                hits.push(json!(
                                    found
                                        .into_iter()
                                        .map(|(id, end)| {
                                            let point =
                                                [0, 1, 2].map(|i| origin[i] + (end - t) * dir[i]);
                                            json!({"occurrence":[id],"point":point})
                                        })
                                        .collect::<Vec<_>>()
                                ));
                                continue;
                            }
                            if dir[2] == 0. {
                                // 侧向：两板各在自己的高度上，互不遮挡；否则下板前后包住上板。
                                let open = trace_path.with_extension("sideways").exists();
                                let upper = origin[2] > 3.5;
                                let along: f64 = (0..3).map(|i| origin[i] * dir[i]).sum();
                                let found = [(3, 1.), (2, 2.)]
                                    .iter()
                                    .filter(|(id, _)| !open || (*id == 3) == upper)
                                    .map(|(id, half)| {
                                        let point =
                                            [0, 1, 2].map(|i| origin[i] - (along + half) * dir[i]);
                                        json!({"occurrence":[id],"point":point})
                                    })
                                    .collect::<Vec<_>>();
                                hits.push(json!(found));
                                continue;
                            }
                            // 下板 2、上板 3，螺钉 7 压在上板上。整机取线各只碰到一块板，
                            // 对两件补线时才同时命中。
                            let pair = params["bodies"].is_array();
                            // 首条补线两侧各 0.06 mm（`wide` 时 0.2 mm）内下板包住上板，再往外只有加高的下板。
                            let contact = trace_path.with_extension("contact");
                            let (mut top, mut upper) = (3., true);
                            if pair && contact.exists() {
                                if fs::read(&contact)?.is_empty() {
                                    fs::write(&contact, x.to_string())?;
                                }
                                let center: f64 = fs::read_to_string(&contact)?.parse()?;
                                let half = if trace_path.with_extension("wide").exists() {
                                    0.2
                                } else {
                                    0.06
                                };
                                if x > center - half {
                                    top = 9.;
                                    upper = x < center + half;
                                }
                            }
                            let found = [(2, 0., top), (3, 4., 7.), (7, 7., 11.)]
                                .into_iter()
                                .filter(|(id, ..)| if pair { *id == 2 || *id == 3 && upper } else { (*id == 2) == (x < 26.) })
                                .map(|(id, lo, hi)| json!({"occurrence":[id],"point":[x,y,if up {lo} else {hi}]}))
                                .collect::<Vec<_>>();
                            hits.push(json!(found));
                        }
                        json!({"hits":hits})
                    }
                    Some("view.pick") if trace_path.with_extension("graph").exists() => {
                        let mut hits = Vec::new();
                        for r in params["rays"].as_array().ok_or("rays")? {
                            let [x, y, z]: [f64; 3] = serde_json::from_value(r["origin"].clone())?;
                            let dz = r["dir"][2].as_f64().ok_or("axis")?;
                            if trace_path.with_extension("clear").exists() {
                                hits.push(Value::Null);
                                continue;
                            }
                            if x == 1. && trace_path.with_extension("dense").exists() {
                                hits.push(Value::Array((100..500).map(|b| json!({"occurrence":[b],"point":[x,y,z+dz*f64::from(b)]})).collect()));
                                continue;
                            }
                            let blocker = if x == 1. {
                                Some(8)
                            } else if x == 25. {
                                Some(5)
                            } else {
                                None
                            };
                            hits.push(blocker.map_or(
                                Value::Null,
                                |b| json!([{"occurrence":[b],"point":[x,y,z+dz*2.]}]),
                            ));
                        }
                        json!({"hits":hits})
                    }
                    Some("view.pick") if trace_path.with_extension("access").exists() => {
                        let rays = params["rays"].as_array().ok_or("access rays")?;
                        assert_eq!(params["all"], true);
                        let mut hits = vec![Value::Null; rays.len()];
                        for (i, r) in rays.iter().enumerate() {
                            let [x, y, z]: [f64; 3] = serde_json::from_value(r["origin"].clone())?;
                            assert_eq!(z, 12.);
                            assert_eq!(r["dir"][2], 1.);
                            if i == 0 {
                                hits[i] = json!([{"occurrence":[5],"point":[x,y,z]}, {"occurrence":[5,2],"point":[x,y,z+1.]}, {"occurrence":[3],"point":[x,y,z+2.]},{"occurrence":[],"point":[x,y,z+4.]},{"occurrence":[11],"point":[x,y,z+60.]}]);
                            }
                            if i == 9 {
                                assert!(((x - 1.).hypot(y - 2.) - 4.).abs() < 1e-6);
                                hits[i] = json!([{"occurrence":[8],"point":[x,y,z+3.]}]);
                            }
                        }
                        json!({"hits":hits})
                    }
                    Some("view.pick") if trace_path.with_extension("scene").is_file() => {
                        let scene: Value =
                            serde_json::from_slice(&fs::read(trace_path.with_extension("scene"))?)?;
                        let mut answers = Vec::new();
                        for ray in params["rays"].as_array().ok_or("rays")? {
                            let origin: [f64; 3] = serde_json::from_value(ray["origin"].clone())?;
                            let dir: [f64; 3] = serde_json::from_value(ray["dir"].clone())?;
                            let mut hits = Vec::new();
                            for part in scene["properties"]
                                .as_object()
                                .ok_or("properties")?
                                .values()
                            {
                                let bbox = &part["bodies"][0]["bbox"];
                                let (mut enter, mut leave) = (f64::MIN, f64::MAX);
                                for i in 0..3 {
                                    let at = |side: &str| {
                                        (bbox[side][i].as_f64().unwrap_or_default() - origin[i])
                                            / dir[i]
                                    };
                                    enter = enter.max(at("min").min(at("max")));
                                    leave = leave.min(at("min").max(at("max")));
                                }
                                let asked = params["bodies"]
                                    .as_array()
                                    .is_none_or(|own| own.contains(&part["bodies"][0]["name"]));
                                if enter <= leave
                                    && enter >= 0.0
                                    && asked
                                    && isolated.contains(&part["path"])
                                {
                                    hits.push((enter, part["path"].clone()));
                                }
                            }
                            hits.sort_by(|a, b| a.0.total_cmp(&b.0));
                            answers.push(
                                hits.into_iter()
                                    .map(|(t, path)| {
                                        let point = [0, 1, 2].map(|i| origin[i] + t * dir[i]);
                                        json!({"occurrence": path, "point": point})
                                    })
                                    .collect::<Vec<_>>(),
                            );
                        }
                        json!({"hits": answers})
                    }
                    Some("view.pick") => {
                        let count = params["rays"].as_array().ok_or("pick rays")?.len();
                        // 装配组图只对首个焦点件拾取，其余隔离件仅作参照。
                        let focus_count = if trace_path.with_extension("split").exists() {
                            1
                        } else {
                            isolated.len()
                        };
                        assert!(!isolated.is_empty() && count.is_multiple_of(focus_count));
                        let hits: Vec<_> = (0..count)
                            .map(|i| {
                                let k = i / (count / focus_count);
                                // 同名件重排或只画第二件时，命中仍在上面声明的实例包围盒中。
                                let x = if isolated[k] == json!([2, 6]) { 2 } else { 22 };
                                json!([{"point":[x,2,4],"occurrence":isolated[k]}])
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
                    let scene = trace_path.with_extension("scene");
                    let mut png = if scene.is_file() {
                        let scene = serde_json::from_slice(&fs::read(scene)?)?;
                        scene_screenshot(args, &scene, &isolated)?
                    } else {
                        peer_screenshot(args)?
                    };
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
        Self::with_step(native, "")
    }

    fn with_step(native: Option<(&Path, &Path)>, products: &str) -> Result<Self> {
        let dir = TempDir::new()?;
        let step = dir.path().join("controlled.step");
        let (exe, drawing, tree) = if let Some((exe, source)) = native {
            sample::assert_solidcraft_pin(exe)?;
            fs::copy(source, &step)?;
            let tree = SolidCraft::new(exe).assembly(&step, &dir.path().join("cad-cache"))?;
            (exe.to_owned(), "cylinder_twice", tree)
        } else {
            // 协议替身不解析几何；这个原件仅用于走归档、哈希和会话打开。
            fs::write(
                &step,
                format!("ISO-10303-21;\n{products}END-ISO-10303-21;\n"),
            )?;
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

    /// 图号一致、图纸 2 件而 BOM 写 3 件：第 2 行停在待复核。
    async fn with_unsettled_row() -> Result<Self> {
        let studio = Self::new(None)?;
        studio.recipe(TARGET, 2).await?;
        studio.archive(|record| {
            record["bom"][0]["qtyProduct"] = json!({"kind":"count","value":3});
        })?;
        Ok(studio)
    }

    fn store(&self) -> Result<Store> {
        Ok(Store::open(self.dir.path().join("studio"))?)
    }

    fn archive(&self, change: impl FnOnce(&mut Value)) -> Result {
        let path = self.store()?.project_file(PROJECT, "ingest.json")?;
        let mut record = serde_json::from_slice(&fs::read(&path)?)?;
        change(&mut record);
        fs::write(path, serde_json::to_vec(&record)?)?;
        Ok(())
    }

    /// 绕过写入校验直接改页，复现升级前留下的数据。
    fn edit_target(&self, change: impl FnOnce(&mut sop_model::MaterialLine)) -> Result {
        let mut store = self.store()?;
        let project = store.project(PROJECT)?;
        let mut page = store.page(PROJECT, TARGET)?;
        change(page.materials.first_mut().ok_or("物料行")?);
        store.put_project(&project, &[page])?;
        Ok(())
    }

    /// 工程师在资料页的裁定。
    async fn review_row(&self, row: u32, verdict: &str, occurrences: &[&str]) -> Result {
        let table = self.api("bom-reviews", None).await?;
        let line = table["rows"]
            .as_array()
            .and_then(|rows| rows.iter().find(|line| line["bomRow"] == row))
            .ok_or("复核表没有这一行")?;
        let body = json!({"verdict":verdict,"occurrences":occurrences,"by":"王工",
            "stepSha256":table["stepSha256"],"bomEvidenceSha256":line["bomEvidenceSha256"]});
        self.api(&format!("bom-reviews/{row}"), Some(&body)).await?;
        Ok(())
    }

    async fn write_materials(&self, cells: &[(&str, &str, &str)], ok: bool) -> Result<Value> {
        let version = self.targets(TARGET).await?["version"].clone();
        let cells: Vec<_> = cells
            .iter()
            .map(|(part_no, attr, value)| {
                json!({"target":{"kind":"material","partNo":part_no,"attr":attr},"value":value,
                    "rationale":"按工艺路线核对","sources":[{"kind":"cad","reference":"2/6"}]})
            })
            .collect();
        self.tool(
            "write_page",
            json!({"pageId":TARGET,"baseVersion":version,"cells":cells}),
            ok,
        )
        .await
    }

    async fn draft_operation(&self, page: &str, change: Value) -> Result {
        let mut args = json!({"pageId":page,"baseVersion":self.targets(page).await?["version"],
            "rationale":"按工艺路线分料","sources":[{"kind":"routing","reference":"合成工艺路线"}]});
        for (key, value) in change.as_object().ok_or("分料")? {
            args[key] = value.clone();
        }
        self.tool("draft_operation", args, true).await?;
        Ok(())
    }

    /// 按 BOM 行给 A02 分料，每行 1 件。
    async fn allocate(&self, rows: &[u32]) -> Result {
        let materials: Vec<_> = rows
            .iter()
            .map(|row| {
                json!({"kind":"bom","bomRow":row,"quantity":{"kind":"count","value":1},
                    "basis":{"kind":"routing","reference":"合成工艺路线 工序 A02 用量栏"}})
            })
            .collect();
        self.draft_operation(TARGET, json!({"materials":materials}))
            .await
    }

    async fn material(&self) -> Result<Value> {
        let page = self
            .tool("assembly_materials", json!({"pageId":TARGET}), true)
            .await?;
        Ok(page["materials"]["items"][0].clone())
    }

    async fn render_both(&self) -> Result {
        let queued = self
            .tool("render", order(TARGET, &["2/6", "3/6"]), true)
            .await?;
        let job = self.finish(&queued["jobId"], 60).await?;
        assert_eq!(job["state"]["kind"], "done", "{job}");
        Ok(())
    }

    /// 正式出图被拒，理由指向 BOM 复核。
    async fn render_waits_for_review(&self) -> Result {
        let refused = self
            .tool("render", order(TARGET, &["2/6", "3/6"]), false)
            .await?;
        assert_waits_for_review(&refused);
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
async fn rendering_the_same_slot_on_two_figure_pages_keeps_both_views() -> Result {
    let studio = Studio::new(None)?;
    studio.recipe(TARGET, 2).await?;
    let mut request = order(TARGET, &["2/6", "3/6"]);
    request["order"]["figurePage"] = json!(0);
    studio.tool("render", request.clone(), false).await?;
    for (figure, intent) in [
        (1, "核对整机安装方位"),
        (2, "分开核对局部安装孔"),
        (2, "复核局部安装孔"),
    ] {
        request["order"]["figurePage"] = json!(figure);
        request["order"]["intent"] = json!(intent);
        let receipt = studio.tool("render", request.clone(), true).await?;
        assert_eq!(
            studio.finish(&receipt["jobId"], 60).await?["state"]["kind"],
            "done"
        );
    }
    let ordinary = studio
        .tool("render_targets", json!({"pageId":TARGET,"slot":SLOT}), true)
        .await?;
    assert_eq!(ordinary["cad"]["intent"], "核对整机安装方位");
    let continuation = studio
        .tool(
            "render_targets",
            json!({"pageId":TARGET,"slot":SLOT,"figurePage":2}),
            true,
        )
        .await?;
    assert_eq!(continuation["cad"]["intent"], "复核局部安装孔");
    assert_eq!(continuation["figurePages"], json!([1, 2]));
    let mut store = Store::open(studio.dir.path().join("studio"))?;
    let page = store.page(PROJECT, TARGET)?;
    let local_id = format!("{PANEL}p2");
    assert_eq!(page.panels.len(), 2);
    assert!(page.panels.iter().any(|panel| panel.id == local_id));
    let revision = store.generate(PROJECT)?;
    let (_, bytes) = store.revision_bytes(PROJECT, revision.number)?;
    let workbook = sop_writer::BookView::open(&bytes)?;
    let figure_sheet = format!("{}~F2", page.sheet_name);
    let preview: sop_model::SheetPreview = serde_json::from_value(
        studio
            .api(&format!("pages/{TARGET}/worksheet?part=2"), None)
            .await?,
    )?;
    assert_eq!(preview.sheet, figure_sheet);
    let first = workbook.sheet(&page.sheet_name)?;
    let second = workbook.sheet(&figure_sheet)?;
    assert!(first.shape(PANEL).is_some());
    assert!(first.shape(&local_id).is_none());
    assert!(second.shape(PANEL).is_none());
    assert!(second.shape(&local_id).is_some());
    assert!(preview.shapes.iter().any(|shape| shape.name == local_id));
    assert!(!preview.shapes.iter().any(|shape| shape.name == PANEL));
    let callouts: Vec<_> = page
        .callouts
        .iter()
        .filter(|c| c.panel_id == local_id)
        .collect();
    assert!(!callouts.is_empty());
    for callout in callouts {
        assert!(first.shape(&callout.id).is_none());
        assert!(second.shape(&callout.id).is_some());
        assert!(preview.shapes.iter().any(|shape| shape.name == callout.id));
    }
    Ok(())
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

/// 图号一致但件数不符时，指认和正式出图都要等工程师确认，撤回后又停下。
#[tokio::test]
async fn a_row_that_does_not_match_waits_for_the_engineer_before_designation_and_render() -> Result
{
    let studio = Studio::new(None)?;
    studio.recipe(TARGET, 2).await?;
    let store = Store::open(studio.dir.path().join("studio"))?;
    let archive = store.project_file(PROJECT, "ingest.json")?;
    let mut record: Value = serde_json::from_slice(&fs::read(&archive)?)?;
    record["bom"][0]["qtyProduct"] = json!({"kind":"count","value":3});
    fs::write(&archive, serde_json::to_vec(&record)?)?;

    let materials = studio
        .tool("assembly_materials", json!({"pageId":TARGET}), true)
        .await?;
    let material = &materials["materials"]["items"][0];
    assert_eq!(material["status"], "needsReview", "{material}");
    assert_eq!(material["matchState"], "needsReview");
    assert_eq!(material["pending"], true);
    assert_eq!(material["reliable"], json!([]));
    assert_eq!(
        material["differences"],
        json!([{"field":"count","bom":"3","model":"2"}])
    );
    let designate = async |ok: bool| {
        let version = studio.targets(TARGET).await?["version"].clone();
        studio
            .tool(
                "write_page",
                json!({"pageId":TARGET,"baseVersion":version,"cells":[{
                    "target":{"kind":"material","partNo":material["partNo"],"attr":"occurrences"},
                    "value":"2/6\n3/6","rationale":"图号一致，两处位置与工艺路线相符",
                    "sources":[{"kind":"cad","reference":"2/6"}]
                }]}),
                ok,
            )
            .await
    };
    for refused in [
        designate(false).await?,
        studio
            .tool("render", order(TARGET, &["2/6", "3/6"]), false)
            .await?,
    ] {
        assert!(
            refused
                .as_str()
                .is_some_and(|reason| reason.contains("件数 BOM 3，图纸 2")),
            "{refused}"
        );
    }

    let table = studio.api("bom-reviews", None).await?;
    let mut decision = json!({
        "verdict":"confirmed","occurrences":["2/6","3/6"],"stepSha256":table["stepSha256"],
        "bomEvidenceSha256":table["rows"][0]["bomEvidenceSha256"],"by":"王工"
    });
    studio.api("bom-reviews/2", Some(&decision)).await?;
    designate(true).await?;
    let queued = studio
        .tool("render", order(TARGET, &["2/6", "3/6"]), true)
        .await?;
    let done = studio.finish(&queued["jobId"], 60).await?;
    assert_eq!(done["state"]["kind"], "done", "{done}");

    decision["verdict"] = json!("withdrawn");
    decision["occurrences"] = json!([]);
    studio.api("bom-reviews/2", Some(&decision)).await?;
    studio
        .tool("render", order(TARGET, &["2/6", "3/6"]), false)
        .await?;
    Ok(())
}

fn assert_waits_for_review(refused: &Value) {
    assert!(
        refused
            .as_str()
            .is_some_and(|reason| reason.contains("BOM 第 2 行和 STEP 还没对上")),
        "{refused}"
    );
}

/// 物料行属于哪一行 BOM 由分料来源决定，改料号、重新分料和换序都不能让登记过的实例脱离判定。
#[tokio::test]
async fn renaming_or_redrafting_a_material_does_not_detach_it_from_its_bom_row() -> Result {
    let studio = Studio::with_unsettled_row().await?;
    studio.review_row(2, "confirmed", &["2/6", "3/6"]).await?;
    studio
        .write_materials(&[("PART-1", "occurrences", "2/6\n3/6")], true)
        .await?;
    let refused = studio
        .write_materials(&[("PART-1", "partNo", "RENAMED-1")], false)
        .await?;
    assert!(
        refused
            .as_str()
            .is_some_and(|reason| reason.contains("不能改料号")),
        "{refused}"
    );
    studio.render_both().await?;

    // 升级前已经改过料号的页。
    studio.edit_target(|line| line.part_no = "RENAMED-1".into())?;
    assert_eq!(studio.material().await?["bomRow"], 2);
    studio.render_both().await?;
    studio.review_row(2, "withdrawn", &[]).await?;
    studio.render_waits_for_review().await?;
    let material = studio.material().await?;
    assert_eq!(material["bomRow"], 2);
    assert_eq!(material["matchState"], "needsReview");
    assert_eq!(material["status"], "needsReview");
    studio.review_row(2, "rejected", &["2/6", "3/6"]).await?;
    studio.render_waits_for_review().await?;
    assert_eq!(studio.material().await?["matchState"], "notFound");

    studio.review_row(2, "withdrawn", &[]).await?;
    let basis = json!({"kind":"routing","reference":"合成工艺路线 工序 A02 用量栏"});
    studio
        .draft_operation(
            TARGET,
            json!({"materials":[{"kind":"bom","bomRow":2,"quantity":{"kind":"count","value":2},"basis":basis}]}),
        )
        .await?;
    studio.render_waits_for_review().await?;
    studio
        .write_materials(&[("PART-1", "partNo", "RENAMED-2")], true)
        .await?;
    assert_waits_for_review(
        &studio
            .write_materials(&[("RENAMED-2", "occurrences", "2/6\n3/6")], false)
            .await?,
    );
    Ok(())
}

/// 同一次写入里先对调料号再指认，按改名后的那一行校验。
#[tokio::test]
async fn swapping_part_numbers_in_one_write_cannot_borrow_another_rows_instances() -> Result {
    let studio = Studio::new(None)?;
    studio.archive(|record| {
        let mut second = record["bom"][0].clone();
        second["row"] = json!(3);
        second["sequence"] = json!("2");
        second["partNo"] = json!("PART-2");
        second["name"] = json!("压板");
        second["drawingNo"] = json!("PL-7700");
        second["source"]["reference"] = json!("第3行");
        if let Some(lines) = record["bom"].as_array_mut() {
            lines.push(second);
        }
    })?;
    let line = |row: u32| {
        json!({"kind":"bom","bomRow":row,"quantity":{"kind":"count","value":2},
            "basis":{"kind":"routing","reference":"合成工艺路线 工序 A02 用量栏"}})
    };
    studio
        .draft_operation(
            TARGET,
            json!({"kind":"assembly","materials":[line(2), line(3)]}),
        )
        .await?;
    let refused = studio
        .write_materials(
            &[
                ("PART-1", "partNo", "SPARE"),
                ("PART-2", "partNo", "PART-1"),
                ("PART-1", "occurrences", "2/6\n3/6"),
            ],
            false,
        )
        .await?;
    assert!(
        refused
            .as_str()
            .is_some_and(|reason| reason.contains("BOM 第 3 行")),
        "{refused}"
    );
    studio
        .write_materials(&[("PART-1", "occurrences", "2/6\n3/6")], true)
        .await?;
    studio.render_both().await?;
    Ok(())
}

/// 复述的预制件没有自己的 BOM 行，但它的实例仍是未对上行的候选。
#[tokio::test]
async fn a_restated_prefab_cannot_use_candidates_of_an_unsettled_row() -> Result {
    let studio = Studio::with_unsettled_row().await?;
    studio
        .draft_operation(OTHER, json!({"kind":"prefabrication"}))
        .await?;
    studio
        .draft_operation(
            TARGET,
            json!({"materials":[{"kind":"restated","operationId":OTHER,"name":"支架预制件","count":2,
                "basis":{"kind":"routing","reference":"合成工艺路线 工序 A02"}}]}),
        )
        .await?;
    let designate = async |value: &str, ok: bool| {
        studio
            .write_materials(&[(OTHER, "occurrences", value)], ok)
            .await
    };
    assert_waits_for_review(&designate("2/6\n3/6", false).await?);
    // 节点里只有未对上的候选，指认节点等于指认候选。
    assert_waits_for_review(&designate("2\n3", false).await?);
    studio.edit_target(|line| line.occurrences = vec!["2".into(), "3".into()])?;
    assert_waits_for_review(
        &studio
            .tool("render", order(TARGET, &["2", "3"]), false)
            .await?,
    );
    studio.edit_target(|line| line.occurrences.clear())?;
    // 节点里还有别的零件时照常指认和出图，但不能把别的零件藏起来只画候选。
    studio.archive(|record| {
        if let Some(parts) = record["matches"]["unmatchedOccurrences"].as_array_mut() {
            for group in ["2", "3"] {
                parts.push(json!({"occurrenceId":format!("{group}/7"),"path":["PIN:1"],
                    "componentName":"PIN","bodies":["Pin"],"subtreeBodyCount":1}));
            }
        }
    })?;
    designate("2\n3", true).await?;
    studio
        .tool("render", order(TARGET, &["2", "3"]), true)
        .await?;
    let mut hiding = order(TARGET, &["2", "3"]);
    hiding["order"]["hidden"] = json!(["2/7", "3/7"]);
    assert_waits_for_review(&studio.tool("render", hiding, false).await?);

    studio.edit_target(|line| line.occurrences = vec!["2/6".into(), "3/6".into()])?;
    studio.render_waits_for_review().await?;
    let material = studio.material().await?;
    assert_eq!(material["status"], "needsReview", "{material}");
    assert_eq!(material["matchState"], "needsReview");
    assert_eq!(material["pending"], true);

    studio.review_row(2, "confirmed", &["2/6", "3/6"]).await?;
    designate("2/6\n3/6", true).await?;
    studio.render_both().await?;
    let material = studio.material().await?;
    assert_eq!(material["status"], "registered", "{material}");
    assert_eq!(material["pending"], false);
    Ok(())
}

/// 第 2 行没对上，候选 2/6、3/6；第 3 行组件认定 2（里面还有 2/7）；第 4 行认定 4；5 没人认领。
/// A02 分了第 3、4 行。
async fn with_matched_group() -> Result<Studio> {
    let studio = Studio::with_unsettled_row().await?;
    studio.archive(|record| {
        for (row, drawing, name, occurrence, bodies) in [
            (3, "GR-500", "支架组件", "2", 0),
            (4, "WS-40", "垫圈", "4", 1),
        ] {
            let mut line = record["bom"][0].clone();
            line["row"] = json!(row);
            line["sequence"] = json!((row - 1).to_string());
            line["partNo"] = json!(format!("PART-{}", row - 1));
            line["name"] = json!(name);
            line["drawingNo"] = json!(drawing);
            line["qtyProduct"] = json!({"kind":"count","value":1});
            line["source"]["reference"] = json!(format!("第{row}行"));
            let mut found = record["matches"]["lines"][0].clone();
            found["row"] = json!(row);
            let mut candidate = found["candidates"][0].clone();
            candidate["occurrenceId"] = json!(occurrence);
            candidate["path"] = json!([format!("{drawing}:1")]);
            candidate["component"] = json!(drawing);
            candidate["bodyCount"] = json!(bodies);
            candidate["subtreeBodyCount"] = json!(2);
            candidate["basis"]["drawingNo"] = json!(drawing);
            found["candidates"] = json!([candidate]);
            if let Some(lines) = record["bom"].as_array_mut() {
                lines.push(line);
            }
            if let Some(lines) = record["matches"]["lines"].as_array_mut() {
                lines.push(found);
            }
        }
        if let Some(parts) = record["matches"]["unmatchedOccurrences"].as_array_mut() {
            parts.retain(|part| part["occurrenceId"] != "2");
            for (id, name) in [("2/7", "PIN"), ("5", "COVER")] {
                parts.push(json!({"occurrenceId":id,"path":[name],"componentName":name,
                    "bodies":["Solid"],"subtreeBodyCount":1}));
            }
        }
    })?;
    let table = studio.api("bom-reviews", None).await?;
    let states: Vec<_> = table["rows"]
        .as_array()
        .ok_or("复核表")?
        .iter()
        .map(|row| row["state"].clone())
        .collect();
    assert_eq!(states, ["needsReview", "matched", "matched"], "{table}");
    studio.allocate(&[3, 4]).await?;
    Ok(studio)
}

/// 对上的上级、空焦点的整机图，藏掉其他零件后只剩没对上的候选，都不能出图。
#[tokio::test]
async fn hiding_other_parts_cannot_single_out_an_unsettled_candidate() -> Result {
    let studio = with_matched_group().await?;
    let view = |purpose: &str, focus: &[&str], context: &[&str], hidden: &[&str]| {
        let mut args = order(TARGET, focus);
        args["order"]["purpose"] = json!(purpose);
        args["order"]["context"] = json!(context);
        args["order"]["hidden"] = json!(hidden);
        args
    };
    let mut labelled = view("localAssembly", &["2"], &[], &["2/7"]);
    labelled["order"]["focus"][0]["label"] = json!("支架");
    for refused in [
        labelled,
        view("localAssembly", &["2", "4"], &[], &["2/7"]),
        view("localAssembly", &["2"], &["4"], &["2/07"]),
        view("localAssembly", &["4"], &["3/6"], &["4"]),
        view("overview", &["2"], &[], &["2/7"]),
        view("overview", &[], &[], &["2/7", "4", "5"]),
        view("overview", &[], &["2/6"], &["2/7", "3", "4", "5"]),
        view("overview", &["4"], &[], &["2/7", "4", "5"]),
    ] {
        assert_waits_for_review(&studio.tool("render", refused, false).await?);
    }
    assert!(!studio.dir.path().join("rpc.jsonl").exists());
    for allowed in [
        view("overview", &[], &[], &[]),
        view("overview", &[], &[], &["5"]),
        view("overview", &[], &[], &["3", "4", "5"]),
        view("localAssembly", &["2"], &[], &[]),
        view("localAssembly", &["2"], &[], &["2/6"]),
        view("localAssembly", &["4"], &["5"], &["3"]),
    ] {
        let queued = studio.tool("render", allowed, true).await?;
        studio.finish(&queued["jobId"], 60).await?;
    }
    Ok(())
}

/// 候选装配里的零件被工程师否认后，藏掉别的零件或指认上级节点，画的仍是没对上的装配。
#[tokio::test]
async fn rejecting_the_parts_inside_does_not_free_the_candidate_assembly() -> Result {
    let studio = Studio::with_unsettled_row().await?;
    studio.archive(|record| {
        let base = record["matches"]["lines"][0]["candidates"][0].clone();
        let part = |id: &str, bodies: u32, subtree: u32| {
            let mut part = base.clone();
            part["occurrenceId"] = json!(id);
            part["bodyCount"] = json!(bodies);
            part["subtreeBodyCount"] = json!(subtree);
            part
        };
        record["matches"]["lines"][0]["candidates"] = json!([
            part("2/6", 0, 3),
            part("2/6/1", 1, 1),
            part("2/6/2", 1, 1),
            part("2/6/3", 1, 1)
        ]);
        record["matches"]["unmatchedOccurrences"] = json!([]);
    })?;
    studio
        .draft_operation(OTHER, json!({"kind":"prefabrication"}))
        .await?;
    studio
        .draft_operation(
            TARGET,
            json!({"materials":[{"kind":"restated","operationId":OTHER,"name":"支架预制件","count":1,
                "basis":{"kind":"routing","reference":"合成工艺路线 工序 A02"}}]}),
        )
        .await?;
    studio
        .review_row(2, "rejected", &["2/6/1", "2/6/2", "2/6/3"])
        .await?;
    let table = studio.api("bom-reviews", None).await?;
    assert_eq!(table["rows"][0]["state"], "needsReview", "{table}");
    assert_eq!(
        table["rows"][0]["candidates"][0]["occurrences"],
        json!(["2/6"])
    );
    let designate = async |ok: bool| {
        studio
            .write_materials(&[(OTHER, "occurrences", "2")], ok)
            .await
    };
    assert_waits_for_review(&designate(false).await?);

    studio.archive(|record| {
        record["matches"]["unmatchedOccurrences"] = ["2/7", "5"]
            .map(|id| {
                json!({"occurrenceId":id,"path":["PIN"],"componentName":"PIN",
                    "bodies":["Pin"],"subtreeBodyCount":1})
            })
            .into();
    })?;
    designate(true).await?;
    let mut hiding = order(TARGET, &["2"]);
    hiding["order"]["hidden"] = json!(["2/7"]);
    assert_waits_for_review(&studio.tool("render", hiding, false).await?);
    let mut whole = order(TARGET, &[]);
    whole["order"]["purpose"] = json!("overview");
    whole["order"]["hidden"] = json!(["2/7", "5"]);
    assert_waits_for_review(&studio.tool("render", whole, false).await?);
    studio.tool("render", order(TARGET, &["2"]), true).await?;
    Ok(())
}

/// 待复核候选可以当参照件，但出图结果要说明它是哪一行的；藏起来或工程师确认后不再提示。
#[tokio::test]
async fn unsettled_context_is_drawn_and_reported() -> Result {
    let studio = Studio::new(None)?;
    studio.recipe(TARGET, 1).await?;
    // 第 2 行认定 2/6；第 3 行版次不同，候选 3/6。
    studio.archive(|record| {
        let mut line = record["bom"][0].clone();
        line["row"] = json!(3);
        line["sequence"] = json!("2");
        line["partNo"] = json!("PART-2");
        line["drawingNo"] = json!("BR-1200-A");
        line["source"]["reference"] = json!("第3行");
        let mut found = record["matches"]["lines"][0].clone();
        found["row"] = json!(3);
        for (found, id) in [
            (&mut record["matches"]["lines"][0], "2/6"),
            (&mut found, "3/6"),
        ] {
            let mut candidate = found["candidates"][0].clone();
            candidate["occurrenceId"] = json!(id);
            found["candidates"] = json!([candidate]);
        }
        found["candidates"][0]["basis"]["drawingNo"] = json!("BR-1200-A");
        found["candidates"][0]["basis"]["needsConfirmation"] = json!(true);
        found["candidates"][0]["rank"] = json!(3);
        if let Some(lines) = record["bom"].as_array_mut() {
            lines.push(line);
            for line in lines {
                line["qtyProduct"] = json!({"kind":"count","value":1});
            }
        }
        if let Some(lines) = record["matches"]["lines"].as_array_mut() {
            lines.push(found);
        }
    })?;
    let table = studio.api("bom-reviews", None).await?;
    assert_eq!(table["rows"][0]["state"], "matched", "{table}");
    assert_eq!(table["rows"][1]["state"], "needsReview", "{table}");
    fs::write(studio.dir.path().join("rpc.split"), b"")?;
    let notes = async |context: &[&str], hidden: &[&str]| -> Result<Vec<String>> {
        let mut args = order(TARGET, &["2/6"]);
        args["order"]["context"] = json!(context);
        args["order"]["hidden"] = json!(hidden);
        let queued = studio.tool("render", args, true).await?;
        let job = studio.finish(&queued["jobId"], 60).await?;
        assert_eq!(job["state"]["kind"], "done", "{job}");
        Ok(job["state"]["findings"]
            .as_array()
            .ok_or("findings")?
            .iter()
            .filter_map(|finding| finding["message"].as_str())
            .filter(|message| message.contains("待复核候选"))
            .map(str::to_owned)
            .collect())
    };
    let found = notes(&["3/6"], &[]).await?;
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("参照件 3/6 对应 BOM 第 3 行的待复核候选"),
        "{found:?}"
    );
    assert!(notes(&[], &[]).await?.is_empty());
    assert!(notes(&["3/6"], &["3/6"]).await?.is_empty());
    studio.review_row(3, "confirmed", &["3/6"]).await?;
    assert!(notes(&["3/6"], &[]).await?.is_empty());
    Ok(())
}

/// 参照件自己对上了、藏完只剩里面的候选时，要报候选那一行，不是参照件那一行。
#[tokio::test]
async fn a_context_opened_to_its_candidate_reports_the_waiting_row() -> Result {
    let studio = with_matched_group().await?;
    fs::write(studio.dir.path().join("rpc.split"), b"")?;
    let mut args = order(TARGET, &["4"]);
    args["order"]["context"] = json!(["2"]);
    args["order"]["hidden"] = json!(["2/7"]);
    let queued = studio.tool("render", args, true).await?;
    let job = studio.finish(&queued["jobId"], 60).await?;
    assert_eq!(job["state"]["kind"], "done", "{job}");
    let findings = job["state"]["findings"].to_string();
    assert!(
        findings.contains("参照件 2 对应 BOM 第 2 行的待复核候选"),
        "{findings}"
    );
    Ok(())
}

/// 物料不能改成另一行的料号，拿本行的零件冒充；其他编辑照常。
#[tokio::test]
async fn a_material_cannot_take_the_part_number_of_another_bom_row() -> Result {
    let studio = with_matched_group().await?;
    studio.allocate(&[4]).await?;
    for part_no in [
        "PART-1",
        " part-1 ",
        "PART—1",
        "ＰＡＲＴ－１",
        "PART\u{200b}-1",
        "PART\u{202d}-1",
    ] {
        let refused = studio
            .write_materials(
                &[
                    ("PART-3", "name", "支架"),
                    ("PART-3", "partNo", part_no),
                    (part_no.trim(), "occurrences", "4"),
                ],
                false,
            )
            .await?;
        assert!(
            refused
                .as_str()
                .is_some_and(|reason| reason.contains("BOM 第2行的料号")
                    && reason.contains("draft_operation")),
            "{refused}"
        );
    }
    studio
        .write_materials(
            &[
                ("PART-3", "name", "平垫圈"),
                ("PART-3", "partNo", "SPARE-3"),
                ("SPARE-3", "qtyPage", "1"),
            ],
            true,
        )
        .await?;
    assert_eq!(studio.material().await?["bomRow"], 4);
    // 旧页已经改成别的行的料号：仍对回原行，也能改回来。
    studio.edit_target(|line| line.part_no = "PART-1".into())?;
    assert_eq!(studio.material().await?["bomRow"], 4);
    studio
        .write_materials(&[("PART-1", "partNo", "PART-3")], true)
        .await?;
    studio
        .write_materials(&[("PART-3", "occurrences", "4")], true)
        .await?;
    studio.tool("render", order(TARGET, &["4"]), true).await?;
    Ok(())
}

/// 旧页登记的不是该行认定的实例时，说明该行认定的是哪几件。
#[tokio::test]
async fn a_misplaced_registration_names_the_settled_instances() -> Result {
    let studio = with_matched_group().await?;
    studio.allocate(&[4]).await?;
    studio.edit_target(|line| line.occurrences = vec!["5".into()])?;
    let refused = studio.tool("render", order(TARGET, &["5"]), false).await?;
    assert!(
        refused
            .as_str()
            .is_some_and(|reason| reason.contains("5 不是 BOM 第 4 行认定的实例")
                && reason.contains("认定的是 4。")),
        "{refused}"
    );
    Ok(())
}

/// 没有候选的行先由 Agent 提出实例，工程师才有可确认的；出图和检查说的是同一句。
#[tokio::test]
async fn a_row_without_candidates_asks_for_a_proposal_first() -> Result {
    let studio = Studio::with_unsettled_row().await?;
    studio.archive(|record| {
        record["bom"][0]["drawingNo"] = json!("ZZ-9999-A");
        record["bom"][0]["name"] = json!("压板");
        let candidates = record["matches"]["lines"][0]["candidates"].take();
        record["matches"]["lines"][0]["candidates"] = json!([]);
        record["matches"]["unmatchedOccurrences"] = candidates
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                json!({"occurrenceId":c["occurrenceId"],"path":c["path"],"componentName":"BR-1200",
                    "bodies":["Bracket"],"subtreeBodyCount":1})
            })
            .collect();
    })?;
    studio.edit_target(|line| line.occurrences = vec!["2/6".into(), "3/6".into()])?;
    assert_eq!(studio.material().await?["matchState"], "notFound");
    let refused = studio
        .tool("render", order(TARGET, &["2/6", "3/6"]), false)
        .await?;
    let checked = studio
        .tool("check", json!({"operationIds":[TARGET]}), true)
        .await?;
    for text in [refused.to_string(), checked.to_string()] {
        assert!(text.contains("BOM 第 2 行和 STEP 还没对上"), "{text}");
        assert!(text.contains(sop_store::NO_CANDIDATES), "{text}");
    }

    let step = studio.api("bom-reviews", None).await?["stepSha256"].clone();
    studio
        .tool(
            "propose_material",
            json!({"bomRow":2,"stepSha256":step,"occurrences":["2/6","3/6"],"reason":"位置与工艺路线相符"}),
            true,
        )
        .await?;
    studio.render_waits_for_review().await?;
    studio.review_row(2, "confirmed", &["2/6", "3/6"]).await?;
    studio.render_both().await
}

/// 工程师确认页面草稿不等于确认 BOM 行；裁定撤回、否认、改归别的行后都不能按旧指认出图。
#[tokio::test]
async fn confirming_the_page_does_not_settle_the_bom_row() -> Result {
    let studio = Studio::with_unsettled_row().await?;
    // 升级前写入、从未对上的指认。
    studio.edit_target(|line| line.occurrences = vec!["2/6".into(), "3/6".into()])?;
    studio.render_waits_for_review().await?;
    studio.edit_target(|line| line.occurrences.clear())?;

    studio.review_row(2, "confirmed", &["2/6", "3/6"]).await?;
    studio
        .write_materials(&[("PART-1", "occurrences", "2/6\n3/6")], true)
        .await?;
    studio
        .store()?
        .confirm_page_drafts(PROJECT, TARGET, "王工")?;
    studio.render_both().await?;
    assert_eq!(studio.material().await?["status"], "registered");

    studio.review_row(2, "withdrawn", &[]).await?;
    studio.render_waits_for_review().await?;
    let material = studio.material().await?;
    assert_eq!(material["matchState"], "needsReview", "{material}");
    assert_eq!(material["status"], "needsReview");
    assert_eq!(material["pending"], true);

    studio.review_row(2, "rejected", &["2/6", "3/6"]).await?;
    studio.render_waits_for_review().await?;
    let material = studio.material().await?;
    assert_eq!(material["matchState"], "notFound", "{material}");
    assert_eq!(material["status"], "insufficient");
    assert_eq!(material["reason"], "noCandidates");

    // 同一批实例改由另一行认定。
    studio.archive(|record| {
        let mut second = record["bom"][0].clone();
        second["row"] = json!(3);
        second["sequence"] = json!("2");
        second["partNo"] = json!("PART-2");
        second["source"]["reference"] = json!("第3行");
        if let Some(lines) = record["bom"].as_array_mut() {
            lines.push(second);
        }
        let mut candidates = record["matches"]["lines"][0].clone();
        candidates["row"] = json!(3);
        if let Some(lines) = record["matches"]["lines"].as_array_mut() {
            lines.push(candidates);
        }
    })?;
    studio.review_row(3, "confirmed", &["2/6", "3/6"]).await?;
    studio.render_waits_for_review().await?;
    Ok(())
}

/// Agent 的关联草稿不能靠对话里点选变成出图焦点。
#[tokio::test]
async fn a_material_draft_is_not_a_render_choice() -> Result {
    let studio = Studio::with_unsettled_row().await?;
    studio.recipe(TARGET, 1).await?;
    studio.archive(|record| {
        record["bom"][0]["drawingNo"] = json!("ZZ-9999-A");
        record["bom"][0]["name"] = json!("压板");
        let candidates = record["matches"]["lines"][0]["candidates"].take();
        record["matches"]["lines"][0]["candidates"] = json!([]);
        record["matches"]["unmatchedOccurrences"] = candidates
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                json!({"occurrenceId":c["occurrenceId"],"path":c["path"],"componentName":"BR-1200",
                    "bodies":["Bracket"],"subtreeBodyCount":1})
            })
            .collect();
    })?;
    let step = studio.api("bom-reviews", None).await?["stepSha256"].clone();
    studio
        .tool(
            "propose_material",
            json!({"bomRow":2,"stepSha256":step,"occurrences":["2/6"],"reason":"位置与工艺路线相符"}),
            true,
        )
        .await?;
    let material = studio.material().await?;
    assert_eq!(material["status"], "needsReview", "{material}");
    assert_eq!(material["materialProposal"]["occurrences"], json!(["2/6"]));
    for refused in [
        studio
            .tool(
                "ask",
                json!({"cadSelection":{"pageId":TARGET,"materialSeq":1}}),
                false,
            )
            .await?,
        studio
            .tool("render", order(TARGET, &["2/6"]), false)
            .await?,
    ] {
        assert_waits_for_review(&refused);
        assert!(refused.to_string().contains("ZZ-9999-A"), "{refused}");
    }

    studio.review_row(2, "confirmed", &["2/6"]).await?;
    let queued = studio.tool("render", order(TARGET, &["2/6"]), true).await?;
    assert_eq!(
        studio.finish(&queued["jobId"], 60).await?["state"]["kind"],
        "done"
    );
    Ok(())
}

/// 检查的提示和出图的结论一致：没对上的行请工程师复核，对上了才催出图。
#[tokio::test]
async fn check_asks_for_review_where_render_would_refuse() -> Result {
    let studio = Studio::with_unsettled_row().await?;
    let hints = async || -> Result<String> {
        let checked = studio
            .tool("check", json!({"operationIds":[TARGET]}), true)
            .await?;
        Ok(checked.to_string())
    };
    for occurrences in [vec![], vec!["2/6".to_owned(), "3/6".to_owned()]] {
        studio.edit_target(|line| line.occurrences = occurrences)?;
        studio.render_waits_for_review().await?;
        let found = hints().await?;
        assert!(found.contains("BOM 第 2 行和 STEP 还没对上"), "{found}");
        assert!(!found.contains("按 cad-illustration 出图"), "{found}");
    }
    studio.review_row(2, "confirmed", &["2/6", "3/6"]).await?;
    let found = hints().await?;
    assert!(!found.contains("还没对上"), "{found}");
    assert!(found.contains("按 cad-illustration 出图"), "{found}");
    studio.render_both().await?;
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
async fn cad_inspection_keeps_repeated_instances_and_cross_body_layers_distinct() -> Result {
    let studio = Studio::new(None)?;
    let trace = studio.dir.path().join("rpc.jsonl");
    studio
        .tool(
            "cad_relations",
            json!({"occurrence":"3/6","offset":-1}),
            false,
        )
        .await?;
    studio.tool("cad_relations", json!({}), false).await?;
    assert!(!trace.exists());

    let right = studio
        .tool("cad_relations", json!({"occurrence":"03"}), true)
        .await?;
    assert_eq!(right["occurrence"], "3");
    assert_eq!(right["units"], "mm");
    assert_eq!(right["coordinateFrame"], "world");
    assert_eq!(right["kind"], "holeAlignmentCandidates");
    assert!(right["stepSha256"].is_string());
    assert_eq!(right["total"], 1);
    assert_eq!(right["offset"], 0);
    assert!(right["next"].is_null());
    assert_eq!(
        right["items"],
        json!([{
            "axis":[0.0,0.0,-1.0],"start":[1.0,2.0,10.0],"end":[1.0,2.0,0.0],"gripMm":10.0,
            "layers":[
                {"occurrence":"4","body":"Base","diameterMm":5.0,"t":[0.0,2.0]},
                {"occurrence":"3/6","body":"Bracket (Right/Part)","diameterMm":6.0,"t":[2.0,7.0],"slot":{"length_mm":9,"along":[1,0,0]}},
                {"occurrence":"4","body":"Base","diameterMm":4.0,"t":[7.0,10.0]}
            ]
        }])
    );
    assert_eq!(right["unchecked"]["targetTotal"], 0);
    let base = studio
        .tool("cad_relations", json!({"occurrence":"4","offset":1}), true)
        .await?;
    assert_eq!(base["total"], 2);
    assert_eq!(base["items"], right["items"]);
    assert_eq!(
        base["unchecked"],
        json!({"worldTotal":1,"targetTotal":1,
        "examples":[{"occurrence":"4","body":"Pad","reason":"mesh"}]})
    );
    let holes = studio
        .tool("cad_holes", json!({"occurrence":"3/6"}), true)
        .await?;
    assert_eq!(
        holes["bodies"][0]["holes"][0]["body"],
        "Bracket (Right/Part)"
    );
    let clearance = studio
        .tool(
            "cad_clearance",
            json!({"occurrences":["2/6"],"against":["3/6"]}),
            true,
        )
        .await?;
    assert_eq!(
        clearance["occurrences"],
        json!([
            {"role":"bodies","occurrence":"2/6","bodies":["Bracket"]},
            {"role":"against","occurrence":"3/6","bodies":["Bracket (Right/Part)"]}
        ])
    );
    studio
        .tool("cad_relations", json!({"occurrence":"6"}), false)
        .await?;
    let calls = fs::read_to_string(trace)?;
    assert_eq!(calls.matches("inspect.hole_stacks").count(), 2);
    assert_eq!(calls.matches("component.list").count(), 5);
    assert_eq!(calls.matches("sop.manifest").count(), 5);
    assert!(!calls.contains("names_only"));
    Ok(())
}

#[tokio::test]
async fn fasteners_group_by_stack_without_counting_the_head_or_an_offset_copy() -> Result {
    let studio = Studio::new(None)?;
    let query = |path: &str| json!({"occurrence":path,"mode":"fasteners"});
    let result = studio.tool("cad_relations", query("3/6"), true).await?;
    assert_eq!(result["kind"], "fastenerCandidates");
    assert_eq!(result["total"], 1);
    let group = &result["items"][0];
    assert_eq!(group["layers"][0]["identity"]["role"], "washer");
    assert!(group["layers"][1]["identity"].is_null());
    let shafts = group["shaftCandidates"].as_array().ok_or("缺带杆件候选")?;
    assert_eq!(shafts.len(), 1);
    assert_eq!(shafts[0]["occurrence"], "5");
    assert_eq!(shafts[0]["identity"]["role"], "screwAssembly");
    assert_eq!(shafts[0]["overlapsEveryLayer"], true);
    assert_eq!(shafts[0]["diameterConflict"], true);
    let segments = shafts[0]["segments"].as_array().ok_or("缺杆段")?;
    assert_eq!(segments.len(), 1);
    assert_eq!(segments[0]["definitionFaces"], json!(["outer"]));
    assert_eq!(
        segments[0]["overlaps"],
        json!([
            {"layer":0,"lengthMm":2.0,"diameterConflict":false},
            {"layer":1,"lengthMm":5.0,"diameterConflict":false},
            {"layer":2,"lengthMm":3.0,"diameterConflict":true}
        ])
    );
    let reverse = studio.tool("cad_relations", query("5"), true).await?;
    assert_eq!(reverse["items"][1], *group);
    let combined = &reverse["items"][2];
    assert_eq!(combined["layers"][0]["occurrence"], "5");
    assert_eq!(combined["shaftCandidates"][0]["occurrence"], "5");
    assert_eq!(combined["shaftCandidates"][0]["segments"][0]["body"], "Rod");
    let other = studio.tool("cad_relations", query("7"), true).await?;
    assert_eq!(other["total"], 0);
    Ok(())
}

#[tokio::test]
async fn fit_separates_hole_features_from_world_body_intersections() -> Result {
    let studio = Studio::new(None)?;
    let query = json!({"mode":"fit","occurrence":"5","offset":1});
    let page = studio.tool("cad_relations", query.clone(), true).await?;
    assert_eq!(page["kind"], "fitInspection");
    assert_eq!(page["total"], 3);
    assert_eq!(page["next"], 2);
    assert_eq!(page["items"].as_array().map(Vec::len), Some(1));
    let group = &page["items"][0];
    let layers = &group["layers"];
    assert_eq!(layers[0]["bore"]["kind"], "through");
    assert_eq!(layers[0]["bore"]["threadStatus"], "explicit");
    assert_eq!(layers[1]["bore"]["status"], "slot");
    assert_eq!(layers[2]["bore"]["kind"], "blind");
    assert_eq!(layers[2]["bore"]["threadStatus"], "unknown");
    assert_eq!(layers[2]["bore"]["feature"]["counterbore"]["depth"], 1);
    let pairs = &group["bodyPairs"];
    assert_eq!(pairs[0]["candidateLayers"], json!([0, 2]));
    assert_eq!(pairs[0]["status"], "overlap");
    assert_eq!(pairs[0]["volumeMm3"], 2.3);
    assert_eq!(pairs[1]["host"]["occurrence"], "3/6");
    assert_eq!(pairs[1]["status"], "unchecked");
    assert_eq!(studio.tool("cad_relations", query, true).await?, page);
    let trace = fs::read_to_string(studio.dir.path().join("rpc.jsonl"))?;
    assert_eq!(trace.matches("inspect.holes").count(), 1);
    assert_eq!(trace.matches("inspect.interference").count(), 2);
    Ok(())
}

#[tokio::test]
async fn completeness_preserves_drawing_disputes_and_conflicting_roles() -> Result {
    let studio = Studio::with_step(None, "#1=PRODUCT('id','沉头','盘头螺钉 M5×10',());\n")?;
    for flag in ["rpc.pattern", "rpc.headconflict", "rpc.joint"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let store = Store::open(studio.dir.path().join("studio"))?;
    let archive = store.project_file(PROJECT, "ingest.json")?;
    let mut record: Value = serde_json::from_slice(&fs::read(&archive)?)?;
    let mut c = record["matches"]["lines"][0]["candidates"][0].clone();
    c["occurrenceId"] = json!("5");
    let mut line = record["bom"][0].clone();
    line["name"] = json!("螺钉");
    line["specification"] = json!("盘头 M5×10");
    let mut other = line.clone();
    other["row"] = json!(3);
    other["specification"] = Value::Null;
    record["bom"] = json!([line, other]);
    record["matches"]["lines"] = json!([{"row":2,"candidates":[c]},{"row":3,"candidates":[c]}]);
    fs::write(&archive, serde_json::to_vec(&record)?)?;
    let page = studio
        .tool("cad_completeness", json!({"bomRow":2}), true)
        .await?;
    assert_eq!(page["items"][0]["matching"]["candidates"], 0);
    assert_eq!(page["items"][0]["matching"]["contested"], 1);
    assert_eq!(page["items"][1]["otherRows"], json!([3]));
    assert_eq!(page["items"][1]["sites"], json!([0]));
    assert_eq!(page["items"][1]["review"][0], "conflictingIdentity");
    record["matches"]["lines"] = json!([{"row":2,"candidates":[c]}]);
    record["bom"][0]["specification"] = json!("六角螺母 M5");
    fs::write(&archive, serde_json::to_vec(&record)?)?;
    let page = studio.tool("cad_completeness", json!({}), true).await?;
    assert_eq!(page["items"][0]["modelInstances"], 1);
    assert_eq!(page["items"][0]["matching"]["conflicts"], 1);
    assert!(page["items"][0]["role"].is_null());
    assert_eq!(page["items"][0]["roleConflict"], true);
    Ok(())
}

#[tokio::test]
async fn completeness_measures_disputed_shaft_without_a_step_label() -> Result {
    let studio = Studio::new(None)?;
    for flag in ["rpc.pattern", "rpc.unnamed"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let store = Store::open(studio.dir.path().join("studio"))?;
    let archive = store.project_file(PROJECT, "ingest.json")?;
    let mut record: Value = serde_json::from_slice(&fs::read(&archive)?)?;
    let mut c = record["matches"]["lines"][0]["candidates"][0].clone();
    c["occurrenceId"] = json!("5");
    let mut line = record["bom"][0].clone();
    line["name"] = json!("螺钉");
    line["specification"] = Value::Null;
    let mut other = line.clone();
    other["row"] = json!(3);
    record["bom"] = json!([line, other]);
    record["matches"]["lines"] = json!([{"row":2,"candidates":[c]},{"row":3,"candidates":[c]}]);
    fs::write(archive, serde_json::to_vec(&record)?)?;
    let page = studio
        .tool("cad_completeness", json!({"bomRow":3}), true)
        .await?;
    assert_eq!(page["items"][0]["modelInstances"], 0);
    assert_eq!(page["items"][1]["status"], "contested");
    assert_eq!(page["items"][1]["otherRows"], json!([2]));
    assert_eq!(page["items"][1]["sites"], json!([0]));
    assert!(page["items"][2]["shafts"][0]["role"].is_null());
    Ok(())
}

#[tokio::test]
async fn fit_honors_diameter_in_bom_name_when_specification_is_empty() -> Result {
    let studio = Studio::new(None)?;
    fs::write(studio.dir.path().join("rpc.joint"), b"")?;
    let store = Store::open(studio.dir.path().join("studio"))?;
    let archive = store.project_file(PROJECT, "ingest.json")?;
    let mut record: Value = serde_json::from_slice(&fs::read(&archive)?)?;
    record["bom"][0]["name"] = json!("组合螺钉 M6×10");
    record["bom"][0]["specification"] = Value::Null;
    let mut c = record["matches"]["lines"][0]["candidates"][0].clone();
    c["occurrenceId"] = json!("5");
    record["matches"]["lines"] = json!([{"row":2,"candidates":[c]}]);
    fs::write(archive, serde_json::to_vec(&record)?)?;
    let fit = studio
        .tool(
            "cad_relations",
            json!({"occurrence":"5","mode":"fit"}),
            true,
        )
        .await?;
    let joint = &fit["items"][0]["bodyPairs"][0]["joint"];
    assert_eq!(joint["engagementIssue"], "diameterConflict");
    assert_eq!(joint["diametersMm"]["bom"], 6.);
    assert!(joint["nominalDiameterMm"].is_null());
    Ok(())
}

#[tokio::test]
async fn completeness_links_specs_without_assigning_or_counting_contested_instances() -> Result {
    let studio = Studio::with_step(None, "#1=PRODUCT('item','螺钉','盘头螺钉 M5×10',());\n")?;
    fs::write(studio.dir.path().join("rpc.pattern"), b"")?;
    let mut store = Store::open(studio.dir.path().join("studio"))?;
    let archive = store.project_file(PROJECT, "ingest.json")?;
    let mut record: Value = serde_json::from_slice(&fs::read(&archive)?)?;
    let mut line = record["bom"][0].clone();
    line["name"] = json!("螺钉");
    line["specification"] = json!("M5*10 盘头螺钉");
    let mut other = line.clone();
    other["row"] = json!(3);
    other["specification"] = json!("M5x10 沉头螺钉");
    other["partNo"] = json!("alternate");
    record["bom"] = json!([line, other]);
    record["matches"]["lines"] = json!([]);
    fs::write(&archive, serde_json::to_vec(&record)?)?;
    let overview = studio.tool("cad_completeness", json!({}), true).await?;
    let summary = &overview["items"][0];
    assert_eq!(summary["modelInstances"], 0);
    assert_eq!(summary["matching"]["candidates"], 3, "{summary}");
    assert_eq!(overview["items"][1]["matching"]["candidates"], 0);
    let args = json!({"bomRow":2});
    let selected = studio.tool("cad_completeness", args.clone(), true).await?;
    assert_ne!(selected["inspectionId"], overview["inspectionId"]);
    assert_eq!(selected["allocation"]["total"], 0);
    assert_eq!(selected["total"], 7);
    let items = selected["items"].as_array().ok_or("items")?;
    let inst = items
        .iter()
        .find(|x| x["occurrence"] == "5")
        .ok_or("instance")?;
    assert_eq!(inst["status"], "candidate");
    assert_eq!(inst["sites"], json!([0]));
    assert_eq!(inst["geometry"]["cylinderDiameterMm"], 5.);
    let site = items.iter().find(|x| x["site"] == 0).ok_or("site")?;
    assert_eq!(site["materialLinks"][0]["possibleRows"], json!([2]));
    assert!(site["shafts"][0]["bomRow"].is_null());
    studio.recipe(TARGET, 2).await?;
    let allocated = studio.tool("cad_completeness", args.clone(), true).await?;
    assert_eq!(allocated["inspectionId"], selected["inspectionId"]);
    assert_eq!(allocated["allocation"]["items"][0]["basis"], "bomLineOnly");
    let before = studio
        .tool("cad_assembly_groups", args.clone(), true)
        .await?;
    assert_eq!(before["items"][0]["operationStatus"], "unresolved");
    let m = store
        .page(PROJECT, TARGET)?
        .materials
        .into_iter()
        .next()
        .ok_or("material")?;
    let p = store.add_proposal(
        PROJECT,
        sop_store::ProposalDraft {
            page_id: TARGET.into(),
            target: sop_model::FieldRef::Material {
                part_no: m.part_no,
                attr: sop_model::MaterialAttr::Occurrences,
            },
            after: "5,7".into(),
            rationale: "模拟已登记装配".into(),
            sources: vec![],
            author: "测试".into(),
        },
    )?;
    store.accept_proposal(PROJECT, &p.id, "测试")?;
    let after = studio
        .tool("cad_assembly_groups", args.clone(), true)
        .await?;
    assert_eq!(before["inspectionId"], after["inspectionId"]);
    let registered = after["items"]
        .as_array()
        .ok_or("groups")?
        .iter()
        .find(|g| g["target"] == "3")
        .ok_or("registered group")?;
    assert_eq!(
        registered["operationCandidates"][0]["basis"][0]["kind"], "registeredMember",
        "{registered}"
    );
    let fresh = studio.tool("cad_completeness", args.clone(), true).await?;
    assert_eq!(
        fresh["allocation"]["items"][0]["registeredOnThisPage"],
        json!(["5", "7"])
    );
    let empty = studio
        .tool("cad_completeness", json!({"bomRow":3}), true)
        .await?;
    assert_eq!(empty["total"], 1);
    studio
        .tool(
            "cad_review_site",
            json!({"inspectionId":selected["inspectionId"],"site":0}),
            false,
        )
        .await?;
    record["bom"][1]["specification"] = json!("盘头螺钉 M5x10mm");
    fs::write(archive, serde_json::to_vec(&record)?)?;
    let tie = studio.tool("cad_completeness", args, true).await?;
    assert_eq!(tie["items"][0]["matching"]["contested"], 3);
    assert_eq!(tie["items"][1]["otherRows"], json!([3]));
    assert!(tie["items"][0]["matching"]["deltaVsExpected"].is_null());
    Ok(())
}

#[tokio::test]
async fn completeness_does_not_locate_a_loose_washer_by_its_own_bore() -> Result {
    let studio = Studio::new(None)?;
    for flag in ["rpc.pattern", "rpc.loose"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let store = Store::open(studio.dir.path().join("studio"))?;
    let archive = store.project_file(PROJECT, "ingest.json")?;
    let mut record: Value = serde_json::from_slice(&fs::read(&archive)?)?;
    record["bom"][0]["name"] = json!("垫圈");
    let c = &mut record["matches"]["lines"][0]["candidates"];
    c.as_array_mut().ok_or("candidates")?.truncate(1);
    c[0]["occurrenceId"] = json!("9");
    fs::write(archive, serde_json::to_vec(&record)?)?;
    let page = studio.tool("cad_completeness", json!({}), true).await?;
    let counts = &page["items"][0];
    assert_eq!(counts["modelInstances"], 1);
    assert_eq!(counts["locatedInstances"], 0);
    assert_eq!(counts["observedSites"], 0);
    assert_eq!(counts["singleBoreSites"], 0);
    assert_eq!(counts["examples"]["unlocated"], "9");
    Ok(())
}

#[tokio::test]
async fn completeness_checks_single_bores_but_not_against_conflicting_rods() -> Result {
    for small in [false, true] {
        let studio = Studio::new(None)?;
        for flag in ["rpc.pattern", "rpc.single"] {
            fs::write(studio.dir.path().join(flag), b"")?;
        }
        if small {
            fs::write(studio.dir.path().join("rpc.small"), b"")?;
        }
        let page = studio.tool("cad_completeness", json!({}), true).await?;
        assert_eq!(page["summary"]["stacks"], 0);
        assert_eq!(page["summary"]["singleBores"], 4);
        assert_eq!(page["summary"]["singleBoresWithShaft"], 3);
        let rows = page["items"].as_array().ok_or("sites")?;
        if small {
            assert_eq!(page["summary"]["reviewSites"], 0);
            assert!(rows.iter().all(|s| s["review"].is_null()));
        } else {
            let missing = rows.iter().find(|s| s["site"] == 3).ok_or("single site")?;
            assert_eq!(missing["source"], "singleBore");
            assert_eq!(
                missing["review"]["reasons"],
                json!(["missingShaftCandidate"])
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn completeness_distinguishes_different_bom_rows_for_the_same_accessory_role() -> Result {
    let studio = Studio::new(None)?;
    for flag in ["rpc.pattern", "rpc.mixed"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let store = Store::open(studio.dir.path().join("studio"))?;
    let archive = store.project_file(PROJECT, "ingest.json")?;
    let mut record: Value = serde_json::from_slice(&fs::read(&archive)?)?;
    let mut first = record["bom"][0].clone();
    first["name"] = json!("垫圈");
    let mut second = first.clone();
    second["row"] = json!(3);
    record["bom"] = json!([first, second]);
    let candidate = |path: &str| {
        let mut c = record["matches"]["lines"][0]["candidates"][0].clone();
        c["occurrenceId"] = json!(path);
        c
    };
    record["matches"]["lines"] = json!([{"row":2,"candidates":[candidate("9"),candidate("10")]},{"row":3,"candidates":[candidate("11")]}]);
    fs::write(archive, serde_json::to_vec(&record)?)?;
    let page = studio.tool("cad_completeness", json!({}), true).await?;
    let site = page["items"]
        .as_array()
        .and_then(|items| items.iter().find(|r| r["site"] == 2))
        .ok_or("site")?;
    assert_eq!(site["accessories"][0]["bomRow"], 3);
    assert_eq!(site["review"]["examples"][0]["accessories"][0]["bomRow"], 2);
    assert_eq!(site["review"]["reasons"][0], "accessoryDifference");
    Ok(())
}

#[tokio::test]
async fn assembly_groups_do_not_attach_a_washer_beyond_the_shaft() -> Result {
    let studio = Studio::new(None)?;
    for flag in ["rpc.pattern", "rpc.beyond"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let page = studio.tool("cad_assembly_groups", json!({}), true).await?;
    let items = page["items"].as_array().ok_or("groups")?;
    let washer = items
        .iter()
        .find(|g| g["basis"] == "accessoryOnly")
        .ok_or("washer group")?;
    assert_eq!(washer["members"], json!(["9"]));
    assert_eq!(page["summary"]["groupedInstances"], 5);
    Ok(())
}

#[tokio::test]
async fn assembly_graph_parts_require_both_normals_and_keep_intervening_layers() -> Result {
    let studio = Studio::new(None)?;
    for flag in ["rpc.pattern", "rpc.parts", "rpc.graph", "rpc.clear"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let plain = studio.tool("cad_assembly_graph", json!({}), true).await?;
    assert!(plain["summary"]["coverage"]["parts"].is_null());
    studio
        .tool("cad_assembly_groups", json!({"includeParts":true}), false)
        .await?;
    let graph = studio
        .tool("cad_assembly_graph", json!({"includeParts":true}), true)
        .await?;
    assert_ne!(graph["graphId"], plain["graphId"]);
    let stats = &graph["summary"]["coverage"]["parts"];
    assert_eq!(stats["eligibleInstances"], 2, "{stats}");
    assert_eq!(stats["faceSections"], 4, "{stats}");
    assert_eq!(stats["nestedSections"], 1);
    assert_eq!(stats["intermediateSections"], 1);
    assert_eq!(stats["instancePairs"], 1);
    assert_eq!(stats["rejectedByNormals"], 2);
    assert_eq!(
        graph["summary"]["precedenceEdges"],
        plain["summary"]["precedenceEdges"]
    );
    studio
        .tool(
            "cad_route_draft",
            json!({"graphId":plain["graphId"]}),
            false,
        )
        .await?;
    let draft = studio
        .tool(
            "cad_route_draft",
            json!({"graphId":graph["graphId"],"export":true}),
            true,
        )
        .await?;
    let rows = draft["items"].as_array().ok_or("items")?;
    let action = rows
        .iter()
        .find(|r| r["kind"] == "partAction")
        .ok_or("action")?;
    assert_eq!(action["action"], "checkLayers");
    assert_eq!(action["order"], "undetermined");
    assert_eq!(action["sections"], 5);
    assert_eq!(action["intermediate"], json!(["11", "12", "13"]));
    fs::write(studio.dir.path().join("rpc.motion"), b"")?;
    let query = json!({"graphId":graph["graphId"],"interfaceId":action["interfaceId"],"site":2});
    let mut invalid = query.clone();
    invalid["axis"] = json!([0, 0, 1]);
    studio.tool("cad_insertion_path", invalid, false).await?;
    let motion = studio
        .tool("cad_insertion_path", query.clone(), true)
        .await?;
    assert_eq!(motion["participants"], json!(["2", "3"]));
    assert_eq!(motion["travelMm"], 7.);
    let pair = &motion["pairs"][0];
    assert!(pair["baseline"].is_null());
    assert_eq!(pair["trials"][0]["status"], "shiftOverlap");
    assert_eq!(pair["trials"][1]["status"], "noSampleHit");
    assert_eq!(pair["trials"][0]["insertionDirection"][2], -1.);
    let witness = &pair["trials"][0]["firstWitness"];
    assert!(witness["movingPoint"][2].as_f64().ok_or("from")? < 3.);
    assert!(witness["fixedPoint"][2].as_f64().ok_or("to")? > 4.);
    assert_eq!(
        motion,
        studio
            .tool("cad_insertion_path", query.clone(), true)
            .await?
    );
    let mut export = json!({"graphId":graph["graphId"],"pathId":"stale","export":true});
    studio
        .tool("cad_route_draft", export.clone(), false)
        .await?;
    export["pathId"] = motion["pathId"].clone();
    let with_path = studio.tool("cad_route_draft", export, true).await?;
    assert_ne!(with_path["draftId"], draft["draftId"]);
    let path_store = Store::open(studio.dir.path().join("studio"))?;
    let (_, path_bytes) = path_store.artifact_bytes(
        PROJECT,
        with_path["workbook"]["sha256"].as_str().ok_or("xlsx")?,
    )?;
    assert!(
        sop_audit::Workbook::open_reference(&path_bytes)?
            .table("轴向试移")?
            .cells
            .values()
            .any(|v| v == "移位发现重叠")
    );
    let mut world_query = query.clone();
    world_query["includeWorld"] = json!(true);
    let index = motion["queueIndex"].as_u64().ok_or("queue")?;
    assert_eq!(motion["queueTotal"], draft["summary"]["insertionTasks"]);
    assert!(
        rows.iter()
            .any(|s| s["kind"] == "partInterface" && s["queueIndex"] == index && s["site"] == 2)
    );
    assert!(rows.iter().any(|s| s["kind"] == "partInterface"
        && s["queueIndex"] == 0
        && s["participantCount"] == 5));
    let mut mixed = world_query.clone();
    mixed["queueIndex"] = json!(index);
    studio.tool("cad_insertion_path", mixed, false).await?;
    studio
        .tool(
            "cad_insertion_path",
            json!({"graphId":graph["graphId"],"queueIndex":motion["queueTotal"]}),
            false,
        )
        .await?;
    let global = studio
        .tool(
            "cad_insertion_path",
            json!({"graphId":graph["graphId"],"queueIndex":index}),
            true,
        )
        .await?;
    assert_ne!(global["pathId"], motion["pathId"]);
    assert_eq!(global["pairs"], motion["pairs"]);
    assert_eq!(global["scope"], "world");
    let world = &global["world"];
    assert_eq!(world["bodyCount"], 5);
    assert_eq!(
        world["plans"][0]["trials"][0]["baselineOverlap"],
        json!(["5"])
    );
    let witness_z = |fixed: &str, i: usize| {
        let pair = world["pairs"]
            .as_array()?
            .iter()
            .find(|p| p["moving"] == "2" && p["fixed"] == fixed)?;
        pair["trials"][i]["firstWitness"]["fixedPoint"][2].as_f64()
    };
    assert!(witness_z("7", 0).ok_or("upper")? > 8.);
    assert!(witness_z("9", 1).ok_or("lower")? < -1.);
    assert_eq!(
        world["plans"][0]["trials"][0]["installAfterCandidates"],
        json!(["3", "7"])
    );
    let combo = &world["plans"][2];
    assert_eq!(combo["members"], json!(["2", "3"]));
    assert_eq!(combo["trials"][0]["installAfterCandidates"], json!(["7"]));
    assert_eq!(combo["trials"][1]["installAfterCandidates"], json!(["9"]));
    assert_eq!(
        combo["trials"][0]["conditionalOrder"],
        json!([{"before":"2","after":"7","routeStatus":"unresolved"},{"before":"3","after":"7","routeStatus":"unresolved"}])
    );
    assert_eq!(
        global,
        studio.tool("cad_insertion_path", world_query, true).await?
    );
    let mut draft_query =
        json!({"graphId":graph["graphId"],"pathId":motion["pathId"],"export":true});
    studio
        .tool("cad_route_draft", draft_query.clone(), false)
        .await?;
    draft_query["pathId"] = global["pathId"].clone();
    let exported = studio.tool("cad_route_draft", draft_query, true).await?;
    let (_, bytes) = path_store.artifact_bytes(
        PROJECT,
        exported["workbook"]["sha256"]
            .as_str()
            .ok_or("global xlsx")?,
    )?;
    let wb = sop_audit::Workbook::open_reference(&bytes)?;
    assert!(
        wb.table("条件装配顺序")?
            .cells
            .values()
            .any(|s| s == "依据不足")
    );
    assert!(
        wb.table("预装方案比较")?
            .cells
            .values()
            .any(|s| s == "2、3")
    );
    assert!(
        wb.table("整机邻件试移")?
            .cells
            .values()
            .any(|s| s == "移位发现重叠")
    );
    assert_eq!(
        motion,
        studio.tool("cad_insertion_path", query, true).await?
    );
    assert!(rows.iter().any(|r| {
        r["site"] == 0
            && r["relation"] == "localFaceContact"
            && r["sampleRadiusMm"]
                .as_f64()
                .is_some_and(|v| v > 2.65 && v < 2.7)
    }));
    assert!(rows.iter().any(|r| r["kind"] == "partInterface"
        && r["a"] == "3"
        && r["b"] == "2"
        && r["wallHits"] == 4
        && r["axialOverlapMm"] == 2.));
    let store = Store::open(studio.dir.path().join("studio"))?;
    let (_, bytes) =
        store.artifact_bytes(PROJECT, draft["workbook"]["sha256"].as_str().ok_or("sha")?)?;
    let book = sop_audit::Workbook::open_reference(&bytes)?;
    assert!(
        book.table("零件动作待核")?
            .cells
            .values()
            .any(|s| s == "待核，未排序")
    );
    assert!(
        book.table("零件截面证据")?
            .cells
            .values()
            .any(|s| s == "已见中间件")
    );
    Ok(())
}

#[tokio::test]
async fn assembly_sequence_scans_once_and_exports_the_solved_order() -> Result {
    let studio = Studio::new(None)?;
    for flag in ["rpc.pattern", "rpc.parts", "rpc.graph", "rpc.clear"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let plain = studio.tool("cad_assembly_graph", json!({}), true).await?;
    studio
        .tool(
            "cad_assembly_sequence",
            json!({"graphId":plain["graphId"]}),
            false,
        )
        .await?;
    let graph = studio
        .tool("cad_assembly_graph", json!({"includeParts":true}), true)
        .await?;
    fs::write(studio.dir.path().join("rpc.sequence"), b"")?;
    let query = json!({"graphId":graph["graphId"]});
    let order = studio
        .tool("cad_assembly_sequence", query.clone(), true)
        .await?;
    let summary = &order["summary"];
    assert_eq!(summary["parts"], 2, "{summary}");
    assert_eq!(summary["unassignedInstances"], 1);
    assert_eq!(summary["lockedParts"], 0);
    assert_eq!(summary["pairsRechecked"], 1);
    assert_eq!(summary["partsBelowLineTarget"], 0);
    let rows = order["items"].as_array().ok_or("items")?;
    let steps: Vec<_> = rows
        .iter()
        .filter(|r| r["kind"] == "sequenceStep")
        .collect();
    assert_eq!(steps[0]["action"], "base");
    assert_eq!(steps[0]["parts"], json!(["3"]));
    assert_eq!(steps[1]["action"], "place");
    assert_eq!(steps[1]["parts"], json!(["2"]));
    // 下板向下退出，装入方向朝上。
    assert_eq!(steps[1]["insertionDirection"], json!([0., 0., 1.]));
    assert!(steps.len() > 2);
    assert!(
        steps[2..]
            .iter()
            .all(|s| matches!(s["action"].as_str(), Some("fasten" | "fitAccessory")))
    );
    let path = |id: &str| {
        rows.iter()
            .find(|r| r["kind"] == "partPath" && r["occurrence"] == id)
            .ok_or("path")
    };
    let lower = path("2")?;
    assert_eq!(lower["directions"][0]["blockers"], json!(["3"]));
    assert_eq!(lower["directions"][1]["status"], "noBlockObserved");
    let upper = path("3")?;
    assert_eq!(upper["openDirections"], 0);
    assert_eq!(upper["directions"][0]["blockerCount"], 0);
    assert_eq!(upper["directions"][0]["fastenerGroupCount"], 1);
    assert_eq!(upper["directions"][1]["blockers"], json!(["2"]));
    let picks = || -> Result<usize> {
        Ok(fs::read_to_string(studio.dir.path().join("rpc.jsonl"))?
            .matches("view.pick")
            .count())
    };
    let before = picks()?;
    assert_eq!(
        order,
        studio.tool("cad_assembly_sequence", query, true).await?
    );
    assert_eq!(picks()?, before);
    let mut export = json!({"graphId":graph["graphId"],"sequenceId":"stale","export":true});
    studio
        .tool("cad_route_draft", export.clone(), false)
        .await?;
    export["sequenceId"] = order["sequenceId"].clone();
    let mut both = export.clone();
    both["pathId"] = json!("path");
    studio.tool("cad_route_draft", both, false).await?;
    let draft = studio.tool("cad_route_draft", export.clone(), true).await?;
    assert_eq!(draft["summary"]["sequenceId"], order["sequenceId"]);
    let store = Store::open(studio.dir.path().join("studio"))?;
    let (_, bytes) =
        store.artifact_bytes(PROJECT, draft["workbook"]["sha256"].as_str().ok_or("xlsx")?)?;
    let book = sop_audit::Workbook::open_reference(&bytes)?;
    for (sheet, text) in [
        ("整机装配顺序", "基准件"),
        ("批量装入路径", "检查线未见阻挡"),
    ] {
        assert!(book.table(sheet)?.cells.values().any(|s| s.contains(text)));
    }
    // BOM 变化后重查装配图，旧顺序的组下标不再适用。
    fs::remove_file(studio.dir.path().join("rpc.sequence"))?;
    let archive = store.project_file(PROJECT, "ingest.json")?;
    let mut record: Value = serde_json::from_slice(&fs::read(&archive)?)?;
    record["bom"][0]["name"] = json!("垫圈");
    fs::write(archive, serde_json::to_vec(&record)?)?;
    studio
        .tool("cad_assembly_graph", json!({"includeParts":true}), false)
        .await?;
    let fresh = studio
        .tool("cad_assembly_graph", json!({"includeParts":true}), true)
        .await?;
    assert_ne!(fresh["graphId"], graph["graphId"]);
    export["graphId"] = fresh["graphId"].clone();
    let refused = studio.tool("cad_route_draft", export, false).await?;
    assert!(
        refused
            .as_str()
            .is_some_and(|text| text.contains("装配图已重查")),
        "{refused}"
    );
    studio
        .tool("cad_route_draft", json!({"graphId":fresh["graphId"]}), true)
        .await?;
    Ok(())
}

#[tokio::test]
async fn assembly_sequence_crosses_a_narrow_contact_and_lists_it_for_review() -> Result {
    let studio = Studio::new(None)?;
    for flag in ["rpc.pattern", "rpc.parts", "rpc.graph", "rpc.clear"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let graph = studio
        .tool("cad_assembly_graph", json!({"includeParts":true}), true)
        .await?;
    for flag in ["rpc.sequence", "rpc.contact"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let order = studio
        .tool(
            "cad_assembly_sequence",
            json!({"graphId":graph["graphId"]}),
            true,
        )
        .await?;
    let summary = &order["summary"];
    assert_eq!(summary["lockedParts"], 0, "{summary}");
    assert_eq!(summary["stepsOverContacts"], 1, "{summary}");
    // 侧向也被挡住，查满三条轴后才越过窄接触。
    assert_eq!(summary["axes"].as_array().map(Vec::len), Some(3));
    let rows = order["items"].as_array().ok_or("items")?;
    let placed = rows
        .iter()
        .find(|r| r["action"] == "place")
        .ok_or("place")?;
    assert_eq!(placed["narrowContacts"].as_array().map(Vec::len), Some(1));
    let contact = rows
        .iter()
        .find(|r| r["kind"] == "sequenceContact")
        .ok_or("contact")?;
    // 上板向上退出时被下板的窄带挡住。
    assert_eq!([&contact["a"], &contact["b"]], ["3", "2"]);
    assert_eq!(contact["exitDirection"], json!([0., 0., 1.]));
    let width = contact["widthMm"].as_f64().ok_or("width")?;
    assert!((0.12..=0.2).contains(&width), "{contact}");
    let draft = studio
        .tool(
            "cad_route_draft",
            json!({"graphId":graph["graphId"],"sequenceId":order["sequenceId"],"export":true}),
            true,
        )
        .await?;
    let store = Store::open(studio.dir.path().join("studio"))?;
    let (_, bytes) =
        store.artifact_bytes(PROJECT, draft["workbook"]["sha256"].as_str().ok_or("xlsx")?)?;
    let book = sop_audit::Workbook::open_reference(&bytes)?;
    let sheet = book.table("重叠与窄接触")?;
    assert!(sheet.cells.values().any(|s| s == "窄接触"));
    Ok(())
}

#[tokio::test]
async fn assembly_sequence_prefers_an_open_added_axis_to_a_narrow_contact() -> Result {
    let studio = Studio::new(None)?;
    for flag in ["rpc.pattern", "rpc.parts", "rpc.graph", "rpc.clear"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let graph = studio
        .tool("cad_assembly_graph", json!({"includeParts":true}), true)
        .await?;
    for flag in ["rpc.sequence", "rpc.contact", "rpc.sideways"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let order = studio
        .tool(
            "cad_assembly_sequence",
            json!({"graphId":graph["graphId"]}),
            true,
        )
        .await?;
    let summary = &order["summary"];
    assert_eq!(summary["addedAxes"], 1, "{summary}");
    assert_eq!(summary["stepsOverContacts"], 0, "{summary}");
    assert_eq!(summary["lockedParts"], 0, "{summary}");
    let rows = order["items"].as_array().ok_or("items")?;
    let placed = rows
        .iter()
        .find(|r| r["action"] == "place")
        .ok_or("place")?;
    // 沿补查的侧向装入，不越过竖直方向的窄接触。
    assert_eq!(placed["insertionDirection"][2], 0.);
    assert!(placed["narrowContacts"].is_null());
    Ok(())
}

#[tokio::test]
async fn confirmed_deformable_parts_unlock_the_assembly_sequence() -> Result {
    let mut studio = Studio::new(None)?;
    for flag in ["rpc.pattern", "rpc.parts", "rpc.graph", "rpc.clear"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let graph = studio
        .tool("cad_assembly_graph", json!({"includeParts":true}), true)
        .await?;
    for flag in ["rpc.sequence", "rpc.contact", "rpc.wide"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let solve = json!({"graphId":graph["graphId"]});
    let locked = studio
        .tool("cad_assembly_sequence", solve.clone(), true)
        .await?;
    assert_eq!(locked["summary"]["lockedParts"], 2, "{locked}");
    assert_eq!(locked["summary"]["deformableParts"], 0);
    let sha = graph["stepSha256"].as_str().ok_or("stepSha256")?;
    let refused = studio
        .tool(
            "cad_deformable",
            json!({"graphId":graph["graphId"],"occurrences":["99"],"reason":"密封圈按未变形建模，与壳体重叠"}),
            false,
        )
        .await?;
    assert!(
        refused.as_str().is_some_and(|text| text.contains("99")),
        "{refused}"
    );
    let request = json!({
        "graphId": graph["graphId"],
        "occurrences": ["3", "2", "2"],
        "reason": "密封圈按未变形建模，与壳体重叠",
    });
    let asked = studio.tool("cad_deformable", request.clone(), true).await?;
    let id = asked["questionId"].as_str().ok_or("questionId")?.to_owned();
    assert!(
        asked["note"]
            .as_str()
            .is_some_and(|text| text.contains("cad_assembly_sequence")),
        "{asked}"
    );
    let mut store = Store::open(studio.dir.path().join("studio"))?;
    let events = store.events(&studio.conversation, 0)?;
    let card = events
        .iter()
        .find_map(|event| match &event.body {
            EventBody::Ask {
                question_id,
                prompt,
                options,
                ..
            } if question_id == &id => Some((event.actor.clone(), prompt.clone(), options.clone())),
            _ => None,
        })
        .ok_or("确认卡")?;
    assert_eq!(card.0, Actor::Studio);
    assert!(card.1.contains("「Bracket」2 件"), "{}", card.1);
    assert!(
        card.1
            .contains("Agent 依据：密封圈按未变形建模，与壳体重叠"),
        "{}",
        card.1
    );
    let options = card.2;
    assert_eq!(options.len(), 2);
    assert_eq!(options[0].label, "是可变形件");
    assert_eq!(options[1].label, "不是，按硬零件处理");
    assert!(options[1].sources.is_empty());
    let sources = &options[0].sources;
    let refs: Vec<_> = sources
        .iter()
        .map(|source| source.reference.as_str())
        .collect();
    assert_eq!(refs, vec!["2", "3"]);
    let note = format!("SHA256 {sha}");
    assert!(
        sources
            .iter()
            .all(|source| source.kind == sop_model::SourceKind::Cad
                && source.note.as_deref() == Some(note.as_str())),
        "{sources:?}"
    );
    assert_eq!(
        studio.tool("cad_deformable", request.clone(), true).await?["questionId"],
        id
    );
    // 旧卡未答就换了一轮，旧卡不能再答，同一名单要重新发卡。
    store.finish_turn(&studio.turn, sop_model::TurnOutcome::Completed)?;
    let next = store.start_turn(
        &studio.conversation,
        UserMessage {
            text: "继续".into(),
            mentions: vec![],
            focus: None,
            attachments: vec![],
        },
        ChatMode::Dispatch,
        ModelRef {
            provider_id: "test".into(),
            model: "test-agent".into(),
        },
    )?;
    studio.turn = next.id;
    let next_asked = studio.tool("cad_deformable", request.clone(), true).await?;
    assert!(next_asked["questionId"].is_string(), "{next_asked}");
    assert_ne!(next_asked["questionId"], id, "{next_asked}");
    let answer = |asked: &Value, index: u32| -> Result {
        store.append_event(
            &studio.conversation,
            None,
            &Actor::Engineer { name: None },
            EventBody::Answer {
                question_id: asked["questionId"].as_str().ok_or("questionId")?.into(),
                answer: AnswerChoice::Choice { index },
            },
        )?;
        Ok(())
    };
    let mut one = request.clone();
    one["occurrences"] = json!(["2"]);
    // 先确认一件，再提整份名单时只问剩下的。
    for (query, listed) in [(&one, "2"), (&request, "3")] {
        let asked = studio.tool("cad_deformable", query.clone(), true).await?;
        let events = store.events(&studio.conversation, 0)?;
        let last = events.iter().rev().find_map(|event| match &event.body {
            EventBody::Ask { options, .. } => Some(&options[0].sources),
            _ => None,
        });
        let refs: Vec<_> = last.into_iter().flatten().map(|s| &s.reference).collect();
        assert_eq!(refs, [listed]);
        answer(&asked, 0)?;
    }
    let again = studio.tool("cad_deformable", request.clone(), true).await?;
    assert_eq!(again["confirmed"], json!(["2", "3"]), "{again}");
    assert!(again.get("questionId").is_none(), "{again}");
    // 名单变化后旧结果不能再导出，重新求解时沿用已取的整机线。
    let draft = |order: &Value| json!({"graphId":graph["graphId"],"sequenceId":order["sequenceId"],"export":true});
    let refused = studio
        .tool("cad_route_draft", draft(&locked), false)
        .await?;
    assert!(
        refused
            .as_str()
            .is_some_and(|text| text.contains("可变形件")),
        "{refused}"
    );
    let whole = || -> Result<usize> {
        let log = fs::read_to_string(studio.dir.path().join("rpc.jsonl"))?;
        let picks = log.lines().filter(|line| line.contains("view.pick"));
        Ok(picks.filter(|line| !line.contains("\"bodies\"")).count())
    };
    let before = whole()?;
    let order = studio
        .tool("cad_assembly_sequence", solve.clone(), true)
        .await?;
    assert_eq!(whole()?, before);
    let summary = &order["summary"];
    assert_eq!(summary["lockedParts"], 0, "{summary}");
    assert_eq!(summary["deformableParts"], 2, "{summary}");
    assert_eq!(summary["stepsOverContacts"], 1, "{summary}");
    let rows = order["items"].as_array().ok_or("items")?;
    let contact = rows
        .iter()
        .find(|r| r["kind"] == "sequenceContact")
        .ok_or("contact")?;
    assert_eq!(contact["deformable"], json!(["3", "2"]), "{contact}");
    let width = contact["widthMm"].as_f64().ok_or("width")?;
    assert!((0.4..0.5).contains(&width), "{contact}");
    let exported = studio.tool("cad_route_draft", draft(&order), true).await?;
    let (_, bytes) = store.artifact_bytes(
        PROJECT,
        exported["workbook"]["sha256"].as_str().ok_or("xlsx")?,
    )?;
    let book = sop_audit::Workbook::open_reference(&bytes)?;
    let sheet = book.table("重叠与窄接触")?;
    assert!(sheet.cells.values().any(|s| s == "可变形件重叠"));
    // 工程师改正答复后恢复按硬零件求解。
    let mut recheck = request.clone();
    recheck["recheck"] = json!(true);
    answer(&studio.tool("cad_deformable", recheck, true).await?, 1)?;
    let restored = studio.tool("cad_assembly_sequence", solve, true).await?;
    assert_eq!(restored["summary"]["lockedParts"], 2, "{restored}");
    // 改回其中一件后，另一件仍是已否定，不再发卡。
    one["recheck"] = json!(true);
    for (denied, change) in [(json!(["2", "3"]), true), (json!(["3"]), false)] {
        let refused = studio.tool("cad_deformable", request.clone(), true).await?;
        assert_eq!(refused["denied"], denied, "{refused}");
        assert!(refused["questionId"].is_null(), "{refused}");
        if change {
            answer(&studio.tool("cad_deformable", one.clone(), true).await?, 0)?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn confirmed_sleeve_slides_along_its_own_axis() -> Result {
    let studio = Studio::new(None)?;
    for flag in ["rpc.pattern", "rpc.parts", "rpc.graph", "rpc.clear"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let graph = studio
        .tool("cad_assembly_graph", json!({"includeParts":true}), true)
        .await?;
    for flag in ["rpc.sequence", "rpc.tube"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let solve = json!({"graphId":graph["graphId"]});
    let locked = studio
        .tool("cad_assembly_sequence", solve.clone(), true)
        .await?;
    assert_eq!(locked["summary"]["lockedParts"], 2, "{locked}");
    assert_eq!(locked["summary"]["tubeAxes"], 0);
    let asked = studio
        .tool(
            "cad_deformable",
            json!({"graphId":graph["graphId"],"occurrences":["3"],"reason":"热缩套管"}),
            true,
        )
        .await?;
    let store = Store::open(studio.dir.path().join("studio"))?;
    store.append_event(
        &studio.conversation,
        None,
        &Actor::Engineer { name: None },
        EventBody::Answer {
            question_id: asked["questionId"].as_str().ok_or("questionId")?.into(),
            answer: AnswerChoice::Choice { index: 0 },
        },
    )?;
    let order = studio.tool("cad_assembly_sequence", solve, true).await?;
    let summary = &order["summary"];
    assert_eq!(summary["lockedParts"], 0, "{summary}");
    assert_eq!(summary["tubeAxes"], 1, "{summary}");
    let rows = order["items"].as_array().ok_or("items")?;
    let find = |key: &str, value: &str| rows.iter().find(|r| r[key] == value).ok_or("row");
    assert_eq!(find("action", "base")?["parts"], json!(["2"]));
    let placed = find("action", "place")?;
    assert_eq!(placed["parts"], json!(["3"]));
    assert_eq!(placed["narrowContacts"], json!(["2"]));
    let along = placed["insertionDirection"][0].as_f64().ok_or("axis")?;
    assert!((along.abs() - 0.6).abs() < 1e-9, "{placed}");
    let contact = find("kind", "sequenceContact")?;
    let mm = contact["expansionMm"].as_f64().ok_or("expansion")?;
    assert!((0.75..=0.82).contains(&mm), "{contact}");
    assert!(contact["widthMm"].is_null() && contact["depthMm"].is_null());
    // 套管的轴线只列给套管自己。
    for (id, directions) in [("2", 6), ("3", 8)] {
        let path = find("occurrence", id)?["directions"].as_array();
        assert_eq!(path.map(Vec::len), Some(directions));
    }
    let draft = studio
        .tool(
            "cad_route_draft",
            json!({"graphId":graph["graphId"],"sequenceId":order["sequenceId"],"export":true}),
            true,
        )
        .await?;
    let (_, bytes) =
        store.artifact_bytes(PROJECT, draft["workbook"]["sha256"].as_str().ok_or("xlsx")?)?;
    let book = sop_audit::Workbook::open_reference(&bytes)?;
    let sheet = book.table("重叠与窄接触")?;
    assert!(sheet.cells.values().any(|s| s == "套管内孔半径须增加 mm"));
    assert!(sheet.cells.values().any(|s| *s == mm.to_string()));
    Ok(())
}

#[tokio::test]
async fn assembly_graph_pages_dense_hits_and_keeps_placements_without_access() -> Result {
    let studio = Studio::new(None)?;
    for flag in ["rpc.pattern", "rpc.graph", "rpc.dense"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let mut page = studio.tool("cad_assembly_graph", json!({}), true).await?;
    assert_eq!(page["summary"]["obstructionEdges"], 400);
    assert_eq!(page["summary"]["coverage"]["unscannedHeadPositions"], 2);
    assert_eq!(page["summary"]["coverage"]["axisPositions"], 1);
    assert_eq!(page["summary"]["coverage"]["scannedGroups"], 0);
    assert!(page["next"].is_number());
    let mut items = Vec::new();
    loop {
        items.extend_from_slice(page["items"].as_array().ok_or("items")?);
        let Some(next) = page["next"].as_u64() else {
            break;
        };
        assert_eq!(next as usize, items.len());
        page = studio
            .tool("cad_assembly_graph", json!({"offset":next}), true)
            .await?;
    }
    let places: Vec<_> = items
        .iter()
        .filter(|i| i["relation"] == "placeBeforeTighten")
        .collect();
    assert_eq!(places.len(), 3);
    for path in ["7", "8"] {
        assert!(places.iter().any(|i| i["after"] == path
            && i["access"] == "unchecked"
            && i["partial"] == true
            && i["reason"].is_string()));
    }
    let group = |path: &str| {
        places
            .iter()
            .find(|i| i["after"] == path)
            .map(|i| &i["groupId"])
    };
    assert_eq!(group("5"), group("7"));
    let hits: std::collections::BTreeSet<_> = items
        .iter()
        .filter(|i| i["relation"] == "tightenBeforeInstall" && i["before"] == "5")
        .map(|i| i["after"].as_str())
        .collect();
    assert_eq!(hits.len(), 400);
    Ok(())
}

#[tokio::test]
async fn assembly_graph_rechecks_route_and_distinguishes_actions_on_cached_geometry() -> Result {
    let studio = Studio::new(None)?;
    for flag in ["rpc.pattern", "rpc.graph"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    studio
        .tool("cad_assembly_graph", json!({"bomRow":2}), false)
        .await?;
    let initial = studio.tool("cad_assembly_graph", json!({}), true).await?;
    assert_eq!(
        initial["summary"]["coverage"]["axisPositions"], 3,
        "{initial}"
    );
    assert_eq!(initial["summary"]["obstructionEdges"], 2);
    assert_eq!(initial["summary"]["actionCycles"], 1);
    assert_eq!(initial["summary"]["operationCycles"], 0);
    assert_eq!(initial["summary"]["route"]["counts"]["unresolved"], 5);
    let mut store = Store::open(studio.dir.path().join("studio"))?;
    for (page, path) in [(OTHER, "5"), (TARGET, "8")] {
        studio.recipe(page, 1).await?;
        let m = store
            .page(PROJECT, page)?
            .materials
            .into_iter()
            .next()
            .ok_or("material")?;
        let draft = store.add_proposal(
            PROJECT,
            sop_store::ProposalDraft {
                page_id: page.into(),
                target: sop_model::FieldRef::Material {
                    part_no: m.part_no,
                    attr: sop_model::MaterialAttr::Occurrences,
                },
                after: path.into(),
                rationale: "合成登记".into(),
                sources: vec![],
                author: "测试".into(),
            },
        )?;
        store.accept_proposal(PROJECT, &draft.id, "测试")?;
    }
    let updated = studio.tool("cad_assembly_graph", json!({}), true).await?;
    assert_ne!(initial["graphId"], updated["graphId"]);
    assert_eq!(updated["summary"]["operationCycles"], 1, "{updated}");
    assert_eq!(updated["summary"]["route"]["counts"]["inverted"], 1);
    assert_eq!(updated["summary"]["route"]["counts"]["inOrder"], 1);
    assert_eq!(updated["items"][0]["before"], "8");
    assert_eq!(updated["items"][0]["after"], "5");
    assert_eq!(updated["items"][0]["operationCycle"], 1);
    studio
        .tool(
            "cad_route_draft",
            json!({"graphId":initial["graphId"],"export":true}),
            false,
        )
        .await?;
    let before = store.project(PROJECT)?.route;
    let draft = studio
        .tool(
            "cad_route_draft",
            json!({"graphId":updated["graphId"],"export":true}),
            true,
        )
        .await?;
    assert_eq!(draft["summary"]["tighteningPositions"], 3);
    let operation_id = store.page(PROJECT, OTHER)?.operation_id;
    let scoped = studio
        .tool(
            "cad_route_draft",
            json!({"graphId":updated["graphId"],"operationId":operation_id}),
            true,
        )
        .await?;
    assert_eq!(scoped["operationId"], operation_id);
    assert_ne!(scoped["draftId"], draft["draftId"]);
    assert!(scoped["workbook"].is_null());
    let scoped_rows = scoped["items"].as_array().ok_or("scoped rows")?;
    assert_eq!(
        scoped_rows
            .iter()
            .filter(|r| r["kind"] == "existing")
            .count(),
        1
    );
    assert!(scoped_rows.iter().any(|r| r["kind"] == "dependency"
        && r["routeStatus"] == "inverted"
        && r["operationCycle"] == 1));
    assert!(
        scoped_rows
            .iter()
            .any(|r| r["kind"] == "step" && r["operationId"] == operation_id && r["hold"] == true)
    );
    studio
        .tool(
            "cad_route_draft",
            json!({"graphId":updated["graphId"],"operationId":operation_id,"export":true}),
            false,
        )
        .await?;
    let rows = draft["items"].as_array().ok_or("rows")?;
    let member = |p: &str| {
        rows.iter()
            .find(|r| r["kind"] == "material" && r["occurrence"] == p)
    };
    let five = member("5").ok_or("5")?;
    let seven = member("7").ok_or("7")?;
    assert_ne!(five["batch"], seven["batch"]);
    for (m, review) in [(five, true), (seven, false)] {
        let step = rows
            .iter()
            .find(|r| r["kind"] == "step" && r["batch"] == m["batch"])
            .ok_or("step")?;
        assert_eq!(step["routeReview"], review);
        assert_eq!(step["count"], 1);
        assert!(
            step["instruction"]
                .as_str()
                .ok_or("step text")?
                .contains(m["batch"].as_str().ok_or("batch")?)
        );
    }
    for path in ["5", "8"] {
        assert!(rows.iter().any(|r| r["kind"] == "step"
            && r["action"] == "install"
            && r["occurrence"] == path
            && r["level"].is_null()
            && r["hold"] == true));
    }
    assert!(rows.iter().any(|r| r["kind"] == "dependency"
        && r["routeStatus"] == "inverted"
        && r["operationCycle"] == 1));
    let (artifact, bytes) =
        store.artifact_bytes(PROJECT, draft["workbook"]["sha256"].as_str().ok_or("xlsx")?)?;
    assert_eq!(artifact.sha256, sop_store::sha256_hex(&bytes));
    let book = sop_audit::Workbook::open_reference(&bytes)?;
    assert!(
        book.table("装配先后")?
            .cells
            .values()
            .any(|s| s == "顺序倒置")
    );
    assert_eq!(store.project(PROJECT)?.route, before);
    let page = studio
        .tool("cad_assembly_graph", json!({"offset":1}), true)
        .await?;
    assert_eq!(updated["graphId"], page["graphId"]);
    assert_eq!(updated["items"][1], page["items"][0]);
    let trace = fs::read_to_string(studio.dir.path().join("rpc.jsonl"))?;
    assert_eq!(trace.matches("inspect.hole_stacks").count(), 1);
    Ok(())
}

#[tokio::test]
async fn process_tightening_keeps_stage_sources_and_uses_the_checked_shaft_spec() -> Result {
    use sop_writer::office::{Cell, Sheet, write_xlsx};
    let studio = Studio::with_step(None, "#1=PRODUCT('item','螺钉','盘头螺钉 M5×10',());\n")?;
    fs::write(studio.dir.path().join("rpc.pattern"), b"")?;
    fs::write(studio.dir.path().join("rpc.split"), b"")?;
    let folder = studio.dir.path().join("standards");
    fs::create_dir(&folder)?;
    let mut store = Store::open(studio.dir.path().join("studio"))?;
    store.update_project_meta(
        PROJECT,
        None,
        &Actor::Engineer { name: None },
        sop_model::ProjectPatch {
            folder: Some(folder.to_string_lossy().into_owned()),
            ..Default::default()
        },
    )?;
    let archive = store.project_file(PROJECT, "ingest.json")?;
    let mut record: Value = serde_json::from_slice(&fs::read(&archive)?)?;
    record["bom"][0]["name"] = json!("螺钉");
    record["bom"][0]["specification"] = json!("M5*10 盘头螺钉");
    record["matches"]["lines"] = json!([]);
    fs::write(&archive, serde_json::to_vec(&record)?)?;
    let bytes = write_xlsx(&[Sheet {
        name: "要求".into(),
        rows: [
            "阶段要求",
            "盖板一次紧固螺钉力矩：M4要求8kgf.cm、M5要求10kgf.cm，中心向外",
            "老化后二次紧固，M5要求15kgf.cm、M6要求21kgf.cm",
            "终紧 M4=20 kgf.cm",
            "工具外径=8 mm，检查长度=50 mm",
        ]
        .into_iter()
        .map(|s| vec![Cell::Text(s.into())])
        .collect(),
    }])?;
    let mut zip = Package::new();
    zip.set("基线.xlsx", bytes);
    let file = folder.join("标准.zip");
    fs::write(&file, zip.to_bytes()?)?;
    let sha =
        studio.tool("process_standards", json!({}), true).await?["items"][0]["sha256"].clone();
    let page = studio
        .tool("cad_assembly_groups", json!({"bomRow":2}), true)
        .await?;
    let group = page["items"]
        .as_array()
        .ok_or("groups")?
        .iter()
        .find(|g| g["target"] == "3")
        .ok_or("group")?;
    assert_eq!(group["nominalDiameterMm"], 5.);
    let mut args = json!({"inspectionId":page["inspectionId"],"groupId":group["groupId"],"strategy":"crossBalanced"});
    let route = studio
        .tool("cad_tightening_route", args.clone(), true)
        .await?;
    assert_eq!(route["strategy"], "crossBalanced");
    assert_eq!(route["steps"][1]["oppositePrevious"], true);
    fs::write(studio.dir.path().join("rpc.access"), b"")?;
    let mut access = args.clone();
    access["occurrence"] = json!("5");
    let axis = studio.tool("cad_tool_access", access.clone(), true).await?;
    assert_eq!(axis["mode"], "axisOnly");
    assert_eq!(axis["dependencies"][0]["installAfterCandidate"], "11");
    assert_eq!(axis["items"][0]["number"], route["steps"][0]["number"]);
    access["tool"] =
        json!({"path":"标准.zip","sha256":sha,"member":"基线.xlsx","sheet":"要求","cell":"A5"});
    let tool = studio.tool("cad_tool_access", access.clone(), true).await?;
    assert_eq!(tool["raysPerPoint"], 17);
    assert_eq!(
        tool["dependencies"],
        json!([{"tightenFirst":["5"],"installAfterCandidate":"8"}])
    );
    let obstacles = &tool["items"][0]["obstacles"];
    assert_eq!(obstacles[0]["relation"], "unmappedReview");
    assert_eq!(obstacles[1]["relation"], "hostReview");
    assert_eq!(obstacles[2]["relation"], "sameGroupReview");
    assert_eq!(obstacles[3]["distanceMm"], 3.);
    let mut bad = access.clone();
    bad["tool"]["diameterMm"] = json!(10);
    studio.tool("cad_tool_access", bad, false).await?;
    let mut bad = access.clone();
    bad["occurrence"] = json!("9");
    studio.tool("cad_tool_access", bad, false).await?;
    let stage = |kind: &str, cell: &str| json!({"stage":kind,"path":"标准.zip","sha256":sha,"member":"基线.xlsx","sheet":"要求","cell":cell});
    args["stages"] = json!([
        stage("initial", "A2"),
        stage("final", "A4"),
        stage("retighten", "A3")
    ]);
    let answer = studio
        .tool("process_tightening", args.clone(), true)
        .await?;
    assert_eq!(answer["applicability"], "unconfirmed");
    assert_eq!(answer["group"]["route"]["strategy"], route["strategy"]);
    let stages = &answer["stages"];
    assert_eq!(stages[0]["torque"]["value"].as_f64(), Some(10.), "{answer}");
    assert!(stages[1]["torque"].is_null());
    assert_eq!(stages[2]["torque"]["value"].as_f64(), Some(15.));
    assert_eq!(stages[2]["evidence"]["requestedCell"], "A3");
    fs::write(studio.dir.path().join("rpc.graph"), b"")?;
    fs::write(studio.dir.path().join("rpc.clear"), b"")?;
    let graph = studio.tool("cad_assembly_graph", json!({}), true).await?;
    let mut query = json!({"graphId":graph["graphId"],"stageSources":[{"groupId":group["groupId"],"stages":args["stages"]}],"export":true});
    let draft = studio.tool("cad_route_draft", query.clone(), true).await?;
    let values: Vec<_> = draft["items"]
        .as_array()
        .ok_or("items")?
        .iter()
        .filter(|i| i["kind"] == "stage")
        .collect();
    assert_eq!(values.len(), 3);
    assert_eq!(values[0]["torque"]["value"], 10.);
    assert!(values[1]["torque"].is_null());
    assert_eq!(values[2]["torque"]["value"], 15.);
    assert_eq!(values[2]["cell"], "A3");
    assert!(values.iter().all(|v| v["applicability"] == "unconfirmed"));
    let (_, xlsx) = store.artifact_bytes(
        PROJECT,
        draft["workbook"]["sha256"].as_str().ok_or("draft")?,
    )?;
    let book = sop_audit::Workbook::open_reference(&xlsx)?;
    let table = book.table("阶段与力矩")?;
    assert_eq!(
        table
            .cells
            .get(&sop_audit::cellref::CellRef::parse("C2")?)
            .map(String::as_str),
        Some("10")
    );
    assert!(
        !table
            .cells
            .contains_key(&sop_audit::cellref::CellRef::parse("C3")?)
    );
    studio.recipe(OTHER, 1).await?;
    let part = store.page(PROJECT, OTHER)?.materials[0].part_no.clone();
    let registration = store.add_proposal(
        PROJECT,
        sop_store::ProposalDraft {
            page_id: OTHER.into(),
            target: sop_model::FieldRef::Material {
                part_no: part,
                attr: sop_model::MaterialAttr::Occurrences,
            },
            after: "5".into(),
            rationale: "合成分批登记".into(),
            sources: vec![],
            author: "测试".into(),
        },
    )?;
    store.accept_proposal(PROJECT, &registration.id, "测试")?;
    let changed = studio.tool("cad_assembly_graph", json!({}), true).await?;
    query["graphId"] = changed["graphId"].clone();
    let split = studio.tool("cad_route_draft", query.clone(), true).await?;
    let split_rows = split["items"].as_array().ok_or("rows")?;
    assert!(split_rows.iter().any(|r| r["kind"] == "stage"
        && r["stage"] == "initial"
        && r["torque"].is_null()
        && r["issue"] == "splitOrderUnverified"));
    assert!(
        split_rows.iter().any(|r| r["kind"] == "stage"
            && r["stage"] == "retighten"
            && r["torque"]["value"] == 15.)
    );
    query["stageSources"][0]["stages"][0]["torque"] = json!(30);
    studio.tool("cad_route_draft", query, false).await?;
    let mut wrong = args.clone();
    wrong["stages"] = json!([stage("initial", "A3")]);
    let mismatch = studio.tool("process_tightening", wrong, true).await?;
    assert!(mismatch["stages"][0]["torque"].is_null());
    for field in ["torque", "nominalDiameterMm"] {
        let mut bad = args.clone();
        bad[field] = json!(12);
        studio.tool("process_tightening", bad, false).await?;
    }
    let mut stale = args.clone();
    stale["inspectionId"] = json!("stale");
    studio.tool("process_tightening", stale, false).await?;
    record["bom"][0]["name"] = json!("螺柱");
    fs::write(archive, serde_json::to_vec(&record)?)?;
    studio.tool("process_tightening", args, false).await?;
    studio.tool("cad_tool_access", access, false).await?;
    assert!(store.page(PROJECT, TARGET)?.materials.is_empty());
    Ok(())
}

#[tokio::test]
async fn assembly_groups_merge_segments_keep_accessories_and_bind_views() -> Result {
    let studio = Studio::with_step(None, "#1=PRODUCT('item','螺钉','盘头螺钉 M5×10',());\n")?;
    for flag in ["rpc.pattern", "rpc.split"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let store = Store::open(studio.dir.path().join("studio"))?;
    let archive = store.project_file(PROJECT, "ingest.json")?;
    let mut record: Value = serde_json::from_slice(&fs::read(&archive)?)?;
    record["bom"][0]["name"] = json!("螺钉");
    record["bom"][0]["specification"] = json!("M5*10 盘头螺钉");
    record["matches"]["lines"] = json!([]);
    fs::write(&archive, serde_json::to_vec(&record)?)?;
    let args = json!({"bomRow":2});
    let page = studio
        .tool("cad_assembly_groups", args.clone(), true)
        .await?;
    assert_eq!(page["total"], 2, "{page}");
    assert_eq!(page["summary"]["groupedInstances"], 5);
    let group = page["items"]
        .as_array()
        .ok_or("groups")?
        .iter()
        .find(|g| g["target"] == "3")
        .ok_or("head side")?;
    assert_eq!(group["basis"], "headSide");
    assert_eq!(group["siteCount"], 3);
    assert_eq!(group["pointCount"], 2);
    assert_eq!(group["memberCount"], 4);
    assert_eq!(group["operationStatus"], "unresolved");
    let screws = group["materials"]
        .as_array()
        .ok_or("materials")?
        .iter()
        .find(|m| m["bomRow"] == 2)
        .ok_or("screws")?;
    assert_eq!(screws["occurrences"], json!(["5", "7"]));
    assert_eq!(screws["quantity"], 2);
    assert_eq!(screws["status"], "candidate");
    let views = json!({"inspectionId":page["inspectionId"],"groupId":group["groupId"]});
    let mut forged = views.clone();
    forged["points"] = json!([[0, 0, 0]]);
    studio
        .tool("cad_tightening_route", forged.clone(), false)
        .await?;
    studio.tool("cad_group_views", forged, false).await?;
    let route = studio
        .tool("cad_tightening_route", views.clone(), true)
        .await?;
    assert_eq!(route["status"], "draft");
    assert_eq!(route["total"], 2);
    assert_eq!(route["steps"][0]["occurrence"], "5");
    assert_eq!(route["steps"][1]["occurrence"], "7");
    assert_eq!(route["steps"][1]["number"], 2);
    assert_eq!(route["steps"][0]["radiusMm"], 6.);
    let sha = route["views"][0]["sha256"]
        .as_str()
        .ok_or("numbered image")?;
    let (artifact, bytes) = store.artifact_bytes(PROJECT, sha)?;
    assert_eq!(sop_store::sha256_hex(&bytes), sha);
    assert!(
        artifact
            .sources
            .iter()
            .any(|s| s.reference == "#2 · 实例 7")
    );
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("png")?];
    let frame = reader.next_frame(&mut pixels)?;
    for (i, rgb) in [[0, 105, 102], [15, 39, 75]].into_iter().enumerate() {
        let [x, y]: [usize; 2] = serde_json::from_value(route["steps"][i]["pixel"].clone())?;
        let start = 4 * ((y - 9) * frame.width as usize + x);
        assert_eq!(pixels[start..start + 3], rgb);
        let glyph: Vec<u8> = (0..7)
            .map(|r| {
                (0..5).fold(0, |bits, c| {
                    let pos = 4 * ((y - 7 + 2 * r) * frame.width as usize + x - 5 + 2 * c);
                    (bits << 1) | u8::from(pixels[pos..pos + 3] == [255; 3])
                })
            })
            .collect();
        assert_eq!(
            glyph,
            [[4, 12, 4, 4, 4, 4, 14], [14, 17, 1, 2, 4, 8, 31]][i]
        );
    }
    let mut missing = views.clone();
    missing["page"] = json!(1);
    studio.tool("cad_tightening_route", missing, false).await?;
    let result = studio.tool("cad_group_views", views.clone(), true).await?;
    for (i, role) in ["location", "detail", "fastening"].iter().enumerate() {
        let v = &result["views"][i];
        assert_eq!(v["role"], *role);
        let sha = v["sha256"].as_str().ok_or("sha")?;
        assert_eq!(
            sop_store::sha256_hex(&store.artifact_bytes(PROJECT, sha)?.1),
            sha
        );
    }
    assert_eq!(result["views"][2]["pointCount"], 2);
    assert!(store.page(PROJECT, TARGET)?.materials.is_empty());
    studio.tool("cad_completeness", args.clone(), true).await?;
    studio.tool("cad_group_views", views.clone(), false).await?;
    studio
        .tool("cad_tightening_route", views.clone(), false)
        .await?;
    studio.tool("cad_assembly_groups", args, true).await?;
    record["bom"][0]["name"] = json!("螺柱");
    fs::write(archive, serde_json::to_vec(&record)?)?;
    studio.tool("cad_group_views", views, false).await?;
    Ok(())
}

#[tokio::test]
async fn completeness_identifies_only_comparable_sites_and_binds_the_review_image() -> Result {
    let studio = Studio::new(None)?;
    fs::write(studio.dir.path().join("rpc.pattern"), b"")?;
    let store = Store::open(studio.dir.path().join("studio"))?;
    let archive = store.project_file(PROJECT, "ingest.json")?;
    let mut record: Value = serde_json::from_slice(&fs::read(&archive)?)?;
    record["bom"][0]["name"] = json!("螺钉");
    record["bom"][0]["qtyProduct"] = json!({"kind":"count","value":4});
    let c = &mut record["matches"]["lines"][0]["candidates"];
    let mut third = c[0].clone();
    c[0]["occurrenceId"] = json!("5");
    c[1]["occurrenceId"] = json!("7");
    third["occurrenceId"] = json!("8");
    c.as_array_mut().ok_or("candidates")?.push(third);
    fs::write(&archive, serde_json::to_vec(&record)?)?;
    let page = studio.tool("cad_completeness", json!({}), true).await?;
    let items = page["items"].as_array().ok_or("items")?;
    let counts = &items[0];
    assert_eq!(counts["expectedCount"], 4, "{counts}");
    assert_eq!(counts["modelInstances"], 3);
    assert_eq!(counts["locatedInstances"], 3);
    assert_eq!(counts["observedSites"], 3);
    assert_eq!(counts["countStatus"], "fewer");
    let row = |id: usize| items.iter().find(|r| r["site"] == id).ok_or("site");
    assert_eq!(
        row(3)?["review"]["reasons"],
        json!(["missingShaftCandidate"]),
        "{page}"
    );
    assert_eq!(
        row(2)?["review"]["reasons"],
        json!(["accessoryDifference", "reversedCandidate"])
    );
    assert_eq!(row(0)?["direction"], row(1)?["direction"]);
    assert!(row(4)?["review"].is_null());
    assert_eq!(page["summary"]["reviewSites"], 2);
    let id = &page["inspectionId"];
    let review = json!({"inspectionId":id,"site":3});
    for bad in [
        json!({"inspectionId":"stale","site":3}),
        json!({"inspectionId":id,"site":12}),
        json!({"inspectionId":id,"site":3,"point":[1,2,3]}),
    ] {
        studio.tool("cad_review_site", bad, false).await?;
    }
    let image = studio.tool("cad_review_site", review.clone(), true).await?;
    assert_eq!(image["views"][0]["marker"]["point"], row(3)?["point"]);
    let view = &image["views"][0];
    let sha = view["sha256"].as_str().ok_or("image sha")?;
    let (_, bytes) = store.artifact_bytes(PROJECT, sha)?;
    assert_eq!(sop_store::sha256_hex(&bytes), sha);
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("png")?];
    let output = reader.next_frame(&mut pixels)?;
    assert_eq!(output.color_type, png::ColorType::Rgba);
    let [x, y]: [usize; 2] = serde_json::from_value(view["marker"]["pixel"].clone())?;
    let pixel = |x: usize, y: usize| {
        let i = 4 * (y * output.width as usize + x);
        &pixels[i..i + 4]
    };
    assert_eq!(pixel(x, y), [0xad, 0xad, 0xad, 255]);
    for (a, b) in [(x + 32, y), (x - 32, y), (x, y + 32), (x, y - 32)] {
        assert_eq!(pixel(a, b), [220, 20, 38, 255]);
    }
    record["bom"][0]["name"] = json!("螺柱");
    fs::write(archive, serde_json::to_vec(&record)?)?;
    let error = studio.tool("cad_review_site", review, false).await?;
    assert!(error.as_str().is_some_and(|s| s.contains("已变更")));
    Ok(())
}

#[tokio::test]
async fn fit_reports_mismatched_receiving_thread_without_assuming_a_clamp() -> Result {
    let studio = Studio::new(None)?;
    for flag in ["rpc.joint", "rpc.mismatch"] {
        fs::write(studio.dir.path().join(flag), b"")?;
    }
    let fit = studio
        .tool(
            "cad_relations",
            json!({"occurrence":"5","mode":"fit"}),
            true,
        )
        .await?;
    let joint = &fit["items"][0]["bodyPairs"][0]["joint"];
    assert_eq!(joint["engagementIssue"], "diameterConflict");
    assert_eq!(joint["diametersMm"]["bore"], 6.);
    assert_eq!(joint["diametersMm"]["engagement"], 5.);
    assert!(joint["clampThicknessMm"].is_null());
    assert!(joint["nominalDiameterMm"].is_null());
    Ok(())
}

#[tokio::test]
async fn fit_does_not_assign_pair_thread_to_an_unmarked_support_hole() -> Result {
    let studio = Studio::new(None)?;
    for name in ["rpc.joint", "rpc.plain"] {
        fs::write(studio.dir.path().join(name), b"")?;
    }
    let fit = studio
        .tool(
            "cad_relations",
            json!({"occurrence":"5","mode":"fit"}),
            true,
        )
        .await?;
    let joint = &fit["items"][0]["bodyPairs"][0]["joint"];
    assert_eq!(joint["support"]["supportedSpanMm"], 2.0);
    assert!(joint["clampThicknessMm"].is_null());
    assert_eq!(joint["effectiveEngagementMm"], 7.5);
    assert_eq!(joint["length"]["blindFloor"]["status"], "unverifiedFloor");
    Ok(())
}

#[tokio::test]
async fn process_engagement_checks_original_clause_against_cached_engine_measurements() -> Result {
    use sop_writer::office::{Cell, Sheet, write_xlsx};
    let studio = Studio::new(None)?;
    fs::write(studio.dir.path().join("rpc.joint"), b"")?;
    let folder = studio.dir.path().join("standards");
    fs::create_dir(&folder)?;
    let mut store = Store::open(studio.dir.path().join("studio"))?;
    store.update_project_meta(
        PROJECT,
        None,
        &Actor::Engineer { name: None },
        sop_model::ProjectPatch {
            folder: Some(folder.to_string_lossy().into_owned()),
            ..Default::default()
        },
    )?;
    let bytes = write_xlsx(&[Sheet {
        name: "要求".into(),
        rows: [
            "基线要求",
            "螺钉旋合大于1.5d",
            "旋合长度≥1.5D",
            "旋合长度大于2d",
            "旋合长度按图",
            "旋合长度大于1d",
            "旋合长度≥1d；且不得少于8mm",
            "旋合长度≥2d",
            "旋合长度大于1.6d",
        ]
        .into_iter()
        .map(|v| vec![Cell::Text(v.into())])
        .collect(),
    }])?;
    let mut zip = Package::new();
    zip.set("基线.xlsx", bytes);
    fs::write(folder.join("标准.zip"), zip.to_bytes()?)?;
    let file = studio.tool("process_standards", json!({}), true).await?["items"][0].clone();
    let fit = studio
        .tool(
            "cad_relations",
            json!({"mode":"fit","occurrence":"5"}),
            true,
        )
        .await?;
    let pair = &fit["items"][0]["bodyPairs"][0];
    assert_eq!(pair["joint"]["clampThicknessMm"], 2.0);
    assert_eq!(pair["joint"]["support"]["shaftInHostMm"], 8.0);
    assert_eq!(pair["joint"]["effectiveEngagementMm"], 7.5);
    let length = &pair["joint"]["length"];
    assert_eq!(length["underHeadLengthMm"], 10.);
    assert_eq!(length["blindFloor"]["gapMm"], 0.);
    assert_eq!(length["blindFloor"]["status"], "bottomingCandidate");
    let args = |cell: &str, i: usize| json!({"fitId":fit["fitId"],"pairIndex":i,"path":"标准.zip","member":"基线.xlsx","sha256":file["sha256"],"sheet":"要求","cell":cell});
    for (cell, expected) in [
        ("A2", "belowRequirement"),
        ("A3", "satisfies"),
        ("A4", "belowRequirement"),
        ("A5", "unknown"),
        ("A6", "satisfies"),
        ("A7", "unknown"),
        ("A8", "belowRequirement"),
        ("A9", "belowRequirement"),
    ] {
        let result = studio
            .tool("process_engagement", args(cell, 0), true)
            .await?;
        assert_eq!(result["comparison"], expected, "{result}");
        assert_eq!(result["stepSha256"], fit["stepSha256"]);
        assert_eq!(result["evidence"]["source"]["cell"], cell);
        assert_eq!(result["applicability"], "unconfirmed");
        let f = &result["feasibility"];
        match cell {
            "A4" => assert_eq!(f["model"]["status"], "insufficient"),
            "A8" => assert_eq!(f["model"]["status"], "notExcluded"),
            "A9" => {
                assert_eq!(f["model"]["status"], "notExcluded");
                assert_eq!(
                    f["receivingLayer"]["model"],
                    json!({"upperBoundMm":8.,"status":"insufficient"})
                );
            }
            "A5" | "A7" => assert_eq!(f["status"], "unknown"),
            _ => (),
        }
    }
    studio.recipe(TARGET, 2).await?;
    let queued = studio
        .tool("render", order(TARGET, &["2/6", "3/6"]), true)
        .await?;
    let job = studio.finish(&queued["jobId"], 10).await?;
    assert_eq!(job["state"]["kind"], "done", "{job}");
    let no_thread = studio
        .tool("process_engagement", args("A4", 1), true)
        .await?;
    assert_eq!(no_thread["comparison"], "unknown");
    assert_eq!(no_thread["issue"], "noThreadEngagement");
    let location = &no_thread["reviewLocations"]["items"][0];
    assert_eq!(location["pageId"], TARGET, "{location}");
    assert_eq!(location["panels"][0]["panelId"], PANEL);
    assert_eq!(location["panels"][0]["target"], "host");
    // 图位引用不等于物料行登记。仅在显式登记后，同一个 fitId 才能定位到用料行。
    assert_eq!(location["materials"], json!([]));
    let line = store
        .page(PROJECT, TARGET)?
        .materials
        .into_iter()
        .next()
        .ok_or("material")?;
    let proposal = store.add_proposal(
        PROJECT,
        sop_store::ProposalDraft {
            page_id: TARGET.into(),
            target: sop_model::FieldRef::Material {
                part_no: line.part_no,
                attr: sop_model::MaterialAttr::Occurrences,
            },
            after: "2/06,3/6".into(),
            rationale: "合成实例登记".into(),
            sources: vec![],
            author: "测试".into(),
        },
    )?;
    store.accept_proposal(PROJECT, &proposal.id, "测试")?;
    let linked = studio
        .tool("process_engagement", args("A4", 1), true)
        .await?;
    assert_eq!(
        linked["reviewLocations"]["items"][0]["materials"],
        json!([{"target":"host","materialSeq":line.seq}])
    );
    let mut forged = args("A4", 0);
    forged["effectiveEngagementMm"] = json!(15);
    studio.tool("process_engagement", forged, false).await?;
    let mut stale = args("A4", 0);
    stale["fitId"] = json!("old");
    studio.tool("process_engagement", stale, false).await?;
    studio
        .tool("process_engagement", args("A4", 2), false)
        .await?;
    zip.set(
        "基线.xlsx",
        write_xlsx(&[Sheet {
            name: "要求".into(),
            rows: vec![vec![Cell::Text("基线要求".into())]; 4],
        }])?,
    );
    fs::write(folder.join("标准.zip"), zip.to_bytes()?)?;
    let error = studio
        .tool("process_engagement", args("A4", 0), false)
        .await?;
    assert!(error.as_str().is_some_and(|s| s.contains("原件已变化")));
    Ok(())
}

#[tokio::test]
async fn fit_rejects_changed_material_evidence_during_work_and_changed_step_on_retrieval() -> Result
{
    let studio = Studio::new(None)?;
    let store = Store::open(studio.dir.path().join("studio"))?;
    let archive = store.project_file(PROJECT, "ingest.json")?;
    let (step, _) = store.step_source(PROJECT)?;
    let query = json!({"mode":"fit","occurrence":"5","offset":1});
    let hold = studio.dir.path().join("rpc.hold");
    fs::write(&hold, b"")?;
    let change = async {
        while !studio.dir.path().join("rpc.entered").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let mut record: Value = serde_json::from_slice(&fs::read(&archive)?)?;
        record["bom"][0]["name"] = json!("调整后的物料");
        fs::write(archive, serde_json::to_vec(&record)?)?;
        fs::remove_file(hold)?;
        Result::Ok(())
    };
    let (error, change) = tokio::join!(
        studio.tool("cad_relations", query.clone(), false),
        tokio::time::timeout(Duration::from_secs(5), change)
    );
    change??;
    assert!(
        error?
            .as_str()
            .is_some_and(|s| s.contains("精查依据已变更"))
    );
    studio.tool("cad_relations", query.clone(), true).await?;
    fs::write(step, b"different STEP")?;
    let error = studio.tool("cad_relations", query, false).await?;
    assert!(error.as_str().is_some_and(|s| s.contains("STEP 已变更")));
    Ok(())
}

#[tokio::test]
async fn fastener_identity_conflict_survives_both_query_directions() -> Result {
    let studio = Studio::with_step(None, "DATA;#1=PRODUCT('','组合螺钉','nut',());ENDSEC;\n")?;
    for path in ["3/6", "5"] {
        let r = studio
            .tool(
                "cad_relations",
                json!({"occurrence":path,"mode":"fasteners"}),
                true,
            )
            .await?;
        let candidate = &r["items"][0]["shaftCandidates"][0];
        assert_eq!(candidate["occurrence"], "5");
        assert_eq!(
            candidate["identity"],
            json!({"role":null,"stepProperty":"nut","componentName":"screwAssembly","conflict":true})
        );
    }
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
async fn native_workbook_rejects_garbled_steps_and_keeps_the_previous_xlsx() -> Result {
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
        "steps":["核对\u{fffd}装配面"],"materials":[{"kind":"bom","bomRow":2,"quantity":{"kind":"count","value":2},"basis":{"kind":"routing","reference":"合成工艺路线 工序 A02 用量栏"}}],"parameters":[]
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
        error.contains(TARGET) && error.contains("A5") && error.contains("U+FFFD"),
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
async fn export_checks_the_archived_workbook_even_without_a_bom_role() -> Result {
    let studio = bom_view_studio()?;
    let store = Store::open(studio.dir.path().join("studio"))?;
    assert!(store.ingest_record(PROJECT)?.bom_source.is_none());
    let export = |out: &Path| -> Result<Value> {
        let plan = serde_json::from_value(json!({"views": [{
            "kind": "location", "title": "第二处支架", "focus": [{"row": 10, "occurrences": ["5"]}]
        }]}))?;
        sop_server::export_bom_views(&store, &studio.exe, PROJECT, plan, out, &|_| {})
    };
    let first = studio.dir.path().join("first");
    let manifest = export(&first)?;
    let view = &manifest["views"][0];
    assert_eq!(view["instances"][0]["occurrence"], "5");
    assert_eq!(view["composition"]["focusCount"], 1);
    let png = first.join(view["file"].as_str().ok_or("missing file")?);
    assert_eq!(sha256_hex(&fs::read(&png)?), view["sha256"]);

    fs::write(store.project_file(PROJECT, "sources/bom.xlsx")?, b"changed")?;
    let second = studio.dir.path().join("second");
    assert!(export(&second).is_err());
    assert!(!second.exists());
    assert_eq!(sha256_hex(&fs::read(png)?), view["sha256"]);
    Ok(())
}

fn bom_view_studio() -> Result<Studio> {
    let studio = Studio::new(None)?;
    let part = |id: u64, name: &str, body: &str, placed: &[u64]| {
        let placed: Vec<_> = placed
            .iter()
            .map(|id| json!({"id": id, "parent": 1}))
            .collect();
        json!({"id": id, "name": name, "parent": 1, "bodies": [body], "children": [], "occurrences": placed})
    };
    let placed = |id: u64, component: u64, body: &str, x: f64, size: f64, height: f64| {
        json!({
            "name": format!("part:{id}"), "coordinate_frame": "world", "occurrence": id, "path": [id], "body_count": 1,
            "bodies": [{"name": body, "component": component, "path": [id],
                "bbox": {"min": [x, 0.0, 0.0], "max": [x + size, size, height]}}]
        })
    };
    let identity = json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]);
    let scene = json!({
        "components": {"components": [
            {"id": 1, "name": "Root", "parent": null, "bodies": [], "children": [
                {"id": 1, "component": 10, "name": "Chassis:1", "transform": identity},
                {"id": 2, "component": 20, "name": "Bracket:1", "transform": identity},
                {"id": 4, "component": 40, "name": "Screw:1", "transform": identity},
                {"id": 5, "component": 20, "name": "Bracket:2", "transform": identity},
                {"id": 7, "component": 50, "name": "Unknown:1", "transform": identity},
                {"id": 8, "component": 60, "name": "Cover:1", "transform": identity}
            ]},
            part(10, "CHASSIS", "ChassisBody", &[1]),
            part(20, "BR2000", "BracketBody", &[2, 5]),
            part(40, "SC4000-B", "ScrewBody", &[4]),
            part(50, "PART_99", "UnknownBody", &[7]),
            part(60, "CV6000-B", "CoverBody", &[8])
        ]},
        "properties": {
            "1": placed(1, 10, "ChassisBody", 0.0, 400.0, 1.0),
            "2": placed(2, 20, "BracketBody", 10.0, 4.0, 4.0),
            "4": placed(4, 40, "ScrewBody", 14.0, 4.0, 4.0),
            "5": placed(5, 20, "BracketBody (Bracket:2)", 300.0, 4.0, 4.0),
            "7": placed(7, 50, "UnknownBody", 200.0, 4.0, 4.0),
            "8": placed(8, 60, "CoverBody", 14.0, 20.0, 2.0)
        }
    });
    fs::write(
        studio.dir.path().join("rpc.scene"),
        serde_json::to_vec(&scene)?,
    )?;
    let ingest_path =
        Store::open(studio.dir.path().join("studio"))?.project_file(PROJECT, "ingest.json")?;
    let mut archive: Value = serde_json::from_slice(&fs::read(&ingest_path)?)?;
    let bom_line = |row: u32, name: &str, drawing: &str, qty: u32| {
        json!({
            "row": row, "sequence": row.to_string(), "partNo": format!("P-{row}"), "drawingNo": drawing, "name": name,
            "quantity": {"kind": "count", "value": qty}, "qtyProduct": {"kind": "count", "value": qty},
            "unit": "件", "keyMaterial": false, "source": {"kind": "bom", "reference": format!("第 {row} 行")}
        })
    };
    let candidate = |occurrence: &str, component: &str, drawing: &str, partial: bool| {
        json!({
            "occurrenceId": occurrence, "path": [component], "component": component,
            "bodyCount": 1, "subtreeBodyCount": 1, "rank": if partial { 3 } else { 1 },
            "basis": {"kind": "drawing", "drawingNo": drawing, "needsConfirmation": partial}
        })
    };
    archive["bom"] = json!([
        bom_line(10, "支架", "BR2000", 2),
        bom_line(11, "螺钉", "SC4000-A", 1),
        bom_line(12, "包装箱", "PK9000", 1),
        bom_line(13, "盖板", "CV6000-A", 1)
    ]);
    archive["matches"] = json!({
        "lines": [
            {"row": 10, "candidates": [candidate("2", "BR2000", "BR2000", false), candidate("5", "BR2000", "BR2000", false)]},
            {"row": 11, "candidates": [candidate("4", "SC4000-B", "SC4000-A", true)]},
            {"row": 12, "candidates": []},
            {"row": 13, "candidates": [candidate("8", "CV6000-B", "CV6000-A", true)]}
        ],
        "unmatchedOccurrences": [
            {"occurrenceId": "1", "path": ["Chassis:1"], "componentName": "CHASSIS", "bodies": ["ChassisBody"], "subtreeBodyCount": 1},
            {"occurrenceId": "7", "path": ["Unknown:1"], "componentName": "PART_99", "bodies": ["UnknownBody"], "subtreeBodyCount": 1}
        ]
    });
    fs::write(&ingest_path, serde_json::to_vec(&archive)?)?;

    Ok(studio)
}

#[tokio::test]
async fn nearby_parts_name_the_bom_rows_at_the_same_place() -> Result {
    let studio = bom_view_studio()?;
    let plain = studio
        .tool("cad_properties", json!({"occurrence": "2"}), true)
        .await?;
    assert!(plain.get("nearby").is_none());
    let found = studio
        .tool(
            "cad_properties",
            json!({"occurrence": "2", "nearby": true}),
            true,
        )
        .await?;
    let items = found["nearby"]["items"].as_array().ok_or("nearby")?;
    let paths: Vec<_> = items.iter().map(|item| &item["occurrence"]).collect();
    // 底板最大排最后；同款的另一处支架和远处的零件不列。
    assert_eq!(paths.len(), 3, "{found}");
    assert_eq!(paths.last(), Some(&&json!("1")), "{found}");
    let screw = items
        .iter()
        .find(|item| item["occurrence"] == "4")
        .ok_or("screw")?;
    assert_eq!(
        screw["bomRows"],
        json!([{"bomRow": 11, "name": "螺钉", "matchState": "needsReview"}])
    );
    assert_eq!(screw["bomRowCount"], 1);

    let store = Store::open(studio.dir.path().join("studio"))?;
    let near =
        |target| sop_server::list_bom_neighbours(&store, &studio.exe, PROJECT, target, &|_| {});
    let row = near(NearTarget::Row(10))?;
    let targets = row["targets"].as_array().ok_or("targets")?;
    let listed: Vec<_> = targets.iter().map(|t| &t["occurrence"]).collect();
    assert_eq!(listed, ["2", "5"]);
    // 和对话里查到的一致。
    assert_eq!(&targets[0]["items"], &found["nearby"]["items"]);
    assert_eq!(targets[0]["bounds"], found["bounds"]);
    assert_eq!(targets[0]["bomRows"][0]["matchState"], "matched");
    let two = near(NearTarget::Occurrences(vec!["5".into(), "4".into()]))?;
    assert_eq!(two["targets"][0], targets[1]);
    // 按路径查待复核的候选时，标明它还没对上。
    assert_eq!(
        two["targets"][1]["bomRows"],
        json!([{"bomRow": 11, "name": "螺钉", "matchState": "needsReview", "differences": "版次 BOM A，图纸 B"}])
    );
    // 没对上的行不给实例，照列差异。
    let refused = near(NearTarget::Row(11)).err().ok_or("误放行待复核行")?;
    assert!(
        refused.to_string().contains("版次 BOM A，图纸 B"),
        "{refused}"
    );
    assert!(near(NearTarget::Occurrences(vec!["99".into()])).is_err());
    Ok(())
}

#[tokio::test]
async fn viewer_plan_rejects_a_missing_source_and_a_replaced_reference_before_creating_a_job()
-> Result {
    let studio = bom_view_studio()?;
    let store = Store::open(studio.dir.path().join("studio"))?;
    let ingest = store.project_file(PROJECT, "ingest.json")?;
    let mut record: Value = serde_json::from_slice(&fs::read(&ingest)?)?;
    let bom = sha256_hex(&fs::read(store.project_file(PROJECT, "sources/bom.xlsx")?)?);
    record["bomSource"] = json!({"path":"bom.xlsx", "sha256":bom, "declarations":{}});
    for (index, name) in ["Bracket:1", "Bracket:2"].into_iter().enumerate() {
        record["matches"]["lines"][0]["candidates"][index]["path"] = json!([name]);
    }
    record["matches"]["lines"][1]["candidates"][0]["path"] = json!(["Screw:1"]);
    record["matches"]["lines"][3]["candidates"][0]["path"] = json!(["Cover:1"]);
    let scene_path = studio.dir.path().join("rpc.scene");
    let mut scene: Value = serde_json::from_slice(&fs::read(&scene_path)?)?;
    scene["components"]["components"][0]["children"][1]["transform"][3][0] = json!(10.);
    scene["components"]["components"][0]["children"][3]["transform"][3][0] = json!(300.);
    let transforms = sop_ingest::placement_transforms_sha256(&scene["components"])?;
    fs::write(&ingest, serde_json::to_vec(&record)?)?;
    let snapshot = serde_json::from_value(json!({
        "version":1, "title":"底板上的支架", "engineRevision":"c".repeat(40),
        "stepSha256": store.step_source(PROJECT)?.1.sha256, "bomSha256":bom,
        "transformSha256": transforms,
        "camera":{"eye":[0,-100,0],"target":[0,0,0],"up":[0,0,1],"projection":"orthographic","scale":80},
        "viewport":[960,640],
        "focus":[{"row":10,"partNo":"P-10","state":"matched","occurrences":[{"id":"2","path":["Bracket:1"]}]}],
        "display":{"scope":"detail","references":[{"id":"1","path":["Chassis:1"]}],"hidden":[],
            "opacity":35,"locator":false,"others":"hidden","style":0,"autoColors":false,
            "summaries":false,"rows":[],"notes":[]}
    }))?;
    let mut plan = sop_server::plan_bom_view(&store, PROJECT, &snapshot)?;
    assert_eq!(plan["views"][0]["context"], json!(["1"]));
    let (status, body) = studio
        .request(
            Method::POST,
            &format!("/mcp/{}/main", studio.conversation),
            Some(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}})),
            true,
        )
        .await?;
    assert_eq!(status, StatusCode::OK);
    let listing: Value = serde_json::from_slice(&body)?;
    let schema = &listing["result"]["tools"]
        .as_array()
        .ok_or("tool list")?
        .iter()
        .find(|tool| tool["name"] == "cad_bom_export")
        .ok_or("export tool")?["inputSchema"];
    let source = &schema["properties"]["source"];
    assert_eq!(source["additionalProperties"], false);
    let item = &schema["properties"]["views"]["items"];
    assert_eq!(item["additionalProperties"], false);
    assert_eq!(
        item["properties"]["style"]["enum"],
        json!(["whiteModel", "accentModel"])
    );
    assert_eq!(item["properties"]["section"]["additionalProperties"], false);
    assert_eq!(plan["source"]["transformSha256"], transforms);
    for field in plan["source"].as_object().ok_or("source")?.keys() {
        assert_eq!(source["properties"][field]["type"], "string", "{field}");
    }
    let mut moved = scene.clone();
    moved["components"]["components"][0]["children"][1]["transform"][3][0] = json!(300.);
    moved["components"]["components"][0]["children"][3]["transform"][3][0] = json!(10.);
    let mut renamed = scene.clone();
    renamed["components"]["components"][4]["name"] = json!("Changed");
    let out = studio.dir.path().join("refused");
    for (model, reason) in [(moved, "安装位置或方向"), (renamed, "组件和实例名称")] {
        fs::write(&scene_path, serde_json::to_vec(&model)?)?;
        let error = sop_server::export_bom_views(
            &store,
            &studio.exe,
            PROJECT,
            serde_json::from_value(plan.clone())?,
            &out,
            &|_| {},
        )
        .err()
        .ok_or("未阻止装配变化")?;
        assert!(error.to_string().contains(reason), "{error}");
        assert!(!out.exists());
    }
    fs::write(&scene_path, serde_json::to_vec(&scene)?)?;
    let stripped = json!({"views":plan["views"]});
    let mut no_transforms = plan.clone();
    no_transforms["source"]
        .as_object_mut()
        .ok_or("source")?
        .remove("transformSha256");
    plan["views"][0]["context"] = json!(["7"]);
    for (invalid, message) in [
        (stripped, "source"),
        (no_transforms, "原件或选件不一致"),
        (plan, "原件或选件不一致"),
    ] {
        let error = sop_server::export_bom_views(
            &store,
            &studio.exe,
            PROJECT,
            serde_json::from_value(invalid.clone())?,
            &out,
            &|_| {},
        )
        .err()
        .ok_or("误用了缺少来源或更换参照件的图单")?;
        assert!(error.to_string().contains(message), "{error}");
        assert!(!out.exists());
        let refused = studio.tool("cad_bom_export", invalid, false).await?;
        assert!(
            refused.as_str().is_some_and(|s| s.contains(message)),
            "{refused}"
        );
    }
    assert!(
        studio
            .events()?
            .iter()
            .all(|e| !matches!(e.body, EventBody::Job { .. }))
    );
    assert_eq!(studio.api("artifacts", None).await?, json!([]));

    let mut plain = serde_json::to_value(&snapshot)?;
    plain["display"]["references"] = json!([]);
    plain["display"]["scope"] = json!("parts");
    plain["camera"] = json!({"eye":[12,-13,2],"target":[12,2,2],"up":[0,0,1],
        "projection":"orthographic","scale":12});
    let mut white = plain.clone();
    white["display"]["whiteModel"] = json!(true);
    let book = json!({"version":1,"step_sha256":plain["stepSha256"],"bom_sha256":plain["bomSha256"],"entries":[
        {"id":"a","name":"着色视图","updatedAtMs":1,"note":"","snapshot":plain},
        {"id":"b","name":"白模视图","updatedAtMs":2,"note":"","snapshot":white}
    ]});
    let mut moved = book.clone();
    for entry in moved["entries"].as_array_mut().ok_or("entries")? {
        entry["snapshot"]["transformSha256"] = json!("9".repeat(64));
    }
    let invalid = sop_server::plan_bom_viewbook(&store, PROJECT, moved)?;
    let queued = studio.tool("cad_bom_export", invalid, true).await?;
    let failed = studio.finish(&queued["jobId"], 30).await?;
    assert_eq!(failed["state"]["kind"], "failed", "{failed}");
    assert_eq!(failed["failed"][1]["title"], "白模视图");
    assert!(
        failed["failed"][1]["reason"]
            .as_str()
            .is_some_and(|s| s.contains("安装位置或方向")),
        "{failed}"
    );
    assert_eq!(studio.api("artifacts", None).await?, json!([]));

    let valid = sop_server::plan_bom_viewbook(&store, PROJECT, book)?;
    assert_eq!(item["properties"]["selectionSha256"]["type"], "string");
    for (key, value) in [
        ("style", json!("wrong")),
        ("section", json!({"origin":[0,0,0],"normal":[0,1]})),
    ] {
        let mut malformed = valid.clone();
        malformed["views"][1][key] = value;
        let refused = studio.tool("cad_bom_export", malformed, false).await?;
        assert!(
            refused
                .as_str()
                .is_some_and(|s| s.contains("第 2 张图「白模视图」")),
            "{refused}"
        );
    }
    let mut offscreen = valid.clone();
    offscreen["views"][1]["framing"]["target"] = json!([10000., 0., 0.]);
    let queued = studio.tool("cad_bom_export", offscreen, true).await?;
    let failed = studio.finish(&queued["jobId"], 30).await?;
    assert_eq!(failed["state"]["kind"], "failed", "{failed}");
    assert_eq!(failed["failed"][0]["index"], 2, "{failed}");
    assert_eq!(failed["failed"][0]["title"], "白模视图");
    assert_eq!(failed["views"], json!([]));
    assert_eq!(studio.api("artifacts", None).await?, json!([]));

    let queued = studio.tool("cad_bom_export", valid, true).await?;
    let drawn = studio.finish(&queued["jobId"], 30).await?;
    assert_eq!(drawn["state"]["kind"], "done", "{drawn}");
    assert_eq!(drawn["views"][0]["style"], "accentModel");
    assert_eq!(drawn["views"][1]["style"], "whiteModel");
    assert_eq!(drawn["views"][1]["reuse"]["style"], "whiteModel");
    assert!(
        drawn["views"][1]["reuse"]["focus"][0]["label"]
            .as_str()
            .is_some_and(|s| s.starts_with("第10行")),
        "{drawn}"
    );
    let archived = studio.api("artifacts", None).await?;
    let archived = archived.as_array().ok_or("artifacts")?;
    assert_eq!(archived.len(), 2);
    for view in drawn["views"].as_array().ok_or("views")? {
        assert!(
            archived
                .iter()
                .any(|v| v["title"] == view["title"] && v["sha256"] == view["sha256"])
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_chat_bom_plan_draws_in_the_background_and_archives_the_same_figures_as_the_cli() -> Result
{
    let studio = bom_view_studio()?;
    let archived = async || -> Result<Vec<Value>> {
        let shown = studio.api("artifacts", None).await?;
        Ok(shown.as_array().cloned().unwrap_or_default())
    };
    let refused = studio
        .tool(
            "cad_bom_export",
            json!({"views": [
                {"kind": "location", "title": "位置", "focus": [{"row": 10}]},
                {"kind": "part", "title": "螺钉", "focus": [{"row": 11}]}
            ]}),
            false,
        )
        .await?;
    let refused = refused.as_str().ok_or("refusal")?;
    assert!(
        refused.contains("第 2 张图") && refused.contains("版次 BOM A，图纸 B"),
        "{refused}"
    );
    assert!(
        studio
            .events()?
            .iter()
            .all(|event| !matches!(event.body, EventBody::Job { .. })),
        "整份拒绝时不能留下作业"
    );

    let plan = json!({"views": [
        {"kind": "location", "title": "支架位置", "focus": [{"row": 10}]},
        {"kind": "part", "title": "支架外形", "focus": [{"row": 10, "occurrences": ["2"]}]},
        {"kind": "assembly", "title": "支架装在底板上", "focus": [{"row": 10}], "context": ["1"]},
        {"kind": "assembly", "title": "两处支架", "focus": [{"row": 10}]}
    ]});
    let queued = studio.tool("cad_bom_export", plan.clone(), true).await?;
    assert_eq!(queued["total"], 4);
    let id = queued["jobId"].as_str().ok_or("job id")?;
    let done = studio.finish(&queued["jobId"], 30).await?;
    assert_eq!(done["state"]["kind"], "done", "{done}");
    // 两处支架相距太远，这张画不成，其他图照出。
    let failed = &done["failed"];
    assert_eq!(failed.as_array().map(Vec::len), Some(1), "{done}");
    assert_eq!(failed[0]["index"], 4);
    assert!(
        failed[0]["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("2 处互不挨着（2、5）")),
        "{done}"
    );
    assert_eq!(done["next"], Value::Null);
    let views = done["views"].as_array().ok_or("views")?;
    assert_eq!(views.len(), 3, "{done}");
    assert_eq!(done["manualImageReviewRequired"], true);
    for view in views {
        // 补上 slot 就是一份完整的 render order。
        let mut order = view["reuse"].clone();
        order["slot"] = json!(0);
        assert_eq!(order["intent"], view["title"]);
        serde_json::from_value::<sop_server::ViewOrder>(order)?;
    }
    assert_eq!(views[1]["rows"][0]["count"], 1);
    assert_eq!(views[1]["reuse"]["focus"][0]["occurrence"], "2");
    let last = studio
        .tool("render_status", json!({"jobId": id, "offset": 2}), true)
        .await?;
    assert_eq!(last["views"], json!([views[2]]));
    assert_eq!(
        studio.job_events(id).await?,
        [
            (0, 4, JobState::Running),
            (1, 4, JobState::Running),
            (2, 4, JobState::Running),
            (3, 4, JobState::Running),
            (4, 4, JobState::Running),
            (3, 4, JobState::Completed)
        ]
    );
    let kept = archived().await?;
    for view in views {
        assert!(
            kept.iter().any(|item| item["sha256"] == view["sha256"]),
            "{view}"
        );
    }
    let (_, listed) = studio
        .request(Method::GET, "/api/renders", None, false)
        .await?;
    assert_eq!(serde_json::from_slice::<Value>(&listed)?, json!([]));

    let mut plan = plan;
    let _ = plan["views"].as_array_mut().and_then(Vec::pop);
    let store = Store::open(studio.dir.path().join("studio"))?;
    let manifest = sop_server::export_bom_views(
        &store,
        &studio.exe,
        PROJECT,
        serde_json::from_value(plan)?,
        &studio.dir.path().join("cli"),
        &|_| {},
    )?;
    for (view, direct) in views
        .iter()
        .zip(manifest["views"].as_array().ok_or("manifest")?)
    {
        assert_eq!(view["sha256"], direct["sha256"]);
        assert_eq!(view["risks"], direct["risks"]);
    }
    Ok(())
}

#[tokio::test]
async fn a_chat_bom_plan_archives_nothing_once_cancelled_or_reviewed_again() -> Result {
    let studio = bom_view_studio()?;
    let hold = studio.dir.path().join("rpc.hold");
    let entered = studio.dir.path().join("rpc.entered");
    let start = async || -> Result<Value> {
        let _ = fs::remove_file(&entered);
        fs::write(&hold, b"")?;
        let queued = studio
            .tool(
                "cad_bom_export",
                json!({"views": [{"kind": "part", "title": "支架", "focus": [{"row": 10, "occurrences": ["2"]}]}]}),
                true,
            )
            .await?;
        tokio::time::timeout(Duration::from_secs(8), async {
            while !entered.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        Ok(queued["jobId"].clone())
    };

    let id = start().await?;
    let path = format!("/api/renders/{}", id.as_str().ok_or("job id")?);
    let (status, _) = studio.request(Method::DELETE, &path, None, false).await?;
    assert_eq!(status, StatusCode::OK);
    fs::remove_file(&hold)?;
    let events = studio.job_events(id.as_str().ok_or("job id")?).await?;
    assert_eq!(events.last(), Some(&(0, 1, JobState::Cancelled)));

    let id = start().await?;
    let table = studio.api("bom-reviews", None).await?;
    let decision = json!({
        "verdict": "confirmed", "occurrences": table["rows"][1]["candidates"][0]["occurrences"],
        "stepSha256": table["stepSha256"], "bomEvidenceSha256": table["rows"][1]["bomEvidenceSha256"], "by": "王工"
    });
    studio.api("bom-reviews/11", Some(&decision)).await?;
    fs::remove_file(&hold)?;
    let stale = studio.finish(&id, 30).await?;
    assert_eq!(stale["state"]["code"], "selectionChanged", "{stale}");
    assert_eq!(stale["views"], json!([]));
    assert_eq!(studio.api("artifacts", None).await?, json!([]));
    Ok(())
}

#[tokio::test]
async fn cad_bom_views_draws_only_the_rows_that_match_or_were_confirmed() -> Result {
    let studio = bom_view_studio()?;
    let mixed = studio
        .tool("cad_bom_views", json!({"bomRows": [11, 10, 12]}), true)
        .await?;
    let rows = mixed["rows"].as_array().ok_or("rows")?;
    let states: Vec<_> = rows.iter().map(|row| &row["state"]).collect();
    assert_eq!(states, ["needsReview", "matched", "notFound"]);
    assert_eq!(
        rows[0]["differences"],
        json!([{"field": "revision", "bom": "A", "model": "B"}])
    );
    assert_eq!(rows[0]["candidates"][0]["component"], "SC4000-B");
    assert!(rows[0]["candidates"][0]["drawn"].is_null());
    assert!(rows[0]["unassigned"].as_array().is_some_and(|parts| {
        parts
            .iter()
            .any(|part| part["component"] == "PART_99" && part["count"] == 1)
    }));
    assert_eq!(
        rows[1]["drawn"]["instances"].as_array().map(Vec::len),
        Some(2)
    );
    assert!(mixed["reviewNote"].is_string());
    // 命令行出图和对话里是同一套判定、同一张图。
    let draw = |rows: &[u32], candidate| {
        sop_server::draw_bom_rows(
            &Store::open(studio.dir.path().join("studio"))?,
            &studio.exe,
            PROJECT,
            rows.to_vec(),
            candidate,
            Vec::new(),
            &|_| {},
        )
    };
    let direct = draw(&[11, 10, 12], None)?;
    for key in ["rows", "views", "context", "stepSha256"] {
        assert_eq!(direct.summary[key], mixed[key]);
    }
    assert_eq!(
        direct.figures.len(),
        direct.summary["views"].as_array().map_or(0, Vec::len)
    );
    for ((_, png), view) in direct
        .figures
        .iter()
        .zip(direct.summary["views"].as_array().ok_or("views")?)
    {
        assert_eq!(json!(sop_store::sha256_hex(png)), view["sha256"]);
    }
    let waiting = draw(&[11, 12], None)?;
    assert!(waiting.figures.is_empty(), "没对上的行不能出图");
    let peek = draw(&[], Some(11))?;
    assert!(
        !peek.figures.is_empty()
            && peek
                .figures
                .iter()
                .all(|(artifact, _)| artifact.title.starts_with("候选，待复核"))
    );
    assert!(draw(&[], None).is_err() && draw(&[], Some(10)).is_err());
    assert_eq!(
        mixed["context"],
        json!({"source": "auto", "occurrences": ["1"]})
    );
    let views = mixed["views"].as_array().ok_or("views")?;
    assert_eq!(views[0]["role"], "location");
    assert!(views.len() > 1, "支架远小于底板，应另出局部放大: {mixed}");
    assert_eq!(mixed["detailOmittedRows"], json!([]));
    assert!(
        rows[1]["drawn"]["instances"]
            .as_array()
            .is_some_and(|all| all.iter().all(|shown| shown["visible"] == true)),
        "{mixed}"
    );
    assert_eq!(views[0]["composition"]["visibleFocus"], 2);
    assert_eq!(views[0]["risks"], json!([]));
    for view in views {
        assert!(
            !view["reuse"]["focus"].to_string().contains("\"4\""),
            "没确认的候选不能出现在图里: {view}"
        );
    }
    // 盖板贴着支架，也是待复核的候选：可以当承接件画，但要写明。
    let touching = "参照件 8 是第13行待复核的候选";
    let warned = |view: &Value, text: &str| {
        view["warnings"]
            .as_array()
            .is_some_and(|all| all.iter().any(|item| item == text))
    };
    assert_eq!(views[1]["reuse"]["context"], json!(["1", "8"]), "{mixed}");
    assert!(warned(&views[1], touching), "{mixed}");
    assert!(!warned(&views[0], touching), "{mixed}");
    let calls = || fs::read_to_string(studio.dir.path().join("rpc.jsonl"));
    assert!(
        !calls()?.contains("inspect.clearance"),
        "精确比较遇到大件会超时断掉会话"
    );

    let refuse = studio.dir.path().join("rpc.nopick");
    fs::write(&refuse, b"")?;
    let plain = studio
        .tool("cad_bom_views", json!({"bomRows": [10]}), true)
        .await?;
    fs::remove_file(refuse)?;
    assert_eq!(plain["views"].as_array().map(Vec::len), Some(2), "{plain}");
    assert_eq!(plain["views"][1]["reuse"]["context"], json!(["1"]));
    assert!(
        warned(
            &plain["views"][1],
            "承接件可能未显示：没查出这一件贴着图外的哪个零件"
        ),
        "{plain}"
    );

    let listed = studio
        .tool("cad_bom_views", json!({"bomRows": [11, 12]}), true)
        .await?;
    assert_eq!(listed["views"], json!([]));

    let peek = studio
        .tool("cad_bom_views", json!({"candidateRow": 11}), true)
        .await?;
    assert_eq!(peek["rows"][0]["state"], "needsReview");
    assert!(peek["rows"][0]["candidates"][0]["drawn"].is_object());
    let shown = studio.api("artifacts", None).await?;
    let sha = &peek["views"][0]["sha256"];
    let artifact = shown
        .as_array()
        .ok_or("artifacts")?
        .iter()
        .find(|artifact| {
            &artifact["sha256"] == sha
                && artifact["title"]
                    .as_str()
                    .is_some_and(|t| t.starts_with("候选，待复核"))
        })
        .ok_or_else(|| format!("候选图名: {shown}"))?;
    assert!(
        artifact["warnings"][0]
            .as_str()
            .is_some_and(|text| text.contains("版次 BOM A，图纸 B"))
    );
    studio
        .tool("cad_bom_views", json!({"candidateRow": 10}), false)
        .await?;

    // 别的预览入口单独画候选时同样标明；候选只作参照时图名照常。
    let flagged = |view: &Value| {
        view["title"]
            .as_str()
            .is_some_and(|t| t.starts_with("候选，待复核 · "))
            && view["warnings"][0]
                .as_str()
                .is_some_and(|t| t.contains("第11行版次 BOM A，图纸 B"))
    };
    let gallery = studio
        .tool(
            "cad_gallery",
            json!({"views": [
                {"subject": "part", "intent": "看螺钉", "focus": [{"occurrence": "4"}]},
                {"subject": "assemblyPart", "intent": "支架靠着盖板", "focus": [{"occurrence": "2"}], "context": ["8"]}
            ]}),
            true,
        )
        .await?;
    assert!(flagged(&gallery["views"][0]), "{gallery}");
    assert_eq!(gallery["views"][1]["title"], "支架靠着盖板");
    assert!(warned(&gallery["views"][1], touching), "{gallery}");
    let pair = studio
        .tool(
            "cad_assembly_views",
            json!({"intent": "装螺钉", "focus": [{"occurrence": "4"}], "context": ["1"], "detail": ["4"], "detailIsolated": true}),
            true,
        )
        .await?;
    assert!(
        flagged(&pair["views"][0]) && flagged(&pair["views"][1]),
        "{pair}"
    );
    let preview = studio
        .tool(
            "cad_preview",
            json!({"purpose": "localAssembly", "intent": "看螺钉", "focus": [{"occurrence": "4"}]}),
            true,
        )
        .await?;
    assert!(flagged(&preview), "{preview}");
    let titles = studio.api("artifacts", None).await?.to_string();
    for title in [
        "候选，待复核 · 看螺钉",
        "候选，待复核 · 整机定位 · 装螺钉",
        "候选，待复核 · 独立结构 · 装螺钉",
    ] {
        assert!(titles.contains(title), "{title}: {titles}");
    }

    let table = studio.api("bom-reviews", None).await?;
    let mut decision = json!({
        "verdict": "confirmed", "occurrences": table["rows"][1]["candidates"][0]["occurrences"],
        "stepSha256": table["stepSha256"], "bomEvidenceSha256": table["rows"][1]["bomEvidenceSha256"], "by": "王工"
    });
    let after = studio.api("bom-reviews/11", Some(&decision)).await?;
    assert_eq!(after["rows"][1]["state"], "confirmed");
    let drawn = studio
        .tool("cad_bom_views", json!({"bomRows": [11]}), true)
        .await?;
    assert_eq!(drawn["rows"][0]["state"], "confirmed");
    assert_eq!(drawn["rows"][0]["drawn"]["instances"][0]["occurrence"], "4");
    assert!(
        drawn["views"][0]["reuse"]["intent"]
            .as_str()
            .is_some_and(|text| text.contains("工程师确认"))
    );
    let bom = studio.tool("bom", json!({"occurrence": "4"}), true).await?;
    assert_eq!(bom["bom"]["items"][0]["matchState"], "confirmed");
    assert_eq!(
        bom["bom"]["items"][0]["candidates"][0]["basis"]["kind"],
        "confirmed"
    );

    decision["verdict"] = json!("withdrawn");
    decision["occurrences"] = json!([]);
    let after = studio.api("bom-reviews/11", Some(&decision)).await?;
    assert_eq!(after["rows"][1]["state"], "needsReview");
    let listed = studio
        .tool("cad_bom_views", json!({"bomRows": [11]}), true)
        .await?;
    assert_eq!(listed["views"], json!([]));

    // 打开模型后复核结果变了，这次出图作废。
    let table = studio.api("bom-reviews", None).await?;
    let data = studio.dir.path().join("studio");
    let change: sop_model::BomReviewRequest = serde_json::from_value(json!({
        "verdict": "confirmed", "occurrences": table["rows"][1]["candidates"][0]["occurrences"],
        "stepSha256": table["stepSha256"], "bomEvidenceSha256": table["rows"][1]["bomEvidenceSha256"], "by": "王工"
    }))?;
    let engineer = Actor::Engineer {
        name: Some("王工".into()),
    };
    let changed = sop_server::draw_bom_rows(
        &Store::open(&data)?,
        &studio.exe,
        PROJECT,
        vec![10, 11],
        None,
        Vec::new(),
        &|stage| {
            if stage == "出图" {
                let saved = Store::open(&data)
                    .and_then(|mut store| store.review_bom_line(PROJECT, 11, &engineer, &change));
                assert!(saved.is_ok(), "{saved:?}");
            }
        },
    );
    assert!(changed.is_err_and(|e| e.to_string().contains("复核结果变了")));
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
        request["order"]["purpose"] = json!("perHole");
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

/// 上游 tests/step-conformance/cylinder_twice.step；不读取任意生产模型。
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

#[tokio::test]
#[ignore = "需固定版本 SolidCraft 和公开 cylinder_twice STEP"]
async fn native_subassembly_preview_uses_a_visible_leaf_without_reassigning_it() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    let studio = Studio::new(Some((&exe, &step)))?;
    for purpose in ["localAssembly", "foolproof"] {
        let preview = studio
            .tool(
                "cad_preview",
                json!({
                    "intent":"预制件整体定位","purpose":purpose,"focus":[{"occurrence":"2"}],
                    "direction":"top"
                }),
                true,
            )
            .await?;
        assert_eq!(preview["composition"]["confirmedFocus"], 1, "{preview}");
        assert_eq!(preview["focus"][0]["occurrence"], "2");
        assert!(matches!(
            preview["anchors"][0]["occurrence"].as_str(),
            Some("2/4" | "2/5")
        ));
        let pixel = &preview["focus"][0]["surfaceHit"]["pixel"];
        assert!(pixel.is_array());
        assert_eq!(pixel, &preview["anchors"][0]["pixel"]);
        assert!(
            !preview["risks"]
                .as_array()
                .ok_or("risks")?
                .iter()
                .any(|risk| risk == "unconfirmed")
        );
    }
    Ok(())
}

/// 真实装配通过查看器图单出图，核对剖面、独立样式、复位和不同实例的取景。
#[test]
#[ignore = "由 scripts/check-cad-workbook.mjs 提供固定版本 SolidCraft 和公开 STEP"]
fn native_viewbook_preserves_sections_styles_and_order() -> Result {
    let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?);
    let source = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    );
    sample::assert_solidcraft_pin(&exe)?;
    let dir = TempDir::new()?;
    let project = dir.path().join("input");
    fs::create_dir(&project)?;
    let step = project.join("assembly.step");
    let route = project.join("route.csv");
    let bom = project.join("bom.xls");
    fs::copy(source, &step)?;
    fs::copy(LEGACY_BOM, &bom)?;
    fs::write(&route, sample::ROUTE)?;
    let tree = sop_server::pinned_solidcraft(&exe)?.assembly(&step, &dir.path().join("cache"))?;
    let placements = sop_ingest::read_occurrences(&tree)?;
    let transforms = sop_ingest::placement_transforms_sha256(&serde_json::from_slice(&tree)?)?;
    let names = sop_ingest::placement_index_sha256(placements.iter().map(|p| {
        (
            p.occurrence_id.as_str(),
            p.component_name.as_str(),
            p.path.as_slice(),
        )
    }))?;
    let mut store = Store::open(dir.path().join("studio"))?;
    let id = store
        .open_folder(project.to_str().ok_or("project path")?)?
        .id;
    let draft = import_project(
        ProjectMeta {
            id: id.clone(),
            name: "合成装配".into(),
            model: String::new(),
            revision: "1".into(),
        },
        &route,
        &bom,
        &tree,
        &[],
    )?;
    let bom_hash = sop_ingest::file_sha256(&bom)?;
    store.import_into_with_workbook_evidence(
        &id,
        draft,
        &[
            SourceFile {
                name: "route.csv",
                path: &route,
            },
            SourceFile {
                name: "bom.xls",
                path: &bom,
            },
            SourceFile {
                name: "assembly.step",
                path: &step,
            },
        ],
        Some(2),
        None,
        sop_store::WorkbookImportEvidence {
            bom_source: Some(sop_model::ImportWorkbookEvidence {
                path: "bom.xls".to_owned(),
                sha256: bom_hash.clone(),
                declarations: Default::default(),
            }),
            reference_assessment: None,
        },
    )?;
    let at = |index: &str| -> Result<Value> {
        let p = placements
            .iter()
            .find(|p| p.occurrence_id == index)
            .ok_or("missing placement")?;
        Ok(json!({"id":index,"path":p.path}))
    };
    let first = at("2/4")?;
    let mut accent = json!({
        "version":1,"title":"原始标题","engineRevision":"c".repeat(40),
        "stepSha256":sop_ingest::file_sha256(&step)?,"bomSha256":bom_hash,
        "transformSha256":transforms,"placementIndexSha256":names,
        "camera":{"eye":[0,-80,75],"target":[0,0,15],"up":[0,0.6,0.8],"projection":"orthographic","scale":80},
        "viewport":[640,480],
        "focus":[{"row":2,"partNo":"PART-1","state":"matched","occurrences":[first]}],
        "display":{"scope":"parts","references":[],"hidden":[],"opacity":35,"locator":false,
            "others":"hidden","style":0,"autoColors":false,"summaries":false,"rows":[],"notes":[]}
    });
    let mut cut = accent.clone();
    cut["display"]["sections"] = json!([{"origin":[0,0,15],"normal":[0,0,4]}]);
    let mut white = accent.clone();
    white["display"]["whiteModel"] = json!(true);
    let mut cut_white = cut.clone();
    cut_white["display"]["whiteModel"] = json!(true);
    cut_white["viewport"] = json!([800, 600]);
    let plain = accent.clone();
    accent["focus"][0]["occurrences"] = json!([at("2/5")?]);
    accent["display"]["scope"] = json!("detail");
    accent["display"]["references"] = json!([first]);
    accent["camera"]["eye"] = json!([37.5, -100, 87.5]);
    accent["camera"]["target"] = json!([37.5, 0, 12.5]);
    accent["camera"]["scale"] = json!(100);
    accent["viewport"] = json!([960, 540]);
    let entries:Vec<_>=[("强调色",&plain),("剖面",&cut),("复原",&plain),("白模",&white),
        ("白模剖面",&cut_white),("另一处",&accent)].into_iter().enumerate()
        .map(|(i,(title,view))| json!({"id":format!("v{i}"),"name":title,"note":"","updatedAtMs":i,"snapshot":view})).collect();
    let book = json!({"version":1,"step_sha256":plain["stepSha256"],"bom_sha256":bom_hash,"entries":entries});
    let plan = sop_server::plan_bom_viewbook(&store, &id, book)?;
    let export = |value: Value, path: &Path| -> Result<Value> {
        sop_server::export_bom_views(
            &store,
            &exe,
            &id,
            serde_json::from_value(value)?,
            path,
            &|_| {},
        )
    };
    let out = dir.path().join("batch");
    let result = export(plan.clone(), &out)?;
    let views = result["views"].as_array().ok_or("views")?;
    assert_eq!(views.len(), entries.len());
    let mut pixels = Vec::new();
    for (view, entry) in views.iter().zip(&entries) {
        assert_eq!(view["title"], entry["name"]);
        assert_eq!(view["reuse"]["viewDirection"], json!([0.0, 0.8, -0.6]));
        assert_eq!(view["composition"]["visibleFocus"], 1);
        let file = out.join(view["file"].as_str().ok_or("file")?);
        let bytes = fs::read(file)?;
        assert_eq!(sha256_hex(&bytes), view["sha256"]);
        let mut reader = png::Decoder::new(io::Cursor::new(bytes)).read_info()?;
        let mut data = vec![0; reader.output_buffer_size().ok_or("png")?];
        let frame = reader.next_frame(&mut data)?;
        assert_eq!(
            json!([frame.width, frame.height]),
            entry["snapshot"]["viewport"]
        );
        assert_eq!(frame.color_type, png::ColorType::Rgba);
        let different = data
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(i, pixel)| {
                let start = 4 * (i / frame.width as usize) * frame.width as usize;
                pixel[..3] != data[start..start + 3]
            })
            .count();
        assert!(different > 1000, "空图 {}", view["title"]);
        // 导出引线的深色端点与真实可见表面的像素一致。
        let hit = &view["instances"][0]["surfaceHit"]["pixel"];
        let x = hit[0].as_u64().ok_or("anchor x")? as usize;
        let y = hit[1].as_u64().ok_or("anchor y")? as usize;
        let at = 4 * (y * frame.width as usize + x);
        assert_eq!(&data[at..at + 3], &[23, 47, 67], "{}", view["title"]);
        pixels.push(data);
    }
    assert_eq!(views[0]["style"], "accentModel");
    assert_eq!(views[3]["style"], "whiteModel");
    assert_eq!(views[4]["style"], "whiteModel");
    assert_eq!(views[5]["context"], json!(["2/4"]));
    assert!(
        views[5]["risks"]
            .as_array()
            .ok_or("risks")?
            .iter()
            .any(|r| r == "detached")
    );
    let notes = views[5]["warnings"].to_string();
    assert!(
        notes.contains("参照件（2/4）与焦点件未相连") && !notes.contains("焦点件分在"),
        "{notes}"
    );
    assert_eq!(views[5]["anchors"][0]["occurrence"], "2/5");
    for i in [1, 4] {
        assert_eq!(views[i]["section"]["normal"], json!([0., 0., 1.]));
        let z = views[i]["anchors"][0]["point"][2]
            .as_f64()
            .ok_or("cap anchor")?;
        assert!((z - 15.).abs() < 1e-6, "{z}");
    }
    assert!(views[2].get("section").is_none());
    assert_eq!(views[2]["sha256"], views[0]["sha256"]);
    assert!(pixels[0] != pixels[1]);
    let yellow = |data: &[u8]| {
        data.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0].saturating_sub(p[2]) > 50)
            .count()
    };
    assert!(yellow(&pixels[0]) > 1000);
    assert_eq!(yellow(&pixels[3]), 0);
    for (name, snapshot, index) in [("cut", cut, 1), ("white", white, 3)] {
        let single = sop_server::plan_bom_view(&store, &id, &serde_json::from_value(snapshot)?)?;
        let actual = export(single, &dir.path().join(name))?;
        assert_eq!(actual["views"][0]["sha256"], views[index]["sha256"]);
    }
    let mut invalid = plan.clone();
    invalid["views"][5]["context"] = json!([]);
    let refused = dir.path().join("changed");
    let error = export(invalid, &refused).err().ok_or("未发现参照变化")?;
    assert!(error.to_string().contains("第 6 张图「另一处」"), "{error}");
    assert!(!refused.exists());
    let mut invisible = plan;
    invisible["views"][1]["section"]["origin"] = json!([0, 0, -10]);
    let refused = dir.path().join("partial");
    let error = export(invisible, &refused)
        .err()
        .ok_or("不能发布残缺图单")?;
    assert!(error.to_string().contains("第 2 张图「剖面」"), "{error}");
    assert!(!refused.exists());
    Ok(())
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
    let labels = page["callouts"].as_array().ok_or("callouts")?;
    assert_eq!(labels.len(), 1);
    let book = BookView::open(&workbook)?;
    let sheet = book.sheet(TARGET)?;
    let shape = sheet
        .shape(labels[0]["id"].as_str().ok_or("callout id")?)
        .ok_or("工作表缺少独立标注形状")?;
    assert!(shape.off.is_some());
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
