//! 不依赖真实资料的存储流程检查：生成、Excel 回收、复审门禁、确认、署名、
//! 修改建议、工序页评论，导出目录的导入与重复导入，以及对话里的账本、草稿写入与撤回。
//!
//! 运行：`cargo test -p sop-store --test synthetic`

#[path = "../../sop-writer/tests/support/mod.rs"]
#[allow(dead_code, reason = "共用辅助里的 FixedMedia 这里用不到")]
mod support;

use std::error::Error;
use std::fs;
use std::path::Path;

use serde_json::json;
use sop_audit::{Workbook, read};
use sop_ingest::{MatchReport, ProductDraft, read_route};
use sop_model::{
    Actor, AnswerChoice, AskOption, ChatMode, CommentBody, CommentState, CommentTarget,
    CompanyLibrary, DRAFT_LABEL, EventBody, FieldRef, FileChange, Finding, FlowStep, HeaderField,
    HeaderFlag, MaterialAttr, ModelRef, NewComment, OperationKind, Page, Project, ProjectPatch,
    ProposalState, Quantity, Rect, Severity, SignGate, SignRole, Source, SourceKind, TaskState,
    TextSection, TurnOutcome, UserMessage, Verdict, View, WorkState, WriteState,
};
use sop_store::{
    DraftCell, NewTask, OperationDraft, ProjectImport, ProposalDraft, RecipeUpdate, RenderDraft,
    RenderedPanel, SourceFile, Store, StoreError, TaskChange, sha256_hex,
};
use sop_writer::{
    BookSheetInput, BookView, DirMedia, Package, SourceBook, extract_template, write_book,
};
use support::{layout, page, template, tools};
use tempfile::TempDir;

type TestResult = Result<(), Box<dyn Error>>;

const ID: &str = "demo";
const IMPORTED: &str = "new-project";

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

/// 一个带公司库、模板、配图和一道工序的空白存储。
fn store() -> Result<(TempDir, Store), Box<dyn Error>> {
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
fn edited_file(store: &Store, page: &Page) -> Result<Vec<u8>, Box<dyn Error>> {
    let layout = layout()?;
    let pkg = write_book(
        &template(&layout)?,
        &layout,
        &[BookSheetInput {
            page,
            hidden: false,
        }],
        &DirMedia(store.project_dir(ID)?),
    )?;
    Ok(pkg.to_bytes()?)
}

fn is_conflict<T>(result: Result<T, StoreError>) -> bool {
    matches!(result, Err(StoreError::Conflict(_)))
}

fn op_state(store: &Store) -> Result<WorkState, Box<dyn Error>> {
    Ok(store.project(ID)?.route[0].state.clone())
}

#[test]
fn generated_revision_passes_and_signs_once_per_role() -> TestResult {
    let (_dir, mut store) = store()?;
    let rev = store.generate(ID)?;
    assert_eq!(rev.number, 1);
    assert_eq!(store.gate(ID, 1)?.gate, SignGate::Ready);
    assert_eq!(op_state(&store)?, WorkState::ReadyForReview);

    let again = store.generate(ID)?;
    assert_eq!(again.number, 1, "配方没变时重新生成不应新建修订");

    let sha = rev.file.sha256.clone();
    store.sign(ID, 1, &sha, "编制人", SignRole::Drafter)?;
    assert!(is_conflict(store.sign(
        ID,
        1,
        &sha,
        "另一人",
        SignRole::Drafter
    )));
    assert!(is_conflict(store.sign(
        ID,
        1,
        "0000",
        "审核人",
        SignRole::Reviewer
    )));
    store.sign(ID, 1, &sha, "批准人", SignRole::Approver)?;
    assert_eq!(op_state(&store)?, WorkState::Signed { revision: 1 });

    let (_, bytes) = store.revision_bytes(ID, 1)?;
    assert_eq!(bytes, fs::read(store.project_file(ID, &rev.file.path)?)?);
    Ok(())
}

#[test]
fn returned_file_with_wrong_quantity_is_blocked() -> TestResult {
    let (_dir, mut store) = store()?;
    let rev1 = store.generate(ID)?;
    let mut edited = recipe()?;
    edited.materials[1].qty_page = Quantity::Count { value: 5 };
    let rev2 = store.upload(ID, "改过.xlsx", &edited_file(&store, &edited)?)?;
    assert_eq!((rev2.number, rev2.parent), (2, Some(1)));

    let state = store.review_state(ID)?;
    assert_eq!(state.gates[1].gate, SignGate::Blocked);
    assert_eq!(
        serde_json::to_value(state.workbook_freshness.as_ref())?,
        json!([
            {"revision":rev1.number, "state":"current"},
            {"revision":rev2.number, "state":"unknown"},
        ])
    );
    let diff = state.history.diffs.first().ok_or("没有差异")?;
    assert!(diff.changes.iter().any(|c| matches!(c,
        FileChange::Field { field: FieldRef::Material { part_no, attr: MaterialAttr::QtyPage }, before, after, .. }
            if part_no == "M-002" && before == "4" && after == "5")));
    assert!(matches!(op_state(&store)?, WorkState::Conflict { .. }));

    assert!(is_conflict(store.sign(
        ID,
        2,
        &rev2.file.sha256,
        "审核人",
        SignRole::Reviewer
    )));
    assert!(
        is_conflict(store.sign(ID, 1, &rev1.file.sha256, "审核人", SignRole::Reviewer)),
        "旧修订已不是最新，不能再署名"
    );
    Ok(())
}

#[test]
fn text_change_needs_confirmation_before_signing() -> TestResult {
    let (_dir, mut store) = store()?;
    store.generate(ID)?;
    let mut edited = recipe()?;
    edited.steps[0] = "拧紧螺钉并点漆".into();
    let rev2 = store.upload(ID, "改过.xlsx", &edited_file(&store, &edited)?)?;
    let sha = rev2.file.sha256.clone();
    assert_eq!(store.gate(ID, 2)?.gate, SignGate::NeedsConfirmation);
    assert!(is_conflict(store.sign(
        ID,
        2,
        &sha,
        "审核人",
        SignRole::Reviewer
    )));

    store.confirm(ID, 2, &sha, "工艺员", Some("步骤补充点漆"))?;
    assert_eq!(store.gate(ID, 2)?.gate, SignGate::Ready);
    assert_eq!(op_state(&store)?, WorkState::ReadyForReview);
    store.sign(ID, 2, &sha, "审核人", SignRole::Reviewer)?;
    assert!(is_conflict(store.confirm(ID, 2, &sha, "工艺员", None)));
    Ok(())
}

#[test]
fn imported_draft_cannot_be_confirmed_by_erasing_the_sheet_marker_or_route_state() -> TestResult {
    let (dir, mut store) = store()?;
    let route = dir.path().join("route.csv");
    fs::write(&route, "工序号,工序名称\nOP2,装配支架\n")?;
    let route = read_route(&route)?;
    let mut project = project()?;
    project.id = IMPORTED.into();
    project.route = route.operations;
    // 旧版本可能已把工序状态改为“可复审”，导入的类别缺项仍在。
    project.route[0].state = WorkState::ReadyForReview;
    store.create_project(
        ProductDraft {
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
            findings: route.findings,
        },
        &[],
        None,
        None,
    )?;

    let rev = store.generate(IMPORTED)?;
    let (_, bytes) = store.revision_bytes(IMPORTED, rev.number)?;
    let sheet = Workbook::open(&bytes)?.sheet("OP2")?;
    let cell = sop_audit::cellref::CellRef::parse("B2")?;
    assert_eq!(read::cell(&sheet, cell), format!("{DRAFT_LABEL}装配支架"));
    for cb in layout()?.map.checkboxes {
        assert_eq!(read::checkbox(&sheet, &cb).as_deref(), Some("未勾选"));
    }
    assert_draft(&mut store, &rev)?;
    let findings = &store.review(IMPORTED)?.audits[0].findings;
    for id in [
        "operation:OP2:kind",
        "operation:OP2:materials",
        "OP2:draft:steps",
        "OP2:draft:hsf",
        "OP2:draft:esd",
        "OP2:draft:marker",
    ] {
        assert!(findings.iter().any(|f| f.id == id), "缺少发现 {id}");
    }

    let mut pkg = Package::from_bytes(&bytes)?;
    let sheet_path = "xl/worksheets/sheet1.xml";
    pkg.set(
        sheet_path,
        pkg.text(sheet_path)?.replace(DRAFT_LABEL, "").into_bytes(),
    );
    let stripped = store.upload(IMPORTED, "删除草稿标识.xlsx", &pkg.to_bytes()?)?;
    assert_ne!(stripped.number, rev.number);
    assert_draft(&mut store, &stripped)?;

    // HSF 与默认值同为未勾选，工程师在配方里确认后同样算已裁定。
    store.save_recipe(
        IMPORTED,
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
    assert_draft(&mut store, &stripped)?;

    let complete = store.generate(IMPORTED)?;
    let (_, bytes) = store.revision_bytes(IMPORTED, complete.number)?;
    let sheet = Workbook::open(&bytes)?.sheet("OP2")?;
    assert_eq!(read::cell(&sheet, cell), "装配支架");
    let checkboxes = layout()?.map.checkboxes;
    assert_eq!(
        read::checkbox(&sheet, &checkboxes[0]).as_deref(),
        Some("未勾选")
    );
    assert_eq!(
        read::checkbox(&sheet, &checkboxes[1]).as_deref(),
        Some("勾选")
    );
    assert_eq!(store.gate(IMPORTED, complete.number)?.gate, SignGate::Ready);

    // 配方完整也不能放行带草稿标识的文件。
    let mut marked = Package::from_bytes(&bytes)?;
    marked.set(
        sheet_path,
        marked
            .text(sheet_path)?
            .replace(">装配支架</t>", &format!(">{DRAFT_LABEL}装配支架</t>"))
            .into_bytes(),
    );
    let returned = store.upload(IMPORTED, "仍是草稿.xlsx", &marked.to_bytes()?)?;
    assert_ne!(returned.number, stripped.number);
    assert_draft(&mut store, &returned)?;
    let current = store.review(IMPORTED)?;
    let findings = &current.audits.last().ok_or("找不到复审")?.findings;
    assert!(findings.iter().any(|f| f.id == "OP2:draft:marker"));
    assert!(!findings.iter().any(|f| f.id == "operation:OP2:kind"));

    let mut edited = Package::from_bytes(&bytes)?;
    let mut sheet = sop_writer::sheet::SheetXml::parse(&edited.text(sheet_path)?)?;
    let h1 = sop_writer::CellRef::parse("H1")?;
    sheet.set_text(h1, sheet.style(h1), "补充固定标题");
    edited.set(sheet_path, sheet.to_xml().into_bytes());
    let edited = store.upload(IMPORTED, "普通文件改动.xlsx", &edited.to_bytes()?)?;
    let gate = store.gate(IMPORTED, edited.number)?;
    assert_eq!(gate.gate, SignGate::NeedsConfirmation);
    assert!(
        gate.unchecked
            .iter()
            .any(|change| matches!(change, FileChange::FileOnly { .. }))
    );
    store.confirm(IMPORTED, edited.number, &edited.file.sha256, "审核人", None)?;
    store.sign(
        IMPORTED,
        edited.number,
        &edited.file.sha256,
        "审核人",
        SignRole::Reviewer,
    )?;
    Ok(())
}

fn assert_draft(store: &mut Store, rev: &sop_model::Revision) -> TestResult {
    let review = store.review_state(IMPORTED)?;
    assert_eq!(
        review.gates.last().ok_or("找不到门禁")?.gate,
        SignGate::Draft
    );
    assert_eq!(
        review.history.audits.last().ok_or("找不到复审")?.verdict,
        Verdict::Draft
    );
    assert!(is_conflict(store.confirm(
        IMPORTED,
        rev.number,
        &rev.file.sha256,
        "审核人",
        None
    )));
    assert!(is_conflict(store.sign(
        IMPORTED,
        rev.number,
        &rev.file.sha256,
        "审核人",
        SignRole::Reviewer
    )));
    assert!(review.history.confirmations.is_empty());
    assert!(review.history.signatures.is_empty());
    Ok(())
}

#[test]
fn accepted_proposal_changes_recipe_and_stale_one_conflicts() -> TestResult {
    let (_dir, mut store) = store()?;
    store.generate(ID)?;
    let draft = |after: &str| ProposalDraft {
        page_id: "OP2".into(),
        target: FieldRef::Material {
            part_no: "M-002".into(),
            attr: MaterialAttr::QtyPage,
        },
        after: after.into(),
        rationale: "BOM 每台用 5 件".into(),
        sources: Vec::new(),
        author: "工艺员".into(),
    };
    let first = store.add_proposal(ID, draft("5"))?;
    let second = store.add_proposal(ID, draft("6"))?;
    assert_eq!(first.before, "4");

    let accepted = store.accept_proposal(ID, &first.id, "主管")?;
    assert!(matches!(accepted.state, ProposalState::Accepted { .. }));
    let page = store.page(ID, "OP2")?;
    assert_eq!(page.materials[1].qty_page, Quantity::Count { value: 5 });
    assert_eq!(page.overrides.len(), 1);
    assert_eq!(page.overrides[0].revision, 2);
    assert_eq!(op_state(&store)?, WorkState::Draft);

    assert!(is_conflict(store.accept_proposal(ID, &second.id, "主管")));
    store.reject_proposal(ID, &second.id, "主管", Some("已按 5 件采纳"))?;
    assert!(is_conflict(store.accept_proposal(ID, &first.id, "主管")));

    let note = store.add_proposal(
        ID,
        ProposalDraft {
            target: FieldRef::Text {
                section: TextSection::Steps,
                index: Some(1),
            },
            ..draft("核对间隙")
        },
    )?;
    store.reject_proposal(ID, &note.id, "主管", None)?;

    let rev2 = store.generate(ID)?;
    assert_eq!(rev2.number, 2);
    assert_eq!(store.gate(ID, 2)?.gate, SignGate::Ready);
    Ok(())
}

/// 把存储里的项目原样导出成导入目录的格式。
fn export(store: &Store, out: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(out.join("pages"))?;
    fs::create_dir_all(out.join("templates"))?;
    fs::create_dir_all(out.join("media"))?;
    fs::create_dir_all(out.join("revisions"))?;
    fs::write(
        out.join("library.json"),
        serde_json::to_vec(&store.library()?)?,
    )?;
    fs::write(
        out.join("project.json"),
        serde_json::to_vec(&store.project(ID)?)?,
    )?;
    for page in store.pages(ID)? {
        fs::write(
            out.join("pages").join(format!("{}.json", page.id)),
            serde_json::to_vec(&page)?,
        )?;
    }
    fs::copy(
        store.root().join("library/templates/test.xlsx"),
        out.join("templates/test.xlsx"),
    )?;
    fs::copy(
        store.project_file(ID, "media/a.png")?,
        out.join("media/a.png"),
    )?;
    let review = store.review(ID)?;
    for rev in &review.revisions {
        fs::copy(
            store.project_file(ID, &rev.file.path)?,
            out.join(&rev.file.path),
        )?;
    }
    fs::write(out.join("review.json"), serde_json::to_vec(&review)?)?;
    Ok(())
}

#[test]
fn import_is_idempotent_and_drops_mismatched_signatures() -> TestResult {
    let (dir, mut source) = store()?;
    let rev = source.generate(ID)?;
    source.sign(ID, 1, &rev.file.sha256, "编制人", SignRole::Drafter)?;
    let out = dir.path().join("export");
    export(&source, &out)?;

    let mut target = Store::open(dir.path().join("target"))?;
    let first = target.import(&out, false)?;
    assert_eq!(first.project, ProjectImport::Created);
    assert_eq!(first.library_added, 1);
    assert_eq!((first.files_copied, first.revisions_added), (2, 1));
    assert_eq!(first.signatures, 1);
    assert!(first.dropped.is_empty(), "{:?}", first.dropped);
    let review = target.review_state(ID)?;
    assert_eq!(review.gates[0].gate, SignGate::Ready);
    assert_eq!(
        serde_json::to_value(&review.workbook_freshness)?,
        json!([
            {"revision":1, "state":"unknown"}
        ])
    );
    assert_eq!(target.pages(ID)?, source.pages(ID)?);

    let second = target.import(&out, false)?;
    assert_eq!(second.project, ProjectImport::Unchanged);
    assert_eq!(
        (
            second.library_added,
            second.files_copied,
            second.revisions_added
        ),
        (0, 0, 0)
    );
    assert_eq!((second.revisions_kept, second.signatures), (1, 0));
    assert_eq!(target.review(ID)?.signatures.len(), 1);

    let mut changed = source.pages(ID)?;
    changed[0].steps.push("清洁".into());
    fs::write(out.join("pages/OP2.json"), serde_json::to_vec(&changed[0])?)?;
    assert!(is_conflict(target.import(&out, false)));
    assert_eq!(target.import(&out, true)?.project, ProjectImport::Replaced);
    assert_eq!(target.page(ID, "OP2")?.steps.len(), 3);

    let mut review: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("review.json"))?)?;
    review["signatures"][0]["sha256"] = json!("0000");
    fs::write(out.join("review.json"), serde_json::to_vec(&review)?)?;
    let mut other = Store::open(dir.path().join("other"))?;
    let report = other.import(&out, false)?;
    assert_eq!((report.signatures, report.dropped.len()), (0, 1));
    Ok(())
}

