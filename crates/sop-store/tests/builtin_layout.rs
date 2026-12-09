//! 空存储用内置通用版式新建项目：版式和母版写进公司库，写出的修订过得了复审。
//!
//! 运行：`cargo test -p sop-store --test builtin_layout`

use std::error::Error;
use std::fs;

use serde_json::json;
use sop_audit::{Workbook, read};
use sop_ingest::{MatchReport, ProductDraft};
use sop_model::{
    Actor, ChatMode, DRAFT_LABEL, HeaderFlag, ModelRef, OperationKind, Project, SheetField,
    SignGate, SignRole, TurnOutcome, UserMessage, Verdict, WorkState,
};
use sop_store::{RecipeUpdate, RenderDraft, RenderedPanel, Store, StoreError};
use sop_writer::{BookView, Package, grid::Grid};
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

fn approved_recipe(step: &str) -> RecipeUpdate {
    RecipeUpdate {
        by: "现场工程师".into(),
        base_version: None,
        basis: "合成工艺路线".into(),
        kind: OperationKind::Other,
        hsf: false,
        esd: true,
        no_new_material: true,
        steps: vec![step.to_owned()],
        materials: Vec::new(),
        parameters: Vec::new(),
    }
}

#[test]
fn mixed_workbook_keeps_incomplete_operation_and_pending_figure_unapproved() -> TestResult {
    const ID: &str = "mixed-steps";
    const FIRST: &str = "核对来料并记录结果";
    const SECOND: &str = "按图确认支架安装位置";
    let (_dir, mut store) = empty_store()?;
    let mut project = draft(ID)?;
    let mut op = project.project.route[0].clone();
    op.id = "OP3".into();
    op.code = "OP3".into();
    op.name = "复核位置".into();
    project.project.route.push(op);
    store.create_project(project, &[], None, None)?;
    let layout = store.library()?.layouts.remove(0);

    // 已完整的 OP2 无图也可审，OP3 还没有作业步骤或配图。
    store.save_recipe(ID, "OP2", approved_recipe(FIRST))?;
    let blank = store.generate(ID)?;
    let (_, blank_bytes) = store.revision_bytes(ID, blank.number)?;
    let book = BookView::open(&blank_bytes)?;
    assert_eq!(book.sheet_names(), ["OP2", "OP3"]);
    assert_eq!(book.sheet("OP2")?.text("I2")?.as_deref(), Some("装配支架"));
    assert_eq!(book.sheet("OP2")?.text("A5")?, Some(format!("1、{FIRST}")));
    let blank_sheet = book.sheet("OP3")?;
    assert_eq!(
        blank_sheet.text("I2")?,
        Some(format!("{DRAFT_LABEL}复核位置"))
    );
    assert_eq!(blank_sheet.text("A5")?, None);
    assert!(blank_sheet.shape("Panel_OP3_0").is_none());
    assert_eq!(store.gate(ID, blank.number)?.gate, SignGate::Draft);
    assert!(matches!(
        store.sign(
            ID,
            blank.number,
            &blank.file.sha256,
            "现场复核人",
            SignRole::Approver
        ),
        Err(StoreError::Conflict(_))
    ));

    store.save_recipe(ID, "OP3", approved_recipe(SECOND))?;
    let model = ModelRef {
        provider_id: "fixture".into(),
        model: "fixture".into(),
    };
    let conversation =
        store.create_conversation("选图", Some(ID), ChatMode::Dispatch, model.clone())?;
    let turn = store.start_turn(
        &conversation.id,
        UserMessage {
            text: "用合成选件配图".into(),
            mentions: Vec::new(),
            focus: None,
            attachments: Vec::new(),
        },
        ChatMode::Dispatch,
        model.clone(),
    )?;
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0\x90\x77\x53\xde\0\0\0\x0cIDAT\x78\x9c\x63\xf8\xbf\x25\0\0\x04\xb9\x02\x04\x4e\xec\x8a\x04\0\0\0\0IEND\xae\x42\x60\x82";
    let view = serde_json::from_value(json!({
        "id": "Panel_OP3_0", "purpose": "localAssembly", "anchors": [],
        "source":{"kind":"cad","recipe":{
            "selectors":[{"occurrencePath":"2/5","role":"focus"}],
            "camera":{"eye":[1.0,1.0,1.0],"target":[0.0,0.0,0.0],"up":[0.0,0.0,1.0],
                "projection":"orthographic","scale":1.0},
            "resolution":[1,1],"units":"millimeter","intent":"核对已选安装位置","side":"front","verified":[]
        }}
    }))?;
    let slot = layout
        .map
        .panel_slots
        .first()
        .ok_or("missing built-in slot")?;
    assert_eq!(slot, "O4:AD26");
    store.attach_view_draft(
        ID,
        "OP3",
        RenderedPanel {
            view,
            rect: Grid::new(&layout.map.grid)?.area(slot)?,
            callouts: Vec::new(),
            png: png.to_vec(),
        },
        &RenderDraft {
            turn_id: turn.id.clone(),
            actor: Actor::Agent { model },
            rationale: "核对合成安装位".into(),
            sources: Vec::new(),
        },
    )?;
    store.finish_turn(&turn.id, TurnOutcome::Completed)?;
    let pending = store.generate(ID)?;
    let (_, pending_bytes) = store.revision_bytes(ID, pending.number)?;
    assert_eq!(
        BookView::open(&pending_bytes)?.sheet("OP3")?.text("I2")?,
        Some(format!("{DRAFT_LABEL}复核位置"))
    );
    assert_eq!(store.gate(ID, pending.number)?.gate, SignGate::Draft);
    assert!(matches!(
        store.sign(
            ID,
            pending.number,
            &pending.file.sha256,
            "现场复核人",
            SignRole::Approver
        ),
        Err(StoreError::Conflict(_))
    ));

    assert_eq!(store.confirm_all_drafts(ID, "现场工程师")?.len(), 1);
    let complete = store.generate(ID)?;
    let (_, complete_bytes) = store.revision_bytes(ID, complete.number)?;
    let final_book = BookView::open(&complete_bytes)?;
    assert_eq!(
        final_book.sheet("OP3")?.text("I2")?.as_deref(),
        Some("复核位置")
    );
    assert_eq!(
        final_book.sheet("OP3")?.text("A5")?,
        Some(format!("1、{SECOND}"))
    );
    for bytes in [&pending_bytes, &complete_bytes] {
        let archive = Workbook::open_for_receipt(bytes)?;
        let images = archive.receipt_pictures()?;
        let [image] = images.as_slice() else {
            return Err("仅 OP3 应有工序图".into());
        };
        assert_eq!(
            (image.sheet, image.name.as_str(), image.from_cell.as_deref()),
            ("OP3", "Panel_OP3_0", Some("O4"))
        );
        assert_eq!(image.bytes, png);
    }
    assert_eq!(store.gate(ID, complete.number)?.gate, SignGate::Ready);
    store.sign(
        ID,
        complete.number,
        &complete.file.sha256,
        "现场复核人",
        SignRole::Approver,
    )?;
    assert!(store.project(ID)?.route.iter().all(
        |op| matches!(op.state, WorkState::Signed { revision } if revision == complete.number)
    ));
    assert_eq!(store.revision_bytes(ID, blank.number)?.1, blank_bytes);
    if let Some(out) = std::env::var_os("SOP_DRAFT_WORKBOOK_TEST_EXPORT") {
        let out = std::path::PathBuf::from(out);
        fs::write(out.join("incomplete.xlsx"), &blank_bytes)?;
        fs::write(out.join("figure-pending.xlsx"), &pending_bytes)?;
        fs::write(out.join("confirmed.xlsx"), &complete_bytes)?;
    }
    Ok(())
}

