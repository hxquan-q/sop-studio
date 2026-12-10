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
        bom_fields: Vec::new(),
        bom_sheets: Vec::new(),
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

fn with_sheet_state(bytes: &[u8], name: &str, state: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    use sop_writer::xml;

    const PART: &str = "xl/workbook.xml";
    let mut package = Package::from_bytes(bytes)?;
    let mut workbook = package.text(PART)?;
    let root = xml::root(&workbook)?.inner.ok_or("missing workbook body")?;
    let sheets = xml::child(&workbook, root, "sheets")?
        .and_then(|list| list.inner)
        .ok_or("missing sheet list")?;
    let sheet = xml::children(&workbook, sheets)?
        .into_iter()
        .find(|entry| entry.local() == "sheet" && entry.attr("name").as_deref() == Some(name))
        .ok_or("fixture worksheet not found")?;
    let mut attrs = sheet.attrs;
    attrs.retain(|(key, _)| key != "state");
    attrs.push(("state".to_owned(), state.to_owned()));
    workbook.replace_range(
        sheet.start_tag,
        &xml::start_tag(&sheet.name, &attrs, sheet.inner.is_none()),
    );
    package.set(PART, workbook.into_bytes());
    Ok(package.to_bytes()?)
}

#[test]
fn excel_return_cannot_sign_when_a_required_operation_sheet_is_hidden() -> TestResult {
    const ID: &str = "visible-operation";
    const STEPS: &str = "1、核对安装位置\n2、记录复核结果";
    let (_dir, mut store) = empty_store()?;
    let mut product = draft(ID)?;
    let mut op = product.project.route[0].clone();
    op.id = "OP3".into();
    op.code = "OP3".into();
    op.name = "复核位置".into();
    product.project.route.push(op);
    let project = store.create_project(product, &[], None, None)?;
    assert!(project.book.iter().all(|sheet| !sheet.hidden));
    store.save_recipe(ID, "OP2", approved_recipe("核对来料"))?;
    let mut recipe = approved_recipe("核对安装位置");
    recipe.steps.push("记录复核结果".into());
    store.save_recipe(ID, "OP3", recipe)?;

    let first = store.generate(ID)?;
    let (_, first_bytes) = store.revision_bytes(ID, first.number)?;
    assert_eq!(store.gate(ID, first.number)?.gate, SignGate::Ready);
    let signature = store.sign(
        ID,
        first.number,
        &first.file.sha256,
        "现场复核人",
        SignRole::Approver,
    )?;
    let hidden = with_sheet_state(&first_bytes, "OP3", "hidden")?;
    if let Some(out) = std::env::var_os("SOP_SHEET_VISIBILITY_TEST_EXPORT") {
        let out = std::path::PathBuf::from(out);
        fs::write(out.join("both-visible.xlsx"), &first_bytes)?;
        fs::write(out.join("second-hidden.xlsx"), &hidden)?;
    }
    let book = Workbook::open(&hidden)?;
    let step_cell = sop_audit::cellref::CellRef::parse("A5")?;
    assert!(!book.sheet("OP2")?.hidden);
    let second_sheet = book.sheet("OP3")?;
    assert!(second_sheet.hidden);
    assert_eq!(read::cell(&second_sheet, step_cell), STEPS);

    let returned = store.upload(ID, "隐藏了工序页.xlsx", &hidden)?;
    let review = store.review(ID)?;
    let audit = review.audits.last().ok_or("missing returned audit")?;
    assert_eq!(
        (audit.verdict, store.gate(ID, returned.number)?.gate),
        (Verdict::Blocked, SignGate::Blocked),
        "{audit:#?}"
    );
    let [finding] = &audit.findings[..] else {
        return Err(format!("expected exactly one visibility finding: {audit:#?}").into());
    };
    assert_eq!(finding.id, "OP3:sheet:hidden");
    assert_eq!(finding.page_id.as_deref(), Some("OP3"));
    assert_eq!(finding.sources[0].reference, "OP3");
    assert!(matches!(
        store.confirm(
            ID,
            returned.number,
            &returned.file.sha256,
            "现场复核人",
            None
        ),
        Err(StoreError::Conflict(_))
    ));
    assert!(matches!(
        store.sign(
            ID,
            returned.number,
            &returned.file.sha256,
            "现场复核人",
            SignRole::Approver
        ),
        Err(StoreError::Conflict(_))
    ));

    let restored = store.upload(ID, "恢复可见.xlsx", &first_bytes)?;
    assert_eq!(restored.number, returned.number + 1);
    assert_eq!(
        store
            .review(ID)?
            .audits
            .last()
            .ok_or("missing restored audit")?
            .verdict,
        Verdict::Pass
    );
    assert_eq!(
        store.gate(ID, restored.number)?.gate,
        SignGate::NeedsConfirmation
    );
    store.confirm(
        ID,
        restored.number,
        &restored.file.sha256,
        "现场复核人",
        None,
    )?;
    assert_eq!(store.gate(ID, restored.number)?.gate, SignGate::Ready);
    assert_eq!(store.revision_bytes(ID, first.number)?.1, first_bytes);
    assert_eq!(store.review(ID)?.signatures, vec![signature]);

    // 受控装订记录本来允许隐藏的旧页仍可生成、返稿和复审。
    let mut archived = store.project(ID)?;
    archived
        .book
        .iter_mut()
        .find(|sheet| sheet.sheet_name == "OP3")
        .ok_or("missing archived operation")?
        .hidden = true;
    store.put_project(&archived, &store.pages(ID)?)?;
    let archived_return = store.upload(ID, "归档页保持隐藏.xlsx", &hidden)?;
    assert_eq!(
        store
            .review(ID)?
            .audits
            .last()
            .ok_or("missing archived audit")?
            .verdict,
        Verdict::Pass
    );
    assert_eq!(
        store.gate(ID, archived_return.number)?.gate,
        SignGate::NeedsConfirmation
    );
    store.confirm(
        ID,
        archived_return.number,
        &archived_return.file.sha256,
        "现场复核人",
        None,
    )?;
    let generated = store.generate(ID)?;
    assert!(
        Workbook::open(&store.revision_bytes(ID, generated.number)?.1)?
            .sheet("OP3")?
            .hidden
    );
    assert_eq!(store.gate(ID, generated.number)?.gate, SignGate::Ready);
    Ok(())
}