#[test]
fn replacing_a_recipe_retires_its_old_ingest_without_deleting_originals() -> TestResult {
    let (dir, mut store) = store()?;
    let source = dir.path().join("route.csv");
    fs::write(&source, "工序号,工序名称\nOP2,装配支架\n")?;
    let step = dir.path().join("assembly");
    fs::write(&step, "ISO-10303-21;\nEND-ISO-10303-21;")?;
    let route = read_route(&source)?;
    let mut imported = project()?;
    imported.id = IMPORTED.into();
    imported.route = route.operations;
    let original = store.create_project(
        ProductDraft {
            project: imported,
            bom: Vec::new(),
            bom_fields: Vec::new(),
            bom_sheets: Vec::new(),
            matches: MatchReport {
                lines: Vec::new(),
                unmatched_occurrences: Vec::new(),
                absorbed: Vec::new(),
            },
            allocations: Vec::new(),
            findings: route.findings,
        },
        &[
            SourceFile {
                name: "route.csv",
                path: &source,
            },
            SourceFile {
                name: "assembly",
                path: &step,
            },
        ],
        Some(1),
        None,
    )?;
    let original_page = store.page(IMPORTED, "OP2")?;
    let archived = store.project_file(IMPORTED, "ingest.json")?;
    let archive_contents = fs::read(&archived)?;
    let out = dir.path().join("same-project");
    fs::create_dir_all(out.join("pages"))?;
    fs::write(out.join("project.json"), serde_json::to_vec(&original)?)?;
    let page_path = out.join("pages/OP2.json");
    fs::write(&page_path, serde_json::to_vec(&original_page)?)?;

    assert_eq!(store.import(&out, true)?.project, ProjectImport::Unchanged);
    assert_eq!(
        store.ingest_record(IMPORTED)?.sources[0].path,
        "sources/route.csv"
    );
    let (step_path, step_record) = store.step_source(IMPORTED)?;
    assert_eq!(step_record, store.ingest_record(IMPORTED)?.sources[1]);
    assert_eq!(step_record.path, "sources/assembly");
    assert_eq!(fs::read(&step_path)?, fs::read(step)?);
    // 旧记录没有几何角色，仍可按文件头找到这个没有扩展名的原件。
    fs::write(
        &archived,
        serde_json::to_vec(&store.ingest_record(IMPORTED)?)?,
    )?;
    assert_eq!(
        store.step_source(IMPORTED)?,
        (step_path.clone(), step_record)
    );
    fs::write(&archived, &archive_contents)?;
    assert!(matches!(
        store.step_source(ID),
        Err(StoreError::NotFound(_))
    ));

    let mut legacy_page = original_page;
    legacy_page.steps = vec!["从已编制的工艺资料导入".into()];
    fs::write(&page_path, serde_json::to_vec(&legacy_page)?)?;
    assert!(is_conflict(store.import(&out, false)));
    assert!(store.ingest_record(IMPORTED).is_ok());
    assert_eq!(store.import(&out, true)?.project, ProjectImport::Replaced);

    let root = store.root().to_owned();
    drop(store);
    let mut reopened = Store::open(root)?;
    let attempt = reopened.save_recipe(
        IMPORTED,
        "OP2",
        RecipeUpdate {
            by: "工程师".into(),
            base_version: None,
            basis: "旧导入的证据".into(),
            kind: OperationKind::Assembly,
            hsf: false,
            esd: false,
            no_new_material: true,
            steps: vec!["本不该写入的步骤".into()],
            materials: Vec::new(),
            parameters: Vec::new(),
        },
    );
    assert!(matches!(attempt, Err(StoreError::NotFound(_))));
    assert!(matches!(
        reopened.ingest_record(IMPORTED),
        Err(StoreError::NotFound(_))
    ));
    assert!(matches!(
        reopened.step_source(IMPORTED),
        Err(StoreError::NotFound(_))
    ));
    assert!(step_path.is_file(), "已废止的 STEP 仍保存在项目档案中");
    assert_eq!(reopened.page(IMPORTED, "OP2")?, legacy_page);
    assert_eq!(fs::read(archived)?, archive_contents);
    assert_eq!(
        fs::read(reopened.project_file(IMPORTED, "sources/route.csv")?)?,
        fs::read(source)?
    );
    Ok(())
}

/// 生成两个不同颜色的 1×1 PNG，外壳共用，仅 IDAT 不同。
fn pixel(warm: bool) -> Vec<u8> {
    let header =
        b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0\x90\x77\x53\xde";
    let idat = if warm {
        b"\0\0\0\x0cIDAT\x78\x9c\x63\xf8\xbf\x25\0\0\x04\xb9\x02\x04\x4e\xec\x8a\x04"
    } else {
        b"\0\0\0\x0cIDAT\x78\x9c\x63\x58\x75\xe2\x03\0\x04\x82\x02\x63\x35\xe8\x7e\x36"
    };
    let end = b"\0\0\0\0IEND\xae\x42\x60\x82";
    [header.as_slice(), idat, end].concat()
}

fn use_valid_template_logo(store: &Store) -> TestResult {
    let path = store.root().join("library/templates/test.xlsx");
    let mut template = Package::from_bytes(&fs::read(&path)?)?;
    let logo = template
        .names()
        .find(|name| template.get(name) == Some(b"logo"))
        .ok_or("missing template logo")?
        .to_owned();
    template.set(logo, pixel(true));
    fs::write(path, template.to_bytes()?)?;
    Ok(())
}

#[test]
fn opaque_legacy_image_changes_need_review_even_when_sheet_parts_are_identical() -> TestResult {
    use std::io::{Cursor, Write};
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    let (_dir, mut store) = store()?;
    use_valid_template_logo(&store)?;
    let page = store.page(ID, "OP2")?;
    let panel = &page.panels[0];
    assert!(
        panel.archived_image_digest().is_none(),
        "普通历史图片没有出图摘要"
    );
    let source = store.project_file(ID, &panel.image)?;
    let original_image = pixel(false);
    fs::write(&source, &original_image)?;

    let r1 = store.generate(ID)?;
    let signature = store.sign(
        ID,
        r1.number,
        &r1.file.sha256,
        "现场工程师",
        SignRole::Reviewer,
    )?;
    let (_, original) = store.revision_bytes(ID, r1.number)?;
    let original_package = Package::from_bytes(&original)?;
    let parsed = Workbook::open_for_receipt(&original)?;
    let pictures = parsed.receipt_pictures()?;
    let saved = pictures
        .iter()
        .find(|pic| pic.name == panel.id)
        .ok_or("missing legacy picture")?;
    assert_eq!(saved.sheet, page.sheet_name);
    assert_eq!(saved.bytes, original_image);

    // 同一份工作簿重新压缩 ZIP，实际内嵌图仍是原始字节。
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(1));
    for name in original_package.names() {
        zip.start_file(name, options)?;
        zip.write_all(original_package.get(name).ok_or("missing original part")?)?;
    }
    let repacked = zip.finish()?.into_inner();
    assert_ne!(repacked, original);
    let r2 = store.upload(ID, "重新压缩.xlsx", &repacked)?;
    assert_eq!(r2.parent, Some(r1.number));
    let unchanged = store
        .review(ID)?
        .diffs
        .into_iter()
        .find(|diff| diff.to == r2.number)
        .ok_or("missing repack comparison")?;
    assert!(unchanged.changes.is_empty(), "{unchanged:?}");
    assert_eq!(store.gate(ID, r2.number)?.gate, SignGate::Ready);

    // 替换图片数据，不改工作表、形状名、锚点、绘图 XML 或关系。
    let changed_image = pixel(true);
    let mut edited = original_package.clone();
    edited.set(saved.media_part.clone(), changed_image.clone());
    let changed = edited.to_bytes()?;
    for name in original_package.names() {
        if name != saved.media_part {
            assert_eq!(edited.get(name), original_package.get(name), "{name}");
        }
    }
    let parsed_after = Workbook::open_for_receipt(&changed)?;
    let pictures_after = parsed_after.receipt_pictures()?;
    let replacement = pictures_after
        .iter()
        .find(|pic| pic.name == panel.id)
        .ok_or("missing replacement")?;
    assert_eq!(replacement.sheet, saved.sheet);
    assert_eq!(replacement.from_cell, saved.from_cell);
    assert_eq!(replacement.to_cell, saved.to_cell);
    assert_eq!(replacement.bytes, changed_image);
    if let Some(out) = std::env::var_os("SOP_LEGACY_DIFF_TEST_EXPORT") {
        let out = std::path::PathBuf::from(out);
        fs::write(out.join("signed-r1.xlsx"), &original)?;
        fs::write(out.join("repacked-r2.xlsx"), &repacked)?;
        fs::write(out.join("changed-r3.xlsx"), &changed)?;
    }
    let r3 = store.upload(ID, "换了历史图片.xlsx", &changed)?;
    assert_eq!(r3.parent, Some(r2.number));
    let gate = store.gate(ID, r3.number)?;
    assert_eq!(
        gate.gate,
        SignGate::NeedsConfirmation,
        "只有图字节发生实际变化也须复审"
    );
    assert_eq!(gate.unchecked.len(), 1, "{gate:?}");
    assert!(
        matches!(&gate.unchecked[0], FileChange::FileOnly { page_id: Some(id), description }
        if id == &page.id && description.contains(&panel.id))
    );
    assert!(matches!(
        store.sign(
            ID,
            r3.number,
            &r3.file.sha256,
            "现场工程师",
            SignRole::Reviewer
        ),
        Err(StoreError::Conflict(_))
    ));
    store.confirm(
        ID,
        r3.number,
        &r3.file.sha256,
        "现场工程师",
        Some("已核对历史图片"),
    )?;
    assert_eq!(store.gate(ID, r3.number)?.gate, SignGate::Ready);
    assert_eq!(store.revision_bytes(ID, r1.number)?.1, original);
    assert_eq!(store.revision_bytes(ID, r3.number)?.1, changed);
    assert_eq!(store.review(ID)?.signatures, [signature]);
    assert_eq!(fs::read(source)?, original_image, "不能覆盖原有图片来源");
    Ok(())
}

