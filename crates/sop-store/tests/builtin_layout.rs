//! 空存储用内置通用版式新建项目：版式和母版写进公司库，写出的修订过得了复审。
//!
//! 运行：`cargo test -p sop-store --test builtin_layout`

use std::error::Error;
use std::fs;

use serde_json::json;
use sop_audit::{Workbook, read};
use sop_ingest::{MatchReport, ProductDraft};
use sop_model::{DRAFT_LABEL, HeaderFlag, OperationKind, Project, SignGate, Verdict};
use sop_store::{RecipeUpdate, Store, StoreError};
use tempfile::TempDir;

type TestResult = Result<(), Box<dyn Error>>;

const BUILTIN: &str = "a3-landscape";

fn empty_store() -> Result<(TempDir, Store), Box<dyn Error>> {
    let dir = TempDir::new()?;
    let store = Store::open(dir.path().join("data"))?;
    Ok((dir, store))
}

/// 只有一道工序、没有 BOM 和原件的导入草稿。
fn draft(id: &str) -> Result<ProductDraft, Box<dyn Error>> {
    let project: Project = serde_json::from_value(json!({
        "id": id, "name": "示例产品", "model": "M-1", "revision": "V1.00",
        "route": [{"id": "OP2", "code": "OP2", "name": "装配支架", "kind": "assembly",
                   "keyStation": false, "noNewMaterial": false, "state": {"kind": "draft"}}],
        "book": [], "views": [], "datums": [], "substitutions": []
    }))?;
    Ok(ProductDraft {
        project,
        bom: Vec::new(),
        matches: MatchReport {
            lines: Vec::new(),
            unmatched_occurrences: Vec::new(),
        },
        allocations: Vec::new(),
        findings: Vec::new(),
    })
}

#[test]
fn empty_store_creates_projects_with_the_builtin_layout() -> TestResult {
    let (_dir, mut store) = empty_store()?;
    let library_dir = store.root().join("library");

    // 预检只读：给出内置版式，但不建公司库、不写母版。
    let previewed = store.check_new_project("p1", &[], None)?;
    assert_eq!(previewed.id, BUILTIN);
    assert!(matches!(store.library(), Err(StoreError::NotFound(_))));
    assert!(!library_dir.exists());
    assert!(
        matches!(
            store.check_new_project("p1", &[], Some(BUILTIN)),
            Err(StoreError::Invalid(_))
        ),
        "指定的版式要在公司库里"
    );

    store.create_project(draft("p1")?, &[], None, None)?;
    let library = store.library()?;
    assert_eq!(library.layouts, std::slice::from_ref(&previewed));
    assert!(
        previewed
            .template_file
            .starts_with("templates/a3-landscape-")
    );
    let template = fs::read(library_dir.join(&previewed.template_file))?;
    sop_writer::Template::open(&template)?;
    let pages = store.pages("p1")?;
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].layout_id, BUILTIN);
    assert_eq!(pages[0].document.template_no, "A3-L-01");

    store.create_project(draft("p2")?, &[], None, None)?;
    assert_eq!(store.library()?, library, "公司库已有版式，不再追加");
    assert_eq!(fs::read_dir(library_dir.join("templates"))?.count(), 1);
    assert_eq!(store.pages("p2")?[0].layout_id, BUILTIN);
    assert_eq!(
        store.check_new_project("p3", &[], Some(BUILTIN))?,
        previewed
    );
    Ok(())
}

#[test]
fn builtin_layout_revision_passes_review() -> TestResult {
    let (_dir, mut store) = empty_store()?;
    store.create_project(draft("p1")?, &[], None, None)?;
    let layout = store.library()?.layouts.remove(0);
    let name_cell = sop_audit::cellref::CellRef::parse("I2")?;

    let blank = store.generate("p1")?;
    let (_, bytes) = store.revision_bytes("p1", blank.number)?;
    let sheet = Workbook::open(&bytes)?.sheet("OP2")?;
    assert_eq!(
        read::cell(&sheet, name_cell),
        format!("{DRAFT_LABEL}装配支架")
    );
    for cb in &layout.map.checkboxes {
        assert_eq!(read::checkbox(&sheet, cb).as_deref(), Some("未勾选"));
    }
    assert_eq!(store.gate("p1", blank.number)?.gate, SignGate::Draft);

    store.save_recipe(
        "p1",
        "OP2",
        RecipeUpdate {
            by: "工程师".into(),
            base_version: None,
            basis: "按工艺要求裁定".into(),
            kind: OperationKind::Other,
            hsf: false,
            esd: true,
            no_new_material: true,
            steps: vec!["检查支架固定".into()],
            materials: Vec::new(),
            parameters: Vec::new(),
        },
    )?;
    let complete = store.generate("p1")?;
    let (_, bytes) = store.revision_bytes("p1", complete.number)?;
    let sheet = Workbook::open(&bytes)?.sheet("OP2")?;
    assert_eq!(read::cell(&sheet, name_cell), "装配支架");
    for cb in &layout.map.checkboxes {
        let want = if cb.flag == HeaderFlag::Esd {
            "勾选"
        } else {
            "未勾选"
        };
        assert_eq!(read::checkbox(&sheet, cb).as_deref(), Some(want));
    }
    let review = store.review("p1")?;
    let audit = review.audits.last().ok_or("找不到复审")?;
    assert_eq!(audit.verdict, Verdict::Pass, "{:?}", audit.findings);
    assert!(audit.findings.is_empty(), "{:?}", audit.findings);
    assert_eq!(store.gate("p1", complete.number)?.gate, SignGate::Ready);
    Ok(())
}