fn hide_step_rows(bytes: &[u8], first: u32, last: u32) -> Result<Vec<u8>, Box<dyn Error>> {
    use sop_writer::xml;

    const PART: &str = "xl/worksheets/sheet2.xml";
    let mut package = Package::from_bytes(bytes)?;
    let mut xml = package.text(PART)?;
    let root = xml::root(&xml)?.inner.ok_or("missing sheet body")?;
    let sheet_data = xml::child(&xml, root, "sheetData")?
        .and_then(|data| data.inner)
        .ok_or("missing sheet data")?;
    let mut edited = 0;
    for mut row in xml::children(&xml, sheet_data)?.into_iter().rev() {
        if row.local() != "row"
            || !row
                .attr("r")
                .and_then(|number| number.parse::<u32>().ok())
                .is_some_and(|number| (first..=last).contains(&number))
        {
            continue;
        }
        row.attrs.retain(|(key, _)| key != "hidden");
        row.attrs.push(("hidden".into(), "1".into()));
        xml.replace_range(
            row.start_tag,
            &xml::start_tag(&row.name, &row.attrs, row.inner.is_none()),
        );
        edited += 1;
    }
    assert_eq!(edited, last - first + 1);
    package.set(PART, xml.into_bytes());
    Ok(package.to_bytes()?)
}