fn blank_panel(view_id: &str, rect: Rect, warm: bool) -> Result<RenderedPanel, Box<dyn Error>> {
    let view: View = serde_json::from_value(json!({
        "id": view_id, "purpose": "localAssembly",
        "source": { "kind": "cad", "recipe": {
            "selectors": [], "camera": {
                "eye": [1.0, 1.0, 1.0], "target": [0.0, 0.0, 0.0], "up": [0.0, 0.0, 1.0],
                "projection": "orthographic", "scale": 1.0
            },
            "resolution": [1, 1], "units": "millimeter", "intent": "装配位置",
            "side": "front", "verified": []
        }},
        "anchors": []
    }))?;
    Ok(RenderedPanel {
        view,
        rect,
        callouts: Vec::new(),
        png: pixel(warm),
    })
}

fn attach_blank(store: &mut Store, view_id: &str, rect: Rect) -> Result<Page, Box<dyn Error>> {
    Ok(store.attach_view(ID, "OP2", blank_panel(view_id, rect, false)?)?)
}

fn panel_ids(page: &Page) -> Vec<String> {
    page.panels.iter().map(|panel| panel.id.clone()).collect()
}

#[test]
fn panel_cells_replace_what_they_cover_in_their_own_slot() -> TestResult {
    let (_dir, mut store) = store()?;
    let original = panel_ids(&store.page(ID, "OP2")?);
    let whole = store.page(ID, "OP2")?.panels[0].rect;
    let half = |index: i32| Rect {
        x: whole.x + index * whole.cx / 2,
        cx: whole.cx / 2,
        ..whole
    };
    let with = |extra: &[&str]| {
        let mut ids = original.clone();
        ids.extend(extra.iter().map(|id| (*id).to_owned()));
        ids
    };

    attach_blank(&mut store, "Panel_OP2_5", whole)?;
    let left = attach_blank(&mut store, "Panel_OP2_5_0of2", half(0))?;
    assert_eq!(
        panel_ids(&left),
        with(&["Panel_OP2_5_0of2"]),
        "分格撤下整图，别的图位不动"
    );
    let both = attach_blank(&mut store, "Panel_OP2_5_1of2", half(1))?;
    assert_eq!(
        panel_ids(&both),
        with(&["Panel_OP2_5_0of2", "Panel_OP2_5_1of2"])
    );
    let back = attach_blank(&mut store, "Panel_OP2_5", whole)?;
    assert_eq!(panel_ids(&back), with(&["Panel_OP2_5"]), "整图撤下两格");
    let views: Vec<String> = store
        .project(ID)?
        .views
        .into_iter()
        .map(|view| view.id)
        .collect();
    assert_eq!(views, ["Panel_OP2_5"]);

    // 第一轮出左格撤下整图，第二轮出右格。先撤第一轮会让整图挂不回去，要先撤第二轮。
    let (cid, first) = running_turn(&mut store)?;
    store.attach_view_draft(
        ID,
        "OP2",
        blank_panel("Panel_OP2_5_0of2", half(0), true)?,
        &render_draft(&first),
    )?;
    store.finish_turn(&first, TurnOutcome::Completed)?;
    let second = store
        .start_turn(&cid, message("再出右格"), ChatMode::Dispatch, model())?
        .id;
    store.attach_view_draft(
        ID,
        "OP2",
        blank_panel("Panel_OP2_5_1of2", half(1), true)?,
        &render_draft(&second),
    )?;
    store.finish_turn(&second, TurnOutcome::Completed)?;
    let both = with(&["Panel_OP2_5_0of2", "Panel_OP2_5_1of2"]);
    assert!(matches!(
        store.revert_turn(&first, "工程师"),
        Err(StoreError::Conflict(reason)) if reason.contains("第 2 轮的草稿图 Panel_OP2_5_1of2")
    ));
    assert_eq!(panel_ids(&store.page(ID, "OP2")?), both, "拒绝时页上不动");
    store.revert_turn(&second, "工程师")?;
    store.revert_turn(&first, "工程师")?;
    assert_eq!(
        panel_ids(&store.page(ID, "OP2")?),
        with(&["Panel_OP2_5"]),
        "两轮都撤回后，工程师原来的整图回到图位上"
    );

    // 右格是工程师自己出的：撤回这一轮时整图不挂回，右格留着。
    let third = store
        .start_turn(&cid, message("再出左格"), ChatMode::Dispatch, model())?
        .id;
    store.attach_view_draft(
        ID,
        "OP2",
        blank_panel("Panel_OP2_5_0of2", half(0), false)?,
        &render_draft(&third),
    )?;
    store.finish_turn(&third, TurnOutcome::Completed)?;
    attach_blank(&mut store, "Panel_OP2_5_1of2", half(1))?;
    store.revert_turn(&third, "工程师")?;
    assert_eq!(
        panel_ids(&store.page(ID, "OP2")?),
        with(&["Panel_OP2_5_1of2"])
    );
    Ok(())
}

#[test]
fn rendered_view_replaces_only_its_panel_and_keeps_revision_media() -> TestResult {
    use sop_model::ViewSource;

    let (_dir, mut store) = store()?;
    let mut library = store.library()?;
    library.layouts[0].map.panel_slots.push("E6:H8".into());
    store.put_library(&library)?;
    let original = store.page(ID, "OP2")?;
    let mut view: View = serde_json::from_value(json!({
        "id": "Panel_OP2_1", "purpose": "localAssembly",
        "source": { "kind": "cad", "recipe": {
            "selectors": [], "camera": {
                "eye": [1.0, 1.0, 1.0], "target": [0.0, 0.0, 0.0], "up": [0.0, 0.0, 1.0],
                "projection": "orthographic", "scale": 1.0
            },
            "resolution": [1, 1], "units": "millimeter", "intent": "装配位置",
            "side": "front", "verified": []
        }},
        "anchors": []
    }))?;
    let mut callout = original.callouts[0].clone();
    callout.id = "Callout_OP2_1_0".into();
    callout.text = "装入位置".into();
    let first_png = pixel(false);
    let rect = Rect {
        x: 2_400_000,
        ..original.panels[0].rect
    };
    let shift = rect.x - original.panels[0].rect.x;
    callout.rect.x += shift;
    callout.tip.x += shift;
    let first = store.attach_view(
        ID,
        "OP2",
        RenderedPanel {
            view: view.clone(),
            rect,
            callouts: vec![callout.clone()],
            png: first_png.clone(),
        },
    )?;
    let first_image = format!("media/{}.png", &sha256_hex(&first_png)[..16]);
    assert_eq!(first.panels[1].image, first_image);
    assert_eq!(first.panels[1].id, view.id);
    assert_eq!(first.panels[1].view_id, view.id);
    assert_eq!(first.callouts[1].panel_id, view.id);
    assert_eq!(first.panels[0], original.panels[0]);
    assert_eq!(first.callouts[0], original.callouts[0]);
    assert_eq!(store.project(ID)?.views, [view.clone()]);
    let rev1 = store.generate(ID)?;
    let first_signature = store.sign(
        ID,
        rev1.number,
        &rev1.file.sha256,
        "批准人",
        SignRole::Approver,
    )?;
    let signed = WorkState::Signed {
        revision: rev1.number,
    };
    assert_eq!(op_state(&store)?, signed);
    assert_eq!(
        store.attach_view(
            ID,
            "OP2",
            RenderedPanel {
                view: view.clone(),
                rect,
                callouts: vec![callout.clone()],
                png: first_png.clone(),
            },
        )?,
        first
    );
    assert_eq!(op_state(&store)?, signed, "原样重挂不改变工序状态");

    let ViewSource::Cad { recipe } = &mut view.source else {
        unreachable!("合成视图使用 CAD 配方");
    };
    recipe.intent = "复核装配面".into();
    callout.id = "Callout_OP2_1_1".into();
    callout.text = "核对装配面".into();
    let next_png = pixel(true);
    let next_image = format!("media/{}.png", &sha256_hex(&next_png)[..16]);
    let next_path = store.project_file(ID, &next_image)?;
    let replacement = || RenderedPanel {
        view: view.clone(),
        rect,
        callouts: vec![callout.clone()],
        png: next_png.clone(),
    };
    let before_failure = store.project(ID)?;
    let mut invalid_panel = replacement();
    invalid_panel.view.id = "legacy-view".into();
    assert!(matches!(
        store.attach_view(ID, "OP2", invalid_panel),
        Err(StoreError::Invalid(reason)) if reason.contains("Panel_")
    ));
    let mut invalid_callout = replacement();
    invalid_callout.callouts[0].id = "legacy-callout".into();
    assert!(matches!(
        store.attach_view(ID, "OP2", invalid_callout),
        Err(StoreError::Invalid(reason)) if reason.contains("Callout_")
    ));
    let mut duplicate = replacement();
    duplicate.callouts.push(duplicate.callouts[0].clone());
    assert!(matches!(
        store.attach_view(ID, "OP2", duplicate),
        Err(StoreError::Invalid(reason)) if reason.contains("重复")
    ));
    assert!(!next_path.exists());
    fs::write(&next_path, &first_png)?;
    assert!(matches!(
        store.attach_view(ID, "OP2", replacement()),
        Err(StoreError::Integrity(_))
    ));
    assert_eq!(store.project(ID)?, before_failure);
    assert_eq!(store.page(ID, "OP2")?, first);
    assert_eq!(fs::read(&next_path)?, first_png);
    fs::remove_file(&next_path)?;

    let second = store.attach_view(ID, "OP2", replacement())?;
    assert_eq!(second.panels.len(), 2);
    assert_eq!(second.panels[0], original.panels[0]);
    assert_eq!(second.panels[1].image, next_image);
    assert_eq!(second.callouts.len(), 2);
    assert_eq!(second.callouts[0], original.callouts[0]);
    assert_eq!(second.callouts[1].id, callout.id);
    assert_eq!(store.attach_view(ID, "OP2", replacement())?, second);
    assert_eq!(store.project(ID)?.views, [view.clone()]);
    assert_eq!(op_state(&store)?, WorkState::Draft);
    assert_eq!(
        store.review(ID)?.signatures,
        std::slice::from_ref(&first_signature)
    );
    assert_eq!(fs::read(store.project_file(ID, &first_image)?)?, first_png);
    assert_eq!(fs::read(next_path)?, next_png);

    let rev2 = store.generate(ID)?;
    assert_eq!(
        serde_json::to_value(&store.review_state(ID)?.workbook_freshness)?,
        json!([
            {"revision":rev1.number,"state":"stale"}, {"revision":rev2.number,"state":"current"}
        ])
    );
    let image_path = store.project_file(ID, &next_image)?;
    fs::remove_file(&image_path)?;
    assert_eq!(
        serde_json::to_value(&store.review_state(ID)?.workbook_freshness)?,
        json!([
            {"revision":rev1.number,"state":"unknown"}, {"revision":rev2.number,"state":"unknown"}
        ])
    );
    fs::write(&image_path, &first_png)?;
    assert!(matches!(
        store.generate(ID),
        Err(StoreError::Integrity(reason))
            if reason.contains("OP2") && reason.contains("Panel_OP2_1") && reason.contains("与归档摘要不符")
    ));
    assert_eq!(
        store.latest_revision(ID)?.map(|rev| rev.number),
        Some(rev2.number)
    );
    assert_eq!(fs::read(&image_path)?, first_png);
    fs::write(image_path, &next_png)?;
    let mut amended = replacement();
    let ViewSource::Cad { recipe } = &mut amended.view.source else {
        unreachable!("合成视图使用 CAD 配方");
    };
    recipe.intent = "再核对装配面".into();
    store.attach_view(ID, "OP2", amended)?;
    assert_eq!(
        store.gate(ID, rev2.number)?.gate,
        SignGate::NeedsConfirmation
    );
    store.confirm(
        ID,
        rev2.number,
        &rev2.file.sha256,
        "工程师",
        Some("复核修订配图"),
    )?;
    let second_signature = store.sign(
        ID,
        rev2.number,
        &rev2.file.sha256,
        "批准人",
        SignRole::Approver,
    )?;
    assert_eq!(
        op_state(&store)?,
        WorkState::Draft,
        "旧文件署名不应批准工作页"
    );
    assert_eq!(
        store.review(ID)?.signatures,
        [first_signature, second_signature]
    );
    for (revision, label, png) in [
        (rev1, "Callout_OP2_1_0", first_png),
        (rev2, "Callout_OP2_1_1", next_png),
    ] {
        let (_, bytes) = store.revision_bytes(ID, revision.number)?;
        let book = BookView::open(&bytes)?;
        let sheet = book.sheet("工序二")?;
        assert!(sheet.shape("Panel_OP2_1").is_some());
        assert!(sheet.shape(label).is_some());
        let pkg = Package::from_bytes(&bytes)?;
        assert!(pkg.names().any(|name| {
            name.starts_with("xl/media/") && pkg.get(name) == Some(png.as_slice())
        }));
        let layout = layout()?;
        let template = extract_template(&SourceBook::from_package(pkg)?, "工序二", &layout)?;
        let template_book = BookView::open(&template.to_package("模板", &layout)?.to_bytes()?)?;
        let sheet = template_book.sheet("模板")?;
        assert!(sheet.shape("Panel_OP2_1").is_none());
        assert!(sheet.shape(label).is_none());
    }
    Ok(())
}

fn model() -> ModelRef {
    ModelRef {
        provider_id: "local".into(),
        model: "test-model".into(),
    }
}

fn agent() -> Actor {
    Actor::Agent { model: model() }
}

fn message(text: &str) -> UserMessage {
    UserMessage {
        text: text.into(),
        mentions: Vec::new(),
        focus: None,
        attachments: Vec::new(),
    }
}

/// 归到示例项目的对话里正在运行的一轮。
fn running_turn(store: &mut Store) -> Result<(String, String), Box<dyn Error>> {
    let conversation =
        store.create_conversation("补齐工序二", Some(ID), ChatMode::Dispatch, model())?;
    let turn = store.start_turn(
        &conversation.id,
        message("按 BOM 补齐用量"),
        ChatMode::Dispatch,
        model(),
    )?;
    Ok((conversation.id, turn.id))
}

