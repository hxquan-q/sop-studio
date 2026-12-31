//! 不依赖真实资料的接口检查：只放行本机 Host 和 Origin、错误码映射、导入作业、文件夹项目、
//! 生成→Excel 回收→署名的主路径、界面文件托管，以及内置 Agent 的 MCP 通道。
//!
//! 运行：`cargo test -p sop-server --test synthetic`

#[path = "../../sop-writer/tests/finished/mod.rs"]
#[allow(dead_code, reason = "共用样本里的列宽常量这里用不到")]
mod finished;
mod sample;
#[path = "../../sop-writer/tests/support/mod.rs"]
#[allow(dead_code, reason = "共用辅助里的 FixedMedia、source_book 这里用不到")]
mod support;

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use sample::{ROUTE, assembly, bom_xlsx, bom_xlsx_with_drawing, form};
use serde_json::{Value, json};
use sop_model::{
    Actor, ChatMode, CommentTarget, CompanyLibrary, EventBody, FieldRef, LayoutDraft,
    LayoutDraftUpdate, MaterialAttr, ModelRef, NewComment, Page, Project, ProjectPatch, Quantity,
    Revision, SubAgentInfo, SubAgentScope, SubAgentState, TaskState, TextSection, ToolOutcome,
    TurnOutcome, UserMessage,
};
use sop_server::{AppState, DirAssets, SeatRole, TOKEN_HEADER, router};
use sop_store::{ConversationUpdate, DraftCell, Store, StoreError, sha256_hex};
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
    let (dir, store) = seeded()?;
    let web = dir.path().join("web");
    fs::create_dir_all(web.join("assets"))?;
    fs::write(web.join("index.html"), "<!doctype html><title>SOP</title>")?;
    fs::write(web.join("assets").join("app.js"), "console.log(1)")?;
    Ok((dir, router(store, Some(Arc::new(DirAssets(web))), None)?))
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

/// 在 `dir` 下放好路线、BOM 和实例清单的项目文件夹 `name`。
fn stocked(dir: &Path, name: &str) -> Result<PathBuf, Box<dyn Error>> {
    let folder = dir.join(name);
    fs::create_dir_all(&folder)?;
    fs::write(folder.join("路线.csv"), ROUTE)?;
    fs::write(folder.join("bom.xlsx"), bom_xlsx()?)?;
    fs::write(folder.join("实例.json"), serde_json::to_vec(&assembly())?)?;
    Ok(folder)
}