#[test]
fn return_with_entire_visible_sheet_step_block_hidden_cannot_be_signed() -> TestResult {
    const ID: &str = "hidden-steps";
    let (_dir, mut store) = empty_store()?;
    let mut product = draft(ID)?;
    let mut op = product.project.route[0].clone();
    op.id = "OP3".into();
    op.code = "OP3".into();
    op.name = "复核位置".into();
    product.project.route.push(op);
    store.create_project(product, &[], None, None)?;
    store.save_recipe(ID, "OP2", approved_recipe("核对来料"))?;
    let mut recipe = approved_recipe("核对安装位置");
    recipe.steps.push("记录复核结果".into());
    store.save_recipe(ID, "OP3", recipe)?;

    let first = store.generate(ID)?;
    let (_, original) = store.revision_bytes(ID, first.number)?;
    assert_eq!(store.gate(ID, first.number)?.gate, SignGate::Ready);
    let signature = store.sign(
        ID,
        first.number,
        &first.file.sha256,
        "现场复核人",
        SignRole::Approver,
    )?;

    let partial = hide_step_rows(&original, 14, 14)?;
    let hidden = hide_step_rows(&original, 5, 14)?;
    let workbook = Workbook::open(&hidden)?;
    let sheet = workbook.sheet("OP3")?;
    assert!(!sheet.hidden);
    assert!(sheet.merges.iter().any(|range| range == "A5:N14"));
    assert_eq!(
        read::cell(&sheet, sop_audit::cellref::CellRef::parse("A5")?),
        "1、核对安装位置\n2、记录复核结果"
    );
    if let Some(out) = std::env::var_os("SOP_HIDDEN_STEPS_TEST_EXPORT") {
        let out = std::path::PathBuf::from(out);
        fs::write(out.join("visible.xlsx"), &original)?;
        fs::write(out.join("partially-hidden.xlsx"), &partial)?;
        fs::write(out.join("steps-hidden.xlsx"), &hidden)?;
    }

    let partial = store.upload(ID, "仍有可见步骤区域.xlsx", &partial)?;
    assert_eq!(store.gate(ID, partial.number)?.gate, SignGate::Ready);
    let returned = store.upload(ID, "作业步骤区隐藏.xlsx", &hidden)?;
    let review = store.review(ID)?;
    let audit = review.audits.last().ok_or("missing returned audit")?;
    assert_eq!(
        (audit.verdict, store.gate(ID, returned.number)?.gate),
        (Verdict::Blocked, SignGate::Blocked),
        "{audit:#?}"
    );
    let [finding] = &audit.findings[..] else {
        return Err(format!("expected exactly one visibility finding: {audit:#?}").into());
    };
    assert_eq!(finding.id, "OP3:text:steps-hidden");
    assert_eq!(finding.page_id.as_deref(), Some("OP3"));
    assert_eq!(finding.sources[0].reference, "OP3!A5");
    assert!(matches!(
        store.sign(
            ID,
            returned.number,
            &returned.file.sha256,
            "现场复核人",
            SignRole::Approver
        ),
        Err(StoreError::Conflict(_))
    ));

    let restored = store.upload(ID, "恢复步骤可见.xlsx", &original)?;
    assert_eq!(store.gate(ID, restored.number)?.gate, SignGate::Ready);
    assert_eq!(store.revision_bytes(ID, first.number)?.1, original);
    assert_eq!(store.review(ID)?.signatures, vec![signature]);
    Ok(())
}

fn with_second_sheet_print_area(
    bytes: &[u8],
    formula: Option<&str>,
) -> Result<Vec<u8>, Box<dyn Error>> {
    use sop_writer::xml;

    const PART: &str = "xl/workbook.xml";
    let mut package = Package::from_bytes(bytes)?;
    let mut xml = package.text(PART)?;
    let root = xml::root(&xml)?.inner.ok_or("missing workbook body")?;
    let names = xml::child(&xml, root, "definedNames")?
        .and_then(|list| list.inner)
        .ok_or("missing defined names")?;
    let name = xml::children(&xml, names)?
        .into_iter()
        .find(|n| {
            n.attr("name").as_deref() == Some("_xlnm.Print_Area")
                && n.attr("localSheetId").as_deref() == Some("1")
        })
        .ok_or("missing second sheet print area")?;
    if let Some(formula) = formula {
        xml.replace_range(
            name.inner.ok_or("missing print area formula")?,
            &xml::escape_text(formula),
        );
    } else {
        xml.replace_range(name.span, "");
    }
    package.set(PART, xml.into_bytes());
    Ok(package.to_bytes()?)
}