/// 工序二第二个图位的视图。
fn op2_view() -> Result<View, serde_json::Error> {
    serde_json::from_value(json!({
        "id": "Panel_OP2_1", "purpose": "localAssembly",
        "source": { "kind": "cad", "recipe": {
            "selectors": [], "camera": {
                "eye": [1.0, 1.0, 1.0], "target": [0.0, 0.0, 0.0], "up": [0.0, 0.0, 1.0],
                "projection": "orthographic", "scale": 1.0
            },
            "resolution": [1, 1], "units": "millimeter", "intent": "装配位置",
            "side": "front", "verified": []
        }},
        "anchors": []
    }))
}

fn render_draft(turn: &str) -> RenderDraft {
    RenderDraft {
        turn_id: turn.into(),
        actor: agent(),
        rationale: "看清装入位置".into(),
        sources: Vec::new(),
    }
}

#[test]
fn repeated_excel_saves_do_not_clear_unreviewed_replacement_of_a_recorded_operation_image()
-> TestResult {
    use sop_model::{Selector, SelectorRole, ViewSource};
    use sop_writer::grid::Grid;

    let (_dir, mut store) = store()?;
    use_valid_template_logo(&store)?;
    let mut project = project()?;
    let mut op3 = project.route[0].clone();
    op3.id = "OP3".into();
    op3.code = "OP3".into();
    project.route.push(op3);
    let mut sheet3 = project.book[0].clone();
    sheet3.sheet_name = "工序三".into();
    sheet3.operation_id = Some("OP3".into());
    project.book.push(sheet3);
    let mut first = recipe()?;
    let mut second = page("OP3", "工序三", 2, tools())?;
    first.materials[1].occurrences = vec!["2/4".into()];
    second.materials[1].part_no = "M-003".into();
    // 文字相同，但这行没有预设的 STEP 实例；图来自显式选择，而不是用同名料回填。
    assert_eq!(first.materials[1].name, second.materials[1].name);
    assert!(second.materials[1].occurrences.is_empty());
    for page in [&mut first, &mut second] {
        page.panels.clear();
        page.callouts.clear();
    }
    store.put_project(&project, &[first.clone(), second.clone()])?;
    let (_, turn) = running_turn(&mut store)?;
    let rect = Grid::new(&layout()?.map.grid)?.area("A6:D8")?;
    let mut draft = render_draft(&turn);
    let first_png = pixel(false);
    let second_png = pixel(true);
    for (page, selection, png) in [(&first, "2/4", &first_png), (&second, "2/5", &second_png)] {
        let mut view = op2_view()?;
        view.id = format!("Panel_{}_0", page.id);
        let ViewSource::Cad { recipe } = &mut view.source else {
            return Err("expected CAD recipe".into());
        };
        recipe.selectors = vec![Selector {
            occurrence_path: selection.into(),
            role: SelectorRole::Focus,
        }];
        draft.sources = vec![Source {
            kind: SourceKind::Cad,
            reference: selection.into(),
            note: None,
        }];
        let before = store.versioned_page(ID, &page.id)?;
        store.attach_view_draft(
            ID,
            &page.id,
            RenderedPanel {
                view: view.clone(),
                rect,
                callouts: Vec::new(),
                png: png.clone(),
            },
            &draft,
        )?;
        let after = store.versioned_page(ID, &page.id)?;
        assert_eq!(after.version, before.version + 1);
        assert_eq!(after.page.materials, page.materials);
        let saved = store.project(ID)?;
        assert!(saved.views.contains(&view), "精确的 CAD 选件应随配图保存");
        let writes = store.page_drafts(ID, &page.id)?;
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].base_version, before.version);
        assert_eq!(writes[0].actor, draft.actor);
        assert_eq!(writes[0].sources, draft.sources);
    }
    assert!(store.review(ID)?.signatures.is_empty());
    assert_eq!(store.confirm_all_drafts(ID, "现场工程师")?.len(), 2);
    let r1 = store.generate(ID)?;
    let original_signature = store.sign(
        ID,
        r1.number,
        &r1.file.sha256,
        "现场复审",
        SignRole::Reviewer,
    )?;
    let (_, original) = store.revision_bytes(ID, r1.number)?;
    let xlsx = BookView::open(&original)?;
    let independent = Workbook::open_for_receipt(&original)?;
    let pictures = independent.receipt_pictures()?;
    for (page, part, png) in [
        (&first, "M-002", &first_png),
        (&second, "M-003", &second_png),
    ] {
        let sheet = xlsx.sheet(&page.sheet_name)?;
        assert_eq!(
            sheet.text("D2")?.as_deref(),
            Some(page.operation_id.as_str())
        );
        assert_eq!(sheet.text("A6")?.as_deref(), Some(part));
        let id = format!("Panel_{}_0", page.id);
        let picture = pictures
            .iter()
            .find(|pic| pic.sheet == page.sheet_name && pic.name == id)
            .ok_or("missing embedded picture")?;
        assert_eq!(picture.from_cell.as_deref(), Some("A6"));
        assert_eq!(picture.bytes, png);
    }

    // Excel 的替换图片保留形状名和锚点，只替换第二道工序的内嵌图片。
    let other_part = pictures
        .iter()
        .find(|pic| pic.name == "Panel_OP3_0")
        .ok_or("missing OP3 picture")?;
    let mut package = Package::from_bytes(&original)?;
    package.set(&other_part.media_part, first_png.clone());
    let returned = package.to_bytes()?;
    let r2 = store.upload(ID, "换过图片.xlsx", &returned)?;
    // 同一份图再另存一次。自己的上一版也已是错图，不能靠版本差异确认其身份。
    let rebound_xml = format!("{}\n", package.text("xl/workbook.xml")?);
    package.set("xl/workbook.xml", rebound_xml.into_bytes());
    let saved_again = package.to_bytes()?;
    assert_ne!(saved_again, returned);
    if let Some(out) = std::env::var_os("SOP_CAD_BINDING_TEST_EXPORT") {
        let out = std::path::PathBuf::from(out);
        fs::write(out.join("original.xlsx"), &original)?;
        fs::write(out.join("returned-again.xlsx"), &saved_again)?;
    }
    let r3 = store.upload(ID, "再次另存.xlsx", &saved_again)?;
    assert_eq!(r3.parent, Some(r2.number));
    let returned_book = Workbook::open_for_receipt(&saved_again)?;
    let returned_pictures = returned_book.receipt_pictures()?;
    let replaced = returned_pictures
        .iter()
        .find(|pic| pic.name == "Panel_OP3_0")
        .ok_or("missing replaced embedded picture")?;
    assert_eq!(replaced.sheet, second.sheet_name);
    assert_eq!(replaced.from_cell.as_deref(), Some("A6"));
    assert_eq!(replaced.bytes, first_png);
    assert_eq!(
        [
            store.gate(ID, r2.number)?.gate,
            store.gate(ID, r3.number)?.gate
        ],
        [SignGate::NeedsConfirmation; 2],
        "同名同槽并不表示与原选件图相同"
    );
    let state = store.review(ID)?;
    let audit = &state
        .audits
        .iter()
        .find(|audit| audit.revision == r3.number)
        .ok_or("missing return audit")?;
    let images: Vec<_> = audit
        .findings
        .iter()
        .filter(|finding| matches!(finding.target, FieldRef::Panel { .. }))
        .collect();
    assert_eq!(images.len(), 1, "{audit:?}");
    assert_eq!(images[0].page_id.as_deref(), Some("OP3"));
    assert_eq!(
        images[0].target,
        FieldRef::Panel {
            id: "Panel_OP3_0".into()
        }
    );
    assert_eq!(images[0].severity, Severity::Review);
    assert_eq!(store.revision_bytes(ID, r1.number)?.1, original);
    assert_eq!(state.signatures, [original_signature]);
    assert!(matches!(
        store.sign(
            ID,
            r3.number,
            &r3.file.sha256,
            "现场复审",
            SignRole::Reviewer
        ),
        Err(StoreError::Conflict(_))
    ));
    store.confirm(
        ID,
        r3.number,
        &r3.file.sha256,
        "现场复审",
        Some("已核对返稿配图"),
    )?;
    assert_eq!(store.gate(ID, r3.number)?.gate, SignGate::Ready);
    Ok(())
}

#[test]
fn undoing_agent_drafts_oldest_first_does_not_bring_back_a_withdrawn_value() -> TestResult {
    let (_dir, mut store) = store()?;
    let original = store.page(ID, "OP2")?;
    let rect = original.panels[0].rect;
    let render = |png: Vec<u8>| -> Result<RenderedPanel, serde_json::Error> {
        Ok(RenderedPanel {
            view: op2_view()?,
            rect,
            callouts: Vec::new(),
            png,
        })
    };
    let version = |store: &Store| store.versioned_page(ID, "OP2").map(|p| p.version);
    let (cid, first) = running_turn(&mut store)?;
    store.attach_view_draft(ID, "OP2", render(pixel(false))?, &render_draft(&first))?;
    store.write_drafts(
        ID,
        "OP2",
        &first,
        &agent(),
        version(&store)?,
        vec![qty("5")],
    )?;
    store.finish_turn(&first, TurnOutcome::Completed)?;
    let second = store
        .start_turn(&cid, message("换个角度"), ChatMode::Dispatch, model())?
        .id;
    store.attach_view_draft(ID, "OP2", render(pixel(true))?, &render_draft(&second))?;
    store.write_drafts(
        ID,
        "OP2",
        &second,
        &agent(),
        version(&store)?,
        vec![qty("6")],
    )?;
    store.finish_turn(&second, TurnOutcome::Completed)?;

    store.revert_turn(&first, "工程师")?;
    assert_eq!(
        store.page(ID, "OP2")?.panels[1].image,
        format!("media/{}.png", &sha256_hex(&pixel(true))[..16]),
        "后一轮的图还在"
    );
    store.revert_turn(&second, "工程师")?;
    let page = store.page(ID, "OP2")?;
    assert_eq!(page.panels, original.panels, "前一轮撤回的图不再挂回来");
    assert!(store.project(ID)?.views.is_empty());
    assert_eq!(
        page.materials, original.materials,
        "前一轮撤回的用量也不回来"
    );
    assert!(store.page_drafts(ID, "OP2")?.is_empty());
    Ok(())
}

#[test]
fn undoing_render_drafts_keeps_an_engineer_rerender_with_the_same_image() -> TestResult {
    let (_dir, mut store) = store()?;
    let rect = store.page(ID, "OP2")?.panels[0].rect;
    let render = |view: View, png: Vec<u8>| RenderedPanel {
        view,
        rect,
        callouts: Vec::new(),
        png,
    };
    let mut changed = serde_json::to_value(op2_view()?)?;
    changed["source"]["recipe"]["intent"] = json!("看清锁紧方向");
    let engineer_view: View = serde_json::from_value(changed)?;

    let (cid, first) = running_turn(&mut store)?;
    store.attach_view_draft(
        ID,
        "OP2",
        render(op2_view()?, pixel(false)),
        &render_draft(&first),
    )?;
    store.finish_turn(&first, TurnOutcome::Completed)?;
    // 工程师用同一张图换了用途重出，没有草稿记录。
    store.attach_view(ID, "OP2", render(engineer_view.clone(), pixel(false)))?;
    let second = store
        .start_turn(&cid, message("换个角度"), ChatMode::Dispatch, model())?
        .id;
    store.attach_view_draft(
        ID,
        "OP2",
        render(op2_view()?, pixel(true)),
        &render_draft(&second),
    )?;
    store.finish_turn(&second, TurnOutcome::Completed)?;

    store.revert_turn(&first, "工程师")?;
    store.revert_turn(&second, "工程师")?;
    assert_eq!(store.project(ID)?.views, vec![engineer_view]);
    assert_eq!(
        store.page(ID, "OP2")?.panels[1].image,
        format!("media/{}.png", &sha256_hex(&pixel(false))[..16])
    );
    Ok(())
}

#[test]
fn undoing_a_draft_keeps_a_value_the_engineer_set_after_an_earlier_withdrawal() -> TestResult {
    let (_dir, mut store) = store()?;
    let version = |store: &Store| store.versioned_page(ID, "OP2").map(|p| p.version);
    let (cid, first) = running_turn(&mut store)?;
    store.write_drafts(
        ID,
        "OP2",
        &first,
        &agent(),
        version(&store)?,
        vec![qty("5")],
    )?;
    store.finish_turn(&first, TurnOutcome::Completed)?;
    store.revert_turn(&first, "工程师")?;
    store.generate(ID)?;
    let proposal = store.add_proposal(
        ID,
        ProposalDraft {
            page_id: "OP2".into(),
            target: qty_target(),
            after: "5".into(),
            rationale: "BOM 每台用 5 件".into(),
            sources: Vec::new(),
            author: "工艺员".into(),
        },
    )?;
    store.accept_proposal(ID, &proposal.id, "主管")?;
    let second = store
        .start_turn(&cid, message("再核对一次"), ChatMode::Dispatch, model())?
        .id;
    store.write_drafts(
        ID,
        "OP2",
        &second,
        &agent(),
        version(&store)?,
        vec![qty("6")],
    )?;
    store.finish_turn(&second, TurnOutcome::Completed)?;

    store.revert_turn(&second, "工程师")?;
    assert_eq!(
        store.page(ID, "OP2")?.materials[1].qty_page,
        Quantity::Count { value: 5 },
        "退回主管采纳的值，不退到更早被撤回的草稿之前"
    );
    Ok(())
}