/// 打开文件夹项目、读文件夹状态排上导入并等它结束，返回项目编号和最后读到的文件夹状态。
async fn open_and_import(app: &Router, folder: &Path) -> Result<(String, Value), Box<dyn Error>> {
    let opened = send(
        app,
        post_json("/api/folders/open", &json!({"path": folder}))?,
    )
    .await?
    .json()?;
    let id = opened["id"].as_str().ok_or("没有项目编号")?.to_owned();
    let uri = format!("/api/projects/{id}/folder");
    let mut state = send(app, get(&uri)?).await?.json()?;
    for _ in 0..500 {
        if state["import"]["kind"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        state = send(app, get(&uri)?).await?.json()?;
    }
    Ok((id, state))
}

fn stage_public_step(dir: &Path) -> Result<(PathBuf, PathBuf), Box<dyn Error>> {
    let solidcraft =
        PathBuf::from(std::env::var_os("SOP_SOLIDCRAFT").ok_or("缺少 SOP_SOLIDCRAFT")?);
    let step = fs::read(std::env::var_os("SOP_PUBLIC_STEP").ok_or("缺少 SOP_PUBLIC_STEP")?)?;
    assert_eq!(
        sha256_hex(&step),
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    let folder = dir.join("公开样件");
    fs::create_dir(&folder)?;
    fs::write(folder.join("公开样件.step"), step)?;
    Ok((folder, solidcraft))
}

fn stage_public_cylinders(dir: &Path) -> Result<(PathBuf, PathBuf), Box<dyn Error>> {
    let (folder, solidcraft) = stage_public_step(dir)?;
    fs::write(folder.join("路线.csv"), ROUTE)?;
    fs::write(
        folder.join("bom.xlsx"),
        bom_xlsx_with_drawing(Some("cylinder_twice"))?,
    )?;
    Ok((folder, solidcraft))
}

#[tokio::test]
#[ignore = "需要公开 cylinder_twice STEP 和固定版 SolidCraft CLI：SOP_PUBLIC_STEP 与 SOP_SOLIDCRAFT"]
async fn moved_solidcraft_installation_fails_safely_and_new_session_can_render() -> TestResult {
    let (dir, store) = seeded()?;
    let root = store.root().to_owned();
    let (folder, solidcraft) = stage_public_cylinders(dir.path())?;
    let importer = router(store, None, Some(solidcraft.clone()))?;
    let (pid, imported) = open_and_import(&importer, &folder).await?;
    assert_eq!(imported["import"]["kind"], "imported", "{imported}");
    drop(importer);
    let observer = Store::open(&root)?;
    let page_id = observer
        .pages(&pid)?
        .into_iter()
        .find(|p| p.header.operation_code == "A01")
        .ok_or("缺少装配工序")?
        .id;
    let occurrence = "2/5";
    assert!(
        observer.ingest_record(&pid)?.matches.lines[0]
            .candidates
            .iter()
            .any(|c| c.occurrence_id == occurrence)
    );
    let uri = format!("/api/projects/{pid}/pages/{page_id}/views");
    let order = json!({"purpose": "localAssembly", "slot": 0, "side": "front", "intent": "看清指定装配位置", "focus": [{"occurrence": occurrence}]});

    // 安装迁移后旧配置指向不存在的可执行文件；应用从真实 HTTP 出图入口调用操作系统。
    let old_exe = dir
        .path()
        .join("previous-installation")
        .join("solidcraft-cli.exe");
    let unavailable = router(Store::open(&root)?, None, Some(old_exe.clone()))?;
    assert_eq!(
        send(&unavailable, get("/api/render")?).await?.json()?["available"],
        false
    );
    let failed = wait_for_render(&unavailable, &uri, &order).await?;
    assert_eq!(failed["state"]["kind"], "failed", "{failed}");
    let reason = failed["state"]["reason"]
        .as_str()
        .ok_or("缺少出图失败原因")?;
    assert!(
        !reason.contains("previous-installation"),
        "不要回显旧安装目录：{reason}"
    );
    assert_eq!(failed["state"]["code"], "engineUnavailable");
    assert!(
        reason.contains("引擎") && reason.contains("重试"),
        "{reason}"
    );
    assert!(observer.page(&pid, &page_id)?.panels.is_empty());
    drop(unavailable);

    // 误选目录时同样只公开引擎不可用，不泄露安装路径。
    let installation = dir.path().join("directory-instead-of-engine");
    fs::create_dir(&installation)?;
    let misconfigured = router(Store::open(&root)?, None, Some(installation))?;
    let failed = wait_for_render(&misconfigured, &uri, &order).await?;
    assert_eq!(failed["state"]["kind"], "failed", "{failed}");
    let reason = failed["state"]["reason"]
        .as_str()
        .ok_or("缺少路径类型的出图失败原因")?;
    assert_eq!(failed["state"]["code"], "engineUnavailable");
    assert!(
        reason.contains("引擎") && reason.contains("重试"),
        "{reason}"
    );
    assert!(!reason.contains("directory-instead-of-engine"));
    assert!(observer.page(&pid, &page_id)?.panels.is_empty());
    drop(misconfigured);

    // 修正为已安装版本，显式发起同一请求，无需重导公开工程。
    let recovered = router(Store::open(&root)?, None, Some(solidcraft))?;
    assert_eq!(
        send(&recovered, get("/api/render")?).await?.json()?["available"],
        true
    );
    let job = wait_for_render(&recovered, &uri, &order).await?;
    assert_eq!(job["state"]["kind"], "done", "{job}");
    let pan = observer.page(&pid, &page_id)?.panels;
    assert_eq!(pan.len(), 1);
    assert!(
        fs::read(observer.project_file(&pid, &pan[0].image)?)?.starts_with(b"\x89PNG\r\n\x1a\n")
    );
    Ok(())
}

#[tokio::test]
#[ignore = "需要公开 cylinder_twice STEP 和固定版 SolidCraft CLI：SOP_PUBLIC_STEP 与 SOP_SOLIDCRAFT"]
async fn cancelling_a_two_sided_render_keeps_old_picture_and_retry_uses_exact_slots() -> TestResult
{
    let (dir, store) = seeded()?;
    let mut library = library()?;
    let layout = &mut library.layouts[0];
    layout.map.panel_slots.push("E6:H8".into());
    fs::write(
        store.root().join("library").join(&layout.template_file),
        template(layout)?.to_package("模板", layout)?.to_bytes()?,
    )?;
    store.put_library(&library)?;
    let observer = Store::open(store.root())?;
    let (folder, solidcraft) = stage_public_cylinders(dir.path())?;
    let app = router(store, None, Some(solidcraft))?;
    let (pid, imported) = open_and_import(&app, &folder).await?;
    assert_eq!(imported["import"]["kind"], "imported", "{imported}");
    let page = observer
        .pages(&pid)?
        .into_iter()
        .find(|p| p.header.operation_code == "A01")
        .ok_or("没有装配工序")?;
    let record = observer.ingest_record(&pid)?;
    let candidates = &record.matches.lines[0].candidates;
    assert_eq!(candidates.len(), 2);
    let checked = "2/5";
    assert!(candidates.iter().any(|c| c.occurrence_id == checked));
    let other = candidates
        .iter()
        .find(|c| c.occurrence_id != checked)
        .ok_or("没有另一实例")?
        .occurrence_id
        .as_str();
    let project = format!("/api/projects/{pid}");
    let uri = format!("{project}/pages/{}/views", page.id);
    let order = |selected, side, intent, context| json!({"purpose": "localAssembly", "slot": 0, "side": side, "intent": intent, "focus": [{"occurrence": selected}], "context": context});
    let original_job =
        wait_for_render(&app, &uri, &order(checked, "front", "原工序图", vec![])).await?;
    assert_eq!(original_job["state"]["kind"], "done", "{original_job}");
    let original = observer.page(&pid, &page.id)?;
    assert_eq!(original.panels.len(), 1);
    let original_views = observer.project(&pid)?.views;
    let revision = send(&app, post_json(&format!("{project}/generate"), &json!({}))?).await?;
    assert_eq!(revision.status, StatusCode::OK);
    assert_eq!(revision.json()?["number"], 1);
    let download = |n| format!("{project}/revisions/{n}/file");
    let before = send(&app, get(&download(1))?).await?;
    assert_eq!(before.status, StatusCode::OK);
    assert_eq!(revision.json()?["file"]["sha256"], sha256_hex(&before.body));

    // 操作者在第二面仍在出图时叫停。用真实引擎的阶段，不用暂停脚本或假截图。
    let wrong = order(other, "both", "尚未核对的图", vec![checked]);
    let queued = send(&app, post_json(&uri, &wrong)?).await?;
    assert_eq!(queued.status, StatusCode::ACCEPTED);
    let queued = queued.json()?;
    let job_url = format!(
        "/api/renders/{}",
        queued["id"].as_str().ok_or("没有作业编号")?
    );
    let wait_back = async {
        loop {
            let status = send(&app, get(&job_url)?).await?.json()?;
            if status["state"]["stage"] == "生成背面图" {
                return Ok::<_, Box<dyn Error>>(());
            }
            assert_eq!(
                status["state"]["kind"], "running",
                "背面阶段尚未被观察：{status}"
            );
            tokio::time::sleep(Duration::from_millis(3)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait_back).await??;
    let cancel = || {
        Request::delete(&job_url)
            .header(header::HOST, "127.0.0.1:5180")
            .body(Body::empty())
    };
    let stopped = send(&app, cancel()?).await?;
    assert_eq!(stopped.status, StatusCode::OK, "{}", stopped.json()?);
    assert_eq!(stopped.json()?["state"]["code"], "cancelled");
    assert_eq!(
        stopped.json()?["state"]["reason"],
        "已手动取消，未发布工序图"
    );
    let during = observer.page(&pid, &page.id)?;
    assert_eq!(
        during.panels, original.panels,
        "取消后不能把临时正面图写成最新图"
    );
    assert_eq!(during.callouts, original.callouts);
    assert_eq!(observer.project(&pid)?.views, original_views);
    let after_cancel = send(&app, get(&download(1))?).await?;
    assert_eq!(after_cancel.status, StatusCode::OK);
    assert_eq!(after_cancel.body, before.body);

    // 操作者更正焦点和上下文后显式重试；串行引擎结束上一作业后才会处理这次。
    let corrected = order(checked, "both", "更正后核对正反视角", vec![other]);
    let retry = wait_for_render(&app, &uri, &corrected).await?;
    assert_ne!(retry["id"], queued["id"]);
    assert_eq!(retry["state"]["kind"], "done", "{retry}");
    let finished_job = retry["id"].as_str().ok_or("没有重试作业编号")?;
    let too_late = send(
        &app,
        Request::delete(format!("/api/renders/{finished_job}"))
            .header(header::HOST, "127.0.0.1:5180")
            .body(Body::empty())?,
    )
    .await?;
    assert_eq!(
        too_late.status,
        StatusCode::CONFLICT,
        "已发布的图不能答复已取消"
    );
    assert_eq!(
        send(&app, get(&job_url)?).await?.json()?["state"],
        stopped.json()?["state"]
    );
    let result = observer.page(&pid, &page.id)?;
    assert_eq!(result.panels.len(), 2);
    let project_data = observer.project(&pid)?;
    let generated = send(&app, post_json(&format!("{project}/generate"), &json!({}))?).await?;
    assert_eq!(generated.status, StatusCode::OK);
    assert_eq!(generated.json()?["number"], 2);
    let workbook = send(&app, get(&download(2))?).await?;
    assert_eq!(workbook.status, StatusCode::OK);
    assert_eq!(
        generated.json()?["file"]["sha256"],
        sha256_hex(&workbook.body)
    );
    let sheet = sop_writer::BookView::open(&workbook.body)?.sheet(&page.sheet_name)?;
    for (slot, side, col) in [
        (0, sop_model::Side::Front, 0),
        (1, sop_model::Side::Back, 4),
    ] {
        let id = format!("Panel_{}_{slot}", page.id);
        let panel = result
            .panels
            .iter()
            .find(|p| p.id == id)
            .ok_or("没有重试图位")?;
        let png = fs::read(observer.project_file(&pid, &panel.image)?)?;
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let view = project_data
            .views
            .iter()
            .find(|v| v.id == panel.view_id)
            .ok_or("没有重试视图")?;
        let sop_model::ViewSource::Cad { recipe } = &view.source else {
            return Err("重试视图缺少 CAD 配方".into());
        };
        assert_eq!(recipe.side, side);
        assert!(
            recipe
                .selectors
                .iter()
                .any(|selector| selector.occurrence_path == checked
                    && selector.role == sop_model::SelectorRole::Focus)
        );
        let anchor = sheet
            .shape(&id)
            .and_then(|shape| shape.from)
            .ok_or("工作簿缺少图位锚点")?;
        assert_eq!((anchor.col, anchor.row), (col, 5));
    }
    let retained = send(&app, get(&download(1))?).await?;
    assert_eq!(retained.status, StatusCode::OK);
    assert_eq!(retained.body, before.body);
    Ok(())
}

#[tokio::test]
#[ignore = "需要公开 cylinder_twice STEP 和固定版 SolidCraft CLI：SOP_PUBLIC_STEP 与 SOP_SOLIDCRAFT"]
async fn export_rejects_a_wrong_restored_cad_picture_without_changing_old_revision() -> TestResult {
    let (dir, store) = seeded()?;
    let observer = Store::open(store.root())?;
    let (folder, solidcraft) = stage_public_cylinders(dir.path())?;
    let app = router(store, None, Some(solidcraft))?;
    let (pid, imported) = open_and_import(&app, &folder).await?;
    assert_eq!(imported["import"]["kind"], "imported", "{imported}");
    let page = observer
        .pages(&pid)?
        .into_iter()
        .find(|p| p.header.operation_code == "A01")
        .ok_or("没有装配工序")?;
    let import = observer.ingest_record(&pid)?;
    let candidates = &import.matches.lines[0].candidates;
    assert_eq!(candidates.len(), 2);
    let first_occurrence = &candidates[0].occurrence_id;
    let second_occurrence = &candidates[1].occurrence_id;
    assert_ne!(first_occurrence, second_occurrence);
    let project = format!("/api/projects/{pid}");
    let views = format!("{project}/pages/{}/views", page.id);
    let generate = || post_json(&format!("{project}/generate"), &json!({}));
    let download = |number| get(&format!("{project}/revisions/{number}/file"));
    let image_path = || -> Result<PathBuf, Box<dyn Error>> {
        let page = observer.page(&pid, &page.id)?;
        assert_eq!(page.panels.len(), 1);
        Ok(observer.project_file(&pid, &page.panels[0].image)?)
    };

    let first = json!({"purpose": "localAssembly", "slot": 0, "side": "front", "intent": "确认首件位置", "focus": [{"occurrence": first_occurrence}]});
    let finished = wait_for_render(&app, &views, &first).await?;
    assert_eq!(finished["state"]["kind"], "done", "{finished}");
    let file1 = image_path()?;
    let png1 = fs::read(&file1)?;
    assert!(png1.starts_with(b"\x89PNG\r\n\x1a\n"));
    let generated = send(&app, generate()?).await?;
    assert_eq!(generated.status, StatusCode::OK);
    assert_eq!(generated.json()?["number"], 1);
    let before = send(&app, download(1)?).await?;
    assert_eq!(before.status, StatusCode::OK);
    assert_eq!(
        generated.json()?["file"]["sha256"],
        sha256_hex(&before.body)
    );

    let second = json!({"purpose": "localAssembly", "slot": 0, "side": "back", "intent": "改画另一件背面", "focus": [{"occurrence": second_occurrence}], "context": [first_occurrence]});
    let finished = wait_for_render(&app, &views, &second).await?;
    assert_eq!(finished["state"]["kind"], "done", "{finished}");
    let file2 = image_path()?;
    let png2 = fs::read(&file2)?;
    assert!(png2.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_ne!(sha256_hex(&png1), sha256_hex(&png2));
    assert_ne!(file1, file2);
    // 模拟从工程备份错还原了另一张有效 PNG，而不是损坏 PNG 或修改 STEP。
    fs::write(&file2, &png1)?;
    let mismatched = send(&app, generate()?).await?;
    assert_eq!(
        mismatched.status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "错图不应成为新修订：{}",
        mismatched.json()?
    );
    let message = mismatched.json()?["error"]
        .as_str()
        .ok_or("没有核对失败说明")?
        .to_owned();
    assert!(
        message.contains("A01") && message.contains("摘要") && message.contains("恢复"),
        "{message}"
    );
    assert!(!message.contains(dir.path().to_str().ok_or("缺少测试路径")?));
    assert_eq!(
        observer
            .latest_revision(&pid)?
            .ok_or("没有已有修订")?
            .number,
        1
    );
    assert_eq!(send(&app, download(1)?).await?.body, before.body);
    assert_eq!(fs::read(&file2)?, png1, "生成失败不能自动覆盖工程文件");

    fs::write(&file2, &png2)?;
    let repaired = send(&app, generate()?).await?;
    assert_eq!(repaired.status, StatusCode::OK);
    assert_eq!(repaired.json()?["number"], 2);
    let after = send(&app, download(2)?).await?;
    assert_eq!(after.status, StatusCode::OK);
    assert_eq!(repaired.json()?["file"]["sha256"], sha256_hex(&after.body));
    let sheet = sop_writer::BookView::open(&after.body)?.sheet(&page.sheet_name)?;
    let anchor = sheet
        .shape("Panel_A01_0")
        .and_then(|s| s.from)
        .ok_or("没有目标图位")?;
    assert_eq!((anchor.col, anchor.row), (0, 5));
    for (workbook, expected) in [(&before.body, &png1), (&after.body, &png2)] {
        let package = sop_writer::Package::from_bytes(workbook)?;
        let media: Vec<_> = package
            .names()
            .filter(|path| path.starts_with("xl/media/panel"))
            .collect();
        assert_eq!(media.len(), 1);
        assert_eq!(package.get(media[0]), Some(expected.as_slice()));
    }
    assert_eq!(send(&app, download(1)?).await?.body, before.body);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "需要 Node、公开 cylinder_twice STEP 和固定版 SolidCraft CLI：SOP_PUBLIC_STEP 与 SOP_SOLIDCRAFT"]
async fn partial_native_screenshot_keeps_published_picture_until_explicit_retry() -> TestResult {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let (dir, store) = seeded()?;
    let observer = Store::open(store.root())?;
    let (folder, solidcraft) = stage_public_cylinders(dir.path())?;
    let sidecar = dir.path().join("native-screenshot-recovery");
    fs::create_dir(&sidecar)?;
    symlink(solidcraft.canonicalize()?, sidecar.join("engine-real"))?;
    fs::write(
        sidecar.join("screenshot_recovery.mjs"),
        include_str!("sample/screenshot_recovery.mjs"),
    )?;
    let launcher = sidecar.join("engine");
    fs::write(
        &launcher,
        "#!/bin/sh\nhere=$(dirname \"$0\")\nif [ \"$1\" = mcp ]; then\n  exec node \"$here/screenshot_recovery.mjs\" \"$@\"\nfi\nexec \"$here/engine-real\" \"$@\"\n",
    )?;
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o700))?;

    let app = router(store, None, Some(launcher))?;
    let (pid, imported) = open_and_import(&app, &folder).await?;
    assert_eq!(imported["import"]["kind"], "imported", "{imported}");
    let page = observer.page(&pid, "A01")?;
    let report = observer.ingest_record(&pid)?;
    let candidates = &report.matches.lines[0].candidates;
    assert_eq!(candidates.len(), 2);
    let first = &candidates[0].occurrence_id;
    let second = &candidates[1].occurrence_id;
    assert_ne!(first, second);
    let project = format!("/api/projects/{pid}");
    let view_uri = format!("{project}/pages/{}/views", page.id);
    let orders = [
        json!({"purpose": "localAssembly", "slot": 0, "side": "front", "intent": "原正面图", "focus": [{"occurrence": first}]}),
        json!({"purpose": "localAssembly", "slot": 0, "side": "back", "intent": "核对另一实例背面", "focus": [{"occurrence": second}], "context": [first]}),
    ];
    let generate = || post_json(&format!("{project}/generate"), &json!({}));
    let download = |number| get(&format!("{project}/revisions/{number}/file"));
    let completed = wait_for_render(&app, &view_uri, &orders[0]).await?;
    assert_eq!(completed["state"]["kind"], "done", "{completed}");
    let original = observer.page(&pid, &page.id)?;
    let original_views = observer.project(&pid)?.views;
    let png1 = fs::read(observer.project_file(&pid, &original.panels[0].image)?)?;
    let r1 = send(&app, generate()?).await?;
    assert_eq!(r1.status, StatusCode::OK);
    assert_eq!(r1.json()?["number"], 1);
    let archived = send(&app, download(1)?).await?;
    assert_eq!(archived.status, StatusCode::OK);
    assert_eq!(r1.json()?["file"]["sha256"], sha256_hex(&archived.body));

    for fault in ["truncate-once", "omit-once"] {
        let marker = sidecar.join(fault);
        fs::write(&marker, [])?;
        let failed = wait_for_render(&app, &view_uri, &orders[1]).await?;
        assert!(!marker.exists(), "未实际对 native 输出注入预期故障");
        assert_eq!(failed["state"]["kind"], "failed", "{failed}");
        let reason = failed["state"]["reason"]
            .as_str()
            .ok_or("没有出图失败说明")?;
        assert_eq!(
            failed["state"]["code"], "engineRejected",
            "{fault}: {failed}"
        );
        assert!(
            reason.contains("未能生成") && reason.contains("检查"),
            "{reason}"
        );
        assert!(
            !reason.contains(dir.path().to_str().ok_or("没有测试目录")?),
            "{reason}"
        );
        let current = observer.page(&pid, &page.id)?;
        assert_eq!(current.panels, original.panels);
        assert_eq!(current.callouts, original.callouts);
        assert_eq!(observer.project(&pid)?.views, original_views);
        assert_eq!(
            observer
                .latest_revision(&pid)?
                .ok_or("没有历史修订")?
                .number,
            1
        );
        assert_eq!(send(&app, download(1)?).await?.body, archived.body);
    }
    let retry = wait_for_render(&app, &view_uri, &orders[1]).await?;
    assert_ne!(retry["id"], completed["id"]);
    assert_eq!(retry["state"]["kind"], "done", "{retry}");
    let current = observer.page(&pid, &page.id)?;
    assert_eq!(current.panels.len(), 1);
    let panel = &current.panels[0];
    assert_eq!(panel.id, original.panels[0].id);
    let png2 = fs::read(observer.project_file(&pid, &panel.image)?)?;
    assert_ne!(png1, png2);
    let project_state = observer.project(&pid)?;
    let view = project_state
        .views
        .iter()
        .find(|v| v.id == panel.view_id)
        .ok_or("缺少重试图配方")?;
    let sop_model::ViewSource::Cad { recipe } = &view.source else {
        return Err("重试图不是 CAD 视图".into());
    };
    assert_eq!(recipe.side, sop_model::Side::Back);
    assert!(
        recipe
            .selectors
            .iter()
            .any(|s| s.occurrence_path == *second && s.role == sop_model::SelectorRole::Focus)
    );

    let r2 = send(&app, generate()?).await?;
    assert_eq!(r2.status, StatusCode::OK);
    assert_eq!(r2.json()?["number"], 2);
    let workbook = send(&app, download(2)?).await?;
    assert_eq!(workbook.status, StatusCode::OK);
    assert_eq!(r2.json()?["file"]["sha256"], sha256_hex(&workbook.body));
    let sheet = sop_writer::BookView::open(&workbook.body)?.sheet(&page.sheet_name)?;
    let anchor = sheet
        .shape(&panel.id)
        .and_then(|s| s.from)
        .ok_or("缺少重试图位")?;
    assert_eq!((anchor.col, anchor.row), (0, 5));
    let package = sop_writer::Package::from_bytes(&workbook.body)?;
    let images: Vec<_> = package
        .names()
        .filter(|name| name.starts_with("xl/media/panel"))
        .collect();
    assert_eq!(images.len(), 1);
    assert_eq!(package.get(images[0]), Some(png2.as_slice()));
    assert_eq!(send(&app, download(1)?).await?.body, archived.body);
    Ok(())
}

#[tokio::test]
#[ignore = "需要公开 cylinder_twice STEP 和固定版 SolidCraft CLI：SOP_PUBLIC_STEP 与 SOP_SOLIDCRAFT"]
async fn two_operations_keep_distinct_saved_cad_choices_after_reopening() -> TestResult {
    let (dir, store) = seeded()?;
    let root = store.root().to_owned();
    let observer = Store::open(&root)?;
    let (folder, solidcraft) = stage_public_cylinders(dir.path())?;
    fs::write(
        folder.join("bom.xlsx"),
        sample::bom_xlsx_rows(
            &[
                ["PART-1", "1", "支架", "1", "PC"],
                ["PART-2", "2", "支架", "1", "PC"],
            ],
            Some("cylinder_twice"),
        )?,
    )?;
    let app = router(store, None, Some(solidcraft.clone()))?;
    let (pid, imported) = open_and_import(&app, &folder).await?;
    assert_eq!(imported["import"]["kind"], "imported", "{imported}");
    let project = format!("/api/projects/{pid}");
    let pages = observer.pages(&pid)?;
    let p1 = pages
        .iter()
        .find(|p| p.header.operation_code == "A01")
        .ok_or("没有第一道合成工序")?;
    let p2 = pages
        .iter()
        .find(|p| p.header.operation_code == "A02")
        .ok_or("没有第二道合成工序")?;
    let report = observer.ingest_record(&pid)?;
    assert_eq!(report.matches.lines.len(), 2);
    assert!(
        report
            .matches
            .lines
            .iter()
            .all(|line| line.candidates.len() == 2)
    );
    let chosen = "2/5";
    let other = report.matches.lines[0]
        .candidates
        .iter()
        .find(|c| c.occurrence_id != chosen)
        .ok_or("没有另一个实例")?
        .occurrence_id
        .as_str();
    let pages_with_choices = [
        (p1, 2, "PART-1", chosen, "front", vec![]),
        (p2, 3, "PART-2", other, "back", vec![chosen]),
    ];
    let view_uri = |p: &Page| format!("{project}/pages/{}/views", p.id);
    for (p, row, _, occurrence, side, context) in &pages_with_choices {
        let recipe = json!({
            "by": "工程师", "basis": "合成工序分料", "kind": "assembly", "hsf": false, "esd": false,
            "noNewMaterial": false, "steps": ["按工程师选择的位置装配"], "parameters": [],
            "materials": [{"kind": "bom", "bomRow": row, "quantity": {"kind": "count", "value": 1}, "basis": {"kind": "engineer", "reference": "合成分料依据"}}]
        });
        let recipe = send(
            &app,
            post_json(&format!("{project}/pages/{}/recipe", p.id), &recipe)?,
        )
        .await?;
        assert_eq!(recipe.status, StatusCode::OK, "{}", recipe.json()?);
        let order = json!({"purpose": "localAssembly", "slot": 0, "side": side, "intent": "看清工程师明确选择的实例", "focus": [{"occurrence": occurrence}], "context": context});
        let job = wait_for_render(&app, &view_uri(p), &order).await?;
        assert_eq!(job["state"]["kind"], "done", "{job}");
    }
    let snapshot = |p: &Page| observer.page(&pid, &p.id);
    let before_p2 = snapshot(p2)?;
    let before_p1 = snapshot(p1)?;
    assert_eq!(before_p1.panels.len(), 1);
    assert_eq!(before_p2.panels.len(), 1);
    assert_ne!(before_p1.panels[0].image, before_p2.panels[0].image);
    let r1 = send(&app, post_json(&format!("{project}/generate"), &json!({}))?).await?;
    assert_eq!(r1.status, StatusCode::OK);
    assert_eq!(r1.json()?["number"], 1);
    let download = || get(&format!("{project}/revisions/1/file"));
    let archived = send(&app, download()?).await?;
    assert_eq!(archived.status, StatusCode::OK);
    assert_eq!(r1.json()?["file"]["sha256"], sha256_hex(&archived.body));
    let book = sop_writer::BookView::open(&archived.body)?;
    for (p, _, part_no, ..) in &pages_with_choices {
        let sheet = book.sheet(&p.sheet_name)?;
        assert_eq!(sheet.text("A5")?.as_deref(), Some(*part_no));
        let anchor = sheet
            .shape(&format!("Panel_{}_0", p.id))
            .and_then(|shape| shape.from)
            .ok_or("工作簿缺少工序图位")?;
        assert_eq!((anchor.col, anchor.row), (0, 5));
    }
    drop(app);

    // 新服务与 CAD 会话从磁盘重开；只设置本机通道，不运行 Rebon、替身进程或外部模型。
    let state = AppState::new(Store::open(&root)?, None, Some(solidcraft))?;
    let mut read_actor = Store::open(&root)?;
    let model = ModelRef {
        provider_id: "local".into(),
        model: "local-fixture".into(),
    };
    let conversation =
        read_actor.create_conversation("核对原工序图", Some(&pid), ChatMode::Ask, model.clone())?;
    read_actor.start_turn(
        &conversation.id,
        UserMessage {
            text: "核对两道工序现有图位".into(),
            mentions: Vec::new(),
            focus: None,
            attachments: Vec::new(),
        },
        ChatMode::Ask,
        model,
    )?;
    let seat = Seat {
        app: state.router(),
        uri: format!("/mcp/{}/main", conversation.id),
        token: state.open_seat(&conversation.id, "main", SeatRole::Main)?,
    };
    let mut first_detail = None;
    for (p, row, _, occurrence, side, _) in &pages_with_choices {
        let general = seat.ok("render_targets", json!({"pageId": p.id})).await?;
        assert_eq!(
            general["operationId"], p.operation_id,
            "需要从出图目标回到确切工序：{general}"
        );
        assert_eq!(general["materials"]["items"][0]["bomRow"], *row);
        let detail = seat
            .ok("render_targets", json!({"pageId": p.id, "slot": 0}))
            .await?;
        assert_eq!(detail["slot"]["range"], "A6:D8");
        assert_eq!(detail["cad"]["side"], *side);
        let focus = &detail["cad"]["selectors"]["items"][0];
        assert_eq!(focus["role"], "focus");
        assert_eq!(focus["occurrence"], *occurrence);
        assert_eq!(
            focus["materialEvidence"],
            json!({"count": 1, "match": {"seq": 1, "bomRow": row, "basis": "exactDrawingCandidate", "contested": true}})
        );
        if p.id == p1.id {
            first_detail = Some(detail);
        }
    }
    assert!(
        seat.blocked("render_targets", json!({"pageId": p1.id, "slot": 1}))
            .await?
            .contains("图位")
    );
    let evidence = first_detail.ok_or("没有第一图位的证据")?;
    let cad = &evidence["cad"];
    let stored_focus = cad["selectors"]["items"][0]["occurrence"]
        .as_str()
        .ok_or("没有原焦点路径")?;
    let replay = json!({"purpose": cad["purpose"], "slot": 0, "side": cad["side"], "intent": cad["intent"], "focus": [{"occurrence": stored_focus}]});
    let reopened = state.router();
    let again = wait_for_render(&reopened, &view_uri(p1), &replay).await?;
    assert_eq!(again["state"]["kind"], "done", "{again}");
    assert_eq!(observer.page(&pid, &p2.id)?.panels, before_p2.panels);
    let replayed = seat
        .ok("render_targets", json!({"pageId": p1.id, "slot": 0}))
        .await?;
    assert_eq!(replayed["cad"]["selectors"], cad["selectors"]);
    assert_eq!(send(&reopened, download()?).await?.body, archived.body);
    Ok(())
}

async fn wait_for_render(app: &Router, url: &str, order: &Value) -> Result<Value, Box<dyn Error>> {
    let queued = send(app, post_json(url, order)?).await?;
    assert_eq!(queued.status, StatusCode::ACCEPTED);
    let job = queued.json()?;
    let id = job["id"].as_str().ok_or("缺少作业编号")?;
    let url = format!("/api/renders/{id}");
    for _ in 0..500 {
        let reply = send(app, get(&url)?).await?;
        assert_eq!(reply.status, StatusCode::OK);
        let job = reply.json()?;
        if job["state"]["kind"] != "running" {
            return Ok(job);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Err("没有等到出图作业结束".into())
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

fn put_json(uri: &str, body: &Value) -> Result<Request<Body>, Box<dyn Error>> {
    Ok(Request::put(uri)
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
async fn deleting_a_conversation_requires_resolving_its_own_drafts() -> TestResult {
    let (dir, app) = app()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let model = ModelRef {
        provider_id: "local".into(),
        model: "test-model".into(),
    };
    let mut draft = |title: &str, text: &str| -> Result<_, Box<dyn Error>> {
        let c = store.create_conversation(title, Some(ID), ChatMode::Dispatch, model.clone())?;
        let turn = store.start_turn(
            &c.id,
            UserMessage {
                text: "改写工序步骤".into(),
                mentions: vec![],
                focus: None,
                attachments: vec![],
            },
            ChatMode::Dispatch,
            model.clone(),
        )?;
        let version = store.versioned_page(ID, "OP2")?.version;
        store.write_drafts(
            ID,
            "OP2",
            &turn.id,
            &Actor::Agent {
                model: model.clone(),
            },
            version,
            vec![DraftCell {
                target: FieldRef::Text {
                    section: TextSection::Steps,
                    index: Some(0),
                },
                after: text.into(),
                rationale: "合成步骤检查".into(),
                sources: vec![],
                answer: None,
            }],
        )?;
        Ok((c.id, turn.id))
    };
    let (older, first) = draft("准备工序", "核对第一版")?;
    let (other, second) = draft("独立对话", "核对另一个对话的版本")?;
    store.finish_turn(&second, TurnOutcome::Completed)?;
    let delete = |cid: &str| -> Result<_, Box<dyn Error>> {
        Ok(Request::delete(format!("/api/conversations/{cid}"))
            .header(header::HOST, "127.0.0.1:5180")
            .body(Body::empty())?)
    };

    let running = send(&app, delete(&older)?).await?;
    assert_eq!(running.status, StatusCode::CONFLICT);
    assert!(
        running.json()?["error"]
            .as_str()
            .is_some_and(|s| s.contains("先停止"))
    );
    store.finish_turn(&first, TurnOutcome::Stopped)?;
    let blocked = send(&app, delete(&older)?).await?;
    assert_eq!(
        blocked.status,
        StatusCode::CONFLICT,
        "停止后仍有未决草稿，删除会话不能让它失去来源"
    );
    assert!(
        blocked.json()?["error"]
            .as_str()
            .is_some_and(|s| s.contains("待确认"))
    );
    assert_eq!(
        send(&app, get(&format!("/api/conversations/{older}"))?)
            .await?
            .status,
        StatusCode::OK
    );

    let resolved = send(
        &app,
        post_json(
            &format!("/api/turns/{first}/revert"),
            &json!({"by":"合成核对人"}),
        )?,
    )
    .await?;
    assert_eq!(resolved.status, StatusCode::OK);
    assert_eq!(resolved.json()?[0]["state"]["kind"], "reverted");
    assert_eq!(
        send(&app, delete(&older)?).await?.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send(&app, get(&format!("/api/conversations/{older}"))?)
            .await?
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&app, get(&format!("/api/conversations/{other}"))?)
            .await?
            .status,
        StatusCode::OK
    );
    let pending = store.page_drafts(ID, "OP2")?;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].turn_id, second);
    assert_eq!(store.page(ID, "OP2")?.steps[0], "核对另一个对话的版本");
    Ok(())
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
async fn exporting_again_recognizes_an_identical_output_but_preserves_excel_edits() -> TestResult {
    let (dir, app) = app()?;
    let folder = stocked(dir.path(), "导出重试样件")?;
    let (pid, imported) = open_and_import(&app, &folder).await?;
    assert_eq!(imported["import"]["kind"], "imported", "{imported}");
    let project = format!("/api/projects/{pid}");
    let generate = || post_json(&format!("{project}/generate"), &json!({}));
    let first = send(&app, generate()?).await?;
    assert_eq!(first.status, StatusCode::OK);
    let first = first.json()?;
    assert_eq!(first["number"], 1);
    assert!(first["outputSkipped"].is_null(), "{first}");
    let output_dir = folder.join(sop_store::OUTPUT_DIR);
    let files = fs::read_dir(&output_dir)?.collect::<std::io::Result<Vec<_>>>()?;
    assert_eq!(files.len(), 1);
    let working = files[0].path();
    let exact = fs::read(&working)?;
    assert_eq!(first["file"]["sha256"], sha256_hex(&exact));

    let retry = send(&app, generate()?).await?;
    assert_eq!(retry.status, StatusCode::OK);
    let retry = retry.json()?;
    assert_eq!(retry["number"], 1);
    assert_eq!(retry["file"]["sha256"], first["file"]["sha256"]);
    assert!(
        retry["outputSkipped"].is_null(),
        "相同的导出副本已齐，不应报没写入：{retry}"
    );
    assert_eq!(fs::read(&working)?, exact);

    // 模拟工程师在项目文件夹的副本上补了一句作业说明，仍是有效工作簿。
    let shell = "xl/worksheets/sheet1.xml";
    let mut workbook = sop_writer::Package::from_bytes(&exact)?;
    let before = workbook.text(shell)?;
    let edited = before.replace("装配支架", "装配支架（现场补充说明）");
    assert_ne!(edited, before, "没有修改目标工序");
    workbook.set(shell, edited.into_bytes());
    let edited = workbook.to_bytes()?;
    let book = sop_writer::BookView::open(&edited)?;
    assert!(!book.sheet_names().is_empty());
    fs::write(&working, &edited)?;
    let kept = send(&app, generate()?).await?;
    assert_eq!(kept.status, StatusCode::OK);
    let kept = kept.json()?;
    assert_eq!(kept["number"], 1);
    assert!(
        kept["outputSkipped"]
            .as_str()
            .is_some_and(|why| why.contains("没有覆盖")),
        "{kept}"
    );
    assert_eq!(fs::read(&working)?, edited);

    let archived = send(&app, get(&format!("{project}/revisions/1/file"))?).await?;
    assert_eq!(archived.status, StatusCode::OK);
    assert_eq!(archived.body, exact);
    let review = send(&app, get(&format!("{project}/review"))?)
        .await?
        .json()?;
    assert_eq!(
        review["history"]["revisions"].as_array().map(Vec::len),
        Some(1)
    );
    Ok(())
}

#[tokio::test]
async fn previews_material_continuation_within_the_same_operation() -> TestResult {
    let (dir, app) = app()?;
    let mut store = sop_store::Store::open(dir.path().join("data"))?;
    let mut page = recipe()?;
    let original = page.materials[1].clone();
    for seq in 4..=5 {
        let mut line = original.clone();
        line.seq = seq;
        line.part_no = format!("PART-{seq:02}");
        page.materials.push(line);
    }
    store.put_project(&project()?, &[page.clone()])?;
    let path = format!("/api/projects/{ID}/pages/{}/worksheet", page.id);
    let first = send(&app, get(&path)?).await?;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(first.headers["x-sop-worksheet-parts"], "2");
    let first: sop_model::SheetPreview = serde_json::from_slice(&first.body)?;
    let second = send(&app, get(&format!("{path}?part=2"))?).await?;
    assert_eq!(second.status, StatusCode::OK);
    assert_eq!(second.headers["x-sop-worksheet-parts"], "2");
    let second: sop_model::SheetPreview = serde_json::from_slice(&second.body)?;
    assert_ne!(first.sheet, second.sheet);
    assert!(!first.cells.iter().any(|cell| cell.text == "PART-05"));
    assert!(second.cells.iter().any(|cell| cell.text == "PART-05"));
    assert!(
        !second
            .shapes
            .iter()
            .any(|shape| shape.name.starts_with("Panel_"))
    );
    assert_eq!(
        send(&app, get(&format!("{path}?part=3"))?).await?.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(store.page(ID, &page.id)?.materials.len(), 5);
    Ok(())
}

#[tokio::test]
async fn generate_return_and_sign() -> TestResult {
    let (dir, app) = app()?;
    let page = recipe()?;
    let preview = send(
        &app,
        get(&format!("/api/projects/{ID}/pages/{}/worksheet", page.id))?,
    )
    .await?;
    assert_eq!(preview.status, StatusCode::OK);
    let preview: sop_model::SheetPreview = serde_json::from_slice(&preview.body)?;
    let review = send(&app, get(&format!("/api/projects/{ID}/review"))?)
        .await?
        .json()?;
    assert_eq!(review["history"]["revisions"], json!([]));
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
    let exported = sop_writer::SourceBook::open(&file.body)?;
    let layout = layout()?;
    let sheet = sop_writer::sheet_preview(
        &exported,
        &page.sheet_name,
        Some(layout.map.grid.max_digit_width_px),
        Some(&layout.map.print_area),
    )?;
    assert_eq!(serde_json::to_value(preview)?, serde_json::to_value(sheet)?);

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
async fn excel_return_format_feedback_preserves_archive_and_signature() -> TestResult {
    const OLD_EXCEL: &str = "application/vnd.ms-excel";
    let (dir, app) = app()?;
    let project = format!("/api/projects/{ID}");
    let generated = send(&app, post_json(&format!("{project}/generate"), &json!({}))?).await?;
    assert_eq!(generated.status, StatusCode::OK);
    let first: Revision = serde_json::from_slice(&generated.body)?;
    let signed = send(
        &app,
        post_json(
            &format!("{project}/revisions/{}/sign", first.number),
            &json!({"sha256":first.file.sha256, "name":"编制人", "role":"drafter"}),
        )?,
    )
    .await?;
    assert_eq!(signed.status, StatusCode::OK);
    let review_url = format!("{project}/review");
    let baseline = send(&app, get(&review_url)?).await?.json()?;
    let book_url = format!("{project}/revisions/{}/file", first.number);
    let original = send(&app, get(&book_url)?).await?.body;
    let store = Store::open(dir.path().join("data"))?;
    let files = || {
        fs::read_dir(store.project_dir(ID)?.join("revisions"))
            .map(|items| items.count())
            .map_err(Box::<dyn Error>::from)
    };
    let legacy = include_bytes!("sample/office-return-legacy.xls");
    let locked = include_bytes!("sample/office-return-open-protected.xlsx");
    let send_book = async |name: &str, mime: &str, bytes: &[u8]| {
        let request = Request::post(format!("{project}/revisions?fileName={name}"))
            .header(header::HOST, "127.0.0.1")
            .header(header::CONTENT_TYPE, mime)
            .body(Body::from(bytes.to_vec()))?;
        send(&app, request).await
    };
    let mut actual = Vec::new();
    for (name, mime, bytes, status, code, advice) in [
        (
            "empty.xlsx",
            XLSX,
            b"".as_slice(),
            StatusCode::BAD_REQUEST,
            "excelReturnEmpty",
            "重新选择",
        ),
        (
            "old.xls",
            OLD_EXCEL,
            legacy.as_slice(),
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "excelReturnXlsxRequired",
            "另存",
        ),
        (
            "renamed.xlsx",
            XLSX,
            legacy.as_slice(),
            StatusCode::BAD_REQUEST,
            "excelReturnLegacyXls",
            "不要仅改扩展名",
        ),
        (
            "protected.xlsx",
            XLSX,
            locked.as_slice(),
            StatusCode::BAD_REQUEST,
            "excelReturnPasswordProtected",
            "按组织规则",
        ),
    ] {
        let failed = send_book(name, mime, bytes).await?;
        let body = failed.json()?;
        assert_eq!(failed.status, status, "{name}: {body}");
        assert_eq!(send(&app, get(&review_url)?).await?.json()?, baseline);
        assert_eq!(files()?, 1);
        assert_eq!(send(&app, get(&book_url)?).await?.body, original);
        actual.push((name, body, code, advice));
    }
    for (name, error, code, advice) in actual {
        assert_eq!(error["code"], code, "{name}: {error}");
        assert!(
            error["error"]
                .as_str()
                .is_some_and(|text| text.contains(advice)),
            "{error}"
        );
        for detail in [
            "/tmp/",
            "EncryptedPackage",
            "InvalidArchive",
            "Could not find",
            "Zip archive",
        ] {
            assert!(!error.to_string().contains(detail), "{error}");
        }
    }

    // 可打开的工作簿允许有工作表保护。该保护不同于文件打开密码。
    let mut corrected = sop_writer::Package::read(std::io::Cursor::new(&original))?;
    let sheet = "xl/worksheets/sheet1.xml";
    let ordinary = corrected.text(sheet)?;
    let sheet_with_protection = ordinary.replacen(
        "</sheetData>",
        "</sheetData><sheetProtection sheet=\"1\"/>",
        1,
    );
    assert_ne!(sheet_with_protection, ordinary);
    corrected.set(sheet, sheet_with_protection.into_bytes());
    let corrected = corrected.to_bytes()?;
    let accepted = send_book("corrected.xlsx", XLSX, &corrected).await?;
    assert_eq!(accepted.status, StatusCode::OK);
    let second: Revision = serde_json::from_slice(&accepted.body)?;
    assert_eq!((second.number, second.parent), (2, Some(first.number)));
    assert_eq!(
        send(&app, get(&format!("{project}/revisions/2/file"))?)
            .await?
            .body,
        corrected
    );
    assert_eq!(send(&app, get(&book_url)?).await?.body, original);
    assert_eq!(
        send(&app, get(&review_url)?).await?.json()?["history"]["signatures"],
        baseline["history"]["signatures"]
    );
    Ok(())
}

#[tokio::test]
async fn excel_return_scope_error_keeps_signed_history_and_allows_explicit_correction() -> TestResult
{
    let (dir, app) = app()?;
    let project = format!("/api/projects/{ID}");
    let uploaded = format!("{project}/revisions?fileName=returned.xlsx");
    let generated = send(&app, post_json(&format!("{project}/generate"), &json!({}))?).await?;
    assert_eq!(generated.status, StatusCode::OK);
    let first: Revision = serde_json::from_slice(&generated.body)?;
    let signed = send(
        &app,
        post_json(
            &format!("{project}/revisions/{}/sign", first.number),
            &json!({"sha256":first.file.sha256, "name":"编制人", "role":"drafter"}),
        )?,
    )
    .await?;
    assert_eq!(signed.status, StatusCode::OK);
    let baseline = send(&app, get(&format!("{project}/review"))?)
        .await?
        .json()?;
    assert_eq!(
        baseline["history"]["signatures"]
            .as_array()
            .ok_or("signatures")?
            .len(),
        1
    );
    let book_url = format!("{project}/revisions/{}/file", first.number);
    let prior = send(&app, get(&book_url)?).await?.body;
    let picture_url = format!("{project}/files/media/a.png");
    let picture = send(&app, get(&picture_url)?).await?.body;
    let store = Store::open(dir.path().join("data"))?;
    let project_dir = store.project_dir(ID)?;
    let original_page = store.page(ID, "OP2")?;
    let file_count = || fs::read_dir(project_dir.join("revisions")).map(|items| items.count());
    assert_eq!(file_count()?, 1);

    let mut renamed = recipe()?;
    renamed.sheet_name = "工作表1".into();
    let ordinary_workbook = edited_file(&project_dir, &renamed)?;
    assert_eq!(
        sop_writer::BookView::open(&ordinary_workbook)?.sheet_names(),
        ["工作表1"]
    );
    let failed = send(&app, post_xlsx(&uploaded, ordinary_workbook)?).await?;
    assert_eq!(
        failed.status,
        StatusCode::BAD_REQUEST,
        "不匹配任何工序页不能产生新修订"
    );
    let problem = failed.json()?;
    assert_eq!(problem["code"], "excelReturnNoMatchingSheets");
    assert!(
        problem["error"]
            .as_str()
            .is_some_and(|s| s.contains("从当前项目下载") && s.contains("工作表名称"))
    );
    assert_eq!(
        send(&app, get(&format!("{project}/review"))?)
            .await?
            .json()?,
        baseline
    );
    assert_eq!(send(&app, get(&book_url)?).await?.body, prior);
    assert_eq!(send(&app, get(&picture_url)?).await?.body, picture);
    assert_eq!(store.page(ID, "OP2")?, original_page);
    assert_eq!(file_count()?, 1);
    assert_eq!(
        store.latest_revision(ID)?.ok_or("latest")?.number,
        first.number
    );

    let mut corrected = sop_writer::Package::read(std::io::Cursor::new(&prior))?;
    let workbook_xml = corrected.text("xl/workbook.xml")?;
    corrected.set("xl/workbook.xml", format!("{workbook_xml}\n").into_bytes());
    let corrected = corrected.to_bytes()?;
    assert!(corrected != prior, "普通另存应产生不同的实际 XLSX 原始字节");
    let fixed = send(&app, post_xlsx(&uploaded, corrected.clone())?).await?;
    assert_eq!(fixed.status, StatusCode::OK);
    let second: Revision = serde_json::from_slice(&fixed.body)?;
    assert_eq!((second.number, second.parent), (2, Some(first.number)));
    assert_eq!(
        send(&app, get(&format!("{project}/revisions/2/file"))?)
            .await?
            .body,
        corrected
    );
    assert_eq!(send(&app, get(&book_url)?).await?.body, prior);
    assert_eq!(send(&app, get(&picture_url)?).await?.body, picture);
    let after = send(&app, get(&format!("{project}/review"))?)
        .await?
        .json()?;
    assert_eq!(
        after["history"]["signatures"],
        baseline["history"]["signatures"]
    );
    assert!(
        !after["history"]["signatures"]
            .as_array()
            .ok_or("signatures")?
            .iter()
            .any(|item| item["revision"] == 2)
    );
    Ok(())
}

#[tokio::test]
async fn excel_return_requires_an_established_project_page_scope() -> TestResult {
    let (dir, app) = app()?;
    let blank = dir.path().join("empty-project");
    fs::create_dir(&blank)?;
    let opened = send(
        &app,
        post_json("/api/folders/open", &json!({"path":blank}))?,
    )
    .await?;
    assert_eq!(opened.status, StatusCode::OK);
    let opened = opened.json()?;
    let id = opened["id"].as_str().ok_or("project ID")?;
    let store = Store::open(dir.path().join("data"))?;
    assert!(store.pages(id)?.is_empty());
    let valid_office_book = edited_file(&store.project_dir(ID)?, &recipe()?)?;
    let failed = send(
        &app,
        post_xlsx(
            &format!("/api/projects/{id}/revisions?fileName=returned.xlsx"),
            valid_office_book,
        )?,
    )
    .await?;
    assert_eq!(
        failed.status,
        StatusCode::BAD_REQUEST,
        "没有工序范围不能用上传资料建立签审修订"
    );
    let problem = failed.json()?;
    assert_eq!(problem["code"], "excelReturnNoProjectPages");
    assert!(
        problem["error"]
            .as_str()
            .is_some_and(|s| s.contains("先") && s.contains("导入"))
    );
    assert!(store.revisions(id)?.is_empty());
    assert!(store.pages(id)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn archived_workbook_download_verifies_both_urls_without_rewriting_history() -> TestResult {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    let (dir, app) = app()?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(sop_server::serve(listener, app.clone()));
    let wire_get = async |uri: &str| -> Result<(String, Vec<u8>), Box<dyn Error>> {
        let mut stream = TcpStream::connect(addr).await?;
        stream
            .write_all(
                format!("GET {uri} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .await?;
        let mut raw = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut raw)).await??;
        let split = raw
            .windows(4)
            .position(|end| end == b"\r\n\r\n")
            .ok_or("HTTP response headers")?;
        Ok((
            String::from_utf8(raw[..split].to_vec())?,
            raw[split + 4..].to_vec(),
        ))
    };
    let project = format!("/api/projects/{ID}");
    let first = send(&app, post_json(&format!("{project}/generate"), &json!({}))?).await?;
    assert_eq!(first.status, StatusCode::OK);
    let first: Revision = serde_json::from_slice(&first.body)?;
    let signed = send(
        &app,
        post_json(
            &format!("{project}/revisions/{}/sign", first.number),
            &json!({"sha256":first.file.sha256,"name":"编制人","role":"drafter"}),
        )?,
    )
    .await?;
    assert_eq!(signed.status, StatusCode::OK, "{:?}", signed.json()?);
    let signature = signed.json()?;
    let prior_url = format!("{project}/revisions/{}/file", first.number);
    let prior = send(&app, get(&prior_url)?).await?;
    assert_eq!(prior.status, StatusCode::OK);

    let root = dir.path().join("data");
    let side = Store::open(&root)?;
    let mut edited = recipe()?;
    edited.materials[1].qty_page = Quantity::Count { value: 5 };
    let book = edited_file(&side.project_dir(ID)?, &edited)?;
    let second = send(
        &app,
        post_xlsx(
            &format!("{project}/revisions?fileName=returned.xlsx"),
            book.clone(),
        )?,
    )
    .await?;
    assert_eq!(second.status, StatusCode::OK);
    let second: Revision = serde_json::from_slice(&second.body)?;
    assert_ne!(first.file.sha256, second.file.sha256);
    let exact = format!("{project}/revisions/{}/file", second.number);
    let alias = format!("{project}/files/{}", second.file.path);
    for uri in [&exact, &alias] {
        let reply = send(&app, get(uri)?).await?;
        assert_eq!(reply.status, StatusCode::OK, "{uri}");
        assert_eq!(reply.headers[header::CONTENT_TYPE], XLSX);
        assert_eq!(reply.body, book);
    }

    let path = side.project_file(ID, &second.file.path)?;
    let partial = &book[..book.len() / 2];
    fs::write(&path, partial)?;
    let (headers, body) = wire_get(&alias).await?;
    assert!(headers.starts_with("HTTP/1.1 500"), "{headers}");
    assert!(
        serde_json::from_slice::<Value>(&body)?["error"]
            .as_str()
            .is_some_and(|e| e.contains("校验"))
    );
    for uri in [&alias, &exact] {
        let reply = send(&app, get(uri)?).await?;
        assert_eq!(
            reply.status,
            StatusCode::INTERNAL_SERVER_ERROR,
            "{uri} served bad bytes"
        );
        let error = reply.json()?["error"]
            .as_str()
            .ok_or("missing error")?
            .to_owned();
        assert!(error.contains("校验") && error.contains("原件"), "{error}");
        assert!(!error.contains(&second.file.path), "{error}");
        assert!(!reply.headers.contains_key(header::CONTENT_DISPOSITION));
    }
    assert_eq!(fs::read(&path)?, partial);

    fs::remove_file(&path)?;
    for uri in [&alias, &exact] {
        let reply = send(&app, get(uri)?).await?;
        assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR, "{uri}");
        let error = reply.json()?["error"]
            .as_str()
            .ok_or("missing error")?
            .to_owned();
        assert!(error.contains("原件"), "{error}");
        assert!(!error.contains(root.to_string_lossy().as_ref()), "{error}");
        assert!(!error.contains(&second.file.path), "{error}");
    }
    assert!(!path.exists());
    assert_eq!(side.revision(ID, second.number)?, second);
    let historical = send(&app, get(&prior_url)?).await?;
    assert_eq!(historical.status, StatusCode::OK);
    assert_eq!(historical.body, prior.body);
    let (headers, body) = wire_get(&prior_url).await?;
    assert!(headers.starts_with("HTTP/1.1 200"), "{headers}");
    assert_eq!(body, prior.body);
    let history = send(&app, get(&format!("{project}/review"))?)
        .await?
        .json()?;
    assert!(
        history["history"]["signatures"]
            .as_array()
            .is_some_and(|items| items.contains(&signature))
    );

    // 只有工程师从备份放回完全相同的文件，才再次接受下载。
    fs::write(path, &book)?;
    for uri in [&alias, &exact] {
        let reply = send(&app, get(uri)?).await?;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.body, book);
    }
    let loose = "revisions/unregistered.xlsx";
    fs::write(side.project_file(ID, loose)?, partial)?;
    let unregistered = send(&app, get(&format!("{project}/files/{loose}"))?).await?;
    assert_eq!(unregistered.status, StatusCode::NOT_FOUND);
    server.abort();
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

async fn wait_for_import(app: &Router, pid: &str, job: &str) -> TestResult {
    let uri = format!("/api/imports/{job}");
    let mut result = Value::Null;
    for _ in 0..500 {
        result = send(app, get(&uri)?).await?.json()?;
        if result["state"]["kind"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(result["projectId"], pid, "{result}");
    assert_eq!(result["state"]["kind"], "done", "{result}");
    Ok(())
}

#[tokio::test]
async fn folder_import_runs_as_a_job() -> TestResult {
    let (dir, app) = app()?;
    let folder = stocked(dir.path(), "新产品")?;
    fs::remove_file(folder.join("实例.json"))?;
    fs::write(
        folder.join("整机.step"),
        "ISO-10303-21;\nHEADER;\nENDSEC;\n",
    )?;
    let opened = send(
        &app,
        post_json("/api/folders/open", &json!({"path": folder}))?,
    )
    .await?
    .json()?;
    let id = opened["id"].as_str().ok_or("没有项目编号")?.to_owned();
    let base = format!("/api/projects/{id}/folder");
    let no_cad = send(&app, get(&base)?).await?.json()?;
    assert_eq!(no_cad["import"]["kind"], "failed", "{no_cad}");
    assert!(
        no_cad["import"]["reason"]
            .as_str()
            .is_some_and(|r| r.contains("SolidCraft")),
        "未配置 SolidCraft 时不读 STEP：{no_cad}"
    );

    // 用处按内容认，实例清单即使叫 .step 也不是三维原件。
    fs::remove_file(folder.join("整机.step"))?;
    fs::write(folder.join("实例.step"), serde_json::to_vec(&assembly())?)?;
    let started = send(&app, get(&base)?).await?.json()?;
    let job = started["import"]["jobId"]
        .as_str()
        .ok_or("没有作业号")?
        .to_owned();
    wait_for_import(&app, &id, &job).await?;

    let cancel_done = send(
        &app,
        Request::builder()
            .method("DELETE")
            .uri(format!("/api/imports/{job}"))
            .header(header::HOST, "127.0.0.1:5180")
            .body(Body::empty())?,
    )
    .await?;
    assert_eq!(
        cancel_done.status,
        StatusCode::CONFLICT,
        "已完成导入不能取消"
    );
    let cancel_missing = send(
        &app,
        Request::builder()
            .method("DELETE")
            .uri("/api/imports/import-999")
            .header(header::HOST, "127.0.0.1:5180")
            .body(Body::empty())?,
    )
    .await?;
    assert_eq!(cancel_missing.status, StatusCode::NOT_FOUND);

    let project = send(&app, get(&format!("/api/projects/{id}"))?)
        .await?
        .json()?;
    assert_eq!(project["route"].as_array().map(Vec::len), Some(2));
    let record = send(&app, get(&format!("/api/projects/{id}/ingest"))?)
        .await?
        .json()?;
    assert_eq!(record["bom"].as_array().map(Vec::len), Some(1));
    assert_eq!(record["sources"][0]["path"], "sources/路线.csv");
    assert_eq!(record["sources"][2]["path"], "sources/实例.step");
    assert!(record.get("geometry").is_none());
    let store = Store::open(dir.path().join("data"))?;
    assert!(matches!(
        store.step_source(&id),
        Err(StoreError::NotFound(_))
    ));
    assert!(record["allocations"].as_array().is_some_and(Vec::is_empty));
    let pages = send(&app, get(&format!("/api/projects/{id}/pages"))?)
        .await?
        .json()?;
    assert!(
        pages.as_array().is_some_and(|p| p.len() == 2
            && p.iter()
                .all(|page| page["materials"].as_array().is_some_and(Vec::is_empty))),
        "候选不应写进页面物料"
    );
    let list = send(&app, get("/api/imports")?).await?.json()?;
    assert_eq!(list.as_array().map(Vec::len), Some(1));
    Ok(())
}

/// 在真实导入入口暂停小型合成 STEP 的解析，让另一工作台有机会更新目录或角色。
#[cfg(unix)]
#[tokio::test]
async fn folder_auto_import_retries_restored_step_with_preserved_mtime() -> TestResult {
    use std::os::unix::fs::PermissionsExt;

    let (dir, store) = seeded()?;
    let engine = dir.path().join("solidcraft-retry-fixture");
    let attempts = dir.path().join("attempts");
    fs::write(
        dir.path().join("assembly.json"),
        serde_json::to_vec(&assembly())?,
    )?;
    fs::write(
        &engine,
        format!(
            r#"#!/bin/sh
set -eu
root=${{0%/*}}
version='{version}'
if [ "$1" = "--version" ]; then printf 'solidcraft-cli %s\n' "$version"; exit; fi
on_open() {{
  printf 'attempt\n' >> "$root/attempts"
  if /bin/grep -q 'BADDATA' "$step"; then
    printf 'invalid fixture geometry\n' >&2
    exit 2
  fi
}}
{MCP_FAKE}"#,
            version = sop_render::solidcraft_pin()?.version
        ),
    )?;
    fs::set_permissions(&engine, fs::Permissions::from_mode(0o700))?;
    let app = router(store, None, Some(engine))?;
    let folder = stocked(dir.path(), "重试资料")?;
    fs::remove_file(folder.join("实例.json"))?;
    let step = folder.join("model.step");
    fs::write(&step, "ISO-10303-21;\nBADDATA\n")?;
    let initial = fs::metadata(&step)?;
    let mtime = initial.modified()?;

    let (id, failed) = open_and_import(&app, &folder).await?;
    assert_eq!(failed["import"]["kind"], "failed", "{failed}");
    assert_eq!(fs::read_to_string(&attempts)?, "attempt\n");
    let endpoint = format!("/api/projects/{id}/folder");
    for _ in 0..2 {
        let unchanged = send(&app, get(&endpoint)?).await?.json()?;
        assert_eq!(unchanged["import"], failed["import"], "{unchanged}");
    }
    assert_eq!(fs::read_to_string(&attempts)?, "attempt\n");

    // 用同步工具常见的方式，更换文件内容并还原修改时间；名称、大小、识别用途都相同。
    let restored = folder.join(".restored-model.step");
    fs::write(&restored, "ISO-10303-21;\nFIXDATA\n")?;
    fs::OpenOptions::new()
        .write(true)
        .open(&restored)?
        .set_modified(mtime)?;
    fs::rename(restored, &step)?;
    let changed = fs::metadata(&step)?;
    assert_eq!(changed.len(), initial.len());
    assert_eq!(changed.modified()?, mtime);
    let mut state = send(&app, get(&endpoint)?).await?.json()?;
    assert_eq!(
        state["import"]["kind"], "running",
        "恢复原件后仍卡在上次失败，未自动排队：{state}"
    );
    for _ in 0..500 {
        if state["import"]["kind"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        state = send(&app, get(&endpoint)?).await?.json()?;
    }
    assert_eq!(state["import"]["kind"], "imported", "{state}");
    assert_eq!(state["import"]["changed"], json!([]));
    assert_eq!(fs::read_to_string(&attempts)?, "attempt\nattempt\n");
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn folder_import_does_not_publish_after_relocating() -> TestResult {
    assert_import_stops_after_source_selection_changes(true).await
}

#[cfg(unix)]
#[tokio::test]
async fn folder_import_does_not_publish_after_reassigning() -> TestResult {
    assert_import_stops_after_source_selection_changes(false).await
}

#[cfg(unix)]
#[tokio::test]
async fn render_status_rejects_a_different_engine_version() -> TestResult {
    use std::os::unix::fs::PermissionsExt;
    let (dir, store) = seeded()?;
    let exe = dir.path().join("different-engine");
    fs::write(&exe, "#!/bin/sh\necho solidcraft-cli 0.0.1\n")?;
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700))?;
    let app = router(store, None, Some(exe))?;
    let result = send(&app, get("/api/render")?).await?;
    assert_eq!(result.status, StatusCode::OK);
    assert_eq!(result.json()?["available"], false);
    Ok(())
}

#[cfg(unix)]
fn held_step_fixture(dir: &Path) -> Result<PathBuf, Box<dyn Error>> {
    use std::os::unix::fs::PermissionsExt;
    let engine = dir.join("solidcraft-staged-fixture");
    fs::write(dir.join("assembly.json"), serde_json::to_vec(&assembly())?)?;
    fs::write(
        &engine,
        format!(
            r#"#!/bin/sh
set -eu
root=${{0%/*}}
version='{version}'
if [ "$1" = "--version" ]; then printf 'solidcraft-cli %s\n' "$version"; exit; fi
on_open() {{
  : > "$root/started"
  tries=0
  while [ ! -f "$root/released" ]; do
    tries=$((tries + 1))
    if [ "$tries" -gt 500 ]; then exit 2; fi
    /bin/sleep 0.02
  done
}}
{MCP_FAKE}"#,
            version = sop_render::solidcraft_pin()?.version
        ),
    )?;
    fs::set_permissions(&engine, fs::Permissions::from_mode(0o700))?;
    Ok(engine)
}

/// 假 SolidCraft 的 MCP 会话：`open` 先调脚本里的 `on_open`（`$step` 是模型路径），
/// `component.list` 回 `$root/assembly.json`，其余请求回空结果。
#[cfg(unix)]
const MCP_FAKE: &str = r#"reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$1"; }
while IFS= read -r line; do
  id=$(printf '%s' "$line" | /bin/sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  [ -n "$id" ] || continue
  case "$line" in
    *'"name":"version"'*) reply "{\"structuredContent\":{\"version\":\"$version\"}}" ;;
    *'"name":"open"'*)
      step=$(printf '%s' "$line" | /bin/sed -n 's/.*"path":"\([^"]*\)".*/\1/p')
      on_open
      reply '{}' ;;
    *'"component.list"'*) reply "{\"structuredContent\":{\"result\":$(/bin/cat "$root/assembly.json")}}" ;;
    *) reply '{}' ;;
  esac
done
"#;

#[cfg(unix)]
#[tokio::test]
async fn folder_import_keeps_the_finished_sop_used_for_layout() -> TestResult {
    let (dir, mut store) = seeded()?;
    let bytes = finished::book()?;
    let draft = store.create_layout_draft("成品.xlsx", &bytes)?;
    let mut layout = draft.layout.clone();
    finished::assign(&mut layout);
    layout.id = "from-sop".into();
    store.update_layout_draft(
        &draft.id,
        LayoutDraftUpdate {
            sheet: draft.sheet.clone(),
            layout,
            checkboxes: finished::checkboxes(),
        },
    )?;
    store.commit_layout_draft(&draft.id, "工程师")?;
    let app = router(store, None, Some(held_step_fixture(dir.path())?))?;
    let folder = stocked(dir.path(), "使用参考工作簿")?;
    fs::remove_file(folder.join("实例.json"))?;
    fs::write(
        folder.join("整机.step"),
        "ISO-10303-21;\nHEADER;\nENDSEC;\n",
    )?;
    let existing = folder.join("成品.xlsx");
    fs::write(&existing, &bytes)?;
    let opened = send(
        &app,
        post_json("/api/folders/open", &json!({"path": folder}))?,
    )
    .await?
    .json()?;
    let id = opened["id"].as_str().ok_or("没有项目编号")?;
    let started = send(&app, get(&format!("/api/projects/{id}/folder"))?)
        .await?
        .json()?;
    let job = started["import"]["jobId"].as_str().ok_or("没有作业号")?;
    for _ in 0..300 {
        if dir.path().join("started").is_file() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        dir.path().join("started").is_file(),
        "测试引擎还没进入合成 STEP 读取：{started}"
    );

    // 模拟 Excel 在此期间保存另一份文件：失去原有模板签名的内容不该影响在途导入。
    let replacement = folder.join("正在保存.tmp");
    fs::write(&replacement, bom_xlsx()?)?;
    fs::rename(replacement, existing)?;
    fs::write(dir.path().join("released"), [])?;

    let mut result = Value::Null;
    for _ in 0..300 {
        result = send(&app, get(&format!("/api/imports/{job}"))?)
            .await?
            .json()?;
        if result["state"]["kind"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(result["state"]["kind"], "done", "{result}");
    let pages = send(&app, get(&format!("/api/projects/{id}/pages"))?)
        .await?
        .json()?;
    assert_eq!(pages[0]["layoutId"], "from-sop");
    let ingest = send(&app, get(&format!("/api/projects/{id}/ingest"))?)
        .await?
        .json()?;
    let sources = ingest["sources"].as_array().ok_or("没有导入原件")?;
    assert_eq!(sources.len(), 4, "{ingest}");
    let original = sha256_hex(&bytes);
    assert!(
        sources.iter().any(|source| source["sha256"] == original),
        "{ingest}"
    );
    assert_eq!(
        ingest["referenceAssessment"]["reference"]["sha256"],
        original
    );
    assert_eq!(ingest["referenceAssessment"]["decision"], "layoutOnly");
    Ok(())
}

#[cfg(unix)]
async fn assert_import_stops_after_source_selection_changes(relocate: bool) -> TestResult {
    let (dir, store) = seeded()?;
    let engine = held_step_fixture(dir.path())?;
    let app = router(store, None, Some(engine))?;
    let first = stocked(dir.path(), "待导入")?;
    fs::remove_file(first.join("实例.json"))?;
    fs::write(first.join("整机.step"), "ISO-10303-21;\nHEADER;\nENDSEC;\n")?;
    let second = stocked(dir.path(), "新资料")?;
    fs::write(
        second.join("路线.csv"),
        ROUTE.replace("装配支架", "核对新工序"),
    )?;
    let opened = send(
        &app,
        post_json("/api/folders/open", &json!({"path": first}))?,
    )
    .await?
    .json()?;
    let id = opened["id"].as_str().ok_or("没有项目编号")?;
    let project_path = format!("/api/projects/{id}");
    let started = send(&app, get(&format!("{project_path}/folder"))?)
        .await?
        .json()?;
    let job_id = started["import"]["jobId"].as_str().ok_or("没有作业号")?;
    for _ in 0..300 {
        if dir.path().join("started").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        dir.path().join("started").is_file(),
        "测试引擎还没进入合成 STEP 读取：{started}"
    );
    let changed = if relocate {
        send(
            &app,
            Request::patch(project_path.as_str())
                .header(header::HOST, "localhost:5180")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({"folder": second}))?))?,
        )
        .await?
    } else {
        send(
            &app,
            put_json(
                &format!("{project_path}/folder/roles"),
                &json!({"path":"路线.csv", "role":"bom"}),
            )?,
        )
        .await?
    };
    fs::write(dir.path().join("released"), [])?;
    assert_eq!(changed.status, StatusCode::OK, "{:?}", changed.json());
    let uri = format!("/api/imports/{job_id}");
    let mut finished = Value::Null;
    for _ in 0..300 {
        finished = send(&app, get(&uri)?).await?.json()?;
        if finished["state"]["kind"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(finished["state"]["kind"], "failed", "{finished}");
    assert!(
        finished["state"]["reason"]
            .as_str()
            .is_some_and(|s| s.contains("原件用途已变更")),
        "{finished}"
    );
    assert_eq!(
        send(&app, get(&format!("{project_path}/ingest"))?)
            .await?
            .status,
        StatusCode::NOT_FOUND
    );
    if relocate {
        let next = send(&app, get(&format!("{project_path}/folder"))?)
            .await?
            .json()?;
        assert_eq!(next["import"]["kind"], "running", "{next}");
        let new_job = next["import"]["jobId"].as_str().ok_or("没有新作业号")?;
        assert_ne!(new_job, job_id, "{next}");
        for _ in 0..300 {
            finished = send(&app, get(&format!("/api/imports/{new_job}"))?)
                .await?
                .json()?;
            if finished["state"]["kind"] != "running" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(finished["state"]["kind"], "done", "{finished}");
        let project = send(&app, get(&project_path)?).await?.json()?;
        assert_eq!(project["route"][0]["name"], "核对新工序", "{project}");
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum UploadEnd {
    Complete,
    Rebind,
    Disconnect,
}

async fn streaming_upload(ending: UploadEnd) -> TestResult {
    use axum::body::Bytes;
    use futures_util::{StreamExt, stream};
    use tokio::sync::oneshot;

    let (dir, app) = app()?;
    let old = dir.path().join("初始文件夹");
    let new = dir.path().join("更换后文件夹");
    fs::create_dir_all(&new)?;
    let opened = send(&app, post_json("/api/folders/open", &json!({"path": old}))?)
        .await?
        .json()?;
    let id = opened["id"].as_str().ok_or("没有项目编号")?;
    let project = format!("/api/projects/{id}");
    let (reached_send, reached) = oneshot::channel();
    let (release, wait) = oneshot::channel();
    let prefix = stream::once(async {
        Ok::<_, std::io::Error>(Bytes::from_static(b"--stage-test\r\nContent-Disposition: form-data; name=\"file\"; filename=\"route.csv\"\r\n\r\n"))
    });
    let suffix = stream::once(async move {
        let _ = reached_send.send(());
        match wait.await {
            Ok(true) => Ok(Bytes::from_static(b"import content\r\n--stage-test--\r\n")),
            _ => Err(std::io::Error::other("simulated interrupted upload")),
        }
    });
    let request = Request::post(format!("{project}/folder/files"))
        .header(header::HOST, "localhost:5180")
        .header(
            header::CONTENT_TYPE,
            "multipart/form-data; boundary=stage-test",
        )
        .body(Body::from_stream(prefix.chain(suffix)))?;
    let upload_app = app.clone();
    let pending =
        tokio::spawn(async move { send(&upload_app, request).await.map_err(|e| e.to_string()) });
    tokio::time::timeout(Duration::from_secs(5), reached).await??;
    if matches!(ending, UploadEnd::Rebind) {
        let patch = Request::patch(project.as_str())
            .header(header::HOST, "localhost:5180")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({"folder": new}))?))?;
        let rebound = tokio::time::timeout(Duration::from_secs(5), send(&app, patch)).await??;
        assert_eq!(rebound.status, StatusCode::OK, "{:?}", rebound.json());
    }
    release
        .send(!matches!(ending, UploadEnd::Disconnect))
        .map_err(|_| "上传太早结束")?;
    let reply = tokio::time::timeout(Duration::from_secs(5), pending).await???;
    match ending {
        UploadEnd::Complete => {
            assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.json());
            assert_eq!(fs::read(old.join("route.csv"))?, b"import content");
            assert!(
                reply.json()?["files"]
                    .as_array()
                    .is_some_and(|files| files.iter().any(|file| file["path"] == "route.csv"))
            );
        }
        UploadEnd::Rebind => {
            assert_eq!(reply.status, StatusCode::CONFLICT, "{:?}", reply.json());
            let error = reply.json()?["error"]
                .as_str()
                .ok_or("缺少冲突原因")?
                .to_owned();
            assert!(error.contains("项目文件夹已更换"), "{error}");
            assert!(!error.contains(old.to_string_lossy().as_ref()), "{error}");
            assert!(!old.join("route.csv").exists());
        }
        UploadEnd::Disconnect => {
            assert!(!reply.status.is_success(), "断开的请求不能报告已上传");
            assert!(!old.join("route.csv").exists());
        }
    }
    assert!(!new.join("route.csv").exists());
    assert!(
        !fs::read_dir(old)?
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().starts_with(".upload-"))
    );
    Ok(())
}

#[tokio::test]
async fn folder_upload_rejects_rebind_during_request_body() -> TestResult {
    streaming_upload(UploadEnd::Rebind).await
}

#[tokio::test]
async fn folder_upload_without_rebind_moves_files_to_project_folder() -> TestResult {
    streaming_upload(UploadEnd::Complete).await
}

#[tokio::test]
async fn folder_upload_abandoned_during_request_body_discards_staging() -> TestResult {
    streaming_upload(UploadEnd::Disconnect).await
}

#[tokio::test]
async fn folder_roles_follow_same_bytes_but_not_a_same_named_replacement() -> TestResult {
    let (dir, app) = app()?;
    let original = dir.path().join("原目录");
    let moved = dir.path().join("移动后的同一目录");
    let replacement = dir.path().join("不同原件");
    let path = "工程资料.xlsx";
    fs::create_dir_all(&original)?;
    fs::create_dir_all(&replacement)?;
    fs::write(original.join(path), b"manually classified route")?;
    fs::write(replacement.join(path), bom_xlsx()?)?;

    let opened = send(
        &app,
        post_json("/api/folders/open", &json!({"path": original}))?,
    )
    .await?
    .json()?;
    let id = opened["id"].as_str().ok_or("没有项目编号")?;
    let project = format!("/api/projects/{id}");
    let role_url = format!("{project}/folder/roles");
    let folder_url = format!("{project}/folder");
    let assigned = send(
        &app,
        put_json(&role_url, &json!({"path": path,"role": "route"}))?,
    )
    .await?
    .json()?;
    assert_eq!(assigned["files"][0]["assigned"], "route", "{assigned}");
    let reopened = send(
        &app,
        post_json("/api/folders/open", &json!({"path": original}))?,
    )
    .await?
    .json()?;
    assert_eq!(reopened["id"], id);
    assert_eq!(
        send(&app, get(&folder_url)?).await?.json()?["files"][0]["assigned"],
        "route"
    );

    let patch = |folder: &Path| -> Result<Request<Body>, Box<dyn Error>> {
        Ok(Request::patch(project.as_str())
            .header(header::HOST, "localhost:5180")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({"folder": folder}))?))?)
    };
    fs::rename(&original, &moved)?;
    assert_eq!(send(&app, patch(&moved)?).await?.status, StatusCode::OK);
    let moved_state = send(&app, get(&folder_url)?).await?.json()?;
    assert_eq!(
        moved_state["files"][0]["assigned"], "route",
        "{moved_state}"
    );

    assert_eq!(
        send(&app, patch(&replacement)?).await?.status,
        StatusCode::OK
    );
    let new_state = send(&app, get(&folder_url)?).await?.json()?;
    assert_eq!(
        new_state["files"][0]["recognized"],
        json!(["bom"]),
        "{new_state}"
    );
    assert!(
        new_state["files"][0].get("assigned").is_none(),
        "不同的同名原件不能继承旧用途：{new_state}"
    );
    assert_eq!(
        new_state["import"]["missing"],
        json!(["route", "step"]),
        "{new_state}"
    );
    let reassigned = send(
        &app,
        put_json(&role_url, &json!({"path": path,"role": "bom"}))?,
    )
    .await?
    .json()?;
    assert_eq!(reassigned["files"][0]["assigned"], "bom", "{reassigned}");
    Ok(())
}

#[cfg(unix)]
async fn assert_folder_refreshes_after_preserved_mtime(replace: bool) -> TestResult {
    let (dir, app) = app()?;
    let folder = dir.path().join("恢复的项目资料");
    let opened = send(
        &app,
        post_json("/api/folders/open", &json!({"path": folder}))?,
    )
    .await?
    .json()?;
    let id = opened["id"].as_str().ok_or("没有项目编号")?;
    let endpoint = format!("/api/projects/{id}/folder");
    let path = folder.join("route.csv");
    fs::write(&path, ROUTE)?;
    let before = fs::metadata(&path)?;
    let mtime = before.modified()?;
    let initial = send(
        &app,
        put_json(
            &format!("{endpoint}/roles"),
            &json!({"path":"route.csv","role":"route"}),
        )?,
    )
    .await?
    .json()?;
    assert_eq!(initial["files"][0]["recognized"], json!(["route"]));
    assert_eq!(initial["files"][0]["assigned"], "route");

    // 同步/恢复工具可能保留修改时间。准备相同字节长度的内容，但已不是工艺路线。
    let target = if replace {
        folder.join(".restored-route.csv")
    } else {
        path.clone()
    };
    let junk = vec![b'x'; ROUTE.len()];
    // 分开状态更新时间，使原地写测试在分辨率较粗的本地系统上也不会同一时刻发生。
    tokio::time::sleep(Duration::from_millis(25)).await;
    fs::write(&target, junk)?;
    fs::OpenOptions::new()
        .write(true)
        .open(&target)?
        .set_modified(mtime)?;
    if replace {
        fs::rename(target, &path)?;
    }
    let restored = fs::metadata(&path)?;
    assert_eq!(restored.len(), before.len());
    assert_eq!(restored.modified()?, mtime);
    let updated = send(&app, get(&endpoint)?).await?.json()?;
    assert_eq!(
        updated["files"][0]["recognized"],
        json!([]),
        "仍在用旧识别结果：{updated}"
    );
    assert!(
        updated["files"][0].get("assigned").is_none(),
        "仍在用旧内容摘要：{updated}"
    );
    assert_eq!(
        updated["import"]["missing"],
        json!(["route", "bom", "step"]),
        "{updated}"
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn folder_recognition_invalidates_after_atomic_replacement_with_preserved_mtime() -> TestResult
{
    assert_folder_refreshes_after_preserved_mtime(true).await
}

#[cfg(unix)]
#[tokio::test]
async fn folder_recognition_invalidates_after_in_place_restore_with_preserved_mtime() -> TestResult
{
    assert_folder_refreshes_after_preserved_mtime(false).await
}

#[cfg(unix)]
#[tokio::test]
async fn folder_reports_archived_source_changed_after_preserved_mtime() -> TestResult {
    let (dir, app) = app()?;
    let folder = stocked(dir.path(), "已导入的资料")?;
    let (id, imported) = open_and_import(&app, &folder).await?;
    let path = folder.join("路线.csv");
    let initial = fs::metadata(&path)?;
    let mtime = initial.modified()?;
    let file_status = |state: Value| -> Value {
        state["files"]
            .as_array()
            .and_then(|rows| rows.iter().find(|file| file["path"] == "路线.csv"))
            .map(|file| file["source"].clone())
            .unwrap_or_default()
    };
    assert_eq!(file_status(imported), "current");
    let replacement = folder.join(".restored-route.csv");
    fs::write(&replacement, ROUTE.replace("装配支架", "装配底座"))?;
    fs::OpenOptions::new()
        .write(true)
        .open(&replacement)?
        .set_modified(mtime)?;
    fs::rename(replacement, &path)?;
    assert_eq!(fs::metadata(&path)?.len(), initial.len());
    assert_eq!(fs::metadata(&path)?.modified()?, mtime);
    let updated = send(&app, get(&format!("/api/projects/{id}/folder"))?)
        .await?
        .json()?;
    assert_eq!(
        updated["import"]["changed"],
        json!(["路线.csv"]),
        "{updated}"
    );
    assert_eq!(file_status(updated), "changed");
    Ok(())
}

#[tokio::test]
async fn folder_project_imports_once_its_files_are_in() -> TestResult {
    let (dir, app) = app()?;
    let path = dir.path().join("新产品");
    let opened = send(
        &app,
        post_json("/api/folders/open", &json!({"path": path}))?,
    )
    .await?;
    assert_eq!(
        opened.status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&opened.body)
    );
    let opened = opened.json()?;
    let id = opened["id"].as_str().ok_or("没有项目编号")?.to_owned();
    assert_eq!(opened["name"], "新产品");
    let again = send(
        &app,
        post_json("/api/folders/open", &json!({"path": path}))?,
    )
    .await?;
    assert_eq!(again.json()?["id"], id.as_str(), "同一文件夹是同一项目");

    let base = format!("/api/projects/{id}/folder");
    let empty = send(&app, get(&base)?).await?.json()?;
    assert_eq!(
        empty["import"],
        json!({"kind": "waiting", "missing": ["route", "bom", "step"], "duplicated": [], "ambiguous": []})
    );
    let early = send(&app, post_json(&format!("{base}/import"), &json!({}))?).await?;
    assert_eq!(early.status, StatusCode::CONFLICT, "资料不齐不能导入");

    let files = format!("{base}/files");
    let placed = send(
        &app,
        form(
            &files,
            &[
                ("file", Some("路线.csv"), ROUTE.as_bytes().to_vec()),
                ("file", Some("实例.json"), serde_json::to_vec(&assembly())?),
            ],
        )?,
    )
    .await?;
    assert_eq!(placed.status, StatusCode::OK);
    assert_eq!(placed.json()?["import"]["missing"], json!(["bom"]));
    let placed = send(
        &app,
        form(
            &files,
            &[
                ("dir", None, "资料".as_bytes().to_vec()),
                ("file", Some("清单.xlsx"), bom_xlsx()?),
            ],
        )?,
    )
    .await?;
    assert_eq!(placed.status, StatusCode::OK);
    assert!(path.join("资料").join("清单.xlsx").is_file());
    assert!(
        fs::read_dir(&path)?
            .all(|e| e.is_ok_and(|e| !e.file_name().to_string_lossy().starts_with('.'))),
        "暂存目录已删"
    );

    let mut state = placed.json()?;
    for _ in 0..500 {
        if state["import"]["kind"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        state = send(&app, get(&base)?).await?.json()?;
    }
    assert_eq!(state["import"], json!({"kind": "imported", "changed": []}));
    let pages = send(&app, get(&format!("/api/projects/{id}/pages"))?)
        .await?
        .json()?;
    assert_eq!(pages.as_array().map(Vec::len), Some(2));
    let record = send(&app, get(&format!("/api/projects/{id}/ingest"))?)
        .await?
        .json()?;
    assert_eq!(record["sources"][1]["path"], "sources/资料/清单.xlsx");
    let reimport = send(&app, post_json(&format!("{base}/import"), &json!({}))?).await?;
    assert_eq!(reimport.status, StatusCode::CONFLICT, "已导入不能再导入");

    // 同名同内容的跳过，同名不同内容的不覆盖。
    let same = send(
        &app,
        form(
            &files,
            &[("file", Some("路线.csv"), ROUTE.as_bytes().to_vec())],
        )?,
    )
    .await?;
    assert_eq!(same.status, StatusCode::OK);
    let clash = send(
        &app,
        form(&files, &[("file", Some("路线.csv"), b"another".to_vec())])?,
    )
    .await?;
    assert_eq!(clash.status, StatusCode::CONFLICT);
    assert_eq!(fs::read_to_string(path.join("路线.csv"))?, ROUTE);

    let role = |file: &str, role: Value| -> Result<Request<Body>, Box<dyn Error>> {
        put_json(
            &format!("{base}/roles"),
            &json!({"path": file, "role": role}),
        )
    };
    let assigned = send(&app, role("路线.csv", json!("route"))?).await?;
    assert_eq!(assigned.status, StatusCode::OK);
    let route = &assigned.json()?["files"]
        .as_array()
        .and_then(|f| f.iter().find(|f| f["path"] == "路线.csv").cloned())
        .ok_or("没列出路线")?;
    assert_eq!(
        (&route["assigned"], &route["source"]),
        (&json!("route"), &json!("current"))
    );
    for absent in ["没有.csv", "资料/./清单.xlsx", "资料/清单.XLSX"] {
        let reply = send(&app, role(absent, json!("bom"))?).await?;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{absent}");
    }

    let patch = Request::builder()
        .method("PATCH")
        .uri(format!("/api/projects/{id}"))
        .header(header::HOST, "127.0.0.1:5180")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&json!({"model": "N-2"}))?))?;
    let patched = send(&app, patch).await?;
    assert_eq!(patched.status, StatusCode::OK);
    assert_eq!(patched.json()?["model"], "N-2");
    let page = send(&app, get(&format!("/api/projects/{id}/pages"))?)
        .await?
        .json()?;
    assert_eq!(page[0]["header"]["product"], "新产品 N-2");
    Ok(())
}

#[tokio::test]
async fn finished_sop_becomes_a_layout() -> TestResult {
    let (_dir, app) = app()?;
    let workbook = [("file", Some("成品.xlsx"), finished::book()?)];
    let recognized = send(&app, form("/api/library/recognize", &workbook)?)
        .await?
        .json()?;
    assert_eq!(recognized["sheets"][1]["name"], finished::SHEET);
    assert_eq!(recognized["sheets"][1]["sop"], true);

    let created = send(&app, form("/api/library/drafts", &workbook)?).await?;
    assert_eq!(created.status, StatusCode::CREATED);
    let draft: LayoutDraft = serde_json::from_slice(&created.body)?;
    assert_eq!(draft.file_name, "成品.xlsx");
    let path = format!("/api/library/drafts/{}", draft.id);
    let preview = send(&app, get(&format!("{path}/preview"))?).await?.json()?;
    assert_eq!(preview["printArea"], "A1:H12");

    let mut layout = draft.layout.clone();
    finished::assign(&mut layout);
    let update = LayoutDraftUpdate {
        sheet: draft.sheet.clone(),
        layout,
        checkboxes: finished::checkboxes(),
    };
    let saved = send(&app, put_json(&path, &serde_json::to_value(&update)?)?).await?;
    assert_eq!(
        saved.status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&saved.body)
    );
    let check = send(&app, post_json(&format!("{path}/check"), &json!({}))?)
        .await?
        .json()?;
    assert_eq!(check["issues"], json!([]));

    let commit = format!("{path}/commit");
    let unsigned = send(&app, post_json(&commit, &json!({"by": ""}))?).await?;
    assert_eq!(unsigned.status, StatusCode::BAD_REQUEST);
    let library = send(&app, post_json(&commit, &json!({"by": "工程师"}))?).await?;
    assert_eq!(
        library.status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&library.body)
    );
    assert_eq!(library.json()?["layouts"][1]["id"], "new-a3");
    let again = send(&app, post_json(&commit, &json!({"by": "工程师"}))?).await?;
    assert_eq!(again.status, StatusCode::CONFLICT);

    Ok(())
}

#[tokio::test]
async fn recognize_reference_workbook_returns_evidenced_sheet_roles() -> TestResult {
    let (_dir, app) = app()?;
    let book = finished::mixed_reference(&[
        ("索引", Some("contents")),
        ("生产", Some("productionFlow")),
        ("维修", Some("repairFlow")),
        ("续页", Some("continuation")),
        ("作业页", Some("operation")),
        ("旧版工序", None),
    ])?;
    let parts = [("file", Some("reference.xlsx"), book)];
    let response = send(&app, form("/api/library/recognize", &parts)?).await?;
    assert_eq!(response.status, StatusCode::OK);
    let result = response.json()?;
    let sheets = result["sheets"].as_array().ok_or("sheets")?;
    assert!(sheets.iter().all(|s| s["sop"] == true));
    let role: Vec<_> = sheets
        .iter()
        .map(|sheet| sheet["classification"].clone())
        .collect();
    assert_eq!(
        json!(role),
        json!([
            {"basis":"declared","sheetKind":"contents"},
            {"basis":"declared","sheetKind":"flowChart"},
            {"basis":"declared","sheetKind":"repairFlow"},
            {"basis":"declared","sheetKind":"continuation"},
            {"basis":"declared","sheetKind":"operation"},
            {"basis":"notDeclared"}
        ])
    );
    Ok(())
}

#[tokio::test]
async fn mixed_reference_preserves_flows_but_only_work_page_can_seed_layout() -> TestResult {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (_dir, app) = app()?;
    let roles = [
        ("index", Some("contents")),
        ("production-flow", Some("productionFlow")),
        ("repair-flow", Some("repairFlow")),
        ("annex", Some("continuation")),
        ("work", Some("operation")),
    ];
    let png = [
        STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC")?,
        STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgWMAAAAFEAKH5ZOq+AAAAAElFTkSuQmCC")?,
    ];
    let mut pkg = sop_writer::Package::from_bytes(&finished::mixed_reference(&roles)?)?;
    for (i, bytes) in png.iter().enumerate() {
        let sheet_part = format!("xl/worksheets/sheet{}.xml", i + 11);
        let link = sop_writer::package::rels_path(&sheet_part);
        let drawing = format!("xl/drawings/flow{i}.xml");
        pkg.set(
            &link,
            pkg.text(&link)?
                .replace("drawing1.xml", &format!("flow{i}.xml"))
                .into_bytes(),
        );
        pkg.set(&drawing, pkg.text("xl/drawings/drawing1.xml")?.into_bytes());
        pkg.set(
            sop_writer::package::rels_path(&drawing),
            pkg.text("xl/drawings/_rels/drawing1.xml.rels")?
                .replace("image1.png", &format!("flow{i}.png"))
                .into_bytes(),
        );
        pkg.set(format!("xl/media/flow{i}.png"), bytes.clone());
    }
    let manifest = "xl/workbook.xml";
    pkg.set(
        manifest,
        pkg.text(manifest)?
            .replace("'repair-flow'!$A$1:$H$12", "'repair-flow'!$A$1:$G$11")
            .into_bytes(),
    );
    let original = pkg.to_bytes()?;
    let parts = [("file", Some("mixed-reference.xlsx"), original.clone())];
    let created = send(&app, form("/api/library/drafts", &parts)?).await?;
    assert_eq!(created.status, StatusCode::CREATED);
    let draft: LayoutDraft = serde_json::from_slice(&created.body)?;
    assert_eq!(draft.sheet, "work");
    assert_eq!(draft.sheets, roles.map(|(title, _)| title));
    let uri = format!("/api/library/drafts/{}", draft.id);
    for (sheet, area) in [("production-flow", "A1:H12"), ("repair-flow", "A1:G11")] {
        let preview = send(&app, get(&format!("{uri}/reference-sheet?sheet={sheet}"))?).await?;
        assert_eq!(preview.status, StatusCode::OK);
        let preview = preview.json()?;
        assert_eq!(preview["sheet"], sheet);
        assert_eq!(preview["printArea"], area);
    }
    assert_eq!(
        send(
            &app,
            get(&format!("{uri}/reference-sheet?sheet=not-a-sheet"))?
        )
        .await?
        .status,
        StatusCode::NOT_FOUND
    );
    let after_preview: LayoutDraft = serde_json::from_slice(&send(&app, get(&uri)?).await?.body)?;
    assert_eq!(after_preview, draft);

    let downloaded = send(&app, get(&format!("{uri}/reference"))?).await?;
    assert_eq!(downloaded.status, StatusCode::OK);
    assert_eq!(downloaded.headers[header::CONTENT_TYPE], XLSX);
    assert_eq!(downloaded.body, original);
    assert_eq!(sop_store::sha256_hex(&downloaded.body), draft.source.sha256);
    let book = sop_writer::SourceBook::open(&downloaded.body)?;
    let follows = |part: &str, kind: &str, id: &str| -> Result<String, Box<dyn Error>> {
        let relation = sop_writer::package::parse_rels(
            &book.package().text(&sop_writer::package::rels_path(part))?,
        )?
        .into_iter()
        .find(|r| r.kind() == kind && r.id == id && !r.external)
        .ok_or("reference relation")?;
        Ok(sop_writer::package::resolve_target(part, &relation.target))
    };
    for (i, name) in ["production-flow", "repair-flow"].into_iter().enumerate() {
        let sheet = book
            .sheets()
            .iter()
            .find(|s| s.name == name)
            .ok_or("flow sheet")?;
        let drawing = follows(&sheet.part, "drawing", "rId1")?;
        let image = follows(&drawing, "image", "rId1")?;
        assert_eq!(book.package().get(&image), Some(png[i].as_slice()));
    }
    assert!(book.sheets().iter().any(|s| s.name == "index"));

    let mut update = serde_json::to_value(LayoutDraftUpdate {
        sheet: "annex".into(),
        layout: draft.layout.clone(),
        checkboxes: Vec::new(),
    })?;
    let ignored = send(&app, put_json(&uri, &update)?).await?;
    assert_eq!(ignored.status, StatusCode::OK);
    let checked = send(&app, post_json(&format!("{uri}/check"), &json!({}))?)
        .await?
        .json()?;
    assert!(
        checked["issues"][0]["message"]
            .as_str()
            .ok_or("issue")?
            .contains("不能作为工序母版")
    );
    update["sheet"] = json!("repair-flow");
    assert_eq!(
        send(&app, put_json(&uri, &update)?).await?.status,
        StatusCode::OK
    );
    let blocked = send(
        &app,
        post_json(&format!("{uri}/commit"), &json!({"by":"测试工程师"}))?,
    )
    .await?;
    assert_eq!(blocked.status, StatusCode::BAD_REQUEST);
    Ok(())
}

#[tokio::test]
async fn folder_import_takes_the_layout_the_finished_sop_matches() -> TestResult {
    const BUILTIN: &str = "a3-landscape";
    let dir = TempDir::new()?;
    let app = router(Store::open(dir.path().join("data"))?, None, None)?;
    let mut side = Store::open(dir.path().join("data"))?;
    let layout_of = |pages: Value| pages[0]["layoutId"].clone();
    let pages = |id: String| {
        let app = app.clone();
        async move {
            send(&app, get(&format!("/api/projects/{id}/pages"))?)
                .await?
                .json()
        }
    };

    // 公司库还空着：用内置版式并写进公司库。
    let (first, state) = open_and_import(&app, &stocked(dir.path(), "一")?).await?;
    assert_eq!(state["import"]["kind"], "imported", "{state}");
    assert_eq!(layout_of(pages(first).await?), BUILTIN);

    let bytes = finished::book()?;
    let draft = side.create_layout_draft("成品.xlsx", &bytes)?;
    let mut layout = draft.layout.clone();
    finished::assign(&mut layout);
    layout.id = "from-sop".into();
    side.update_layout_draft(
        &draft.id,
        LayoutDraftUpdate {
            sheet: draft.sheet.clone(),
            layout,
            checkboxes: finished::checkboxes(),
        },
    )?;
    side.commit_layout_draft(&draft.id, "工程师")?;
    assert_eq!(side.library()?.layouts.len(), 2);

    // 文件夹里恰好一份成品 SOP，且对上公司库里恰好一个版式：用它。
    let folder = stocked(dir.path(), "二")?;
    fs::write(folder.join("成品.xlsx"), &bytes)?;
    let (second, state) = open_and_import(&app, &folder).await?;
    assert_eq!(state["import"]["kind"], "imported", "{state}");
    let receipt = send(&app, get(&format!("/api/projects/{second}/ingest"))?)
        .await?
        .json()?;
    assert_eq!(receipt["referenceAssessment"]["comparison"], "unknown");
    assert_eq!(receipt["referenceAssessment"]["decision"], "layoutOnly");
    assert_eq!(layout_of(pages(second).await?), "from-sop");

    // 没有成品 SOP、公司库有好几个版式时用内置版式，不再要求选择。
    let (third, state) = open_and_import(&app, &stocked(dir.path(), "三")?).await?;
    assert_eq!(state["import"]["kind"], "imported", "{state}");
    assert_eq!(layout_of(pages(third).await?), BUILTIN);
    assert_eq!(side.library()?.layouts.len(), 2, "内置版式不重复写入");

    // 同样的图、合并区与字段映射，单是流程页匹配不能为工序选用该版式。
    let support_only = finished::mixed_reference(&[
        ("index", Some("contents")),
        ("flow", Some("productionFlow")),
        ("repair", Some("repairFlow")),
        ("more", Some("continuation")),
        ("unverified", None),
    ])?;
    let folder = stocked(dir.path(), "四")?;
    fs::write(folder.join("reference.xlsx"), support_only)?;
    let (fourth, state) = open_and_import(&app, &folder).await?;
    assert_eq!(state["import"]["kind"], "imported", "{state}");
    assert_eq!(layout_of(pages(fourth).await?), BUILTIN);
    Ok(())
}

fn declare_variant(
    bytes: &[u8],
    variant: &str,
    has_cover: bool,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut pkg = sop_writer::Package::from_bytes(bytes)?;
    let sheet = if has_cover {
        "sheet1.xml"
    } else {
        let book = "xl/workbook.xml";
        let rels = "xl/_rels/workbook.xml.rels";
        pkg.set(
            book,
            pkg.text(book)?
                .replace(
                    "</sheets>",
                    r#"<sheet name="封面" sheetId="2" r:id="rId2"/></sheets>"#,
                )
                .into_bytes(),
        );
        pkg.set(
            rels,
            pkg.text(rels)?.replace("</Relationships>", r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/></Relationships>"#).into_bytes(),
        );
        "sheet2.xml"
    };
    pkg.set(
        format!("xl/worksheets/{sheet}"),
        format!(r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
        <row r="1"><c r="A1" t="inlineStr"><is><t>修订号</t></is></c><c r="B1" t="inlineStr"><is><t>R01</t></is></c></row>
        <row r="3"><c r="A3" t="inlineStr"><is><t>工艺变体</t></is></c><c r="B3" t="inlineStr"><is><t>{variant}</t></is></c></row>
        </sheetData></worksheet>"#).into_bytes(),
    );
    Ok(pkg.to_bytes()?)
}

#[tokio::test]
async fn different_workbook_variants_need_explicit_reference_omission() -> TestResult {
    let dir = TempDir::new()?;
    let app = router(Store::open(dir.path().join("data"))?, None, None)?;
    let folder = stocked(dir.path(), "mismatched-declarations")?;
    fs::write(
        folder.join("bom.xlsx"),
        declare_variant(&bom_xlsx()?, "表面处理甲", false)?,
    )?;
    let reference = folder.join("reference.xlsx");
    let suggested_sop = finished::book()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let draft = store.create_layout_draft("参考.xlsx", &suggested_sop)?;
    let mut layout = draft.layout;
    finished::assign(&mut layout);
    layout.id = "from-reference".into();
    store.update_layout_draft(
        &draft.id,
        LayoutDraftUpdate {
            sheet: draft.sheet,
            layout,
            checkboxes: finished::checkboxes(),
        },
    )?;
    store.commit_layout_draft(&draft.id, "测试工程师")?;
    assert_eq!(store.library()?.layouts.len(), 1);
    fs::write(
        &reference,
        declare_variant(&suggested_sop, "表面处理乙", true)?,
    )?;
    let (id, state) = open_and_import(&app, &folder).await?;
    assert_eq!(state["import"]["kind"], "failed", "{state}");
    let review_uri = format!("/api/projects/{id}/folder/reference-review");
    let review_reply = send(&app, get(&review_uri)?).await?;
    assert_eq!(review_reply.status, StatusCode::OK);
    let review = review_reply.json()?;
    assert_eq!(review["bom"]["declarations"]["revision"]["value"], "R01");
    assert_eq!(
        review["reference"]["declarations"]["revision"]["value"],
        "R01"
    );
    assert_eq!(
        review["reference"]["declarations"]["processVariant"]["cell"],
        "B3"
    );
    assert_eq!(review["comparison"], "different");
    assert!(!String::from_utf8_lossy(&review_reply.body).contains(folder.to_str().ok_or("dir")?));
    let approval_for = |review: &Value| {
        json!({
            "jobId":review["jobId"], "reviewId":review["reviewId"],
            "bomSha256":review["bom"]["sha256"], "referenceSha256":review["reference"]["sha256"]
        })
    };
    let approve = approval_for(&review);
    let pages = format!("/api/projects/{id}/pages");
    assert_eq!(send(&app, get(&pages)?).await?.json()?, json!([]));
    let wrong = "/api/projects/not-this-project/folder/reference-review";
    assert_eq!(
        send(&app, post_json(wrong, &approve)?).await?.status,
        StatusCode::CONFLICT
    );

    drop(app);
    let app = router(Store::open(dir.path().join("data"))?, None, None)?;
    let (_, reopened) = open_and_import(&app, &folder).await?;
    assert_eq!(reopened["import"]["kind"], "failed");
    let review = send(&app, get(&review_uri)?).await?.json()?;
    assert_eq!(review["jobId"], approve["jobId"]);
    assert_ne!(review["reviewId"], approve["reviewId"]);
    assert_eq!(
        send(&app, post_json(&review_uri, &approve)?).await?.status,
        StatusCode::CONFLICT
    );
    let approve = approval_for(&review);

    // 即使新原件也写了不同声明，旧确认也不能跳过重新核对。
    fs::write(
        &reference,
        declare_variant(&suggested_sop, "表面处理丙", true)?,
    )?;
    let stale = send(&app, post_json(&review_uri, &approve)?).await?;
    assert_eq!(stale.status, StatusCode::OK);
    let stale_id = stale.json()?["import"]["jobId"]
        .as_str()
        .ok_or("job id")?
        .to_owned();
    for _ in 0..100 {
        let stale_job = send(&app, get(&format!("/api/imports/{stale_id}"))?)
            .await?
            .json()?;
        if stale_job["state"]["kind"] != "running" {
            assert_eq!(stale_job["state"]["kind"], "failed");
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(send(&app, get(&pages)?).await?.json()?, json!([]));
    let review = send(&app, get(&review_uri)?).await?.json()?;
    assert_ne!(review["jobId"], approve["jobId"]);
    assert_ne!(review["reference"]["sha256"], approve["referenceSha256"]);
    assert_eq!(
        send(&app, post_json(&review_uri, &approve)?).await?.status,
        StatusCode::CONFLICT
    );
    let approve = approval_for(&review);
    assert_eq!(
        send(&app, post_json(&review_uri, &approve)?).await?.status,
        StatusCode::OK
    );
    let (_, state) = open_and_import(&app, &folder).await?;
    assert_eq!(state["import"]["kind"], "imported", "{state}");
    let record = send(&app, get(&format!("/api/projects/{id}/ingest"))?)
        .await?
        .json()?;
    assert_eq!(
        record["referenceAssessment"]["decision"],
        "omittedByEngineer"
    );
    assert_eq!(
        record["referenceAssessment"]["reference"]["sha256"],
        approve["referenceSha256"]
    );
    assert_eq!(record["sources"].as_array().ok_or("sources")?.len(), 4);
    let pages = send(&app, get(&pages)?).await?.json()?;
    let pages = pages.as_array().ok_or("pages")?;
    assert!(!pages.is_empty());
    assert!(pages.iter().all(|p| p["layoutId"] == "a3-landscape"));
    Ok(())
}

#[cfg(windows)]
#[tokio::test]
async fn cancel_running_step_import_kills_subprocess_and_allows_subsequent_import() -> TestResult {
    let (dir, store) = seeded()?;
    let marker = dir.path().join("slow-pid.txt");
    let assembly_json = serde_json::to_string(&assembly())?;
    let assembly_file = dir.path().join("fast-assembly.json");
    fs::write(&assembly_file, &assembly_json)?;
    let ps = dir.path().join("fake_solidcraft.ps1");
    // 假引擎按 MCP 逐行应答：打开含 SLOW 的模型时挂起，其余模型回实例树。
    let ps_body = format!(
        concat!(
            "while (($line = [Console]::In.ReadLine()) -ne $null) {{\n",
            "  $message = $line | ConvertFrom-Json\n",
            "  if ($null -eq $message.id) {{ continue }}\n",
            "  $result = '{{}}'\n",
            "  if ($message.params.name -eq 'version') {{\n",
            "    $result = '{{\"structuredContent\":{{\"version\":\"{}\"}}}}'\n",
            "  }} elseif ($message.params.name -eq 'open') {{\n",
            "    if ((Get-Content -Raw $message.params.arguments.path) -match 'SLOW') {{\n",
            "      Set-Content -Path '{}' -Value \"$PID\"\n",
            "      Start-Sleep -Seconds 60\n",
            "      exit 0\n",
            "    }}\n",
            "  }} elseif ($message.params.arguments.id -eq 'component.list') {{\n",
            "    $tree = (Get-Content -Raw '{}').Trim()\n",
            "    $result = '{{\"structuredContent\":{{\"result\":' + $tree + '}}}}'\n",
            "  }}\n",
            "  [Console]::Out.WriteLine('{{\"jsonrpc\":\"2.0\",\"id\":' + $message.id + ',\"result\":' + $result + '}}')\n",
            "  [Console]::Out.Flush()\n",
            "}}\n"
        ),
        sop_render::solidcraft_pin()?.version,
        marker.display(),
        assembly_file.display()
    );
    fs::write(&ps, ps_body)?;
    let cmd = dir.path().join("fake_solidcraft.cmd");
    fs::write(
        &cmd,
        format!(
            "@echo off\r\nif \"%~1\"==\"--version\" (\r\n  echo solidcraft-cli {version}\r\n  exit /b 0\r\n)\r\npowershell -NoProfile -ExecutionPolicy Bypass -File \"{}\"\r\n",
            ps.display(),
            version = sop_render::solidcraft_pin()?.version
        ),
    )?;
    let app = router(store, None, Some(cmd))?;
    let folder = stocked(dir.path(), "取消测试")?;
    fs::remove_file(folder.join("实例.json"))?;
    fs::write(folder.join("model.step"), "ISO-10303-21;SLOW")?;
    let opened = send(
        &app,
        post_json("/api/folders/open", &json!({"path": folder}))?,
    )
    .await?
    .json()?;
    let id = opened["id"].as_str().ok_or("没有项目编号")?.to_owned();
    let base = format!("/api/projects/{id}/folder");

    // 1. 启动慢速 STEP 导入并等待 SolidCraft 子进程真正运行起来。
    let started = send(&app, get(&base)?).await?.json()?;
    let slow_job = started["import"]["jobId"]
        .as_str()
        .ok_or("没有作业号")?
        .to_owned();

    let mut slow_pid: Option<u32> = None;
    for _ in 0..200 {
        if let Ok(text) = fs::read_to_string(&marker)
            && let Ok(pid) = text.trim().parse::<u32>()
        {
            slow_pid = Some(pid);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let slow_pid = slow_pid.ok_or("慢速 SolidCraft 子进程未按时启动")?;

    // 2. 发起取消：返回 200 且状态为 cancelled；子进程树应退出。
    let cancelled = send(
        &app,
        Request::builder()
            .method("DELETE")
            .uri(format!("/api/imports/{slow_job}"))
            .header(header::HOST, "127.0.0.1:5180")
            .body(Body::empty())?,
    )
    .await?;
    assert_eq!(cancelled.status, StatusCode::OK);
    assert_eq!(cancelled.json()?["state"]["kind"], "cancelled");

    // 3. 重复取消返回 409。
    let dup = send(
        &app,
        Request::builder()
            .method("DELETE")
            .uri(format!("/api/imports/{slow_job}"))
            .header(header::HOST, "127.0.0.1:5180")
            .body(Body::empty())?,
    )
    .await?;
    assert_eq!(dup.status, StatusCode::CONFLICT);

    // 4. 确认子进程已退出、状态保持 cancelled、未创建半成品项目。
    tokio::time::sleep(Duration::from_millis(300)).await;
    let alive = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {slow_pid}"), "/NH", "/FO", "CSV"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{slow_pid}\"")))
        .unwrap_or(false);
    assert!(!alive, "取消后 SolidCraft 子进程 {slow_pid} 仍存活");

    let job_after = send(&app, get(&format!("/api/imports/{slow_job}"))?)
        .await?
        .json()?;
    assert_eq!(job_after["state"]["kind"], "cancelled");

    let project_after = send(&app, get(&format!("/api/projects/{id}"))?)
        .await?
        .json()?;
    assert_eq!(
        project_after["route"],
        json!([]),
        "取消的导入不得落库半成品项目"
    );
    let after = send(&app, get(&base)?).await?.json()?;
    assert_eq!(after["import"]["kind"], "failed", "同一组原件不自动重试");

    // 5. 原件换了之后的导入仍可正常完成。
    fs::write(folder.join("model.step"), "ISO-10303-21;FAST")?;
    let mut state = send(&app, get(&base)?).await?.json()?;
    for _ in 0..300 {
        if state["import"]["kind"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        state = send(&app, get(&base)?).await?.json()?;
    }
    assert_eq!(state["import"]["kind"], "imported", "{state}");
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
    let state = AppState::new(store, None, None)?;
    chat_in(dir, state, mode, project)
}

fn chat_in(
    dir: TempDir,
    state: AppState,
    mode: ChatMode,
    project: Option<&str>,
) -> Result<Chat, Box<dyn Error>> {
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
async fn a_picture_without_a_saved_cad_view_is_not_a_reusable_selection() -> TestResult {
    let chat = chat(ChatMode::Ask, Some(ID))?;
    let slot = chat
        .main
        .ok("render_targets", json!({"pageId": "OP2", "slot": 0}))
        .await?;
    assert_eq!(slot["operationId"], "OP2");
    assert_eq!(slot["slot"]["image"], "media/a.png");
    assert!(
        slot.as_object()
            .and_then(|value| value.get("cad"))
            .is_some_and(Value::is_null)
    );
    assert_eq!(slot["stepAvailable"], false);
    assert!(
        chat.main
            .blocked(
                "render_targets",
                json!({"pageId": "OP2", "slot": 0, "materialSeq": 1})
            )
            .await?
            .contains("不能同填")
    );
    let outside = chat.seat(
        "sub-1",
        chat.sub(SubAgentScope::Review {
            operation_ids: vec!["OTHER".into()],
        }),
    )?;
    assert!(
        outside
            .blocked("render_targets", json!({"pageId": "OP2", "slot": 0}))
            .await?
            .contains("没有领到该工序")
    );
    Ok(())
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
async fn mcp_skill_catalog_delivers_complete_bundled_guides_to_reviewers() -> TestResult {
    let chat = chat(ChatMode::Ask, Some(ID))?;
    let reviewer = chat.seat(
        "sub-1",
        chat.sub(SubAgentScope::Review {
            operation_ids: vec!["OP2".into()],
        }),
    )?;
    assert!(reviewer.tool_names().await?.iter().any(|n| n == "skill"));
    let listed = chat.main.ok("skill", json!({})).await?;
    let catalog = listed["skills"].as_array().ok_or("缺少技能目录")?;
    for (name, guide) in [
        (
            "bom-allocation",
            include_str!("../guides/skills/bom-allocation.md"),
        ),
        (
            "cad-illustration",
            include_str!("../guides/skills/cad-illustration.md"),
        ),
        (
            "sop-writing",
            include_str!("../guides/skills/sop-writing.md"),
        ),
        (
            "review-rework",
            include_str!("../guides/skills/review-rework.md"),
        ),
    ] {
        let entry = catalog.iter().find(|e| e["name"] == name).ok_or(name)?;
        assert!(entry.get("content").is_none(), "目录不内联正文");
        let loaded = reviewer.ok("skill", json!({"name": name})).await?;
        assert_eq!(loaded["name"], name);
        assert_eq!(loaded["summary"], entry["summary"]);
        assert_eq!(loaded["content"].as_str(), Some(guide), "{name}");
    }
    reviewer
        .blocked("skill", json!({"name": "../main.md"}))
        .await?;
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
    assert!(main.iter().any(|n| n == "start_investigation"));
    assert!(!names.iter().any(|n| n == "start_investigation"));
    for main_only in [
        "generate",
        "open_folder",
        "start_investigation",
        "update_project",
        "read_note",
        "write_note",
    ] {
        let refused = drafter.blocked(main_only, json!({})).await?;
        assert!(refused.contains("没有工具"), "{refused}");
    }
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
    assert!(main.iter().any(|n| n == "propose_material"));
    assert!(!names.iter().any(|n| n == "propose_material"));
    assert!(main.iter().any(|n| n == "cad_assembly_views"));
    assert!(!names.iter().any(|n| n == "cad_assembly_views"));
    assert!(main.iter().any(|n| n == "cad_route_draft"));
    assert!(!names.iter().any(|n| n == "cad_route_draft"));
    assert!(main.iter().any(|n| n == "cad_insertion_path"));
    assert!(!names.iter().any(|n| n == "cad_insertion_path"));
    assert!(main.iter().any(|n| n == "cad_assembly_sequence"));
    assert!(!names.iter().any(|n| n == "cad_assembly_sequence"));
    assert!(main.iter().any(|n| n == "cad_deformable"));
    assert!(!names.iter().any(|n| n == "cad_deformable"));
    assert!(main.iter().any(|n| n == "cad_tightening_route"));
    assert!(!names.iter().any(|n| n == "cad_tightening_route"));
    assert!(main.iter().any(|n| n == "cad_group_views"));
    assert!(!names.iter().any(|n| n == "cad_group_views"));
    assert!(main.iter().any(|n| n == "cad_bom_views"));
    assert!(!names.iter().any(|n| n == "cad_bom_views"));
    assert!(main.iter().any(|n| n == "cad_bom_export"));
    assert!(!names.iter().any(|n| n == "cad_bom_export"));
    for tool in [
        "cad_assembly_groups",
        "cad_assembly_graph",
        "cad_tool_access",
        "assembly_materials",
        "cad_tree",
        "cad_placements",
        "cad_properties",
        "cad_pick",
        "cad_topology",
        "cad_measure",
        "cad_holes",
        "cad_clearance",
        "cad_relations",
        "process_standards",
        "process_search",
        "process_evidence",
        "process_engagement",
        "process_tightening",
        "process_flow",
        "cad_preview",
    ] {
        assert!(
            main.iter().any(|n| n == tool) && names.iter().any(|n| n == tool),
            "缺少只读工具 {tool}"
        );
    }
    let refused = reviewer
        .blocked(
            "cad_preview",
            json!({
                "purpose":"overview", "focus":[], "intent":"试拍", "slot":1
            }),
        )
        .await?;
    assert!(refused.contains("slot"), "{refused}");
    for forbidden in [
        "execute",
        "open",
        "batch",
        "screenshot",
        "write_page",
        "draft_operation",
        "render",
        "start_investigation",
        "start_task",
        "complete_task",
        "dispatch",
        "generate",
        "ask",
    ] {
        assert!(
            !names.iter().any(|n| n == forbidden),
            "复核子 Agent 不应可见 {forbidden}"
        );
        let refused = reviewer.blocked(forbidden, json!({})).await?;
        assert!(refused.contains("没有工具"), "{forbidden}: {refused}");
    }
    assert!(names.iter().any(|n| n == "page"));
    assert!(names.iter().any(|n| n == "review"));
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
        EventBody::ToolCall { tool, title, .. } if tool == "write_page" && title == "写工序草稿")));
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

/// 两页草稿先由 Agent 自检返工；人只确认看到的那版，不能连带确认后来的写入或署名。
#[tokio::test]
async fn confirm_checked_agent_workbook_once_and_keep_the_draft() -> TestResult {
    let mut chat = chat(ChatMode::Dispatch, Some(ID))?;
    let mut project = project()?;
    let mut third = project.route[0].clone();
    third.id = "OP3".into();
    third.code = "OP3".into();
    project.route.push(third);
    let mut sheet = project.book[0].clone();
    sheet.sheet_name = "工序三".into();
    sheet.operation_id = Some("OP3".into());
    project.book.push(sheet);
    let mut pages = [recipe()?, page("OP3", "工序三", 2, tools())?];
    for p in &mut pages {
        p.overrides.push(sop_model::FieldOverride {
            field: FieldRef::Header {
                field: sop_model::HeaderField::Hsf,
            },
            before: String::new(),
            after: "勾选".into(),
            basis: sop_model::Source {
                kind: sop_model::SourceKind::Engineer,
                reference: "工艺要求".into(),
                note: None,
            },
            revision: 1,
        });
    }
    chat.side.put_project(&project, &pages)?;
    let uri = |n| format!("/api/projects/{ID}/revisions/{n}/drafts/confirm");
    let request = |r: &Value| {
        post_json(
            &uri(r["revision"].as_u64().ok_or("缺少修订")?),
            &json!({"by":"工艺员", "sha256":r["sha256"]}),
        )
    };
    // 整表清空只有工序写入，不产生被移除各行的 qtyPage 写入。
    let third = chat.main.ok("page", json!({"pageId":"OP3"})).await?;
    chat.main
        .ok(
            "draft_operation",
            json!({
                "pageId":"OP3", "baseVersion":third["version"], "noNewMaterial":true,
                "rationale":"本站只检查前序紧固状态"
            }),
        )
        .await?;
    for (id, step) in [("OP2", "点胶水后拧紧螺钉"), ("OP3", "检查点胶和紧固状态")]
    {
        let p = chat.main.ok("page", json!({"pageId": id})).await?;
        chat.main
            .ok(
                "write_page",
                json!({
                    "pageId": id, "baseVersion": p["version"],
                    "cells": [{"target": {"kind":"text", "section":"steps", "index":0},
                        "value":step, "rationale":"按装配工序核实耗材"}]
                }),
            )
            .await?;
    }
    let r1 = chat.main.ok("generate", json!({})).await?;
    let original = chat.side.revision_bytes(ID, 1)?.1;
    // 工程师答复“无”与默认值相同。即使 XLSX 不变，旧版也不能一并确认新增的裁定。
    let ask = chat
        .main
        .ok("ask", json!({"question":"OP2 的静电防护要求？"}))
        .await?;
    chat.side.append_event(
        &chat.cid,
        None,
        &Actor::Engineer { name: None },
        EventBody::Answer {
            question_id: ask["questionId"].as_str().ok_or("缺少问题")?.into(),
            answer: sop_model::AnswerChoice::Other { text: "无".into() },
        },
    )?;
    let page = chat.main.ok("page", json!({"pageId":"OP2"})).await?;
    chat.main
        .ok(
            "write_page",
            json!({
                "pageId":"OP2", "baseVersion": page["version"],
                "cells": [{"target":{"kind":"header","field":"esd"},
                           "value":"未勾选","rationale":"按工程师裁定","answer":ask["questionId"]}]
            }),
        )
        .await?;
    assert!(chat.side.current_revision(ID)?.is_none());
    let r2 = chat.main.ok("generate", json!({})).await?;
    assert_eq!(r2["revision"], 2);
    assert_eq!(r2["sha256"], r1["sha256"]);
    assert_eq!(chat.main.ok("generate", json!({})).await?["revision"], 2);
    let checked = chat.main.ok("check", json!({})).await?;
    assert_eq!(checked["revision"], 2, "{checked}");
    assert_eq!(checked["total"], 0, "{checked}");
    chat.side.finish_turn(&chat.turn, TurnOutcome::Completed)?;
    let preview = send(
        &chat.main.app,
        get(&format!(
            "/api/projects/{ID}/revisions/2/drafts?sha256={}",
            r2["sha256"].as_str().ok_or("缺少摘要")?
        ))?,
    )
    .await?;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.json()?);
    let preview: sop_model::DraftWorkbookPreview = serde_json::from_value(preview.json()?)?;
    assert_eq!(
        preview
            .writes
            .iter()
            .map(|d| d.page_id.as_str())
            .collect::<Vec<_>>(),
        ["OP2", "OP2", "OP3", "OP3"]
    );
    let [second, third] = preview.materials.as_slice() else {
        return Err("预览必须包含两页完整物料表".into());
    };
    assert_eq!(second.page_id, "OP2");
    assert_eq!(second.rows, pages[0].materials);
    assert_eq!(third.page_id, "OP3");
    assert!(!pages[1].materials.is_empty() && third.rows.is_empty());
    let bad = json!({"by":"工艺员", "sha256":"旧摘要"});
    for stale in [request(&r1)?, post_json(&uri(2), &bad)?] {
        assert_eq!(
            send(&chat.main.app, stale).await?.status,
            StatusCode::CONFLICT
        );
    }
    assert_eq!(chat.side.page_drafts(ID, "OP2")?.len(), 2);
    assert_eq!(chat.side.page_drafts(ID, "OP3")?.len(), 2);

    let reply = send(&chat.main.app, request(&r2)?).await?;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json()?);
    let r3: Revision = serde_json::from_value(reply.json()?)?;
    assert_eq!((r3.number, r3.parent), (3, Some(2)));
    assert_ne!(r2["sha256"], r3.file.sha256);
    for n in [1, 2] {
        assert_eq!(chat.side.revision_bytes(ID, n)?.1, original);
    }
    assert_eq!(chat.side.gate(ID, 3)?.gate, sop_model::SignGate::Ready);
    for snapshot in &preview.materials {
        let id = &snapshot.page_id;
        assert!(chat.side.page_drafts(ID, id)?.is_empty());
        let p = chat.side.page(ID, id)?;
        assert_eq!(snapshot.rows, p.materials);
        assert!(
            p.overrides
                .iter()
                .any(|o| o.revision == 3 && o.basis.reference == "工艺员")
        );
    }
    assert_eq!(
        send(&chat.main.app, request(&r2)?).await?.status,
        StatusCode::CONFLICT
    );
    let history = chat.side.review(ID)?;
    assert_eq!(history.revisions.len(), 3);
    assert!(history.signatures.is_empty() && history.confirmations.is_empty());
    Ok(())
}

#[tokio::test]
async fn mcp_ask_mode_reads_but_does_not_write() -> TestResult {
    let chat = chat(ChatMode::Ask, Some(ID))?;
    assert!(
        chat.main
            .blocked("start_investigation", json!({}))
            .await?
            .contains("问答模式")
    );
    chat.main.ok("read_note", json!({})).await?;
    let denied = chat
        .main
        .blocked(
            "write_note",
            json!({"baseVersion": 0, "text": "草稿", "rationale": "只读模式"}),
        )
        .await?;
    assert!(denied.contains("问答模式"));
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
    assert!(
        chat.main
            .blocked("start_investigation", json!({}))
            .await?
            .contains("计划还没确认")
    );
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
async fn mcp_generate_reports_step_omission_and_rechecks_the_corrected_draft() -> TestResult {
    let chat = chat(ChatMode::Dispatch, Some(ID))?;
    let mut version = chat.main.ok("page", json!({"pageId":"OP2"})).await?["version"].clone();
    for (revision, step) in [(1, "核对间隙"), (2, "涂胶水后核对间隙")] {
        let written = chat
            .main
            .ok(
                "write_page",
                json!({
                    "pageId":"OP2", "baseVersion":version,
                    "cells":[{"target":{"kind":"text","section":"steps","index":1},
                        "value":step, "rationale":"按本页物料表核对操作",
                        "sources":[{"kind":"bom","reference":"工序二物料表第 3 行"}]}]
                }),
            )
            .await?;
        version = written["version"].clone();
        let generated = chat.main.ok("generate", json!({})).await?;
        assert_eq!(generated["revision"], revision);
        let checked = chat.main.ok("check", json!({})).await?;
        assert_eq!(checked["revision"], revision);
        assert_eq!(generated["check"], checked);
        assert_eq!(
            checked["problems"]
                .as_array()
                .ok_or("没有检查结果")?
                .iter()
                .any(|p| p
                    .as_str()
                    .is_some_and(|s| s.contains("agent-steps:OP2:C-003"))),
            revision == 1
        );
        let review = chat.main.ok("review", json!({"revision":revision})).await?;
        assert_eq!(review["sha256"], generated["sha256"]);
        assert_eq!(review["current"], true);
        assert_eq!(review["gate"], "draft");
    }
    Ok(())
}

#[tokio::test]
async fn mcp_generate_and_check_work_when_the_output_copy_fails() -> TestResult {
    let mut chat = chat(ChatMode::Dispatch, Some(ID))?;
    let folder = chat._dir.path().join("示例产品");
    fs::create_dir_all(&folder)?;
    // 「输出」被一份普通文件占着，修订复制不进去。
    fs::write(folder.join("输出"), "不是文件夹")?;
    chat.side.update_project_meta(
        ID,
        None,
        &Actor::Engineer { name: None },
        ProjectPatch {
            folder: Some(folder.to_string_lossy().into_owned()),
            ..ProjectPatch::default()
        },
    )?;
    let generated = chat.main.ok("generate", json!({})).await?;
    assert_eq!(generated["revision"], 1);
    assert!(
        generated["outputSkipped"]
            .as_str()
            .is_some_and(|r| r.contains("复审页下载")),
        "{generated}"
    );
    assert!(
        !generated
            .to_string()
            .contains(folder.to_string_lossy().as_ref())
    );
    let checked = chat
        .main
        .ok("check", json!({"operationIds": ["OP2"]}))
        .await?;
    assert_eq!(checked["revision"], 1, "{checked}");
    Ok(())
}

#[tokio::test]
async fn mcp_ledger_and_questions() -> TestResult {
    let chat = chat(ChatMode::Dispatch, Some(ID))?;
    let add = |title: &str| json!({"title": title, "doneWhen": "用量与 BOM 一致", "step": "draft", "operationIds": ["OP2"]});
    let first = chat.main.ok("add_task", add("补齐用量")).await?;
    let first = first["id"].as_str().ok_or("任务没有编号")?.to_owned();
    chat.main.ok("start_task", json!({"taskId": first})).await?;
    // 还没有修订也直接完成，Studio 不核验。
    let done = chat
        .main
        .ok("complete_task", json!({"taskId": first}))
        .await?;
    assert_eq!(done["state"], json!({"kind": "done"}));
    let checked = chat.main.ok("check", json!({})).await?;
    assert_eq!(checked["revision"], Value::Null, "{checked}");
    assert!(
        checked["note"]
            .as_str()
            .is_some_and(|note| note.contains("generate")),
        "{checked}"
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
    // 编号不分大小写，账本里存小写；待做的任务也能挂到提问上，先开始再等回答。
    let mut third = add("核对扭矩");
    third["dependsOn"] = json!([first.to_uppercase()]);
    let third = chat.main.ok("add_task", third).await?;
    assert_eq!(third["dependsOn"], json!([first]));
    let third = third["id"].as_str().ok_or("任务没有编号")?.to_owned();
    chat.main
        .ok(
            "ask",
            json!({"question": "扭矩按哪份标准？", "taskId": third.to_uppercase()}),
        )
        .await?;
    let waiting = chat
        .side
        .tasks(&chat.cid)?
        .into_iter()
        .find(|t| t.id == third)
        .map(|t| t.state);
    assert_eq!(
        waiting,
        Some(TaskState::AwaitingAnswer {
            question_id: "q2".into()
        })
    );
    // 没有导入记录的项目里没有可裁定的待核项，拒绝时说明 findings 该怎么填。
    let unknown = chat
        .main
        .blocked(
            "ask",
            json!({"question": "第 3 行按哪个实例？", "findings": ["bom:3:count"]}),
        )
        .await?;
    assert!(unknown.contains("findings 留空"), "{unknown}");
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
    let reason = chat
        .main
        .blocked("view_image", json!({"path":"media/a.png"}))
        .await?;
    assert!(reason.contains("人工核图"), "{reason}");
    Ok(())
}

/// 最小的 XLSX：表名「页 」末尾带空格；第 2 行是页头字样（B2「有」、C2「无」、F2:G2 合并写「有」），
/// 第 3～81、85～94 行 A 列有字，读第一段到第 81 行、下一段从第 85 行起。
/// 绘图层：第 1 行（首个非空行之前）一个按样式着色的框；第 2 行三个选项形状（RGB 实心、空心、
/// 主题色实心，锚在合并区右半格）和一个隐藏的兼容形状；第 83 行（两段之间的空行）一个带字的框；第 96 行
/// （表尾之后）一张图。旧式绘图在第 2 行有一勾一空两个表单勾选框。
fn drawn_workbook() -> Result<Vec<u8>, Box<dyn Error>> {
    use std::io::{Cursor, Write};
    use zip::{ZipWriter, write::SimpleFileOptions};
    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let text = |at: &str, t: &str| format!(r#"<c r="{at}" t="inlineStr"><is><t>{t}</t></is></c>"#);
    let header = format!(
        r#"<row r="2">{}{}{}{}</row>"#,
        text("A2", "页头"),
        text("B2", " 有"),
        text("C2", " 无"),
        text("F2", "有")
    );
    let rows: String = std::iter::once(header)
        .chain((3..=81).chain(85..=94).map(|r| {
            format!(
                r#"<row r="{r}">{}</row>"#,
                text(&format!("A{r}"), &format!("第{r}行"))
            )
        }))
        .collect();
    let anchor = |col: u32, row: u32, body: &str| {
        format!(
            "<xdr:twoCellAnchor><xdr:from><xdr:col>{col}</xdr:col><xdr:colOff>0</xdr:colOff>\
             <xdr:row>{row}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to>\
             <xdr:col>{col}</xdr:col><xdr:colOff>9525</xdr:colOff><xdr:row>{row}</xdr:row>\
             <xdr:rowOff>9525</xdr:rowOff></xdr:to>{body}<xdr:clientData/></xdr:twoCellAnchor>"
        )
    };
    // 形状：cNvPr 的属性、spPr 里的填充、spPr 之后的样式和文字。
    let sp = |props: &str, fill: &str, tail: &str| {
        format!(
            r#"<xdr:sp><xdr:nvSpPr><xdr:cNvPr {props}/><xdr:cNvSpPr/></xdr:nvSpPr><xdr:spPr><a:prstGeom prst="roundRect"><a:avLst/></a:prstGeom>{fill}</xdr:spPr>{tail}</xdr:sp>"#
        )
    };
    let solid = |color: &str| format!("<a:solidFill>{color}</a:solidFill>");
    let drawing = [
        anchor(
            1,
            0,
            &sp(
                r#"id="1" name="框 1""#,
                "",
                r#"<xdr:style><a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef></xdr:style>"#,
            ),
        ),
        anchor(
            1,
            1,
            &sp(
                r#"id="2" name="选项 2""#,
                &solid(r#"<a:srgbClr val="000000"/>"#),
                "",
            ),
        ),
        anchor(2, 1, &sp(r#"id="3" name="选项 3""#, "<a:noFill/>", "")),
        anchor(
            6,
            1,
            &sp(
                r#"id="4" name="选项 4""#,
                &solid(r#"<a:schemeClr val="tx1"/>"#),
                "",
            ),
        ),
        anchor(6, 1, &sp(r#"id="5" name="Check Box 1" hidden="1""#, "<a:noFill/>", "")),
        anchor(
            1,
            82,
            &sp(
                r#"id="6" name="框 6""#,
                "<a:noFill/>",
                "<xdr:txBody><a:p><a:r><a:t>间隙</a:t></a:r></a:p></xdr:txBody>",
            ),
        ),
        anchor(
            1,
            95,
            r#"<xdr:pic><xdr:nvPicPr><xdr:cNvPr id="9" name="图片 9"/><xdr:cNvPicPr/></xdr:nvPicPr><xdr:blipFill><a:blip r:embed="rId1"/></xdr:blipFill><xdr:spPr/></xdr:pic>"#,
        ),
    ]
    .concat();
    let drawing = format!(
        r#"<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="{REL}">{drawing}</xdr:wsDr>"#
    );
    let checkbox = |col: u32, text: &str, checked: &str| {
        format!(
            r#"<v:shape><v:textbox><div><font>{text}</font></div></v:textbox><x:ClientData ObjectType="Checkbox"><x:Anchor>{col}, 0, 1, 0, {}, 0, 2, 0</x:Anchor>{checked}</x:ClientData></v:shape>"#,
            col + 1
        )
    };
    let vml = format!(
        r#"<xml xmlns:v="urn:schemas-microsoft-com:vml" xmlns:x="urn:schemas-microsoft-com:office:excel">{}{}</xml>"#,
        checkbox(3, "是", "<x:Checked>1</x:Checked>"),
        checkbox(4, "否", ""),
    );
    let parts = [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="vml" ContentType="application/vnd.openxmlformats-officedocument.vmlDrawing"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/drawings/drawing1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/></Types>"#.to_owned(),
        ),
        (
            "_rels/.rels",
            format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
        ),
        (
            "xl/workbook.xml",
            format!(r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="{REL}"><sheets><sheet name="页 " sheetId="1" r:id="rId1"/></sheets></workbook>"#),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
        ),
        (
            "xl/worksheets/sheet1.xml",
            format!(r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="{REL}"><sheetData>{rows}</sheetData><mergeCells count="1"><mergeCell ref="F2:G2"/></mergeCells><drawing r:id="rId1"/><legacyDrawing r:id="rId2"/></worksheet>"#),
        ),
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/drawing" Target="../drawings/drawing1.xml"/><Relationship Id="rId2" Type="{REL}/vmlDrawing" Target="../drawings/vmlDrawing1.vml"/></Relationships>"#),
        ),
        ("xl/drawings/drawing1.xml", drawing),
        ("xl/drawings/vmlDrawing1.vml", vml),
    ];
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in parts {
        zip.start_file(name, SimpleFileOptions::default())?;
        zip.write_all(body.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}

#[tokio::test]
async fn mcp_updates_one_project_note_without_touching_workbooks() -> TestResult {
    let chat = chat(ChatMode::Dispatch, Some(ID))?;
    let main = &chat.main;
    let empty = main.ok("read_note", json!({})).await?;
    assert_eq!(empty["version"], 0);
    let initial = "工序二：支架用量待核。\n";
    let create = json!({"baseVersion":0, "text":initial, "rationale":"整理工序二交接项"});
    let first = main.ok("write_note", create.clone()).await?;
    assert_eq!(first["version"], 1);
    let snapshot = main.ok("read_note", json!({})).await?;
    assert_eq!(snapshot["text"], initial);
    assert_eq!(snapshot["turnId"], chat.turn);
    let changed = "工序二：支架用量见 BOM。\n后续：核对配图。\n";
    let second = main
        .ok(
            "write_note",
            json!({
                "baseVersion":snapshot["version"], "text":changed, "rationale":"补充核图交接项"
            }),
        )
        .await?;
    assert_eq!(second["version"], 2);
    main.blocked("write_note", create).await?;
    main.blocked(
        "write_note",
        json!({
            "baseVersion":2, "path":"media/a.png", "text":"替换", "rationale":"不应允许路径"
        }),
    )
    .await?;
    assert_eq!(main.ok("read_note", json!({})).await?["text"], changed);
    let basis = "按工程师补充的 BOM 第三行纠正依据";
    let mut correction = json!({"baseVersion":2, "text":changed, "rationale":basis});
    let corrected = main.ok("write_note", correction.clone()).await?;
    assert_eq!(corrected["version"], 3);
    assert_eq!(corrected["path"], second["path"]);
    assert_eq!(main.ok("read_note", json!({})).await?["rationale"], basis);
    main.blocked("write_note", correction.clone()).await?;
    correction["baseVersion"] = json!(3);
    assert_eq!(main.ok("write_note", correction).await?, corrected);
    for (entry, bytes) in [(&first, initial.as_bytes()), (&second, changed.as_bytes())] {
        let sha = sha256_hex(bytes);
        assert_eq!(entry["sha256"], sha);
        let path = entry["path"].as_str().ok_or("缺少草稿路径")?;
        assert_eq!(path, format!("agent-notes/{sha}.txt"));
        let file = send(&main.app, get(&format!("/api/projects/{ID}/files/{path}"))?).await?;
        assert_eq!(file.status, StatusCode::OK);
        assert_eq!(file.body, bytes);
    }
    assert_eq!(
        fs::read(chat.side.project_file(ID, "media/a.png")?)?,
        b"panel-image"
    );
    assert!(chat.side.revisions(ID)?.is_empty());
    Ok(())
}

/// 工程师选好文件夹，主 Agent 从清单发现工艺说明，不需要工程师再给路径。
#[tokio::test]
async fn mcp_reads_the_selected_folder_note_with_line_references() -> TestResult {
    let mut chat = chat(ChatMode::Ask, None)?;
    let folder = stocked(chat._dir.path(), "新产品")?;
    fs::create_dir(folder.join("补充"))?;
    let note = "\u{feff}# 装配要求\r\n\r\nA02：支架朝向以定位孔为准。\r\n";
    fs::write(folder.join("补充/工艺说明.md"), note)?;
    let pid = chat.side.open_folder(&folder.to_string_lossy())?.id;
    chat.side.update_conversation(
        &chat.cid,
        ConversationUpdate {
            project_id: Some(pid),
            ..ConversationUpdate::default()
        },
    )?;
    let inventory = chat.main.ok("files", json!({})).await?;
    let item = inventory["files"]["items"]
        .as_array()
        .ok_or("没有文件清单")?
        .iter()
        .find(|f| f["path"] == "补充/工艺说明.md")
        .ok_or("没有工艺说明")?;
    let read = chat
        .main
        .ok("read_text", json!({"path": item["path"]}))
        .await?;
    assert_eq!(read["path"], item["path"]);
    assert_eq!(read["sha256"], sop_store::sha256_hex(note.as_bytes()));
    assert_eq!(read["lines"][0]["text"], "# 装配要求");
    assert_eq!(
        read["lines"][2],
        json!({"line": 3, "text": "A02：支架朝向以定位孔为准。"})
    );
    Ok(())
}

/// 原件表格里的形状、图片和表单勾选框按锚点行归到各段，首行之前、两段之间和表尾之后的
/// 对象都不漏；选项的着色与勾选状态都读得出，隐藏的兼容形状不列。
#[tokio::test]
async fn mcp_read_sheet_lists_drawn_options_and_checkboxes_by_row() -> TestResult {
    let mut chat = chat(ChatMode::Dispatch, None)?;
    let folder = stocked(chat._dir.path(), "新产品")?;
    fs::write(folder.join("成品.xlsx"), drawn_workbook()?)?;
    let pid = chat.side.open_folder(&folder.to_string_lossy())?.id;
    chat.side.update_conversation(
        &chat.cid,
        ConversationUpdate {
            project_id: Some(pid),
            ..ConversationUpdate::default()
        },
    )?;
    let read = |offset: u32| json!({"path": "成品.xlsx", "sheet": "页", "offset": offset});
    // 表名末尾的空格丢了也能读到这张表。
    let first = chat.main.ok("read_sheet", read(0)).await?;
    assert_eq!(first["sheet"], "页 ", "{first}");
    assert_eq!(first["next"], 80, "{first}");
    let shape = |cell: &str, name: &str, filled: Value, fill: Value| json!({"cell": cell, "to": cell, "name": name, "kind": "shape", "preset": "roundRect", "filled": filled, "fill": fill});
    let with_text = |mut item: Value, text: &str| {
        item["cellText"] = json!(text);
        item
    };
    let mut gap = shape("B83", "框 6", json!(false), Value::Null);
    gap["text"] = json!("间隙");
    assert_eq!(
        first["shapes"],
        json!([
            shape("B1", "框 1", json!(true), Value::Null),
            with_text(shape("B2", "选项 2", json!(true), json!("000000")), "有"),
            with_text(shape("C2", "选项 3", json!(false), Value::Null), "无"),
            {"cell": "D2", "kind": "checkbox", "checked": true, "text": "是"},
            {"cell": "E2", "kind": "checkbox", "checked": false, "text": "否"},
            with_text(shape("G2", "选项 4", json!(true), Value::Null), "有"),
            gap,
        ])
    );
    assert!(first.get("shapesError").is_none(), "{first}");
    let rest = chat.main.ok("read_sheet", read(80)).await?;
    assert_eq!(rest["rows"][0]["row"], 85, "{rest}");
    assert_eq!(
        rest["shapes"],
        json!([{"cell": "B96", "to": "B96", "name": "图片 9", "kind": "picture"}])
    );
    Ok(())
}

#[tokio::test]
async fn mcp_files_distinguishes_standards_with_logos_from_mixed_workbooks() -> TestResult {
    let mut chat = chat(ChatMode::Dispatch, None)?;
    let folder = chat._dir.path().join("测试标准");
    fs::create_dir(&folder)?;
    for mixed in [false, true] {
        let mut sheets = vec![("参数", None)];
        if mixed {
            sheets.push(("作业页", None));
        }
        let mut pkg = sop_writer::Package::from_bytes(&finished::mixed_reference(&sheets)?)?;
        let path = "xl/worksheets/sheet10.xml";
        let xml=pkg.text(path)?.replace("</sheetData>",r#"<row r="13"><c r="C13" t="inlineStr"><is><t>岗位名称</t></is></c><c r="D13" t="inlineStr"><is><t>标准工艺</t></is></c></row></sheetData>"#);
        pkg.set(path, xml.into_bytes());
        fs::write(
            folder.join(if mixed { "混合.xlsx" } else { "标准.xlsx" }),
            pkg.to_bytes()?,
        )?;
    }
    let pid = chat.side.open_folder(&folder.to_string_lossy())?.id;
    chat.side.update_conversation(
        &chat.cid,
        ConversationUpdate {
            project_id: Some(pid),
            ..ConversationUpdate::default()
        },
    )?;
    let files = chat.main.ok("files", json!({})).await?;
    let items = files["files"]["items"].as_array().ok_or("files")?;
    assert_eq!(items.len(), 2);
    for item in items {
        assert_eq!(
            item["recognized"]
                .as_array()
                .ok_or("roles")?
                .contains(&json!("finishedSop")),
            item["path"] == "混合.xlsx",
            "{item}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn mcp_process_documents_keep_merged_sources_versions_and_flow_direction() -> TestResult {
    use sop_writer::Package;
    let mut book = Package::from_bytes(&drawn_workbook()?)?;
    let workbook = "xl/workbook.xml";
    book.set(
        workbook,
        book.text(workbook)?.replace("页 ", "封面 ").into_bytes(),
    );
    let data = "xl/worksheets/sheet1.xml";
    let cell =
        |at: &str, text: &str| format!(r#"<c r="{at}" t="inlineStr"><is><t>{text}</t></is></c>"#);
    let row = |n: u32, c: &str, e: &str| {
        format!(
            r#"<row r="{n}">{}{}</row>"#,
            cell(&format!("C{n}"), c),
            cell(&format!("E{n}"), e)
        )
    };
    let mut rows = [
        row(1, "版 本：", "V2.03"),
        row(2, "岗位名称", "标准工艺"),
        row(3, "紧固支架", "M4×8 初紧"),
        row(4, "", "M4*8 复紧"),
        row(5, "", "M4*8 检验"),
    ]
    .concat();
    for i in 6..140 {
        rows.push_str(&row(i, "分页", &"资料".repeat(100)));
    }
    rows.push_str(&row(140, "支架", "M5×10"));
    rows.push_str(&row(141, "版本", "修订内容"));
    book.set(data, format!(r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheetData>{rows}</sheetData><mergeCells count="1"><mergeCell ref="C3:D4"/></mergeCells><drawing r:id="rId1"/></worksheet>"#).into_bytes());
    let drawing = "xl/drawings/drawing1.xml";
    let edge = |id: u32, ends: &str, arrow: &str| {
        format!(
            r#"<xdr:cxnSp><xdr:nvCxnSpPr><xdr:cNvPr id="{id}"/><xdr:cNvCxnSpPr>{ends}</xdr:cNvCxnSpPr></xdr:nvCxnSpPr><xdr:spPr><a:ln>{arrow}</a:ln></xdr:spPr></xdr:cxnSp>"#
        )
    };
    let ends = r#"<a:stCxn id="2"/><a:endCxn id="6"/>"#;
    let group = format!(
        r#"<xdr:twoCellAnchor><xdr:grpSp>{}{}{}{}</xdr:grpSp></xdr:twoCellAnchor></xdr:wsDr>"#,
        edge(11, ends, r#"<a:tailEnd type="arrow"/>"#),
        edge(12, ends, r#"<a:headEnd type="triangle"/>"#),
        edge(13, ends, ""),
        edge(14, r#"<a:stCxn id="2"/>"#, r#"<a:tailEnd type="arrow"/>"#)
    );
    book.set(
        drawing,
        book.text(drawing)?
            .replace("</xdr:wsDr>", &group)
            .into_bytes(),
    );
    let bytes = book.to_bytes()?;
    let member = "资料/工艺_V2.01.XLSX";
    let mut zip = Package::new();
    zip.set(member, bytes.clone());
    book.set(data, book.text(data)?.replace("V2.03", "A").into_bytes());
    zip.set("另一个目录/工艺_V2.01.xlsx", book.to_bytes()?);
    zip.set("~$临时.xlsx", b"not a workbook".to_vec());
    for i in 0..15 {
        zip.set(format!("附件/{i}.xlsx"), drawn_workbook()?);
    }
    let archive = zip.to_bytes()?;
    let mut chat = chat(ChatMode::Dispatch, None)?;
    let folder = chat._dir.path().join("工艺资料");
    fs::create_dir_all(folder.join(sop_store::OUTPUT_DIR))?;
    fs::write(folder.join("资料.zip"), &archive)?;
    fs::write(folder.join("表.xlsx"), &bytes)?;
    fs::write(folder.join(sop_store::OUTPUT_DIR).join("草稿.xlsx"), &bytes)?;
    let pid = chat.side.open_folder(&folder.to_string_lossy())?.id;
    chat.side.update_conversation(
        &chat.cid,
        ConversationUpdate {
            project_id: Some(pid),
            ..ConversationUpdate::default()
        },
    )?;
    let main = &chat.main;
    let list = main.ok("process_standards", json!({})).await?;
    assert_eq!(list["total"], 2);
    let source = list["items"]
        .as_array()
        .ok_or("items")?
        .iter()
        .find(|v| v["path"] == "资料.zip")
        .ok_or("压缩包")?;
    assert_eq!(source["books"].as_array().map(Vec::len), Some(16));
    assert_eq!(source["booksNext"], 16);
    let rest = main
        .ok(
            "process_standards",
            json!({"path":"资料.zip","bookOffset":source["booksNext"],"sha256":source["sha256"]}),
        )
        .await?;
    assert_eq!(rest["items"][0]["books"][0]["member"], "附件/14.xlsx");
    assert!(rest["items"][0]["booksNext"].is_null());
    let summary = &source["books"][0];
    assert_eq!(summary["member"], member);
    assert_eq!(summary["kinds"], json!(["parameters"]));
    assert_eq!(summary["document"]["versionMismatch"], true);
    assert_eq!(summary["document"]["version"]["cell"], "E1");
    assert_eq!(
        source["books"][1]["document"]["version"],
        json!({"cell":"E1","text":"A"})
    );
    let args = json!({"path":"资料.zip","member":member,"sha256":source["sha256"],"sheet":"封面"});
    let mut query = args.clone();
    query["query"] = json!("支架 M4x8");
    let result = main.ok("process_search", query.clone()).await?;
    assert_eq!(result["total"], 2, "{result}");
    assert_eq!(result["memberSha256"], sop_store::sha256_hex(&bytes));
    assert_eq!(
        result["items"][1]["cells"][0],
        json!({"cell":"C3","text":"紧固支架","range":"C3:D4"})
    );
    assert_eq!(result["items"][1]["cells"][1]["text"], "M4*8 复紧");
    let mut proof = args.clone();
    proof["cell"] = json!("D4");
    let evidence = main.ok("process_evidence", proof).await?;
    assert_eq!(evidence["source"]["cell"], "C3");
    assert_eq!(evidence["sheet"], "封面 ");
    assert_eq!(evidence["items"][2]["row"], 5);
    let chart = main.ok("process_flow", args).await?;
    assert_eq!(chart["nodes"], 5);
    assert_eq!(chart["connectors"], 4);
    assert_eq!(chart["unresolved"], 2);
    assert_eq!(chart["items"][5]["from"], "2");
    assert_eq!(chart["items"][6]["from"], "6");
    assert_eq!(chart["items"][7]["unresolved"], "directionUnknown");
    assert_eq!(chart["items"][8]["unresolved"], "unbound");
    let mut offset = 0;
    loop {
        let page=main.ok("process_search",json!({"path":"表.xlsx","sha256":result["memberSha256"],"query":"分页","offset":offset})).await?;
        assert_eq!(page["items"][0]["row"], 6 + offset);
        offset += page["items"].as_array().ok_or("items")?.len();
        if page["next"].is_null() {
            break;
        }
        assert_eq!(page["next"], offset);
    }
    assert_eq!(offset, 134);
    main.blocked("process_standards", json!({"path":"../表.xlsx"}))
        .await?;
    main.blocked("process_standards", json!({"path":"输出/草稿.xlsx"}))
        .await?;
    let mut wrong = query.clone();
    wrong["member"] = json!("工艺_V2.01.xlsx");
    main.blocked("process_search", wrong).await?;
    assert_eq!(fs::read(folder.join("资料.zip"))?, archive);
    fs::write(folder.join("资料.zip"), b"changed")?;
    assert!(
        main.blocked("process_search", query)
            .await?
            .contains("原件已变化")
    );
    Ok(())
}

#[tokio::test]
async fn mcp_agent_opens_a_folder_and_lists_its_files_from_an_offset() -> TestResult {
    let chat = chat(ChatMode::Dispatch, None)?;
    let folder = chat._dir.path().join("新产品");
    fs::create_dir_all(&folder)?;
    for n in 0..300 {
        fs::write(folder.join(format!("说明-{n:04}.txt")), "随资料附的说明")?;
    }

    // 路径要来自工程师的消息，Agent 不能自己选。
    let guessed = chat
        .main
        .blocked("open_folder", json!({"path": folder}))
        .await?;
    assert!(guessed.contains("照抄工程师"), "{guessed}");
    assert!(chat.side.projects()?.iter().all(|p| p.folder.is_none()));
    chat.side.append_event(
        &chat.cid,
        Some(&chat.turn),
        &Actor::Engineer { name: None },
        EventBody::Steer {
            message: UserMessage {
                text: format!("项目放在 {}", folder.display()),
                mentions: Vec::new(),
                focus: None,
                attachments: Vec::new(),
            },
        },
    )?;
    let opened = chat.main.ok("open_folder", json!({"path": folder})).await?;
    let pid = opened["projectId"].as_str().ok_or("没有项目编号")?;
    assert_eq!(opened["project"]["name"], "新产品");
    assert_eq!(opened["import"]["kind"], "waiting");
    assert_eq!(
        chat.side.conversation(&chat.cid)?.project_id.as_deref(),
        Some(pid)
    );
    // 按字节分页；按 next 续查能列全，offset 从中间接着列。
    let first = &opened["files"];
    assert_eq!(first["total"], 300);
    let mut listed = first["items"].as_array().map_or(0, Vec::len);
    let mut next = first["next"].as_u64();
    while let Some(offset) = next {
        let page = chat.main.ok("files", json!({"offset": offset})).await?;
        listed += page["files"]["items"].as_array().map_or(0, Vec::len);
        next = page["files"]["next"].as_u64();
    }
    assert_eq!(listed, 300);
    let rest = chat.main.ok("files", json!({"offset": 120})).await?;
    assert_eq!(rest["files"]["items"][0]["path"], "说明-0120.txt");

    // Agent 读原件表格、指认用处；工程师指认过的不能改。GBK 编码的 CSV 也能读。
    // 「料号,名称 / 空行 / P-1,支架」的 GBK 字节；行号按物理行算，空行也占一行。
    let gbk = b"\xc1\xcf\xba\xc5,\xc3\xfb\xb3\xc6\n\nP-1,\xd6\xa7\xbc\xdc\n";
    fs::write(folder.join("物料.csv"), gbk)?;
    let sheet = chat
        .main
        .ok(
            "read_sheet",
            json!({"path": "物料.csv", "sheet": "（内容）"}),
        )
        .await?;
    assert_eq!(
        sheet["rows"][1],
        json!({"row": 3, "cells": [["A", "P-1"], ["B", "支架"]]})
    );
    assert_eq!(sheet["total"], 2);
    assert!(sheet["sha256"].is_string(), "{sheet}");
    let not_table = chat
        .main
        .blocked("read_sheet", json!({"path": "说明-0001.txt"}))
        .await?;
    assert!(not_table.contains("不是工作簿或 CSV"), "{not_table}");
    let assigned = chat
        .main
        .ok("set_file_role", json!({"path": "物料.csv", "role": "bom"}))
        .await?;
    let file = assigned["files"]["items"]
        .as_array()
        .and_then(|items| items.iter().find(|f| f["path"] == "物料.csv"))
        .ok_or("没列出物料.csv")?;
    assert_eq!(file["assigned"], "bom");
    let engineer = format!("/api/projects/{pid}/folder/roles");
    send(
        &chat.main.app,
        put_json(
            &engineer,
            &json!({"path": "说明-0000.txt", "role": "route"}),
        )?,
    )
    .await?;
    let refused = chat
        .main
        .blocked(
            "set_file_role",
            json!({"path": "说明-0000.txt", "role": null}),
        )
        .await?;
    assert!(refused.contains("工程师指认过"), "{refused}");
    // 文件改过后工程师的指认失效，Agent 可以重新指认。
    fs::write(folder.join("说明-0000.txt"), "改过的说明")?;
    let reassigned = chat
        .main
        .ok(
            "set_file_role",
            json!({"path": "说明-0000.txt", "role": "bom"}),
        )
        .await?;
    let file = reassigned["files"]["items"]
        .as_array()
        .and_then(|items| items.iter().find(|f| f["path"] == "说明-0000.txt"))
        .ok_or("没列出说明-0000.txt")?;
    assert_eq!(file["assigned"], "bom");

    let updated = chat
        .main
        .ok("update_project", json!({"model": "N-2"}))
        .await?;
    assert_eq!(updated["model"], "N-2");
    assert_eq!(chat.side.project(pid)?.model, "N-2");
    Ok(())
}

#[tokio::test]
#[ignore = "需要公开 cylinder_twice STEP 和固定版 SolidCraft CLI：SOP_PUBLIC_STEP 与 SOP_SOLIDCRAFT"]
async fn mcp_investigation_keeps_material_proposal_when_route_arrives() -> TestResult {
    let (dir, store) = seeded()?;
    let (folder, solidcraft) = stage_public_step(dir.path())?;
    sample::assert_solidcraft_pin(&solidcraft)?;
    fs::write(folder.join("bom.xlsx"), bom_xlsx()?)?;
    let state = AppState::new(store, None, Some(solidcraft))?;
    let app = state.router();
    let (pid, waiting) = open_and_import(&app, &folder).await?;
    assert_eq!(waiting["import"]["missing"], json!(["route"]));
    let chat = chat_in(dir, state, ChatMode::Dispatch, Some(&pid))?;
    let main = &chat.main;
    assert_eq!(send(&app, get("/api/imports")?).await?.json()?, json!([]));

    let started = main.ok("start_investigation", json!({})).await?;
    let job = started["jobId"].as_str().ok_or("没有调查作业号")?;
    wait_for_import(&app, &pid, job).await?;
    let project = main.ok("project", json!({})).await?;
    assert_eq!(project["investigationReady"], true, "{project}");
    assert_eq!(project["imported"], false);
    assert_eq!(project["operations"]["items"], json!([]));
    let files = main.ok("files", json!({})).await?;
    assert_eq!(files["investigationReady"], true, "{files}");
    assert_eq!(files["import"]["kind"], "waiting");
    assert_eq!(files["import"]["missing"], json!(["route"]));

    let bom = main.ok("bom", json!({})).await?;
    let line = &bom["bom"]["items"][0];
    assert_eq!(line["row"], 2);
    assert_eq!(line["candidates"], json!([]));
    let tree = main.ok("cad_tree", json!({"parent":"2"})).await?;
    assert_eq!(tree["total"], 2);
    let placements = main
        .ok(
            "cad_placements",
            json!({"definitionId":tree["items"][0]["definitionId"]}),
        )
        .await?;
    assert_eq!(placements["distinctPlacements"], 2);
    assert_eq!(placements["stepSha256"], tree["stepSha256"]);
    let occurrences = &placements["items"][1]["occurrences"];
    assert_eq!(occurrences, &json!(["2/5"]));
    let proposed = main
        .ok(
            "propose_material",
            json!({
                "bomRow":line["row"], "stepSha256":tree["stepSha256"],
                "occurrences":occurrences, "reason":"横向圆柱，待核实安装位置"
            }),
        )
        .await?;
    assert_eq!(proposed["status"], "draft");
    let proposal = &proposed["materialProposal"];
    assert_eq!(&proposal["occurrences"], occurrences);
    assert_eq!(
        &main.ok("bom", json!({})).await?["bom"]["items"][0]["materialProposal"],
        proposal
    );
    main.blocked("generate", json!({})).await?;
    let pages = format!("/api/projects/{pid}/pages");
    assert_eq!(send(&app, get(&pages)?).await?.json()?, json!([]));
    assert!(chat.side.latest_revision(&pid)?.is_none());

    fs::write(folder.join("路线.csv"), ROUTE)?;
    let files = main.ok("files", json!({})).await?;
    assert_eq!(files["import"]["kind"], "running", "{files}");
    let job = files["import"]["jobId"].as_str().ok_or("没有导入作业号")?;
    wait_for_import(&app, &pid, job).await?;
    let files = main.ok("files", json!({})).await?;
    assert_eq!(files["import"]["kind"], "imported", "{files}");
    assert_eq!(files["investigationReady"], false);
    let project = main.ok("project", json!({})).await?;
    assert_eq!(project["imported"], true, "{project}");
    assert_eq!(project["investigationReady"], false);
    assert_eq!(project["operations"]["total"], 2);
    let operations = &project["operations"]["items"];
    for (index, code) in ["A01", "A02"].into_iter().enumerate() {
        assert_eq!(operations[index]["code"], code);
        assert!(operations[index]["pages"][0]["pageId"].is_string());
    }
    let bom = main.ok("bom", json!({})).await?;
    assert_eq!(&bom["bom"]["items"][0]["materialProposal"], proposal);
    Ok(())
}

#[tokio::test]
async fn mcp_bom_traces_an_exact_instance_and_keeps_competing_rows_visible() -> TestResult {
    let (dir, store) = seeded()?;
    let folder = stocked(dir.path(), "装配核对")?;
    fs::write(
        folder.join("bom.xlsx"),
        sample::bom_xlsx_rows(
            &[
                ["FAST-A", "1", "内六角螺钉\\M6×20", "1", "PC"],
                ["FAST-B", "2", "内六角螺钉\\M6×20", "1", "PC"],
                ["FAST-C", "3", "内六角螺钉\\M6×200", "1", "PC"],
            ],
            None,
        )?,
    )?;
    let mut tree = assembly();
    tree[0]["components"][0]["children"] = json!([
        {"id":2,"component":90,"name":"内六角螺钉_M６x２０:1"},
        {"id":20,"component":90,"name":"内六角螺钉_M６x２０:2"}
    ]);
    tree[0]["components"][1]["name"] = json!("内六角螺钉_M６x２０");
    fs::write(folder.join("实例.json"), serde_json::to_vec(&tree)?)?;
    let state = AppState::new(store, None, None)?;
    let (pid, status) = open_and_import(&state.router(), &folder).await?;
    assert_eq!(status["import"]["kind"], "imported", "{status}");
    let chat = chat_in(dir, state, ChatMode::Ask, Some(&pid))?;
    let main = &chat.main;
    let all = main.ok("bom", json!({"occurrence":"2"})).await?;
    assert_eq!(all["bom"]["total"], 2, "{all}");
    let single = main
        .ok("bom", json!({"occurrence":"2","query":"FAST-A"}))
        .await?;
    assert_eq!(single["bom"]["total"], 1);
    let row = &single["bom"]["items"][0];
    let candidates = row["candidates"].as_array().ok_or("缺少候选")?;
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0]["occurrenceId"], "2");
    assert_eq!(candidates[0]["basis"]["kind"], "name");
    assert_eq!(candidates[0]["contested"], true);
    assert!(row["materialProposal"].is_null());
    let missing = main.ok("bom", json!({"occurrence":"2/1"})).await?;
    assert_eq!(missing["bom"]["total"], 0);
    main.blocked("bom", json!({"occurrence":"../2"})).await?;
    Ok(())
}

#[tokio::test]
async fn mcp_files_imports_only_for_a_main_agent_that_may_write() -> TestResult {
    let mut chat = chat(ChatMode::Plan, None)?;
    let folder = stocked(chat._dir.path(), "新产品")?;
    let pid = chat.side.open_folder(&folder.to_string_lossy())?.id;
    chat.side.update_conversation(
        &chat.cid,
        ConversationUpdate {
            project_id: Some(pid.clone()),
            ..ConversationUpdate::default()
        },
    )?;
    let idle = json!({"kind": "waiting", "missing": [], "duplicated": [], "ambiguous": []});

    let unapproved = chat.main.ok("files", json!({})).await?;
    assert_eq!(unapproved["import"], idle, "计划没确认时不导入");
    assert!(unapproved["note"].is_string(), "{unapproved}");

    let task = json!({"title": "导入资料", "doneWhen": "有导入记录", "step": "import"});
    let task = chat.main.ok("add_task", task).await?;
    let task = task["id"].as_str().ok_or("任务没有编号")?.to_owned();
    chat.main
        .ok("propose_plan", json!({"taskIds": [task]}))
        .await?;
    chat.side.append_event(
        &chat.cid,
        Some(&chat.turn),
        &Actor::Engineer { name: None },
        EventBody::PlanApproved,
    )?;
    let reviewer = chat.seat(
        "sub-1",
        chat.sub(SubAgentScope::Review {
            operation_ids: vec!["A01".into()],
        }),
    )?;
    assert_eq!(
        reviewer.ok("files", json!({})).await?["import"],
        idle,
        "子 Agent 读取不导入"
    );
    let jobs = send(&chat.main.app, get("/api/imports")?).await?.json()?;
    assert_eq!(jobs, json!([]));
    assert!(chat.side.project(&pid)?.route.is_empty());

    let mut approved = chat.main.ok("files", json!({})).await?;
    assert_eq!(approved["import"]["kind"], "running", "{approved}");
    assert!(approved.get("note").is_none());
    for _ in 0..500 {
        if approved["import"]["kind"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        approved = chat.main.ok("files", json!({})).await?;
    }
    assert_eq!(approved["import"]["kind"], "imported", "{approved}");

    // 刚导入的项目起草缺项很多：check 每次列 10 条，next 和 offset 接着列。
    let checked = chat.main.ok("check", json!({})).await?;
    let total = usize::try_from(checked["total"].as_u64().ok_or("没有总数")?)?;
    assert!(total > 10, "{checked}");
    let listed = |v: &Value| v["problems"].as_array().map_or(0, Vec::len);
    assert_eq!(listed(&checked), 10, "{checked}");
    assert_eq!(checked["next"], 10, "{checked}");
    let rest = chat.main.ok("check", json!({"offset": 10})).await?;
    assert_eq!(listed(&rest), (total - 10).min(10), "{rest}");
    assert_eq!(rest["offset"], 10);
    let first = checked["problems"].as_array().ok_or("没有问题列表")?;
    assert!(
        rest["problems"]
            .as_array()
            .ok_or("没有问题列表")?
            .iter()
            .all(|p| !first.contains(p)),
        "{rest}"
    );
    Ok(())
}

#[tokio::test]
async fn agent_replies_to_comments_and_open_ones_block_signing() -> TestResult {
    let chat = chat(ChatMode::Dispatch, Some(ID))?;
    let app = chat.state.router();
    let pinned = send(
        &app,
        post_json(
            &format!("/api/projects/{ID}/comments"),
            &json!({
                "pageId": "OP2",
                "target": {"kind": "field", "field": qty_target()?},
                "text": "M-002 用量按 BOM 改",
                "by": "工程师",
            }),
        )?,
    )
    .await?;
    assert_eq!(
        pinned.status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&pinned.body)
    );
    let id = pinned.json()?["id"]
        .as_str()
        .ok_or("评论没有编号")?
        .to_owned();

    let listed = chat.main.ok("comments", json!({"pageId": "OP2"})).await?;
    assert_eq!(listed["comments"]["items"][0]["id"], id.as_str());
    assert_eq!(listed["comments"]["items"][0]["operationId"], "OP2");

    let outsider = chat.seat(
        "sub-1",
        chat.sub(SubAgentScope::Draft {
            operation_ids: vec!["OP9".into()],
        }),
    )?;
    let refused = outsider
        .blocked("reply_comment", json!({"commentId": id, "text": "已改"}))
        .await?;
    assert!(refused.contains("OP9"), "{refused}");
    chat.main
        .ok(
            "reply_comment",
            json!({"commentId": id, "text": "已按 BOM 第 3 行改为 5", "pages": ["OP2"]}),
        )
        .await?;
    let open_on_page =
        |project: &Value| project["operations"]["items"][0]["pages"][0]["openComments"].clone();
    let overview = chat.main.ok("project", json!({})).await?;
    assert_eq!(open_on_page(&overview), 1);

    let rev: Revision = serde_json::from_slice(
        &send(
            &app,
            post_json(&format!("/api/projects/{ID}/generate"), &json!({}))?,
        )
        .await?
        .body,
    )?;
    let sign = json!({"sha256": rev.file.sha256, "name": "编制人", "role": "drafter"});
    let sign_uri = format!("/api/projects/{ID}/revisions/{}/sign", rev.number);
    let held = send(&app, post_json(&sign_uri, &sign)?).await?;
    assert_eq!(held.status, StatusCode::CONFLICT);
    assert!(
        held.json()?["error"]
            .as_str()
            .is_some_and(|e| e.contains("1 条未解决的评论") && e.contains("OP2")),
        "{}",
        String::from_utf8_lossy(&held.body)
    );
    let review = chat.main.ok("review", json!({})).await?;
    assert_eq!(review["gate"], "openComments");
    let again = chat.main.ok("generate", json!({})).await?;
    assert_eq!(
        (again["revision"].clone(), again["gate"].clone()),
        (json!(rev.number), json!("openComments"))
    );

    let resolved = send(
        &app,
        post_json(
            &format!("/api/projects/{ID}/comments/{id}/resolve"),
            &json!({"by": "工程师"}),
        )?,
    )
    .await?
    .json()?;
    assert_eq!(resolved["state"], "resolved");
    assert_eq!(resolved["thread"][1]["actor"]["kind"], "agent");
    assert_eq!(resolved["thread"][1]["turnId"], chat.turn.as_str());
    assert_eq!(resolved["thread"][1]["body"]["pages"], json!(["OP2"]));
    let late = chat
        .main
        .blocked(
            "reply_comment",
            json!({"commentId": id, "text": "再补一句"}),
        )
        .await?;
    assert!(late.contains("已解决"), "{late}");
    let review = chat.main.ok("review", json!({})).await?;
    assert_eq!(review["gate"], "ready");
    let overview = chat.main.ok("project", json!({})).await?;
    assert_eq!(open_on_page(&overview), 0);

    let signed = send(&app, post_json(&sign_uri, &sign)?).await?;
    assert_eq!(signed.status, StatusCode::OK);
    Ok(())
}

/// 在 OP2 上钉一条整页评论，返回编号。
fn pin_comment(store: &mut Store) -> Result<String, Box<dyn Error>> {
    let comment = store.add_comment(
        ID,
        NewComment {
            page_id: "OP2".into(),
            target: CommentTarget::Page,
            text: "核对用量".into(),
            by: "工程师".into(),
        },
    )?;
    Ok(comment.id)
}

#[tokio::test]
async fn comments_return_whole_threads_in_the_list_and_by_id() -> TestResult {
    let mut chat = chat(ChatMode::Ask, Some(ID))?;
    let id = pin_comment(&mut chat.side)?;
    let actor = Actor::Engineer {
        name: Some("复核人".into()),
    };
    let long = "核对🔧 \"A\"
"
    .repeat(2_000);
    chat.side
        .reply_comment(ID, &id, &actor, None, &long, vec!["OP2".into()])?;
    chat.side
        .reply_comment(ID, &id, &actor, None, "最后的补充", Vec::new())?;
    let expected = serde_json::to_value(chat.side.resolve_comment(ID, &id, "复核人")?.thread)?;

    let list = chat
        .main
        .ok("comments", json!({"state": "resolved", "pageId": "OP2"}))
        .await?;
    let head = &list["comments"]["items"][0];
    assert_eq!(head["id"], id.as_str());
    assert_eq!(head["thread"], expected);

    let one = chat.main.ok("comments", json!({"commentId": id})).await?;
    assert_eq!(one["commentId"], id.as_str());
    assert_eq!(one["state"], "resolved");
    let entries: Vec<Value> = one["thread"]["items"]
        .as_array()
        .ok_or("缺少评论条目")?
        .iter()
        .map(|item| item["entry"].clone())
        .collect();
    assert_eq!(Value::Array(entries), expected);
    let rest = chat
        .main
        .ok("comments", json!({"commentId": id, "offset": 2}))
        .await?;
    assert_eq!(rest["thread"]["items"][0]["entryIndex"], 2);
    Ok(())
}

#[tokio::test]
async fn comment_replies_are_held_by_mode_plan_and_scope() -> TestResult {
    let mut ask = chat(ChatMode::Ask, Some(ID))?;
    let id = pin_comment(&mut ask.side)?;
    let held = ask
        .main
        .blocked("reply_comment", json!({"commentId": id, "text": "已改"}))
        .await?;
    assert!(held.contains("问答模式"), "{held}");

    let mut plan = chat(ChatMode::Plan, Some(ID))?;
    let id = pin_comment(&mut plan.side)?;
    let held = plan
        .main
        .blocked("reply_comment", json!({"commentId": id, "text": "已改"}))
        .await?;
    assert!(held.contains("计划还没确认"), "{held}");

    let mut dispatch = chat(ChatMode::Dispatch, Some(ID))?;
    let two: Project = serde_json::from_value(json!({
        "id": ID, "name": "示例产品", "model": "M-1", "revision": "V1.00",
        "route": [
            {"id": "OP2", "code": "OP2", "name": "装配支架", "kind": "assembly",
             "keyStation": false, "noNewMaterial": false, "state": {"kind": "draft"}},
            {"id": "OP3", "code": "OP3", "name": "装配盖板", "kind": "assembly",
             "keyStation": false, "noNewMaterial": false, "state": {"kind": "draft"}}
        ],
        "book": [
            {"sheetName": "工序二", "kind": "operation", "operationId": "OP2", "hidden": false},
            {"sheetName": "工序三", "kind": "operation", "operationId": "OP3", "hidden": false}
        ],
        "views": [], "datums": [], "substitutions": []
    }))?;
    dispatch
        .side
        .put_project(&two, &[recipe()?, page("OP3", "工序三", 2, tools())?])?;
    let id = pin_comment(&mut dispatch.side)?;
    let drafter = dispatch.seat(
        "sub-1",
        dispatch.sub(SubAgentScope::Draft {
            operation_ids: vec!["OP2".into()],
        }),
    )?;
    let held = drafter
        .blocked(
            "reply_comment",
            json!({"commentId": id, "text": "两页都改了", "pages": ["OP2", "OP3"]}),
        )
        .await?;
    assert!(held.contains("OP3"), "{held}");
    drafter
        .ok(
            "reply_comment",
            json!({"commentId": id, "text": "已改", "pages": ["OP2"]}),
        )
        .await?;
    Ok(())
}

type BookFixture = (TempDir, Project, Vec<Page>, Vec<Vec<u8>>);

fn bound_book_fixture() -> Result<BookFixture, Box<dyn Error>> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (dir, mut store) = seeded()?;
    let png = [
        STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC")?,
        STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgWMAAAAFEAKH5ZOq+AAAAAElFTkSuQmCC")?,
        STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgCLgEAAF2ASPVFieRAAAAAElFTkSuQmCC")?,
    ];
    let mut project = project()?;
    let repair_op = serde_json::from_value(json!({
        "id":"R01","code":"R01","name":"例件维修","kind":"repair",
        "keyStation":false,"noNewMaterial":false,"state":{"kind":"draft"}
    }))?;
    project.route.push(repair_op);
    project.book = serde_json::from_value(json!([
        {"sheetName":"reference-index","kind":"contents","hidden":false},
        {"sheetName":"reference-production-flow","kind":"flowChart","hidden":false},
        {"sheetName":"assembly","kind":"operation","operationId":"OP2","hidden":false},
        {"sheetName":"assembly-annex","kind":"continuation","operationId":"OP2","hidden":false},
        {"sheetName":"reference-repair-flow","kind":"repairFlow","hidden":false},
        {"sheetName":"repair","kind":"operation","operationId":"R01","hidden":false}
    ]))?;
    let mut production = page("OP2", "assembly", 1, tools())?;
    let mut repair = page("R01", "repair", 3, tools())?;
    let mut annex = page("OP2-EXT", "assembly-annex", 2, json!([]))?;
    annex.header.operation_code = "OP2".into();
    annex.operation_id = "OP2".into();
    annex.steps.clear();
    annex.parameters.clear();
    annex.materials.clear();
    annex.continuation = Some(serde_json::from_value(json!({
        "parentPage":"OP2", "imageOnly":true,
        "basis":{"kind":"engineer","reference":"验收工程师明确确认图页归到装配工序"}
    }))?);
    for (p, part) in [(&mut production, "PART-P"), (&mut repair, "PART-R")] {
        let mut material = p.materials[1].clone();
        material.seq = 1;
        material.part_no = part.into();
        p.materials = vec![material];
    }
    for (i, p) in [&mut production, &mut annex, &mut repair]
        .into_iter()
        .enumerate()
    {
        p.document.pages = 3;
        let asset = format!("media/operation-{i}.png");
        p.panels[0].image = asset.clone();
        fs::write(store.project_file(ID, &asset)?, &png[i])?;
    }
    // SQLite 的插入次序不是已核对的装订顺序。
    let pages = vec![repair, annex, production];
    store.put_project(&project, &pages)?;
    Ok((dir, project, pages, png.to_vec()))
}

#[tokio::test]
async fn generated_workbook_follows_declared_pages_with_correct_bom_and_images() -> TestResult {
    let (dir, project, _, png) = bound_book_fixture()?;
    let app = router(Store::open(dir.path().join("data"))?, None, None)?;
    let generate = format!("/api/projects/{ID}/generate");
    let created = send(&app, post_json(&generate, &json!({}))?).await?;
    assert_eq!(created.status, StatusCode::OK);
    let revision: Revision = serde_json::from_slice(&created.body)?;
    let output = format!("/api/projects/{ID}/revisions/{}/file", revision.number);
    let download = send(&app, get(&output)?).await?;
    assert_eq!(download.status, StatusCode::OK);
    let view = sop_writer::BookView::open(&download.body)?;
    assert_eq!(view.sheet_names(), ["assembly", "assembly-annex", "repair"]);
    let source = sop_writer::SourceBook::open(&download.body)?;
    let follow = |part: &str, kind: &str, id: Option<&str>| -> Result<String, Box<dyn Error>> {
        let path = sop_writer::package::rels_path(part);
        let item = sop_writer::package::parse_rels(&source.package().text(&path)?)?
            .into_iter()
            .find(|r| !r.external && r.kind() == kind && id.is_none_or(|id| r.id == id))
            .ok_or("workbook relation")?;
        Ok(sop_writer::package::resolve_target(part, &item.target))
    };
    for (i, (sheet, pane, material)) in [
        ("assembly", "Panel_OP2_0", Some("PART-P")),
        ("assembly-annex", "Panel_OP2-EXT_0", None),
        ("repair", "Panel_R01_0", Some("PART-R")),
    ]
    .into_iter()
    .enumerate()
    {
        let table = view.sheet(sheet)?;
        assert_eq!(table.text("A5")?.as_deref(), material);
        assert_eq!(
            table.text("G12")?.as_deref(),
            Some(format!("第{}页 共3页", i + 1).as_str())
        );
        let part = &source
            .sheets()
            .iter()
            .find(|s| s.name == sheet)
            .ok_or("sheet")?
            .part;
        let drawing_part = follow(part, "drawing", None)?;
        let drawing = sop_writer::drawing::Drawing::parse(&source.package().text(&drawing_part)?)?;
        let anchors = drawing.anchors()?;
        let anchor = anchors
            .iter()
            .find(|a| a.name == pane)
            .ok_or("panel anchor")?;
        assert_eq!(anchor.embeds.len(), 1);
        let image = follow(
            &drawing_part,
            "image",
            anchor.embeds.first().map(String::as_str),
        )?;
        assert_eq!(source.package().get(&image), Some(png[i].as_slice()));
        assert_eq!(
            anchors
                .iter()
                .filter(|a| a.name.starts_with("Panel_"))
                .count(),
            1
        );
    }
    assert_eq!(
        send(&app, get(&format!("/api/projects/{ID}/review"))?)
            .await?
            .status,
        StatusCode::OK
    );
    assert_eq!(send(&app, get(&output)?).await?.body, download.body);
    let current: Project =
        serde_json::from_slice(&send(&app, get(&format!("/api/projects/{ID}"))?).await?.body)?;
    assert_eq!(
        current.book, project.book,
        "只读复审不改索引、流程与工序归属"
    );
    Ok(())
}

#[tokio::test]
async fn generation_rejects_cross_operation_or_unverified_continuation_without_new_revision()
-> TestResult {
    let (dir, project, valid, _) = bound_book_fixture()?;
    let app = router(Store::open(dir.path().join("data"))?, None, None)?;
    let mut store = Store::open(dir.path().join("data"))?;
    let generate = format!("/api/projects/{ID}/generate");
    let previous = send(&app, post_json(&generate, &json!({}))?).await?;
    assert_eq!(previous.status, StatusCode::OK);
    let revision: Revision = serde_json::from_slice(&previous.body)?;
    let archive = format!("/api/projects/{ID}/revisions/{}/file", revision.number);
    let original = send(&app, get(&archive)?).await?.body;
    for invalid in [
        "wrong-parent",
        "no-confirmed-source",
        "material-on-image-only-page",
        "reference-index-as-page",
        "reference-repair-flow-as-page",
        "missing-binding",
    ] {
        let mut bad = valid.clone();
        let production_materials = bad
            .iter()
            .find(|p| p.sheet_name == "assembly")
            .ok_or("production page")?
            .materials
            .clone();
        let annex = bad
            .iter_mut()
            .find(|p| p.sheet_name == "assembly-annex")
            .ok_or("continuation")?;
        let link = annex.continuation.as_mut().ok_or("binding")?;
        match invalid {
            "wrong-parent" => link.parent_page = "R01".into(),
            "no-confirmed-source" => link.basis.kind = sop_model::SourceKind::Cad,
            "material-on-image-only-page" => annex.materials = production_materials,
            "reference-index-as-page" => annex.sheet_name = "reference-index".into(),
            "reference-repair-flow-as-page" => annex.sheet_name = "reference-repair-flow".into(),
            _ => annex.continuation = None,
        }
        store.put_project(&project, &bad)?;
        let blocked = send(&app, post_json(&generate, &json!({}))?).await?;
        assert_eq!(
            blocked.status,
            StatusCode::BAD_REQUEST,
            "{}",
            String::from_utf8_lossy(&blocked.body)
        );
        assert!(String::from_utf8_lossy(&blocked.body).contains("续页"));
        assert_eq!(store.revisions(ID)?.len(), 1);
        assert_eq!(send(&app, get(&archive)?).await?.body, original);
    }
    Ok(())
}

#[tokio::test]
async fn returning_an_engineer_index_keeps_exact_bytes_and_reviews_order_only_changes() -> TestResult
{
    let (dir, project, _, _) = bound_book_fixture()?;
    let app = router(Store::open(dir.path().join("data"))?, None, None)?;
    let generate = format!("/api/projects/{ID}/generate");
    let first: Revision =
        serde_json::from_slice(&send(&app, post_json(&generate, &json!({}))?).await?.body)?;
    let download = |revision| format!("/api/projects/{ID}/revisions/{revision}/file");
    let generated = send(&app, get(&download(first.number))?).await?.body;
    let mut edited = sop_writer::Package::from_bytes(&generated)?;
    let workbook = "xl/workbook.xml";
    let tab = r#"<sheet name="人工目录" sheetId="91" r:id="rIdOperatorIndex"/>"#;
    // 在 Excel 添加目录的等效工作簿编辑；其余工作表与图不重写。
    edited.set(
        workbook,
        edited
            .text(workbook)?
            .replace("localSheetId=\"2\"", "localSheetId=\"3\"")
            .replace("localSheetId=\"1\"", "localSheetId=\"2\"")
            .replace("localSheetId=\"0\"", "localSheetId=\"1\"")
            .replace("<sheets>", &format!("<sheets>{tab}"))
            .into_bytes(),
    );
    let links = "xl/_rels/workbook.xml.rels";
    edited.set(links, edited.text(links)?.replace("</Relationships>", r#"<Relationship Id="rIdOperatorIndex" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/operator-index.xml"/></Relationships>"#).into_bytes());
    let types = "[Content_Types].xml";
    edited.set(types, edited.text(types)?.replace("</Types>", r#"<Override PartName="/xl/worksheets/operator-index.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#).into_bytes());
    edited.set("xl/worksheets/operator-index.xml",
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>人工目录</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>装配</t></is></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>维修</t></is></c></row></sheetData></worksheet>"#.as_bytes().to_vec());
    let added = edited.to_bytes()?;
    let upload = format!("/api/projects/{ID}/revisions?fileName=edited.xlsx");
    let response = send(&app, post_xlsx(&upload, added.clone())?).await?;
    assert_eq!(response.status, StatusCode::OK);
    let second: Revision = serde_json::from_slice(&response.body)?;
    assert_eq!(
        send(&app, get(&download(second.number))?).await?.body,
        added
    );
    let view = sop_writer::BookView::open(&added)?;
    assert_eq!(
        view.sheet_names(),
        ["人工目录", "assembly", "assembly-annex", "repair"]
    );
    assert_eq!(
        view.sheet("人工目录")?.text("A1")?.as_deref(),
        Some("人工目录")
    );
    assert_eq!(
        view.sheet("assembly")?.text("A5")?.as_deref(),
        Some("PART-P")
    );
    assert_eq!(view.sheet("repair")?.text("A5")?.as_deref(), Some("PART-R"));

    // 只拖动工作表：保留各表内容、图片关系及工序的原打印区域。
    edited.set(
        workbook,
        edited
            .text(workbook)?
            .replace(tab, "")
            .replace("</sheets>", &format!("{tab}</sheets>"))
            .replace("localSheetId=\"1\"", "localSheetId=\"0\"")
            .replace("localSheetId=\"2\"", "localSheetId=\"1\"")
            .replace("localSheetId=\"3\"", "localSheetId=\"2\"")
            .into_bytes(),
    );
    let reordered = edited.to_bytes()?;
    let response = send(&app, post_xlsx(&upload, reordered.clone())?).await?;
    assert_eq!(response.status, StatusCode::OK);
    let third: Revision = serde_json::from_slice(&response.body)?;
    assert_eq!(third.parent, Some(second.number));
    assert_eq!(
        send(&app, get(&download(third.number))?).await?.body,
        reordered
    );
    let parts_before = sop_writer::Package::from_bytes(&added)?;
    let source = sop_writer::SourceBook::open(&reordered)?;
    assert_eq!(
        source
            .sheets()
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["assembly", "assembly-annex", "repair", "人工目录"]
    );
    for (index, pane) in ["assembly", "assembly-annex", "repair"]
        .into_iter()
        .enumerate()
    {
        let sheet = source
            .sheets()
            .iter()
            .find(|s| s.name == pane)
            .ok_or("sheet")?;
        assert_eq!(
            source.package().get(&sheet.part),
            parts_before.get(&sheet.part)
        );
        let drawing = format!("xl/drawings/drawing{}.xml", index + 1);
        let record = source.package().get(&drawing).ok_or("drawing")?;
        assert_eq!(Some(record), parts_before.get(&drawing));
        let relationships = sop_writer::package::rels_path(&drawing);
        for image in sop_writer::package::parse_rels(&source.package().text(&relationships)?)?
            .into_iter()
            .filter(|r| !r.external && r.kind() == "image")
        {
            let asset = sop_writer::package::resolve_target(&drawing, &image.target);
            let bytes = source.package().get(&asset).ok_or("image bytes")?;
            assert_eq!(Some(bytes), parts_before.get(&asset));
        }
    }

    let review = send(&app, get(&format!("/api/projects/{ID}/review"))?)
        .await?
        .json()?;
    let delta = review["history"]["diffs"].as_array().ok_or("diffs")?;
    let changes = |n: u32| -> Result<&[Value], Box<dyn Error>> {
        Ok(
            delta.iter().find(|d| d["to"] == n).ok_or("revision diff")?["changes"]
                .as_array()
                .ok_or("changes")?,
        )
    };
    let inserted = changes(second.number)?;
    assert_eq!(
        inserted.len(),
        1,
        "新增目录不应被重复标记为调序：{inserted:?}"
    );
    assert_eq!(inserted[0]["description"], "新增工作表 人工目录");
    assert!(inserted[0]["pageId"].is_null());
    let order = changes(third.number)?;
    assert_eq!(order.len(), 1, "{order:?}");
    assert_eq!(order[0]["kind"], "fileOnly");
    assert!(
        order[0]["description"]
            .as_str()
            .ok_or("order evidence")?
            .contains("调整工作表装订顺序")
    );
    assert!(order[0]["pageId"].is_null());
    let gate = review["gates"]
        .as_array()
        .ok_or("gates")?
        .iter()
        .find(|g| g["revision"] == third.number)
        .ok_or("gate")?;
    assert_eq!(gate["unchecked"], json!(order));
    assert_eq!(
        send(&app, get(&download(second.number))?).await?.body,
        added
    );
    let current: Project =
        serde_json::from_slice(&send(&app, get(&format!("/api/projects/{ID}"))?).await?.body)?;
    assert_eq!(current.book, project.book, "回收与复审不凭空新增项目工序页");
    Ok(())
}