#[test]
fn return_print_area_cannot_exclude_the_entire_work_instruction_block() -> TestResult {
    const ID: &str = "print-worksteps";
    let (_dir, mut store) = empty_store()?;
    let mut product = draft(ID)?;
    let mut op = product.project.route[0].clone();
    op.id = "OP3".into();
    op.code = "OP3".into();
    op.name = "复核位置".into();
    product.project.route.push(op);
    store.create_project(product, &[], None, None)?;
    store.save_recipe(ID, "OP2", approved_recipe("核对来料"))?;
    let mut recipe = approved_recipe("核对安装位置");
    recipe.steps.push("记录复核结果".into());
    store.save_recipe(ID, "OP3", recipe)?;

    let first = store.generate(ID)?;
    let (_, original) = store.revision_bytes(ID, first.number)?;
    assert_eq!(store.gate(ID, first.number)?.gate, SignGate::Ready);
    let signature = store.sign(
        ID,
        first.number,
        &first.file.sha256,
        "现场复核人",
        SignRole::Approver,
    )?;

    let cleared = with_second_sheet_print_area(&original, None)?;
    let includes_steps =
        with_second_sheet_print_area(&original, Some("'OP3'!$A$1:$AD$4,'OP3'!$A$5:$N$20"))?;
    let excludes_steps =
        with_second_sheet_print_area(&original, Some("'OP3'!$A$1:$AD$4,'OP3'!$O$5:$AD$47"))?;
    if let Some(out) = std::env::var_os("SOP_PRINT_AREAS_TEST_EXPORT") {
        let out = std::path::PathBuf::from(out);
        fs::write(out.join("original.xlsx"), &original)?;
        fs::write(out.join("cleared.xlsx"), &cleared)?;
        fs::write(out.join("includes-steps.xlsx"), &includes_steps)?;
        fs::write(out.join("excludes-steps.xlsx"), &excludes_steps)?;
    }
    let book = Workbook::open(&excludes_steps)?;
    assert_eq!(book.sheet_names(), ["OP2", "OP3"]);
    let sheet = book.sheet("OP3")?;
    assert!(!sheet.hidden);
    assert_eq!(
        read::cell(&sheet, sop_audit::cellref::CellRef::parse("A5")?),
        "1、核对安装位置\n2、记录复核结果"
    );
    assert!(sheet.merges.iter().any(|area| area == "A5:N14"));

    for (name, bytes) in [
        ("清除打印范围.xlsx", cleared),
        ("分设两个打印范围.xlsx", includes_steps),
    ] {
        let permitted = store.upload(ID, name, &bytes)?;
        assert_eq!(store.gate(ID, permitted.number)?.gate, SignGate::Ready);
    }

    let returned = store.upload(ID, "打印范围不含步骤.xlsx", &excludes_steps)?;
    let review = store.review(ID)?;
    let audit = review.audits.last().ok_or("missing returned audit")?;
    assert_eq!(
        (audit.verdict, store.gate(ID, returned.number)?.gate),
        (Verdict::Blocked, SignGate::Blocked),
        "{audit:#?}"
    );
    let [finding] = &audit.findings[..] else {
        return Err(format!("expected exactly one print-area finding: {audit:#?}").into());
    };
    assert_eq!(finding.id, "OP3:text:steps-print-area");
    assert_eq!(finding.page_id.as_deref(), Some("OP3"));
    assert_eq!(finding.sources[0].reference, "OP3!A5");
    assert!(matches!(
        store.confirm(
            ID,
            returned.number,
            &returned.file.sha256,
            "现场复核人",
            None
        ),
        Err(StoreError::Conflict(_))
    ));
    assert!(matches!(
        store.sign(
            ID,
            returned.number,
            &returned.file.sha256,
            "现场复核人",
            SignRole::Approver
        ),
        Err(StoreError::Conflict(_))
    ));

    let restored = store.upload(ID, "恢复步骤打印范围.xlsx", &original)?;
    assert_eq!(store.gate(ID, restored.number)?.gate, SignGate::Ready);
    assert_eq!(store.revision_bytes(ID, first.number)?.1, original);
    assert_eq!(store.review(ID)?.signatures, vec![signature]);

    let mut archived = store.project(ID)?;
    archived.book[1].hidden = true;
    store.put_project(&archived, &store.pages(ID)?)?;
    let archive_bytes = with_sheet_state(&excludes_steps, "OP3", "hidden")?;
    store.upload(ID, "归档页不参与打印.xlsx", &archive_bytes)?;
    assert_eq!(
        store
            .review(ID)?
            .audits
            .last()
            .ok_or("missing archived audit")?
            .verdict,
        Verdict::Pass
    );
    Ok(())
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