#[test]
fn undoing_operation_kind_drafts_oldest_first_restores_the_original_kind() -> TestResult {
    let (_dir, mut store) = store()?;
    let op = store.page(ID, "OP2")?.operation_id;
    let kind_of = |store: &Store| -> Result<OperationKind, StoreError> {
        store
            .project(ID)?
            .route
            .iter()
            .find(|o| o.id == op)
            .map(|o| o.kind)
            .ok_or_else(|| StoreError::Invalid("没有工序二".into()))
    };
    let original = kind_of(&store)?;
    let [a, b] = if original == OperationKind::Inspection {
        [OperationKind::Testing, OperationKind::Packing]
    } else {
        [OperationKind::Inspection, OperationKind::Testing]
    };
    let kind = |kind: OperationKind| OperationDraft {
        kind: Some(kind),
        no_new_material: None,
        materials: None,
        rationale: "按工艺路线改类别".into(),
        sources: Vec::new(),
    };
    let version = |store: &Store| store.versioned_page(ID, "OP2").map(|p| p.version);
    let (cid, first) = running_turn(&mut store)?;
    store.draft_operation(ID, "OP2", &first, &agent(), version(&store)?, kind(a))?;
    store.finish_turn(&first, TurnOutcome::Completed)?;
    let second = store
        .start_turn(&cid, message("再改类别"), ChatMode::Dispatch, model())?
        .id;
    store.draft_operation(ID, "OP2", &second, &agent(), version(&store)?, kind(b))?;
    store.finish_turn(&second, TurnOutcome::Completed)?;

    store.revert_turn(&first, "工程师")?;
    assert_eq!(kind_of(&store)?, b, "后一轮的类别还在");
    store.revert_turn(&second, "工程师")?;
    assert_eq!(kind_of(&store)?, original);
    assert!(store.page_drafts(ID, "OP2")?.is_empty());
    Ok(())
}

#[test]
fn an_agent_render_is_a_page_draft_until_the_engineer_decides() -> TestResult {
    let (_dir, mut store) = store()?;
    let original = store.page(ID, "OP2")?;
    let view = op2_view()?;
    let rect = original.panels[0].rect;
    let render = |png: Vec<u8>| RenderedPanel {
        view: view.clone(),
        rect,
        callouts: Vec::new(),
        png,
    };
    let image = |png: Vec<u8>| format!("media/{}.png", &sha256_hex(&png)[..16]);
    let (_cid, turn) = running_turn(&mut store)?;
    let draft = render_draft(&turn);

    let drafted = store.attach_view_draft(ID, "OP2", render(pixel(false)), &draft)?;
    assert_eq!(drafted.panels[1].image, image(pixel(false)));
    let drafts = store.page_drafts(ID, "OP2")?;
    assert_eq!(drafts.len(), 1);
    assert_eq!(
        drafts[0].target,
        FieldRef::Panel {
            id: view.id.clone()
        }
    );
    assert_eq!(drafts[0].before, "");
    assert_eq!(drafts[0].after, image(pixel(false)));
    assert_eq!(drafts[0].actor, agent());
    let rev = store.generate(ID)?;
    assert!(
        store
            .sign(
                ID,
                rev.number,
                &rev.file.sha256,
                "批准人",
                SignRole::Approver
            )
            .is_err(),
        "Agent 的图没确认前不能署名"
    );

    // 撤回换回挂图前的样子。
    store.revert_page_drafts(ID, "OP2", "工程师")?;
    let reverted = store.page(ID, "OP2")?;
    assert_eq!(reverted.panels, original.panels);
    assert_eq!(reverted.callouts, original.callouts);
    assert!(store.project(ID)?.views.is_empty());

    // 确认后图留在页上，草稿清空。
    store.attach_view_draft(ID, "OP2", render(pixel(true)), &draft)?;
    let confirmed = store.confirm_page_drafts(ID, "OP2", "工程师")?;
    assert!(matches!(confirmed[0].state, WriteState::Confirmed { .. }));
    assert_eq!(store.page(ID, "OP2")?.panels[1].image, image(pixel(true)));
    assert!(store.page_drafts(ID, "OP2")?.is_empty());

    // 这一轮停止后才出完的图不再挂。
    store.finish_turn(&turn, TurnOutcome::Stopped)?;
    assert!(matches!(
        store.attach_view_draft(ID, "OP2", render(pixel(false)), &draft),
        Err(StoreError::Conflict(_))
    ));
    assert_eq!(store.page(ID, "OP2")?.panels[1].image, image(pixel(true)));
    Ok(())
}

fn completed_panel_draft(
    store: &mut Store,
    conversation: &str,
    warm: bool,
) -> Result<(String, Page), Box<dyn Error>> {
    let turn = store.start_turn(
        conversation,
        message("出一张装配位置图"),
        ChatMode::Dispatch,
        model(),
    )?;
    let before = store.page(ID, "OP2")?;
    let view: View = serde_json::from_value(json!({
        "id": "Panel_OP2_1", "purpose": "localAssembly",
        "source": { "kind": "cad", "recipe": {
            "selectors": [], "camera": {
                "eye": [1.0, 1.0, 1.0], "target": [0.0, 0.0, 0.0],
                "up": [0.0, 0.0, 1.0], "projection": "orthographic",
                "scale": if warm { 2.0 } else { 1.0 }
            },
            "resolution": [1, 1], "units": "millimeter", "intent": "装配位置",
            "side": "front", "verified": []
        }},
        "anchors": []
    }))?;
    let mut callout = before.callouts[0].clone();
    callout.id = "Callout_OP2_1_0".into();
    callout.text = if warm { "右侧装入" } else { "左侧装入" }.into();
    let after = store.attach_view_draft(
        ID,
        "OP2",
        RenderedPanel {
            view,
            rect: before.panels[0].rect,
            callouts: vec![callout],
            png: pixel(warm),
        },
        &RenderDraft {
            turn_id: turn.id.clone(),
            actor: agent(),
            rationale: "定位装入方向".into(),
            sources: Vec::new(),
        },
    )?;
    store.finish_turn(&turn.id, TurnOutcome::Completed)?;
    Ok((turn.id, after))
}

fn revert_two_panel_drafts(older_first: bool, legacy: bool) -> TestResult {
    let (_dir, mut store) = store()?;
    let baseline = store.page(ID, "OP2")?;
    let baseline_views = store.project(ID)?.views;
    let c = store.create_conversation("核对图位", Some(ID), ChatMode::Dispatch, model())?;
    let (older, old_page) = completed_panel_draft(&mut store, &c.id, false)?;
    let (newer, new_page) = completed_panel_draft(&mut store, &c.id, true)?;
    if legacy {
        let db = rusqlite::Connection::open(store.root().join("studio.sqlite"))?;
        assert_eq!(
            db.execute(
                "UPDATE panel_writes SET body = json_remove(body, '$.origin') WHERE project_id = ?1",
                [ID],
            )?,
            2
        );
    }
    let (rejected, pending, expected_page) = if older_first {
        (&older, &newer, &new_page)
    } else {
        (&newer, &older, &old_page)
    };

    let first = store.revert_turn(rejected, "合成核对人")?;
    assert!(matches!(first[0].state, WriteState::Reverted { .. }));
    let current = store.page(ID, "OP2")?;
    assert_eq!(current.panels, expected_page.panels);
    assert_eq!(current.callouts, expected_page.callouts);
    let drafts = store.page_drafts(ID, "OP2")?;
    assert_eq!(drafts.len(), 1);
    assert_eq!(&drafts[0].turn_id, pending);
    let draft = store.generate(ID)?;
    let review = store.review_state(ID)?;
    assert!(review.history.audits.iter().any(|audit| {
        audit.revision == draft.number
            && audit
                .findings
                .iter()
                .any(|finding| finding.id == "agent-draft:OP2")
    }));

    let second = store.revert_turn(pending, "合成核对人")?;
    assert!(matches!(second[0].state, WriteState::Reverted { .. }));
    assert!(store.page_drafts(ID, "OP2")?.is_empty());
    let restored = store.page(ID, "OP2")?;
    assert_eq!(restored.panels, baseline.panels, "已经拒绝的图不能重回版面");
    assert_eq!(restored.callouts, baseline.callouts);
    assert_eq!(store.project(ID)?.views, baseline_views);
    let restored_book = store.generate(ID)?;
    let (_, bytes) = store.revision_bytes(ID, restored_book.number)?;
    assert!(
        BookView::open(&bytes)?
            .sheet("工序二")?
            .shape("Panel_OP2_1")
            .is_none()
    );
    Ok(())
}

#[test]
fn rejected_render_drafts_restore_the_baseline_in_older_first_order() -> TestResult {
    revert_two_panel_drafts(true, false)
}

#[test]
fn rejected_render_drafts_restore_the_baseline_in_newer_first_order() -> TestResult {
    revert_two_panel_drafts(false, false)
}

#[test]
fn rejected_render_drafts_restore_the_legacy_contiguous_baseline() -> TestResult {
    revert_two_panel_drafts(true, true)
}

#[test]
fn rejected_render_drafts_preserve_a_confirmed_predecessor() -> TestResult {
    let (_dir, mut store) = store()?;
    let c = store.create_conversation("核对图位", Some(ID), ChatMode::Dispatch, model())?;
    let (_, approved) = completed_panel_draft(&mut store, &c.id, false)?;
    let approved_views = store.project(ID)?.views;
    let decisions = store.confirm_page_drafts(ID, "OP2", "合成核对人")?;
    assert!(matches!(decisions[0].state, WriteState::Confirmed { .. }));

    let (replacement, _) = completed_panel_draft(&mut store, &c.id, true)?;
    store.revert_turn(&replacement, "合成核对人")?;
    let restored = store.page(ID, "OP2")?;
    assert_eq!(restored.panels, approved.panels);
    assert_eq!(restored.callouts, approved.callouts);
    assert_eq!(store.project(ID)?.views, approved_views);
    assert!(store.page_drafts(ID, "OP2")?.is_empty());
    Ok(())
}

#[test]
fn rejected_render_drafts_follow_the_restored_predecessor_not_the_latest_old_attempt() -> TestResult
{
    let (_dir, mut store) = store()?;
    let baseline = store.page(ID, "OP2")?;
    let c = store.create_conversation("核对图位", Some(ID), ChatMode::Dispatch, model())?;
    let (older, first) = completed_panel_draft(&mut store, &c.id, false)?;
    let (middle, _) = completed_panel_draft(&mut store, &c.id, true)?;
    store.revert_turn(&middle, "合成核对人")?;
    assert_eq!(store.page(ID, "OP2")?.panels, first.panels);
    let (newest, last) = completed_panel_draft(&mut store, &c.id, true)?;
    store.revert_turn(&older, "合成核对人")?;
    assert_eq!(store.page(ID, "OP2")?.panels, last.panels);
    store.revert_turn(&newest, "合成核对人")?;
    let restored = store.page(ID, "OP2")?;
    assert_eq!(restored.panels, baseline.panels);
    assert_eq!(restored.callouts, baseline.callouts);
    assert!(store.project(ID)?.views.is_empty());
    assert!(store.page_drafts(ID, "OP2")?.is_empty());
    Ok(())
}

#[test]
fn rejected_render_drafts_do_not_infer_a_predecessor_from_matching_engineer_media() -> TestResult {
    let (_dir, mut store) = store()?;
    let c = store.create_conversation("核对图位", Some(ID), ChatMode::Dispatch, model())?;
    let (old, drafted) = completed_panel_draft(&mut store, &c.id, false)?;
    let old_view = store.project(ID)?.views.remove(0);
    let old_panel = drafted.panels.last().ok_or("草稿图位")?;
    store.revert_turn(&old, "合成核对人")?;

    let baseline = store.attach_view(
        ID,
        "OP2",
        RenderedPanel {
            view: old_view.clone(),
            rect: old_panel.rect,
            callouts: drafted
                .callouts
                .iter()
                .filter(|label| label.panel_id == old_panel.id)
                .cloned()
                .collect(),
            png: pixel(false),
        },
    )?;
    let (new, _) = completed_panel_draft(&mut store, &c.id, true)?;
    store.revert_turn(&new, "合成核对人")?;
    let restored = store.page(ID, "OP2")?;
    assert_eq!(restored.panels, baseline.panels);
    assert_eq!(restored.callouts, baseline.callouts);
    assert_eq!(store.project(ID)?.views, vec![old_view]);
    assert!(store.page_drafts(ID, "OP2")?.is_empty());
    Ok(())
}

fn qty_target() -> FieldRef {
    FieldRef::Material {
        part_no: "M-002".into(),
        attr: MaterialAttr::QtyPage,
    }
}

fn qty(after: &str) -> DraftCell {
    DraftCell {
        target: qty_target(),
        after: after.into(),
        rationale: "BOM 每台用 5 件".into(),
        sources: vec![Source {
            kind: SourceKind::Bom,
            reference: "BOM 第 3 行".into(),
            note: None,
        }],
        answer: None,
    }
}

fn step(after: &str) -> DraftCell {
    DraftCell {
        target: FieldRef::Text {
            section: TextSection::Steps,
            index: Some(1),
        },
        after: after.into(),
        rationale: "补充检查动作".into(),
        sources: Vec::new(),
        answer: None,
    }
}

fn task(title: &str, depends_on: Vec<String>) -> NewTask {
    NewTask {
        title: title.into(),
        done_when: "用量与 BOM 一致".into(),
        step: FlowStep::Draft,
        depends_on,
        operation_ids: vec!["OP2".into()],
    }
}

#[test]
fn reverting_an_occurrence_draft_keeps_the_material_line() -> TestResult {
    let (_dir, mut store) = store()?;
    let (_cid, turn) = running_turn(&mut store)?;
    let base = store.versioned_page(ID, "OP2")?.version;
    let before = store.page(ID, "OP2")?.materials;
    let writes = store.write_drafts(
        ID,
        "OP2",
        &turn,
        &agent(),
        base,
        vec![DraftCell {
            target: FieldRef::Material {
                part_no: "M-002".into(),
                attr: MaterialAttr::Occurrences,
            },
            after: "2/4\n2/5".into(),
            rationale: "与主件同轴".into(),
            sources: vec![Source {
                kind: SourceKind::Cad,
                reference: "2/4 2/5".into(),
                note: None,
            }],
            answer: None,
        }],
    )?;
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].before, "");
    let drafted = store.page(ID, "OP2")?;
    assert_eq!(drafted.materials[1].occurrences, ["2/4", "2/5"]);
    store.finish_turn(&turn, TurnOutcome::Completed)?;
    store.revert_page_drafts(ID, "OP2", "工程师")?;
    assert_eq!(
        store.page(ID, "OP2")?.materials,
        before,
        "撤回指认只清空实例，物料行保留"
    );
    Ok(())
}