#[test]
fn recipe_whose_legacy_template_cannot_print_steps_stays_a_marked_draft() -> TestResult {
    const ID: &str = "missing-step-cell";
    let (_dir, mut store) = empty_store()?;
    store.create_project(draft(ID)?, &[], None, None)?;
    // 旧版允许公司库里存在没有步骤格的版式，模拟重开这种已保存的配置。
    let correctly_mapped = store.library()?;
    let mut library = correctly_mapped.clone();
    library.layouts[0]
        .map
        .fields
        .retain(|field| field.field != SheetField::Steps);
    store.put_library(&library)?;
    let step = "操作前核对工装和物料";
    store.save_recipe(ID, "OP2", approved_recipe(step))?;
    let revision = store.generate(ID)?;
    let (_, bytes) = store.revision_bytes(ID, revision.number)?;
    let book = BookView::open(&bytes)?;
    let sheet = book.sheet("OP2")?;
    assert_eq!(sheet.text("A5")?, None);
    assert_eq!(store.page(ID, "OP2")?.steps, [step]);
    if let Some(out) = std::env::var_os("SOP_DRAFT_WORKBOOK_TEST_EXPORT") {
        fs::write(
            std::path::PathBuf::from(out).join("unmapped-steps.xlsx"),
            &bytes,
        )?;
    }
    assert_eq!(
        store.gate(ID, revision.number)?.gate,
        SignGate::Draft,
        "有配方但 Excel 无法承载步骤不能签署"
    );
    assert_eq!(sheet.text("I2")?, Some(format!("{DRAFT_LABEL}装配支架")));
    let audit = store
        .review(ID)?
        .audits
        .into_iter()
        .next()
        .ok_or("missing audit")?;
    assert!(
        audit
            .findings
            .iter()
            .any(|finding| finding.page_id.as_deref() == Some("OP2")
                && finding.message.contains("作业步骤")
                && finding.message.contains("版式"))
    );
    assert!(matches!(
        store.sign(
            ID,
            revision.number,
            &revision.file.sha256,
            "现场复核人",
            SignRole::Approver
        ),
        Err(StoreError::Conflict(_))
    ));
    let mut pkg = Package::from_bytes(&bytes)?;
    let part = "xl/worksheets/sheet1.xml";
    pkg.set(part, pkg.text(part)?.replace(DRAFT_LABEL, "").into_bytes());
    let returned = store.upload(ID, "去掉提示的旧版式.xlsx", &pkg.to_bytes()?)?;
    assert_eq!(
        store.gate(ID, returned.number)?.gate,
        SignGate::Draft,
        "独立复审不能只看草稿字样"
    );
    assert!(store.review(ID)?.signatures.is_empty());
    store.put_library(&correctly_mapped)?;
    let repaired = store.generate(ID)?;
    let (_, repaired_bytes) = store.revision_bytes(ID, repaired.number)?;
    let repaired_book = BookView::open(&repaired_bytes)?;
    assert_eq!(
        repaired_book.sheet("OP2")?.text("A5")?,
        Some(format!("1、{step}"))
    );
    assert_eq!(store.gate(ID, repaired.number)?.gate, SignGate::Ready);
    assert_eq!(store.revision_bytes(ID, revision.number)?.1, bytes);
    Ok(())
}
