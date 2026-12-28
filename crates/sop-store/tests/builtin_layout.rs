//! 空存储用内置通用版式新建项目：版式和母版写进公司库，写出的修订过得了复审。
//!
//! 运行：`cargo test -p sop-store --test builtin_layout`

use std::error::Error;
use std::fs;

use serde_json::json;
use sop_audit::{Workbook, read};
use sop_ingest::{BomLine, MatchReport, ProductDraft};
use sop_model::{
    Actor, ChatMode, DRAFT_LABEL, FieldOverride, FieldRef, FileChange, HeaderField, HeaderFlag,
    MaterialAttr, ModelRef, OperationKind, Project, Quantity, SheetField, SignGate, SignRole,
    Source, SourceKind, TurnOutcome, UserMessage, Verdict, WorkState,
};
use sop_store::{
    OperationDraft, RecipeMaterial, RecipeUpdate, RenderDraft, RenderedPanel, Store, StoreError,
};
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
            absorbed: Vec::new(),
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

    let page = store.save_recipe(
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
            steps: vec!["检查支架固定".into(), "核对装配间隙".into()],
            materials: Vec::new(),
            parameters: Vec::new(),
        },
    )?;
    assert!(page.overrides.iter().any(|entry| matches!(
        entry.field,
        FieldRef::Text {
            section: sop_model::TextSection::Steps,
            index: None
        }
    ) && entry.after
        == "1、检查支架固定\n2、核对装配间隙"));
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
    edit_sheet_entry(bytes, name, |workbook, sheet| {
        let mut attrs = sheet.attrs;
        attrs.retain(|(key, _)| key != "state");
        attrs.push(("state".to_owned(), state.to_owned()));
        workbook.replace_range(
            sheet.start_tag,
            &sop_writer::xml::start_tag(&sheet.name, &attrs, sheet.inner.is_none()),
        );
    })
}

fn edit_sheet_entry(
    bytes: &[u8],
    name: &str,
    edit: impl FnOnce(&mut String, sop_writer::xml::Element),
) -> Result<Vec<u8>, Box<dyn Error>> {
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
    edit(&mut workbook, sheet);
    package.set(PART, workbook.into_bytes());
    Ok(package.to_bytes()?)
}