#[test]
fn agent_draft_on_stale_page_version_is_refused_and_logged() -> TestResult {
    let (_dir, mut store) = store()?;
    let (cid, turn) = running_turn(&mut store)?;
    let base = store.versioned_page(ID, "OP2")?.version;
    assert_eq!(base, 1);
    assert!(
        store
            .write_drafts(ID, "OP2", &turn, &agent(), base, vec![qty("4")])?
            .is_empty()
    );
    assert_eq!(store.versioned_page(ID, "OP2")?.version, base);

    let writes = store.write_drafts(ID, "OP2", &turn, &agent(), base, vec![qty("5")])?;
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].before, "4");
    assert_eq!(writes[0].state, WriteState::Draft);
    let base = store.versioned_page(ID, "OP2")?.version;
    assert_eq!(base, 2);

    let proposal = store.add_proposal(
        ID,
        ProposalDraft {
            page_id: "OP2".into(),
            target: FieldRef::Text {
                section: TextSection::Steps,
                index: Some(0),
            },
            after: "拧紧螺钉至贴合".into(),
            rationale: "补充拧紧要求".into(),
            sources: Vec::new(),
            author: "工艺员".into(),
        },
    )?;
    store.accept_proposal(ID, &proposal.id, "主管")?;
    let current = store.versioned_page(ID, "OP2")?.version;
    assert_eq!(current, 3);

    let stale = store.write_drafts(ID, "OP2", &turn, &agent(), base, vec![step("核对间隙")]);
    let Err(StoreError::PageConflict(conflict)) = stale else {
        return Err("页面已被别人改过，旧版本应被拒绝".into());
    };
    assert_eq!(conflict.version, current);
    assert!(matches!(conflict.by, Actor::Engineer { .. }));
    assert!(store.events(&cid, 0)?.iter().any(|e| matches!(
        &e.body,
        EventBody::Conflict { page_id, .. } if page_id == "OP2"
    )));
    assert_eq!(store.versioned_page(ID, "OP2")?.version, current);
    Ok(())
}

#[test]
fn agent_writes_need_a_running_turn_in_the_project_and_sources_for_quantities() -> TestResult {
    let (_dir, mut store) = store()?;
    let (_cid, turn) = running_turn(&mut store)?;
    let mut unsourced = qty("5");
    unsourced.sources.clear();
    assert!(matches!(
        store.write_drafts(ID, "OP2", &turn, &agent(), 1, vec![unsourced]),
        Err(StoreError::Invalid(_))
    ));
    let mut blank = qty("5");
    for s in &mut blank.sources {
        s.reference = " ".into();
    }
    assert!(matches!(
        store.write_drafts(ID, "OP2", &turn, &agent(), 1, vec![blank]),
        Err(StoreError::Invalid(_))
    ));
    // 署名、修订记录和整段文字不交给 Agent。
    for target in [
        FieldRef::Signoff {
            role: SignRole::Approver,
        },
        FieldRef::History { index: 0 },
        FieldRef::Text {
            section: TextSection::Steps,
            index: None,
        },
    ] {
        let cell = DraftCell {
            target,
            after: "示例签署人".into(),
            rationale: "代签".into(),
            sources: Vec::new(),
            answer: None,
        };
        assert!(matches!(
            store.write_drafts(ID, "OP2", &turn, &agent(), 1, vec![cell]),
            Err(StoreError::Invalid(_))
        ));
    }
    // 同一段可以连续追加两条。
    let appended = store.write_drafts(
        ID,
        "OP2",
        &turn,
        &agent(),
        1,
        vec![step("核对间隙"), {
            let mut next = step("清理碎屑");
            next.target = FieldRef::Text {
                section: TextSection::Steps,
                index: Some(2),
            };
            next
        }],
    )?;
    assert_eq!(appended.len(), 2);
    assert_eq!(store.versioned_page(ID, "OP2")?.version, 2);

    let loose = store.create_conversation("随便问问", None, ChatMode::Ask, model())?;
    let loose_turn = store.start_turn(&loose.id, message("看看工序二"), ChatMode::Ask, model())?;
    assert!(matches!(
        store.write_drafts(
            ID,
            "OP2",
            &loose_turn.id,
            &agent(),
            1,
            vec![step("核对间隙")]
        ),
        Err(StoreError::Invalid(_))
    ));

    store.finish_turn(&turn, TurnOutcome::Completed)?;
    assert!(is_conflict(store.write_drafts(
        ID,
        "OP2",
        &turn,
        &agent(),
        2,
        vec![step("复查间隙")]
    )));
    assert_eq!(store.versioned_page(ID, "OP2")?.version, 2);
    Ok(())
}

#[test]
fn atomic_chat_writes_roll_back_together() -> TestResult {
    let (_dir, mut store) = store()?;
    let (cid, turn) = running_turn(&mut store)?;
    let before = store.events(&cid, 0)?.len();
    let reply = || EventBody::Reply {
        text: "先核对 BOM".into(),
    };
    // 回复记下了，但上一轮没结束、开不出新的一轮：回复一起撤回。
    let failed = store.atomic(|s| {
        s.append_event(&cid, Some(&turn), &agent(), reply())?;
        s.start_turn(&cid, message("再来一轮"), ChatMode::Dispatch, model())
    });
    assert!(is_conflict(failed));
    assert_eq!(store.events(&cid, 0)?.len(), before);
    store.atomic(|s| s.append_event(&cid, Some(&turn), &agent(), reply()))?;
    assert_eq!(store.events(&cid, 0)?.len(), before + 1);
    Ok(())
}

#[test]
fn events_resume_after_a_sequence_and_reserved_kinds_are_refused() -> TestResult {
    let (_dir, mut store) = store()?;
    let (cid, turn) = running_turn(&mut store)?;
    let reply = store.append_event(
        &cid,
        Some(&turn),
        &agent(),
        EventBody::Reply {
            text: "先核对 BOM".into(),
        },
    )?;
    let all = store.events(&cid, 0)?;
    assert!(matches!(
        all.first().map(|e| &e.body),
        Some(EventBody::TurnStarted { .. })
    ));
    assert_eq!(all.last().map(|e| e.seq), Some(reply.seq));
    assert!(store.events(&cid, reply.seq)?.is_empty());

    for body in [
        EventBody::Conflict {
            page_id: "OP2".into(),
            by: Actor::Studio,
        },
        EventBody::Reverted {
            turn_id: turn.clone(),
            cells: 1,
        },
    ] {
        assert!(matches!(
            store.append_event(&cid, Some(&turn), &agent(), body),
            Err(StoreError::Invalid(_))
        ));
    }

    store.finish_turn(&turn, TurnOutcome::Completed)?;
    let rest = store.events(&cid, reply.seq)?;
    assert_eq!(rest.len(), 1);
    assert!(matches!(
        rest.first().map(|e| &e.body),
        Some(EventBody::TurnFinished {
            outcome: TurnOutcome::Completed,
            ..
        })
    ));
    Ok(())
}

/// 账本归 Agent：依赖只作说明，开始不等前一项；没开始、进行中或等回答的项都能直接标记完成，
/// 等回答的项可以改等新问题。
#[test]
fn ledger_task_ignores_dependencies_and_completes_without_verification() -> TestResult {
    let (_dir, mut store) = store()?;
    let (cid, turn) = running_turn(&mut store)?;
    let turn = Some(turn.as_str());
    let first = store.add_task(&cid, turn, &agent(), task("核对 OP2 用量", Vec::new()))?;
    let second = store.add_task(&cid, turn, &agent(), task("出图", vec![first.id.clone()]))?;
    let started = store.update_task(&cid, &second.id, turn, &agent(), TaskChange::Start)?;
    assert_eq!(started.state, TaskState::InProgress);
    let wait = |question_id: &str| TaskChange::Await {
        question_id: question_id.into(),
    };
    store.update_task(&cid, &second.id, turn, &agent(), wait("q1"))?;
    let repointed = store.update_task(&cid, &second.id, turn, &agent(), wait("q2"))?;
    assert_eq!(
        repointed.state,
        TaskState::AwaitingAnswer {
            question_id: "q2".into()
        }
    );
    let answered = store.update_task(&cid, &second.id, turn, &agent(), TaskChange::Complete)?;
    assert_eq!(answered.state, TaskState::Done);

    let done = store.update_task(&cid, &first.id, turn, &agent(), TaskChange::Complete)?;
    assert_eq!(done.state, TaskState::Done);
    assert!(is_conflict(store.update_task(
        &cid,
        &first.id,
        turn,
        &agent(),
        TaskChange::Complete
    )));
    Ok(())
}

/// check 一直列出 BOM 待核项，直到工程师答复（跳过不算）；它不挡 Agent 把任务标记完成。
#[test]
fn check_reports_bom_findings_until_the_engineer_settles_them() -> TestResult {
    let (_dir, mut store) = store()?;
    let mut project = project()?;
    project.id = IMPORTED.into();
    let finding = Finding {
        id: "bom:3:count".into(),
        severity: Severity::Review,
        page_id: None,
        target: qty_target(),
        message: "BOM 第 3 行的件数与模型实例数不一致".into(),
        expected: None,
        actual: None,
        sources: Vec::new(),
    };
    store.create_project(
        ProductDraft {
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
            findings: vec![finding],
        },
        &[],
        None,
        None,
    )?;
    let conversation =
        store.create_conversation("核对 BOM", Some(IMPORTED), ChatMode::Dispatch, model())?;
    let cid = conversation.id;
    let turn = store.start_turn(&cid, message("核对 BOM"), ChatMode::Dispatch, model())?;
    let turn = Some(turn.id.as_str());
    let new_task = NewTask {
        step: FlowStep::BomMatch,
        operation_ids: Vec::new(),
        ..task("核对 BOM", Vec::new())
    };
    let task = store.add_task(&cid, turn, &agent(), new_task)?;
    store.update_task(&cid, &task.id, turn, &agent(), TaskChange::Start)?;
    let done = store.update_task(&cid, &task.id, turn, &agent(), TaskChange::Complete)?;
    assert_eq!(done.state, TaskState::Done);

    let bom_open = |store: &Store| -> Result<bool, StoreError> {
        let report = store.check_problems(IMPORTED, None)?;
        Ok(report.problems.iter().any(|p| p.contains("bom:3:count")))
    };
    let open = store.check_problems(IMPORTED, None)?;
    assert!(
        open.problems.iter().any(|p| p.contains("bom:3:count")),
        "{open:?}"
    );
    // 起草缺项同样列出；还没有修订，复审发现不计入。
    assert!(
        open.problems.iter().any(|p| p.contains(":draft:steps")),
        "{open:?}"
    );
    assert_eq!(open.revision, None);
    // 只看工序时不列不属于任何工序的 BOM 待核项。
    let scoped = store.check_problems(IMPORTED, Some(&["OP2".to_owned()]))?;
    assert!(
        !scoped.problems.iter().any(|p| p.contains("bom:3:count")),
        "{scoped:?}"
    );

    let ask_and_answer = |store: &mut Store, question: &str, answer: AnswerChoice| {
        store.append_event(
            &cid,
            turn,
            &agent(),
            EventBody::Ask {
                question_id: question.into(),
                prompt: "第 3 行按几件算？".into(),
                options: vec![AskOption {
                    label: "按模型 4 件".into(),
                    sources: Vec::new(),
                }],
                findings: vec!["bom:3:count".into()],
                cad_selection: None,
            },
        )?;
        store.append_event(
            &cid,
            None,
            &Actor::Engineer { name: None },
            EventBody::Answer {
                question_id: question.into(),
                answer,
            },
        )
    };
    // “先跳过”不算处理过。
    ask_and_answer(&mut store, "q1", AnswerChoice::Skipped)?;
    assert!(bom_open(&store)?);

    ask_and_answer(&mut store, "q2", AnswerChoice::Choice { index: 0 })?;
    assert!(!bom_open(&store)?);
    Ok(())
}

#[test]
fn garbled_draft_remains_editable_but_cannot_be_archived_or_returned() -> TestResult {
    let (_dir, mut store) = store()?;
    let archived = store.generate(ID)?;
    let original = store.revision_bytes(ID, archived.number)?.1;
    let mut bad = recipe()?;
    bad.callouts[0].text = "M4×12\u{fffd}\u{fffd}钉".into();
    store.put_project(&project()?, &[bad.clone()])?;
    let preview = store.page_worksheet(ID, &bad.id)?;
    assert_eq!(
        preview
            .shapes
            .iter()
            .find(|shape| shape.name == "Callout_OP2_0")
            .map(|shape| shape.text.as_str()),
        Some("M4×12\u{fffd}\u{fffd}钉")
    );
    assert!(
        store
            .check_problems(ID, None)?
            .problems
            .iter()
            .any(|p| p.contains("U+FFFD"))
    );
    assert!(matches!(
        store.generate(ID),
        Err(StoreError::Write(
            sop_writer::WriteError::InvalidText { .. }
        ))
    ));
    let layout = layout()?;
    let returned = sop_writer::book::write_page_preview(
        &template(&layout)?,
        &layout,
        BookSheetInput {
            page: &bad,
            hidden: false,
        },
        &DirMedia(store.project_dir(ID)?),
        &Default::default(),
    )?
    .to_bytes()?;
    assert!(matches!(
        store.upload(ID, "返稿.xlsx", &returned),
        Err(StoreError::Audit(
            sop_audit::AuditError::ExcelReturnInvalidText { .. }
        ))
    ));
    assert_eq!(store.revision_bytes(ID, archived.number)?.1, original);
    assert!(store.revision_bytes(ID, archived.number + 1).is_err());

    let mut removed = Package::from_bytes(&returned)?;
    let sheet_path = "xl/worksheets/sheet1.xml";
    let xml = removed.text(sheet_path)?;
    let start = xml.find("<drawing ").ok_or("工作表缺绘图引用")?;
    let end = start + xml[start..].find("/>").ok_or("绘图引用不完整")? + 2;
    removed.set(
        sheet_path,
        format!("{}{}", &xml[..start], &xml[end..]).into_bytes(),
    );
    let without_drawing = removed.to_bytes()?;
    let returned_without_drawing = store.upload(ID, "删除绘图后的返稿.xlsx", &without_drawing)?;
    assert_eq!(returned_without_drawing.number, archived.number + 1);

    bad.callouts[0].text = "M4×12螺钉".into();
    let repaired = edited_file(&store, &bad)?;
    let fixed = store.upload(ID, "修正的返稿.xlsx", &repaired)?;
    assert_eq!(fixed.number, returned_without_drawing.number + 1);
    let (_, bytes) = store.revision_bytes(ID, fixed.number)?;
    let book = BookView::open(&bytes)?;
    assert_eq!(
        book.sheet("工序二")?
            .shape("Callout_OP2_0")
            .map(|shape| shape.text.as_str()),
        Some("M4×12螺钉")
    );
    Ok(())
}

