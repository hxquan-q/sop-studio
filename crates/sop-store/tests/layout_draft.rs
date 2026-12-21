//! 从成品 SOP 新建版式的存储流程：建草稿、保存指认、检查、署名写入公司库，以及新建项目选版式。
//!
//! 运行：`cargo test -p sop-store --test layout_draft`

#[path = "../../sop-writer/tests/finished/mod.rs"]
#[allow(dead_code, reason = "共用样本里的列宽常量这里用不到")]
mod finished;

use std::error::Error;
use std::fs;

use sop_model::{LayoutDraft, LayoutDraftUpdate, SheetField};
use sop_store::{Store, StoreError, sha256_hex};
use tempfile::TempDir;

type TestResult = Result<(), Box<dyn Error>>;

/// 按样本补齐指认，版式编号用 `id`，保存草稿。
fn assign(store: &mut Store, draft: &LayoutDraft, id: &str) -> sop_store::Result<LayoutDraft> {
    let mut layout = draft.layout.clone();
    finished::assign(&mut layout);
    layout.id = id.to_owned();
    store.update_layout_draft(
        &draft.id,
        LayoutDraftUpdate {
            sheet: draft.sheet.clone(),
            layout,
            checkboxes: finished::checkboxes(),
        },
    )
}

#[test]
fn finished_sop_becomes_a_library_layout() -> TestResult {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let bytes = finished::book()?;

    let recognized = store.recognize_workbook(&bytes)?;
    assert!(
        recognized
            .sheets
            .iter()
            .any(|s| s.name == finished::SHEET && s.sop && s.matches.is_empty())
    );

    let draft = store.create_layout_draft("成品.xlsx", &bytes)?;
    assert_eq!(draft.sheet, finished::SHEET, "跳过封面");
    assert_eq!(draft.sheets, ["封面", finished::SHEET]);
    assert_eq!(draft.source.sha256, sha256_hex(&bytes));
    assert_eq!(draft.layout.map.panel_slots, ["A6:D8"]);
    assert_eq!(store.layout_draft(&draft.id)?, draft);

    let check = store.check_layout_draft(&draft.id)?;
    assert!(!check.issues.is_empty() && check.template.is_none());
    assert!(matches!(
        store.commit_layout_draft(&draft.id, "工程师"),
        Err(StoreError::Invalid(_))
    ));

    let mut layout = draft.layout.clone();
    finished::assign(&mut layout);
    layout.map.grid.columns_emu.clear();
    let saved = store.update_layout_draft(
        &draft.id,
        LayoutDraftUpdate {
            sheet: draft.sheet.clone(),
            layout,
            checkboxes: finished::checkboxes(),
        },
    )?;
    assert_eq!(
        saved.layout.map.grid, draft.layout.map.grid,
        "网格按原件重算"
    );

    let check = store.check_layout_draft(&draft.id)?;
    assert!(check.issues.is_empty(), "{:?}", check.issues);
    assert_eq!(check.removed, [2, 4]);
    let template = check.template.ok_or("通过检查时附母版预览")?;
    assert!(
        template.cells.iter().all(|c| c.cell != "B1"),
        "受管格已清空"
    );
    assert!(template.cells.iter().any(|c| c.cell == "H1"));

    assert!(matches!(
        store.commit_layout_draft(&draft.id, " "),
        Err(StoreError::Invalid(_))
    ));
    let library = store.commit_layout_draft(&draft.id, "工程师")?;
    assert_eq!(store.library()?, library);
    let layout = library
        .layouts
        .iter()
        .find(|l| l.id == "new-a3")
        .ok_or("缺新版式")?;
    assert!(layout.template_file.starts_with("templates/new-a3-"));
    assert_eq!(layout.map.checkboxes.len(), 2);
    let steps = layout
        .map
        .steps_capacity
        .as_ref()
        .ok_or("未从原件登记步骤容量")?;
    assert_eq!(steps.range, "A3:D3");
    assert_eq!(steps.rows, 2, "原件步骤区高 30 磅，足够容纳两行");
    assert!(steps.columns > 10);
    let template = fs::read(store.root().join("library").join(&layout.template_file))?;
    sop_writer::Template::open(&template)?;

    let committed = store.layout_draft(&draft.id)?;
    let commit = committed.committed.ok_or("缺写入记录")?;
    assert_eq!(
        (commit.layout_id.as_str(), commit.by.as_str()),
        ("new-a3", "工程师")
    );
    assert!(matches!(
        store.commit_layout_draft(&draft.id, "工程师"),
        Err(StoreError::Conflict(_))
    ));
    assert!(matches!(
        assign(&mut store, &draft, "new-a3"),
        Err(StoreError::Conflict(_))
    ));

    // 同一份原件再建草稿：原件只存一份，编号重复时写不进公司库。
    let again = store.create_layout_draft("成品.xlsx", &bytes)?;
    assert_ne!(again.id, draft.id);
    assert_eq!(again.source, draft.source);
    assign(&mut store, &again, "new-a3")?;
    assert!(matches!(
        store.commit_layout_draft(&again.id, "工程师"),
        Err(StoreError::Conflict(_))
    ));
    Ok(())
}

#[test]
fn new_project_picks_a_layout_when_the_library_has_several() -> TestResult {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let bytes = finished::book()?;
    let names = ["route.csv", "bom.xlsx", "assembly.json"];

    let first = store.create_layout_draft("成品.xlsx", &bytes)?;
    assign(&mut store, &first, "first")?;
    store.commit_layout_draft(&first.id, "工程师")?;
    assert_eq!(store.check_new_project("p1", &names, None)?.id, "first");

    let second = store.create_layout_draft("成品.xlsx", &bytes)?;
    assign(&mut store, &second, "second")?;
    store.commit_layout_draft(&second.id, "工程师")?;
    assert!(matches!(
        store.check_new_project("p1", &names, None),
        Err(StoreError::Invalid(_))
    ));
    assert_eq!(
        store.check_new_project("p1", &names, Some("second"))?.id,
        "second"
    );
    assert!(matches!(
        store.check_new_project("p1", &names, Some("missing")),
        Err(StoreError::Invalid(_))
    ));
    Ok(())
}

#[test]
fn editable_layout_must_map_the_work_instructions_cell_before_registration() -> TestResult {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let draft = store.create_layout_draft("成品.xlsx", &finished::book()?)?;
    let ready = assign(&mut store, &draft, "step-required")?;
    let mut layout = ready.layout.clone();
    layout
        .map
        .fields
        .retain(|field| field.field != SheetField::Steps);
    store.update_layout_draft(
        &draft.id,
        LayoutDraftUpdate {
            sheet: ready.sheet.clone(),
            layout,
            checkboxes: ready.checkboxes.clone(),
        },
    )?;
    let check = store.check_layout_draft(&draft.id)?;
    assert!(
        check
            .issues
            .iter()
            .any(|issue| issue.message.contains("作业步骤")),
        "{check:?}"
    );
    assert!(matches!(
        store.commit_layout_draft(&draft.id, "现场工程师"),
        Err(StoreError::Invalid(_))
    ));
    store.update_layout_draft(
        &draft.id,
        LayoutDraftUpdate {
            sheet: ready.sheet,
            layout: ready.layout,
            checkboxes: ready.checkboxes,
        },
    )?;
    assert!(
        store
            .commit_layout_draft(&draft.id, "现场工程师")?
            .layouts
            .iter()
            .any(|layout| layout.id == "step-required")
    );
    Ok(())
}