#[test]
fn same_operation_material_continuation_is_editable_and_reviewed_on_return() -> TestResult {
    const ID: &str = "material-continuation";
    const PAGE: &str = "OP2";
    const CONTINUATION: &str = "OP2~M2";
    const LAST_PART: &str = "MAT-025";
    const QTY_CELL: &str = "OP2~M2!I28";
    const PART_CELL: &str = "OP2~M2!B28";
    use sop_audit::cellref::CellRef;

    let (_dir, mut store) = empty_store()?;
    let mut product = draft(ID)?;
    let amount = Quantity::Count { value: 1 };
    let basis = Source {
        kind: SourceKind::ControlledSop,
        reference: "工艺卡".into(),
        note: None,
    };
    let mut materials = Vec::new();
    for i in 1..=25 {
        let row = i + 1;
        product.bom.push(BomLine {
            row,
            sequence: i.to_string(),
            parent_sequence: None,
            part_no: format!("MAT-{i:03}"),
            drawing_no: None,
            name: format!("装配件{i:03}"),
            specification: None,
            quantity: Some(amount.clone()),
            unit: "PC".into(),
            position: None,
            key_material: false,
            qty_product: Some(amount.clone()),
            remark: None,
            source: Source {
                kind: SourceKind::Bom,
                reference: format!("BOM!A{row}"),
                note: None,
            },
        });
        materials.push(RecipeMaterial::Bom {
            bom_row: row,
            sheet: None,
            name: None,
            quantity: amount.clone(),
            basis: basis.clone(),
        });
    }
    store.create_project(product, &[], None, None)?;
    let old = store.generate(ID)?;
    let (_, old_bytes) = store.revision_bytes(ID, old.number)?;
    assert_eq!(Workbook::open(&old_bytes)?.sheet_names(), [PAGE]);
    let mut header_draft = store.page(ID, PAGE)?;
    header_draft.header.hsf = true;
    header_draft.header.esd = true;
    header_draft.overrides.push(FieldOverride {
        field: FieldRef::Header {
            field: HeaderField::Hsf,
        },
        before: String::new(),
        after: "勾选".into(),
        basis: Source {
            kind: SourceKind::Engineer,
            reference: "工艺员".into(),
            note: None,
        },
        revision: old.number + 1,
    });
    let project = store.project(ID)?;
    store.put_project(&project, &[header_draft])?;

    let model = ModelRef {
        provider_id: "fixture".into(),
        model: "fixture".into(),
    };
    let conversation =
        store.create_conversation("分配物料", Some(ID), ChatMode::Dispatch, model.clone())?;
    let turn = store.start_turn(
        &conversation.id,
        UserMessage {
            text: "将全部物料分给这道工序".into(),
            mentions: Vec::new(),
            focus: None,
            attachments: Vec::new(),
        },
        ChatMode::Dispatch,
        model.clone(),
    )?;
    let version = store.versioned_page(ID, PAGE)?.version;
    store.draft_operation(
        ID,
        PAGE,
        &turn.id,
        &Actor::Agent { model },
        version,
        OperationDraft {
            kind: None,
            no_new_material: Some(false),
            materials: Some(materials.clone()),
            rationale: "按实际装入工序分料".into(),
            sources: vec![basis],
        },
    )?;
    store.finish_turn(&turn.id, TurnOutcome::Completed)?;
    let pages = store.pages(ID)?;
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].materials.len(), 25);
    assert_eq!(pages[0].materials[24].part_no, LAST_PART);
    assert_eq!(store.project(ID)?.book.len(), 1);
    assert_eq!(store.page_worksheet(ID, PAGE)?.sheet, PAGE);
    let check = store.check_problems(ID, None)?;
    assert!(
        !check.problems.iter().any(|p| p.contains("超出模板容量")),
        "{check:?}"
    );

    let marked = store.generate(ID)?;
    let (_, marked_bytes) = store.revision_bytes(ID, marked.number)?;
    let marked_book = Workbook::open(&marked_bytes)?;
    assert_eq!(marked_book.sheet_names(), [PAGE, CONTINUATION]);
    let library = store.library()?;
    let flags = &library.layouts[0].map.checkboxes;
    for name in [PAGE, CONTINUATION] {
        let sheet = marked_book.sheet(name)?;
        assert!(read::cell(&sheet, CellRef::parse("I2")?).starts_with(DRAFT_LABEL));
        for cb in flags {
            let expected = if cb.flag == HeaderFlag::Hsf {
                "勾选"
            } else {
                "未勾选"
            };
            assert_eq!(
                read::checkbox(&sheet, cb).as_deref(),
                Some(expected),
                "{name}"
            );
        }
    }
    assert_eq!(store.gate(ID, marked.number)?.gate, SignGate::Draft);
    let review = store.review(ID)?;
    let audit = review.audits.last().ok_or("missing draft audit")?;
    assert!(
        !audit.findings.iter().any(|f| f.id.contains(":checkbox:")),
        "{audit:#?}"
    );
    store.confirm_page_drafts(ID, PAGE, "工艺员")?;
    let mut recipe = approved_recipe("装入本工序全部物料并核对数量");
    recipe.no_new_material = false;
    recipe.materials = materials;
    let mut reduced = recipe.clone();
    reduced.materials.truncate(24);
    assert_eq!(store.save_recipe(ID, PAGE, recipe)?.materials.len(), 25);
    let generated = store.generate(ID)?;
    let (_, original) = store.revision_bytes(ID, generated.number)?;
    let review = store.review(ID)?;
    let audit = review.audits.last().ok_or("missing generated audit")?;
    assert_eq!(audit.verdict, Verdict::Pass, "{audit:#?}");
    assert_eq!(store.gate(ID, generated.number)?.gate, SignGate::Ready);
    let esd = flags
        .iter()
        .find(|cb| cb.flag == HeaderFlag::Esd)
        .ok_or("missing ESD checkbox")?;
    let workbook = Workbook::open(&original)?;
    for name in [PAGE, CONTINUATION] {
        assert_eq!(
            read::checkbox(&workbook.sheet(name)?, esd).as_deref(),
            Some("勾选")
        );
    }
    let mut tampered = Package::from_bytes(&original)?;
    let drawing_part = "xl/drawings/drawing2.xml";
    let mut drawing = sop_writer::drawing::Drawing::parse(&tampered.text(drawing_part)?)?;
    drawing.set_fill(&esd.shape, &esd.unchecked_fill)?;
    tampered.set(drawing_part, drawing.into_xml().into_bytes());
    let returned = store.upload(ID, "取消续页防护勾选.xlsx", &tampered.to_bytes()?)?;
    let review = store.review(ID)?;
    let audit = review.audits.last().ok_or("missing checkbox audit")?;
    assert_eq!(store.gate(ID, returned.number)?.gate, SignGate::Blocked);
    assert!(
        audit
            .findings
            .iter()
            .any(|f| f.page_id.as_deref() == Some(PAGE)
                && f.id.contains(":material-sheet:2:checkbox:")
                && f.target
                    == FieldRef::Header {
                        field: HeaderField::Esd
                    })
    );

    let mut package = Package::from_bytes(&original)?;
    let part = "xl/worksheets/sheet2.xml";
    let mut sheet = sop_writer::sheet::SheetXml::parse(&package.text(part)?)?;
    let qty = sop_writer::CellRef::parse("I28")?;
    sheet.set_number(qty, sheet.style(qty), 2.0);
    package.set(part, sheet.to_xml().into_bytes());
    let edited = store.upload(ID, "调整续页用量.xlsx", &package.to_bytes()?)?;
    let review = store.review(ID)?;
    let audit = review.audits.last().ok_or("missing edited audit")?;
    assert_eq!(audit.verdict, Verdict::Blocked);
    assert_eq!(store.gate(ID, edited.number)?.gate, SignGate::Blocked);
    assert!(audit.findings.iter().any(|f| f.page_id.as_deref() == Some(PAGE)
        && matches!(&f.target, FieldRef::Material { part_no, attr: MaterialAttr::QtyPage } if part_no == LAST_PART)
        && f.sources.iter().any(|source| source.reference == QTY_CELL)), "{audit:#?}");
    assert!(review.diffs.last().ok_or("missing edited diff")?.changes.iter().any(|change| matches!(change,
        FileChange::Field { page_id, field: FieldRef::Material { part_no, attr: MaterialAttr::QtyPage }, before, after, source: Some(source), .. }
        if page_id == PAGE && part_no == LAST_PART && before == "1" && after == "2" && source.reference == QTY_CELL)));

    let mut clipped = Package::from_bytes(&original)?;
    let workbook_xml = clipped.text("xl/workbook.xml")?;
    let area = sop_writer::xml::elements(&workbook_xml, "definedName")?
        .into_iter()
        .find(|entry| {
            entry.attr("name").as_deref() == Some("_xlnm.Print_Area")
                && entry.attr("localSheetId").as_deref() == Some("1")
        })
        .ok_or("missing second print area")?;
    let mut workbook_xml = workbook_xml;
    let start = area.start_tag.end;
    let end = start
        + workbook_xml[start..]
            .find("</definedName>")
            .ok_or("missing print area end")?;
    workbook_xml.replace_range(start..end, "'OP2~M2'!$A$1:$AD$26");
    clipped.set("xl/workbook.xml", workbook_xml.into_bytes());
    let returned = store.upload(ID, "裁掉物料的打印范围.xlsx", &clipped.to_bytes()?)?;
    assert_eq!(store.gate(ID, returned.number)?.gate, SignGate::Blocked);
    assert!(
        store
            .review(ID)?
            .audits
            .last()
            .ok_or("missing print area audit")?
            .findings
            .iter()
            .any(|f| f.message.contains("打印范围")
                && f.sources.iter().any(|source| source.reference == QTY_CELL))
    );

    let mut columns_hidden = Package::from_bytes(&original)?;
    let mut xml = columns_hidden.text(part)?;
    let column = sop_writer::xml::elements(&xml, "col")?
        .into_iter()
        .find(|el| {
            let min = el.attr("min").and_then(|value| value.parse::<u32>().ok());
            let max = el.attr("max").and_then(|value| value.parse::<u32>().ok());
            matches!((min, max), (Some(min), Some(max)) if min <= 9 && max >= 9)
        })
        .ok_or("missing quantity column")?;
    let replacement = format!("{} hidden=\"1\"/>", column.open(&xml));
    xml.replace_range(column.span, &replacement);
    columns_hidden.set(part, xml.into_bytes());
    let returned = store.upload(ID, "隐藏续页用量列.xlsx", &columns_hidden.to_bytes()?)?;
    assert_eq!(store.gate(ID, returned.number)?.gate, SignGate::Blocked);
    assert!(
        store
            .review(ID)?
            .audits
            .last()
            .ok_or("missing column audit")?
            .findings
            .iter()
            .any(|f| f.message.contains("已隐藏")
                && f.sources.iter().any(|source| source.reference == QTY_CELL))
    );

    let hidden = with_sheet_state(&original, CONTINUATION, "veryHidden")?;
    let returned = store.upload(ID, "隐藏续页.xlsx", &hidden)?;
    let review = store.review(ID)?;
    let audit = review.audits.last().ok_or("missing hidden audit")?;
    assert_eq!(store.gate(ID, returned.number)?.gate, SignGate::Blocked);
    assert!(
        audit
            .findings
            .iter()
            .any(|f| f.page_id.as_deref() == Some(PAGE)
                && f.actual.as_deref() == Some("已隐藏")
                && f.sources.iter().any(|s| s.reference == CONTINUATION))
    );
    assert!(review.diffs.last().ok_or("missing hidden diff")?.changes.iter().any(|change| matches!(change,
        FileChange::FileOnly { page_id: Some(page_id), description } if page_id == PAGE && description == "工作表 OP2~M2 已隐藏")));

    let deleted = edit_sheet_entry(&original, CONTINUATION, |xml, sheet| {
        xml.replace_range(sheet.span, "")
    })?;
    let returned = store.upload(ID, "删除续页.xlsx", &deleted)?;
    let review = store.review(ID)?;
    let audit = review.audits.last().ok_or("missing deletion audit")?;
    assert_eq!(store.gate(ID, returned.number)?.gate, SignGate::Blocked);
    assert!(
        audit
            .findings
            .iter()
            .any(|f| f.page_id.as_deref() == Some(PAGE)
                && f.expected.as_deref() == Some(CONTINUATION)
                && f.actual.is_none())
    );
    let changes = &review.diffs.last().ok_or("missing deletion diff")?.changes;
    assert!(changes.iter().any(|change| matches!(change,
        FileChange::FileOnly { page_id: Some(page_id), description } if page_id == PAGE && description == "删除工作表 OP2~M2")));
    assert!(changes.iter().any(|change| matches!(change,
        FileChange::Field { page_id, field: FieldRef::Material { part_no, attr: MaterialAttr::PartNo }, before, after, source: Some(source), .. }
        if page_id == PAGE && part_no == LAST_PART && before == LAST_PART && after.is_empty() && source.reference == PART_CELL)));

    let only_continuation = edit_sheet_entry(&original, PAGE, |xml, sheet| {
        xml.replace_range(sheet.span, "")
    })?;
    let returned = store.upload(ID, "只保留续页.xlsx", &only_continuation)?;
    assert_eq!(store.gate(ID, returned.number)?.gate, SignGate::Blocked);

    store.upload(ID, "恢复完整工序.xlsx", &original)?;
    store.save_recipe(ID, PAGE, reduced)?;
    let shorter = store.generate(ID)?;
    let (_, shorter_bytes) = store.revision_bytes(ID, shorter.number)?;
    assert_eq!(Workbook::open(&shorter_bytes)?.sheet_names(), [PAGE]);
    let review = store.review(ID)?;
    let changes = &review
        .diffs
        .last()
        .ok_or("missing recipe shrink diff")?
        .changes;
    assert!(
        changes.iter().any(|change| matches!(change,
        FileChange::FileOnly { page_id: None, description } if description == "删除工作表 OP2~M2"))
    );
    assert_eq!(store.revision_bytes(ID, old.number)?.1, old_bytes);
    assert_eq!(store.revision_bytes(ID, generated.number)?.1, original);

    let mut stale = Package::from_bytes(&original)?;
    let shorter = Package::from_bytes(&shorter_bytes)?;
    let main = "xl/worksheets/sheet1.xml";
    stale.set(
        main,
        shorter
            .get(main)
            .ok_or("missing current worksheet")?
            .to_vec(),
    );
    const RENAMED: &str = "旧用料附页";
    let stale = edit_sheet_entry(&stale.to_bytes()?, CONTINUATION, |workbook, sheet| {
        let mut attrs = sheet.attrs;
        attrs.retain(|(key, _)| key != "name");
        attrs.push(("name".into(), RENAMED.into()));
        workbook.replace_range(
            sheet.start_tag,
            &sop_writer::xml::start_tag(&sheet.name, &attrs, sheet.inner.is_none()),
        );
    })?;
    let returned = store.upload(ID, "保留旧物料续页.xlsx", &stale)?;
    assert_eq!(store.gate(ID, returned.number)?.gate, SignGate::Blocked);
    let review = store.review(ID)?;
    let audit = review
        .audits
        .last()
        .ok_or("missing unexpected sheet audit")?;
    assert!(
        audit
            .findings
            .iter()
            .any(|f| f.id.contains("unexpected-material-sheet")
                && f.page_id.as_deref() == Some(PAGE)
                && f.actual.as_deref() == Some(RENAMED)
                && f.sources.iter().any(|s| s.reference == "旧用料附页!S1"))
    );
    assert!(audit.findings.iter().any(|f| f.id == "bom:26:allocation"
        && f.expected.as_deref() == Some("1")
        && f.actual.as_deref() == Some("0")));

    let project = store.project(ID)?;
    let pages = store.pages(ID)?;
    let mut library = store.library()?;
    for layout in &mut library.layouts {
        layout
            .map
            .fields
            .retain(|field| field.field != sop_model::SheetField::OperationCode);
    }
    let receipt = sop_audit::ReturnWorkbook::open(&library, &pages, &stale)?;
    let audit = receipt.audit(&library, &project, &pages, None, &[], returned.number)?;
    assert!(
        audit
            .findings
            .iter()
            .any(|f| f.severity == sop_model::Severity::Blocking
                && f.id.contains("unexpected-material-sheet")
                && f.sources.iter().any(|s| s.reference == "旧用料附页!I2"))
    );
    Ok(())
}