/// 表格行超出版式容量的页，还没生成过修订时 check 也报出是哪一页，生成时同样指出这一页。
#[test]
fn check_reports_a_page_whose_tools_overflow_before_any_revision() -> TestResult {
    let (_dir, mut store) = store()?;
    let tools: Vec<serde_json::Value> = (1..=3)
        .map(|seq| json!({"seq": seq, "name": format!("工具{seq}"), "qty": {"kind": "count", "value": 1}}))
        .collect();
    store.put_project(&project()?, &[page("OP2", "工序二", 1, json!(tools))?])?;
    let report = store.check_problems(ID, None)?;
    assert!(
        report
            .problems
            .iter()
            .any(|p| p.contains("OP2") && p.contains("工具第 3 行超出模板容量 2 行")),
        "{report:?}"
    );
    let refused = store.generate(ID);
    assert!(
        matches!(&refused, Err(StoreError::Write(e)) if e.to_string().contains("OP2")),
        "{refused:?}"
    );
    Ok(())
}

/// 已有工序页时，Agent 改名称和型号要照工程师的答复，所填的值在答复里单独写出，页眉跟着改。
#[test]
fn agent_renames_a_project_with_pages_as_the_engineer_answered() -> TestResult {
    let (_dir, mut store) = store()?;
    let (cid, turn) = running_turn(&mut store)?;
    let rename = |name: &str| ProjectPatch {
        name: Some(name.into()),
        model: Some("M-2 甲".into()),
        ..ProjectPatch::default()
    };
    let unasked = store.update_project_meta(ID, Some(&turn), &agent(), rename("新名称"));
    assert!(
        matches!(&unasked, Err(StoreError::Conflict(m)) if m.contains("answer")),
        "{unasked:?}"
    );
    let unanswered =
        store.update_project_meta_as_answered(ID, &turn, &agent(), rename("新名称"), "q1");
    assert!(
        matches!(unanswered, Err(StoreError::Invalid(_))),
        "{unanswered:?}"
    );
    store.append_event(
        &cid,
        Some(&turn),
        &agent(),
        EventBody::Ask {
            question_id: "q1".into(),
            prompt: "项目名称和型号填什么？".into(),
            options: vec![AskOption {
                label: "名称「新名称」、型号「M-2 甲」".into(),
                sources: Vec::new(),
            }],
            findings: Vec::new(),
            cad_selection: None,
        },
    )?;
    store.append_event(
        &cid,
        None,
        &Actor::Engineer { name: None },
        EventBody::Answer {
            question_id: "q1".into(),
            answer: AnswerChoice::Choice { index: 0 },
        },
    )?;
    // 答复里没有的值、从答复里截出的一段、整段选项文字都不算。
    for name in ["别的名称", "新名", "名称「新名称」、型号「M-2 甲」"] {
        let refused =
            store.update_project_meta_as_answered(ID, &turn, &agent(), rename(name), "q1");
        assert!(
            matches!(&refused, Err(StoreError::Invalid(m)) if m.contains(name)),
            "{refused:?}"
        );
    }
    // 引号里的一段只取前几个词也不算。
    let partial = ProjectPatch {
        model: Some("M-2".into()),
        ..ProjectPatch::default()
    };
    let partial = store.update_project_meta_as_answered(ID, &turn, &agent(), partial, "q1");
    assert!(
        matches!(&partial, Err(StoreError::Invalid(m)) if m.contains("「M-2」")),
        "{partial:?}"
    );
    // 问题没问到的项不按它的答复改。
    let revision = ProjectPatch {
        revision: Some("M-2".into()),
        ..ProjectPatch::default()
    };
    let unasked = store.update_project_meta_as_answered(ID, &turn, &agent(), revision, "q1");
    assert!(
        matches!(&unasked, Err(StoreError::Invalid(m)) if m.contains("没有问版本")),
        "{unasked:?}"
    );
    assert_eq!(store.project(ID)?.name, "示例产品");

    let before = store.pages(ID)?;
    assert!(!before.is_empty());
    let updated =
        store.update_project_meta_as_answered(ID, &turn, &agent(), rename("新名称"), "q1")?;
    assert_eq!(
        (updated.name.as_str(), updated.model.as_str()),
        ("新名称", "M-2 甲")
    );
    for page in &before {
        assert_eq!(
            store.versioned_page(ID, &page.id)?.page.header.product,
            "新名称 M-2 甲"
        );
    }
    Ok(())
}

/// 草稿改过物料表或作业步骤的页，物料表里有而作业步骤没写到的物料逐件报出；
/// 步骤补上后不再报。只改了页头或工序类别的页不查。
#[test]
fn drafted_page_reports_materials_missing_from_its_steps() -> TestResult {
    let (_dir, mut store) = store()?;
    let (_cid, turn) = running_turn(&mut store)?;
    let unnamed = |store: &Store| -> Result<Vec<String>, Box<dyn Error>> {
        Ok(store
            .review_state(ID)?
            .history
            .audits
            .last()
            .ok_or("没有复审")?
            .findings
            .iter()
            .filter(|f| f.id.starts_with("agent-steps:"))
            .map(|f| f.id.clone())
            .collect())
    };

    let esd = DraftCell {
        target: FieldRef::Header {
            field: HeaderField::Esd,
        },
        after: "勾选".into(),
        rationale: "本工序装静电敏感件".into(),
        sources: Vec::new(),
        answer: None,
    };
    store.write_drafts(ID, "OP2", &turn, &agent(), 1, vec![esd])?;
    store.draft_operation(
        ID,
        "OP2",
        &turn,
        &agent(),
        2,
        OperationDraft {
            kind: Some(OperationKind::Inspection),
            no_new_material: None,
            materials: None,
            rationale: "按工艺路线改类别".into(),
            sources: Vec::new(),
        },
    )?;
    store.generate(ID)?;
    assert!(unnamed(&store)?.is_empty());

    let version = store.versioned_page(ID, "OP2")?.version;
    store.write_drafts(ID, "OP2", &turn, &agent(), version, vec![step("核对间隙")])?;
    let pending = store.check_problems(ID, Some(&["OP2".to_owned()]))?;
    assert_eq!(pending.revision, None);
    assert!(
        pending
            .problems
            .iter()
            .any(|p| p.contains("agent-steps:OP2:C-003")),
        "{pending:?}"
    );
    let rev = store.generate(ID)?;
    assert_eq!(unnamed(&store)?, ["agent-steps:OP2:C-003"]);
    // check 报出当前修订复审拦下的发现，草稿未确认的那条留给工程师，不报。
    let ops = ["OP2".to_owned()];
    let checked = store.check_problems(ID, Some(&ops))?;
    assert_eq!(checked.revision, Some(rev.number));
    assert!(
        checked
            .problems
            .iter()
            .any(|p| p.contains("agent-steps:OP2:C-003")),
        "{checked:?}"
    );
    assert!(
        !checked.problems.iter().any(|p| p.contains("agent-draft:")),
        "{checked:?}"
    );

    store.write_drafts(
        ID,
        "OP2",
        &turn,
        &agent(),
        version + 1,
        vec![step("涂胶水后核对间隙")],
    )?;
    // 页面改过还没生成，旧修订的复审发现不算数。
    let stale = store.check_problems(ID, Some(&ops))?;
    assert_eq!(stale.revision, None);
    assert!(
        !stale.problems.iter().any(|p| p.contains("agent-steps:")),
        "{stale:?}"
    );
    store.generate(ID)?;
    assert!(unnamed(&store)?.is_empty());
    Ok(())
}

/// 照工程师答复写的防护要求记为工程师裁定；值和原来一样也记，撤回草稿后不再算。
/// 跳过的答复、问别的事的答复和其他格不行。
#[test]
fn protection_written_from_an_engineer_answer_is_an_engineer_ruling() -> TestResult {
    let (_dir, mut store) = store()?;
    let (cid, turn) = running_turn(&mut store)?;
    for (question, prompt, answer) in [
        ("q1", "静电防护要求怎么填？", AnswerChoice::Skipped),
        (
            "q2",
            "静电防护要求怎么填？",
            AnswerChoice::Other {
                text: "静电防护要求全书都填无".into(),
            },
        ),
        (
            "q3",
            "OP2 的支架用哪个 STEP 实例？",
            AnswerChoice::Choice { index: 0 },
        ),
    ] {
        store.append_event(
            &cid,
            Some(&turn),
            &agent(),
            EventBody::Ask {
                question_id: question.into(),
                prompt: prompt.into(),
                options: vec![AskOption {
                    label: "有".into(),
                    sources: Vec::new(),
                }],
                findings: Vec::new(),
                cad_selection: None,
            },
        )?;
        store.append_event(
            &cid,
            None,
            &Actor::Engineer { name: None },
            EventBody::Answer {
                question_id: question.into(),
                answer,
            },
        )?;
    }
    let esd = |question: &str| DraftCell {
        target: FieldRef::Header {
            field: HeaderField::Esd,
        },
        after: "未勾选".into(),
        rationale: "工程师答复本工序不做静电防护".into(),
        sources: Vec::new(),
        answer: Some(question.into()),
    };
    let mut quantity = qty("5");
    quantity.answer = Some("q2".into());
    for cells in [
        vec![esd("q1")],
        vec![esd("q3")],
        vec![esd("q9")],
        vec![quantity],
    ] {
        assert!(matches!(
            store.write_drafts(ID, "OP2", &turn, &agent(), 1, cells),
            Err(StoreError::Invalid(_))
        ));
    }
    assert!(!store.page(ID, "OP2")?.protection_decided(HeaderFlag::Esd));

    let writes = store.write_drafts(ID, "OP2", &turn, &agent(), 1, vec![esd("q2")])?;
    let written: Vec<_> = writes
        .iter()
        .map(|w| (w.before.as_str(), w.after.as_str()))
        .collect();
    assert_eq!(written, [("未勾选", "未勾选")]);
    let page = store.page(ID, "OP2")?;
    assert!(page.protection_decided(HeaderFlag::Esd));
    let ruling = page.overrides.last().ok_or("没有裁定记录")?;
    assert_eq!(
        (
            ruling.basis.kind,
            ruling.basis.reference.as_str(),
            ruling.basis.note.as_deref()
        ),
        (
            SourceKind::Engineer,
            "q2 答复",
            Some("静电防护要求全书都填无")
        )
    );

    store.finish_turn(&turn, TurnOutcome::Completed)?;
    store.revert_turn(&turn, "工程师")?;
    let page = store.page(ID, "OP2")?;
    assert!(!page.protection_decided(HeaderFlag::Esd));
    assert!(
        !page
            .overrides
            .iter()
            .any(|o| o.basis.reference == "q2 答复")
    );
    Ok(())
}

#[test]
fn reverting_a_turn_restores_its_drafts_but_keeps_later_edits() -> TestResult {
    let (_dir, mut store) = store()?;
    let (_cid, turn) = running_turn(&mut store)?;
    store.write_drafts(
        ID,
        "OP2",
        &turn,
        &agent(),
        1,
        vec![qty("5"), step("核对间隙")],
    )?;
    assert!(is_conflict(store.revert_turn(&turn, "工艺员")));
    store.finish_turn(&turn, TurnOutcome::Completed)?;

    let proposal = store.add_proposal(
        ID,
        ProposalDraft {
            page_id: "OP2".into(),
            target: qty_target(),
            after: "6".into(),
            rationale: "主管按新 BOM 改为 6 件".into(),
            sources: Vec::new(),
            author: "主管".into(),
        },
    )?;
    assert_eq!(proposal.before, "5");
    store.accept_proposal(ID, &proposal.id, "主管")?;

    let reverted = store.revert_turn(&turn, "工艺员")?;
    assert_eq!(reverted.len(), 2);
    assert!(
        reverted
            .iter()
            .all(|w| matches!(w.state, WriteState::Reverted { .. }))
    );
    let page = store.page(ID, "OP2")?;
    assert_eq!(page.materials[1].qty_page, Quantity::Count { value: 6 });
    assert_eq!(page.steps[1], "检查间隙");
    assert!(store.page_drafts(ID, "OP2")?.is_empty());
    assert!(is_conflict(store.revert_turn(&turn, "工艺员")));
    Ok(())
}