#[test]
fn continuation_preview_and_export_use_the_same_project_sheet_names() -> TestResult {
    const ID: &str = "preview-sheet-name";
    let (_dir, mut store) = empty_store()?;
    let mut product = draft(ID)?;
    let mut other = product.project.route[0].clone();
    other.id = "OP3".into();
    other.code = "OP3".into();
    product.project.route.push(other);
    let mut project = store.create_project(product, &[], None, None)?;
    let mut pages = store.pages(ID)?;
    let reserved = "OP2~m2";
    let item = pages
        .iter_mut()
        .find(|page| page.id == "OP3")
        .ok_or("missing other page")?;
    project
        .book
        .iter_mut()
        .find(|sheet| sheet.sheet_name == item.sheet_name)
        .ok_or("missing other sheet")?
        .sheet_name = reserved.into();
    item.sheet_name = reserved.into();
    item.document.page = 2;
    item.document.pages = 2;
    let main = pages
        .iter_mut()
        .find(|page| page.id == "OP2")
        .ok_or("missing main page")?;
    main.document.page = 1;
    main.document.pages = 2;
    main.materials = (1..=25)
        .map(|seq| sop_model::MaterialLine {
            seq,
            part_no: format!("MAT-{seq:03}"),
            name: format!("装配件{seq:03}"),
            role: sop_model::MaterialRole::Direct,
            qty_page: Quantity::Count { value: 1 },
            qty_product: None,
            occurrences: Vec::new(),
            sources: Vec::new(),
        })
        .collect();
    store.put_project(&project, &pages)?;

    let (preview, parts) = store.page_worksheet_part(ID, "OP2", 2)?;
    assert_eq!((preview.sheet.as_str(), parts), ("OP2~M2-2", 2));
    assert!(preview.cells.iter().any(|cell| cell.text == "MAT-025"));
    assert!(preview.cells.iter().any(|cell| cell.text == "第2页 共3页"));
    let other = store.page_worksheet(ID, "OP3")?;
    assert!(other.cells.iter().any(|cell| cell.text == "第3页 共3页"));
    let revision = store.generate(ID)?;
    let (_, bytes) = store.revision_bytes(ID, revision.number)?;
    let workbook = Workbook::open(&bytes)?;
    assert_eq!(
        workbook.sheet_names(),
        ["OP2", preview.sheet.as_str(), reserved]
    );
    for (i, name) in workbook.sheet_names().into_iter().enumerate() {
        let sheet = workbook.sheet(name)?;
        assert_eq!(
            read::cell(&sheet, sop_audit::cellref::CellRef::parse("S2")?),
            format!("第{}页 共3页", i + 1)
        );
    }
    Ok(())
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

#[test]
fn long_steps_and_figure_pages_round_trip_through_store() -> TestResult {
    use sop_model::{Callout, Point, Rect, TextSection};
    use sop_writer::{CellRef, drawing::Drawing, sheet::SheetXml};
    use std::collections::BTreeMap;

    const ID: &str = "physical-continuations";
    const PAGE: &str = "OP2";
    const STEPS: &str = "OP2~S2";
    const FIGURE: &str = "OP2~F2";
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0\x90\x77\x53\xde\0\0\0\x0cIDAT\x78\x9c\x63\xf8\xbf\x25\0\0\x04\xb9\x02\x04\x4e\xec\x8a\x04\0\0\0\0IEND\xae\x42\x60\x82";
    let (_dir, mut store) = empty_store()?;
    store.create_project(draft(ID)?, &[], None, None)?;
    let mut installs = store.library()?;
    let archived_template = installs.layouts[0].template_file.clone();
    let registered = installs.layouts[0].map.steps_capacity.take();
    // 旧版已经存好的 A3 只缺容量字段，原模板仍在受控文件库，不需要重新导入。
    store.put_library(&installs)?;
    let layout = store.library()?.layouts.remove(0);
    assert_eq!(layout.template_file, archived_template);
    assert_eq!(layout.map.steps_capacity, registered);
    let capacity = layout
        .map
        .steps_capacity
        .as_ref()
        .ok_or("no recovered step capacity")?;
    assert_eq!(capacity.range, "A5:N14");
    assert!((1..30).contains(&capacity.rows));

    let mut recipe = approved_recipe("核对工步");
    recipe.steps = (1..=30).map(|n| format!("检查第 {n} 个定位标记")).collect();
    // 单条跨 Excel 上限，混用非 BMP 字符，并保留首尾可识别文字。
    recipe
        .steps
        .push("开始".to_owned() + &"核对𠮷".repeat(11_000) + "结束");
    recipe.steps.push("最后核对完工状态".into());
    let logical_steps = recipe.steps.clone();
    store.save_recipe(ID, PAGE, recipe)?;

    let grid = Grid::new(&layout.map.grid)?;
    let rect = grid.area(&layout.map.panel_slots[0])?;
    let tip = Point {
        x: rect.x + rect.cx / 2,
        y: rect.y + rect.cy / 2,
    };
    let rendered = |panel: &str, label: &str| -> Result<RenderedPanel, Box<dyn Error>> {
        let view = serde_json::from_value(json!({
            "id": panel, "purpose": "localAssembly", "anchors": [],
            "source":{"kind":"cad","recipe":{
                "selectors":[{"occurrencePath":"2/5","role":"focus"}],
                "camera":{"eye":[1.0,1.0,1.0],"target":[0.0,0.0,0.0],"up":[0.0,0.0,1.0],
                    "projection":"orthographic","scale":1.0},
                "resolution":[1,1],"units":"millimeter","intent":"核对已选安装位置","side":"front","verified":[]
            }}
        }))?;
        Ok(RenderedPanel {
            view,
            rect,
            png: PNG.to_vec(),
            callouts: vec![Callout {
                id: panel.replacen("Panel_", "Callout_", 1),
                panel_id: panel.into(),
                text: label.into(),
                rect: Rect {
                    cx: rect.cx / 4,
                    cy: rect.cy / 8,
                    ..rect
                },
                tip,
                anchor_id: None,
            }],
        })
    };
    store.attach_view(ID, PAGE, rendered("Panel_OP2_0", "首图")?)?;
    let model = ModelRef {
        provider_id: "fixture".into(),
        model: "fixture".into(),
    };
    let conversation =
        store.create_conversation("核对图页", Some(ID), ChatMode::Dispatch, model.clone())?;
    let turn = store.start_turn(
        &conversation.id,
        UserMessage {
            text: "补图".into(),
            mentions: Vec::new(),
            focus: None,
            attachments: Vec::new(),
        },
        ChatMode::Dispatch,
        model.clone(),
    )?;
    store.attach_view_draft(
        ID,
        PAGE,
        rendered("Panel_OP2_0p2_1of2", "续图")?,
        &RenderDraft {
            turn_id: turn.id.clone(),
            actor: Actor::Agent { model },
            rationale: "区分两处定位".into(),
            sources: Vec::new(),
        },
    )?;
    store.finish_turn(&turn.id, TurnOutcome::Completed)?;
    let page = store.page(ID, PAGE)?;
    assert_eq!(page.panels.len(), 2, "同一图位在另一物理页不能替换首图");
    assert_eq!(store.project(ID)?.book.len(), 1);
    let check = store.check_problems(ID, None)?;
    assert!(check.problems.is_empty(), "{check:?}");

    let marked = store.generate(ID)?;
    let (_, marked_bytes) = store.revision_bytes(ID, marked.number)?;
    let marked_book = BookView::open(&marked_bytes)?;
    for name in [PAGE, STEPS, FIGURE] {
        assert!(
            marked_book
                .sheet(name)?
                .text("I2")?
                .is_some_and(|t| t.starts_with(DRAFT_LABEL))
        );
    }
    assert_eq!(store.gate(ID, marked.number)?.gate, SignGate::Draft);
    store.confirm_page_drafts(ID, PAGE, "现场工程师")?;
    let revision = store.generate(ID)?;
    let (_, bytes) = store.revision_bytes(ID, revision.number)?;
    let book = BookView::open(&bytes)?;
    let names = book.sheet_names();
    assert_eq!(names[0], PAGE);
    assert_eq!(names[1], STEPS);
    assert_eq!(names.last().map(String::as_str), Some(FIGURE));
    assert_eq!(store.gate(ID, revision.number)?.gate, SignGate::Ready);

    let mut collected = BTreeMap::<usize, String>::new();
    let mut last_number = 0;
    for (i, name) in names.iter().enumerate() {
        let sheet = book.sheet(name)?;
        assert_eq!(
            sheet.text("S2")?.as_deref(),
            Some(format!("第{}页 共{}页", i + 1, names.len()).as_str())
        );
        if let Some(text) = sheet.text("A5")? {
            for line in text.split('\n') {
                let (index, body) = line.split_once('、').ok_or("missing global step number")?;
                let index = index.parse::<usize>()?;
                if let Some(piece) = body.strip_prefix("（续）") {
                    assert_eq!(index, last_number);
                    collected
                        .get_mut(&index)
                        .ok_or("missing initial step segment")?
                        .push_str(piece);
                } else {
                    assert_eq!(index, last_number + 1);
                    last_number = index;
                    assert!(collected.insert(index, body.into()).is_none());
                }
            }
        }
    }
    assert_eq!(collected.into_values().collect::<Vec<_>>(), logical_steps);
    let first = book.sheet(PAGE)?;
    assert!(first.shape("Panel_OP2_0").is_some());
    assert!(first.shape("Callout_OP2_0").is_some());
    assert!(first.shape("Panel_OP2_0p2_1of2").is_none());
    assert!(book.sheet(STEPS)?.shape("Panel_OP2_0").is_none());
    let figure = book.sheet(FIGURE)?;
    assert!(figure.shape("Panel_OP2_0").is_none());
    assert!(figure.shape("Callout_OP2_0").is_none());
    assert_eq!(
        figure
            .shape("Callout_OP2_0p2_1of2")
            .map(|s| s.text.as_str()),
        Some("续图")
    );
    assert!(figure.shape("Panel_OP2_0p2_1of2").is_some());
    let (preview, count) = store.page_worksheet_part(ID, PAGE, names.len())?;
    assert_eq!((preview.sheet.as_str(), count), (FIGURE, names.len()));
    let (step_preview, _) = store.page_worksheet_part(ID, PAGE, 2)?;
    assert_eq!(step_preview.sheet, STEPS);
    assert_eq!(
        step_preview
            .cells
            .iter()
            .find(|cell| cell.cell == "A5")
            .map(|cell| cell.text.as_str()),
        book.sheet(STEPS)?.text("A5")?.as_deref()
    );

    let read_back = |store: &mut Store, label: &str, payload: &[u8], expect: &str| -> TestResult {
        let rev = store.upload(ID, label, payload)?;
        assert_eq!(
            store.gate(ID, rev.number)?.gate,
            SignGate::Blocked,
            "{label}"
        );
        let history = store.review(ID)?;
        let audit = history.audits.last().ok_or("missing returned audit")?;
        assert!(
            audit
                .findings
                .iter()
                .any(|f| f.id.contains(expect) && f.page_id.as_deref() == Some(PAGE)),
            "{label}: {audit:#?}"
        );
        Ok(())
    };
    let hidden = with_sheet_state(&bytes, STEPS, "veryHidden")?;
    read_back(
        &mut store,
        "隐藏步骤续页.xlsx",
        &hidden,
        ":step-sheet:2:sheet:hidden",
    )?;
    let removed = edit_sheet_entry(&bytes, FIGURE, |xml, entry| {
        xml.replace_range(entry.span, "")
    })?;
    read_back(
        &mut store,
        "删除图续页.xlsx",
        &removed,
        ":figure-sheet:2:sheet:missing",
    )?;
    let renamed = edit_sheet_entry(&bytes, FIGURE, |xml, entry| {
        let raw = xml[entry.span.clone()].replace(FIGURE, "任意改名");
        xml.replace_range(entry.span, &raw);
    })?;
    read_back(
        &mut store,
        "图页改名.xlsx",
        &renamed,
        ":unexpected-figure-sheet:任意改名",
    )?;
    let renamed = edit_sheet_entry(&bytes, STEPS, |xml, entry| {
        let raw = xml[entry.span.clone()].replace(STEPS, "过期步骤");
        xml.replace_range(entry.span, &raw);
    })?;
    read_back(
        &mut store,
        "步骤改名.xlsx",
        &renamed,
        ":unexpected-steps-sheet:过期步骤",
    )?;

    let mut package = Package::from_bytes(&bytes)?;
    let part = "xl/workbook.xml";
    let xml = package.text(part)?;
    let old = format!("'{STEPS}'!$A$1:$AD$39");
    let crop = format!("'{STEPS}'!$A$1:$AD$8");
    assert!(xml.contains(&old));
    package.set(part, xml.replace(&old, &crop).into_bytes());
    read_back(
        &mut store,
        "只印步骤区域上半部分.xlsx",
        &package.to_bytes()?,
        ":step-sheet:2:text:steps-print-area",
    )?;

    let part = "xl/worksheets/sheet2.xml";
    for (tag, dimension, small, label) in [
        ("row", "ht", "3", "缩小步骤区行高.xlsx"),
        ("col", "width", "0.75", "缩小步骤区列宽.xlsx"),
    ] {
        let mut package = Package::from_bytes(&bytes)?;
        let mut xml = package.text(part)?;
        for mut element in sop_writer::xml::elements(&xml, tag)?.into_iter().rev() {
            if tag == "row"
                && !element
                    .attr("r")
                    .and_then(|n| n.parse::<u32>().ok())
                    .is_some_and(|row| (5..=14).contains(&row))
            {
                continue;
            }
            element.attrs.retain(|(key, _)| key != dimension);
            element.attrs.push((dimension.into(), small.into()));
            let tag = sop_writer::xml::start_tag(
                &element.name,
                &element.attrs,
                xml[element.start_tag.clone()].ends_with("/>"),
            );
            xml.replace_range(element.start_tag, &tag);
        }
        package.set(part, xml.into_bytes());
        read_back(
            &mut store,
            label,
            &package.to_bytes()?,
            ":step-sheet:2:text:steps-capacity",
        )?;
    }

    let changed_steps = |text: &str| -> Result<Vec<u8>, Box<dyn Error>> {
        let mut package = Package::from_bytes(&bytes)?;
        let mut worksheet = SheetXml::parse(&package.text(part)?)?;
        let at = CellRef::parse("A5")?;
        worksheet.set_text(at, worksheet.style(at), text);
        package.set(part, worksheet.to_xml().into_bytes());
        Ok(package.to_bytes()?)
    };
    let steps = book
        .sheet(STEPS)?
        .text("A5")?
        .ok_or("missing steps on second sheet")?;
    let mut package = Package::from_bytes(&bytes)?;
    let mut raw = package.text(part)?;
    let body = sop_writer::xml::elements(&raw, "c")?
        .into_iter()
        .find(|cell| cell.attr("r").as_deref() == Some("A5"))
        .and_then(|cell| cell.inner)
        .ok_or("missing step cell body")?;
    let end = steps.char_indices().next_back().ok_or("empty step text")?.0;
    let (normal, enlarged) = steps.split_at(end);
    use sop_writer::xml::escape_text;
    let rich = format!(
        r#"<is><r><t xml:space="preserve">{}</t></r><r><rPr><sz val="409"/></rPr><t>{}</t></r></is>"#,
        escape_text(normal),
        escape_text(enlarged)
    );
    raw.replace_range(body, &rich);
    package.set(part, raw.into_bytes());
    read_back(
        &mut store,
        "只放大末字.xlsx",
        &package.to_bytes()?,
        ":step-sheet:2:text:steps-capacity",
    )?;

    let mut mild = package.clone();
    mild.set(
        part,
        mild.text(part)?
            .replace("<sz val=\"409\"/>", "<sz val=\"12\"/>")
            .into_bytes(),
    );
    let mild = store.upload(ID, "轻调末字字号.xlsx", &mild.to_bytes()?)?;
    assert_eq!(
        store.gate(ID, mild.number)?.gate,
        SignGate::NeedsConfirmation
    );

    let styles = package.text("xl/styles.xml")?;
    assert!(styles.contains("wrapText=\"1\""));
    let mut package = Package::from_bytes(&bytes)?;
    package.set(
        "xl/styles.xml",
        styles
            .replace("wrapText=\"1\"", "wrapText=\"0\"")
            .into_bytes(),
    );
    read_back(
        &mut store,
        "关闭长步骤折行.xlsx",
        &package.to_bytes()?,
        ":text:steps-capacity",
    )?;

    let changed = steps.replacen("检查第", "核对第", 1);
    assert_ne!(changed, steps);
    let returned = store.upload(ID, "更改步骤正文.xlsx", &changed_steps(&changed)?)?;
    assert_eq!(
        store.gate(ID, returned.number)?.gate,
        SignGate::NeedsConfirmation
    );
    let history = store.review(ID)?;
    let audit = history.audits.last().ok_or("missing returned audit")?;
    assert_eq!(audit.verdict, Verdict::NeedsReview, "{audit:#?}");
    assert!(history.diffs.last().ok_or("missing diff")?.changes.iter().any(|change| matches!(change,
        FileChange::Field { page_id, field: FieldRef::Text { section: TextSection::Steps, .. }, source: Some(source), .. }
            if page_id == PAGE && source.reference == "OP2~S2!A5")));
    store.confirm(
        ID,
        returned.number,
        &returned.file.sha256,
        "现场复核人",
        None,
    )?;
    assert_eq!(store.gate(ID, returned.number)?.gate, SignGate::Ready);
    let (first, rest) = steps
        .split_once('\n')
        .ok_or("expected multiple step segments")?;
    read_back(
        &mut store,
        "删掉一个步骤段.xlsx",
        &changed_steps(rest)?,
        ":step-sheet:2:text:steps",
    )?;
    let (number, _) = first.split_once('、').ok_or("missing step number")?;
    read_back(
        &mut store,
        "清空步骤段正文.xlsx",
        &changed_steps(&format!("{number}、\n{rest}"))?,
        ":step-sheet:2:text:steps",
    )?;
    read_back(
        &mut store,
        "清空步骤格.xlsx",
        &changed_steps("")?,
        ":step-sheet:2:text:steps",
    )?;

    let mut package = Package::from_bytes(&bytes)?;
    let part = format!("xl/drawings/drawing{}.xml", names.len());
    let original = package.text(&part)?;
    let mut drawing = Drawing::parse(&original)?;
    drawing.remove_where(|anchor| anchor.name == "Panel_OP2_0p2_1of2")?;
    package.set(&part, drawing.into_xml().into_bytes());
    read_back(
        &mut store,
        "删去续页图片.xlsx",
        &package.to_bytes()?,
        ":figure-sheet:2:panel:Panel_OP2_0p2_1of2",
    )?;
    let mut drawing = Drawing::parse(&original)?;
    let mut overlay = page.panels[1].clone();
    let picture = drawing
        .anchors()?
        .into_iter()
        .find(|anchor| anchor.name == overlay.id)
        .ok_or("missing picture anchor")?;
    overlay.id = "覆盖层".into();
    drawing.append(&drawing.pic_anchor(
        grid.span(&overlay.rect),
        drawing.max_id()? + 1,
        &overlay,
        &picture.embeds[0],
    ))?;
    package.set(&part, drawing.into_xml().into_bytes());
    read_back(
        &mut store,
        "上层遮住图片.xlsx",
        &package.to_bytes()?,
        ":figure-sheet:2:panel:Panel_OP2_0p2_1of2:occluded",
    )?;
    Ok(())
}