#[test]
fn confirmed_drafts_become_overrides_and_release_the_sign_gate() -> TestResult {
    let (_dir, mut store) = store()?;
    store.generate(ID)?;
    assert_eq!(store.gate(ID, 1)?.gate, SignGate::Ready);

    let (_cid, turn) = running_turn(&mut store)?;
    store.write_drafts(
        ID,
        "OP2",
        &turn,
        &agent(),
        1,
        vec![qty("5"), step("核对间隙")],
    )?;
    assert_eq!(store.gate(ID, 1)?.gate, SignGate::Draft);
    assert_eq!(op_state(&store)?, WorkState::Draft);
    store.finish_turn(&turn, TurnOutcome::Completed)?;

    let confirmed = store.confirm_page_drafts(ID, "OP2", "工艺员")?;
    assert_eq!(confirmed.len(), 2);
    assert!(
        confirmed
            .iter()
            .all(|w| matches!(w.state, WriteState::Confirmed { .. }))
    );
    let page = store.page(ID, "OP2")?;
    assert_eq!(page.materials[1].qty_page, Quantity::Count { value: 5 });
    assert_eq!(page.overrides.len(), 2);
    assert!(
        page.overrides
            .iter()
            .all(|o| o.revision == 2 && o.basis.kind == SourceKind::Engineer)
    );
    assert!(store.page_drafts(ID, "OP2")?.is_empty());

    let rev2 = store.generate(ID)?;
    assert_eq!(rev2.number, 2);
    assert_eq!(store.gate(ID, 2)?.gate, SignGate::Ready);
    Ok(())
}

#[test]
fn confirming_operation_kind_draft_clears_the_imported_kind_finding() -> TestResult {
    let (dir, mut store) = store()?;
    let route = dir.path().join("route.csv");
    fs::write(&route, "工序号,工序名称\nOP2,装配支架\n")?;
    let route = read_route(&route)?;
    let mut project = project()?;
    project.id = IMPORTED.into();
    project.route = route.operations;
    assert!(matches!(
        &project.route[0].state,
        WorkState::NeedsConfirmation { findings }
            if findings.iter().any(|f| f.id == "operation:OP2:kind")
    ));
    store.create_project(
        ProductDraft {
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
            findings: route.findings,
        },
        &[],
        None,
        None,
    )?;
    let conversation =
        store.create_conversation("补齐工序", Some(IMPORTED), ChatMode::Dispatch, model())?;

    let turn = store.start_turn(
        &conversation.id,
        message("补步骤"),
        ChatMode::Dispatch,
        model(),
    )?;
    let base_version = store.versioned_page(IMPORTED, "OP2")?.version;
    let mut edit = step("检查支架固定");
    edit.target = FieldRef::Text {
        section: TextSection::Steps,
        index: Some(0),
    };
    store.write_drafts(
        IMPORTED,
        "OP2",
        &turn.id,
        &agent(),
        base_version,
        vec![edit],
    )?;
    store.finish_turn(&turn.id, TurnOutcome::Completed)?;
    let before = store.project(IMPORTED)?.route[0].state.clone();
    assert!(
        matches!(&before, WorkState::NeedsConfirmation { findings }
            if findings.iter().any(|f| f.id == "operation:OP2:kind")),
        "确认前应保留类别缺项：{before:?}"
    );
    store.confirm_page_drafts(IMPORTED, "OP2", "工艺员")?;
    let still_open = store.project(IMPORTED)?.route[0].state.clone();
    assert!(
        matches!(&still_open, WorkState::NeedsConfirmation { findings }
            if findings.iter().any(|f| f.id == "operation:OP2:kind")),
        "只确认步骤时类别缺项仍应保留：{still_open:?}"
    );

    let turn = store.start_turn(
        &conversation.id,
        message("补类别"),
        ChatMode::Dispatch,
        model(),
    )?;
    let base_version = store.versioned_page(IMPORTED, "OP2")?.version;
    store.draft_operation(
        IMPORTED,
        "OP2",
        &turn.id,
        &agent(),
        base_version,
        OperationDraft {
            kind: Some(OperationKind::Prefabrication),
            no_new_material: Some(true),
            materials: None,
            rationale: "按预制工序编制".into(),
            sources: Vec::new(),
        },
    )?;
    store.finish_turn(&turn.id, TurnOutcome::Completed)?;
    let confirmed = store.confirm_page_drafts(IMPORTED, "OP2", "工艺员")?;
    assert!(
        confirmed
            .iter()
            .all(|w| matches!(w.state, WriteState::Confirmed { .. }))
    );
    let project = store.project(IMPORTED)?;
    assert_eq!(project.route[0].kind, OperationKind::Prefabrication);
    assert_eq!(
        project.route[0].state,
        WorkState::Draft,
        "确认类别后路线状态应立即刷新，不再等待类别确认"
    );
    Ok(())
}

fn recover_legacy_orphan(confirm: bool) -> TestResult {
    let (_dir, mut store) = store()?;
    let baseline = store.page(ID, "OP2")?;
    let (cid, tid) = running_turn(&mut store)?;
    let version = store.versioned_page(ID, "OP2")?.version;
    let mut edit = step("保留的合成改动");
    edit.target = FieldRef::Text {
        section: TextSection::Steps,
        index: Some(0),
    };
    store.write_drafts(ID, "OP2", &tid, &agent(), version, vec![edit])?;
    store.finish_turn(&tid, TurnOutcome::Stopped)?;
    // Replay only the old deletion shape on a local fixture; the write itself was persisted.
    let db = rusqlite::Connection::open(store.root().join("studio.sqlite"))?;
    db.execute("DELETE FROM events WHERE conversation_id = ?1", [&cid])?;
    db.execute("DELETE FROM turns WHERE conversation_id = ?1", [&cid])?;
    db.execute("DELETE FROM conversations WHERE id = ?1", [&cid])?;
    drop(db);
    assert!(matches!(store.turn(&tid), Err(StoreError::NotFound(_))));
    let draft = store.page_drafts(ID, "OP2")?;
    assert_eq!(draft.len(), 1);
    assert_eq!(draft[0].turn_id, tid);
    assert_eq!(store.page(ID, "OP2")?.steps[0], "保留的合成改动");

    let decided = if confirm {
        store.confirm_page_drafts(ID, "OP2", "合成核对人")?
    } else {
        store.revert_page_drafts(ID, "OP2", "合成核对人")?
    };
    assert_eq!(decided.len(), 1);
    assert_eq!(decided[0].turn_id, tid);
    assert!(store.page_drafts(ID, "OP2")?.is_empty());
    assert!(matches!(
        store.conversation(&cid),
        Err(StoreError::NotFound(_))
    ));
    let page = store.page(ID, "OP2")?;
    if confirm {
        assert!(
            matches!(&decided[0].state, WriteState::Confirmed { by, .. } if by == "合成核对人")
        );
        assert_eq!(page.steps[0], "保留的合成改动");
        assert!(
            page.overrides
                .iter()
                .any(|entry| entry.basis.reference == "合成核对人")
        );
    } else {
        assert!(matches!(&decided[0].state, WriteState::Reverted { by, .. } if by == "合成核对人"));
        assert_eq!(page.steps, baseline.steps);
    }
    Ok(())
}

#[test]
fn legacy_orphaned_conversation_drafts_can_be_confirmed_in_their_page() -> TestResult {
    recover_legacy_orphan(true)
}

#[test]
fn legacy_orphaned_conversation_drafts_can_be_reverted_in_their_page() -> TestResult {
    recover_legacy_orphan(false)
}

#[test]
fn confirm_all_drafts_and_delete_conversation_work() -> TestResult {
    let (_dir, mut store) = store()?;
    let (cid, turn) = running_turn(&mut store)?;
    store.write_drafts(
        ID,
        "OP2",
        &turn,
        &agent(),
        1,
        vec![qty("5"), step("核对间隙")],
    )?;
    // 运行中的对话不能删除
    assert!(store.delete_conversation(&cid).is_err());
    store.finish_turn(&turn, TurnOutcome::Completed)?;
    // 还有待确认的草稿时也不能：删了轮次，草稿就确认不了也撤不回
    assert!(matches!(
        store.delete_conversation(&cid),
        Err(StoreError::Conflict(_))
    ));

    // 批量确认全部待确认草稿
    let confirmed = store.confirm_all_drafts(ID, "工艺工程师")?;
    assert_eq!(confirmed.len(), 2);
    assert!(store.page_drafts(ID, "OP2")?.is_empty());

    // 结束后允许删除对话，且页面已确认的依据不受影响
    store.delete_conversation(&cid)?;
    assert!(store.conversation(&cid).is_err());
    assert_eq!(store.page(ID, "OP2")?.overrides.len(), 2);
    Ok(())
}

#[test]
fn schema_v4_store_drops_agent_turns() -> TestResult {
    let (dir, store) = store()?;
    drop(store);
    let path = dir.path().join("data").join("studio.sqlite");
    let db = rusqlite::Connection::open(&path)?;
    db.execute_batch(
        "CREATE TABLE agent_turns (
             project_id TEXT NOT NULL REFERENCES projects(id),
             id TEXT NOT NULL,
             page_id TEXT NOT NULL,
             body TEXT NOT NULL,
             PRIMARY KEY (project_id, id)
         );
         INSERT INTO agent_turns VALUES ('demo', 't1', 'OP2', '{}');
         DROP INDEX projects_folder;
         ALTER TABLE projects DROP COLUMN folder;
         DROP TABLE folder_roles;
         UPDATE meta SET value = '4' WHERE key = 'schema';",
    )?;
    drop(db);

    let mut store = Store::open(dir.path().join("data"))?;
    let db = rusqlite::Connection::open(&path)?;
    let tables: i64 = db.query_row(
        "SELECT count(*) FROM sqlite_master WHERE name = 'agent_turns'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(tables, 0);
    let schema: String = db.query_row("SELECT value FROM meta WHERE key = 'schema'", [], |r| {
        r.get(0)
    })?;
    assert_eq!(schema, "8");
    assert_eq!(store.versioned_page(ID, "OP2")?.version, 1);
    let (_cid, turn) = running_turn(&mut store)?;
    store.write_drafts(ID, "OP2", &turn, &agent(), 1, vec![step("核对间隙")])?;
    Ok(())
}

#[test]
fn schema_v3_store_gains_page_versions_and_chat_tables() -> TestResult {
    let (dir, store) = store()?;
    drop(store);
    let db = rusqlite::Connection::open(dir.path().join("data").join("studio.sqlite"))?;
    db.execute_batch(
        "DROP TABLE page_writes;
         DROP TABLE ledger_tasks;
         DROP TABLE events;
         DROP TABLE turns;
         DROP TABLE conversations;
         ALTER TABLE pages DROP COLUMN version;
         ALTER TABLE pages DROP COLUMN writer;
         ALTER TABLE pages DROP COLUMN writer_turn;
         DROP INDEX projects_folder;
         ALTER TABLE projects DROP COLUMN folder;
         DROP TABLE folder_roles;
         UPDATE meta SET value = '3' WHERE key = 'schema';",
    )?;
    drop(db);

    let mut store = Store::open(dir.path().join("data"))?;
    assert_eq!(store.versioned_page(ID, "OP2")?.version, 1);
    let (_cid, turn) = running_turn(&mut store)?;
    store.write_drafts(ID, "OP2", &turn, &agent(), 1, vec![step("核对间隙")])?;
    assert_eq!(store.versioned_page(ID, "OP2")?.version, 2);
    Ok(())
}

#[test]
fn comment_threads_append_and_open_comments_block_signing() -> TestResult {
    let (_dir, mut store) = store()?;
    let pin = |target: CommentTarget, text: &str| NewComment {
        page_id: "OP2".into(),
        target,
        text: text.into(),
        by: "工程师".into(),
    };
    assert!(matches!(
        store.add_comment(ID, pin(CommentTarget::Slot { slot: 1 }, "换个角度")),
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        store.add_comment(ID, pin(CommentTarget::Page, "  ")),
        Err(StoreError::Invalid(_))
    ));
    let first = store.add_comment(ID, pin(CommentTarget::Slot { slot: 0 }, "换个角度"))?;
    let second = store.add_comment(ID, pin(CommentTarget::Page, "整页再核对"))?;
    assert_ne!(first.id, second.id);
    assert_eq!((first.state, first.page_version), (CommentState::Open, 1));

    let rev = store.generate(ID)?;
    let sha = rev.file.sha256.clone();
    assert_eq!(store.gate(ID, rev.number)?.gate, SignGate::OpenComments);
    let held = store.sign(ID, rev.number, &sha, "编制人", SignRole::Drafter);
    assert!(
        matches!(&held, Err(StoreError::Conflict(m)) if m.contains("2 条未解决的评论")),
        "{held:?}"
    );

    store.reply_comment(
        ID,
        &first.id,
        &agent(),
        Some("t-1"),
        "改成俯视",
        vec!["OP2".into()],
    )?;
    assert!(matches!(
        store.reply_comment(ID, &first.id, &agent(), None, "附页", vec!["OP9".into()]),
        Err(StoreError::NotFound(_))
    ));
    store.resolve_comment(ID, &first.id, "工程师")?;
    assert!(is_conflict(store.resolve_comment(ID, &first.id, "工程师")));
    assert!(is_conflict(store.reply_comment(
        ID,
        &first.id,
        &agent(),
        None,
        "再改",
        Vec::new()
    )));
    let reopened = store.reopen_comment(ID, &first.id, "工程师")?;
    assert_eq!(reopened.state, CommentState::Open);
    let kinds: Vec<&CommentBody> = reopened.thread.iter().map(|e| &e.body).collect();
    assert!(matches!(
        kinds.as_slice(),
        [
            CommentBody::Note { .. },
            CommentBody::Note { .. },
            CommentBody::Resolved,
            CommentBody::Reopened
        ]
    ));
    assert_eq!(reopened.thread[1].turn_id.as_deref(), Some("t-1"));
    assert!(
        store
            .comments(ID, None, Some(CommentState::Resolved))?
            .is_empty()
    );

    store.resolve_comment(ID, &first.id, "工程师")?;
    store.resolve_comment(ID, &second.id, "工程师")?;
    assert_eq!(store.gate(ID, rev.number)?.gate, SignGate::Ready);
    store.sign(ID, rev.number, &sha, "编制人", SignRole::Drafter)?;
    Ok(())
}
