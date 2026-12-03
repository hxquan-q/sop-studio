//! 不依赖真实资料的存储流程检查：生成、Excel 回收、复审门禁、确认、署名、
//! 修改建议，以及导出目录的导入与重复导入。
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
    CompanyLibrary, DRAFT_LABEL, FieldOverride, FieldRef, FileChange, HeaderField, MaterialAttr,
    OperationKind, Page, Project, ProposalState, Quantity, SignGate, SignRole, Source, SourceKind,
    TextSection, Verdict, WorkState,
};
use sop_store::{ProjectImport, ProposalDraft, RecipeUpdate, SourceFile, Store, StoreError};
use sop_writer::{BookSheetInput, DirMedia, Package, write_book};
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
    let mut project = store.create_project(
        ProductDraft {
            project,
            bom: Vec::new(),
            matches: MatchReport {
                lines: Vec::new(),
                unmatched_occurrences: Vec::new(),
            },
            allocations: Vec::new(),
            findings: route.findings,
        },
        &[],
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

    let mut page = store.page(IMPORTED, "OP2")?;
    let override_with = |field, after: &str| FieldOverride {
        field,
        before: "未勾选".into(),
        after: after.into(),
        basis: Source {
            kind: SourceKind::Engineer,
            reference: "工程师".into(),
            note: Some("按工艺要求裁定".into()),
        },
        revision: 3,
    };
    page.steps.push("检查支架固定".into());
    page.header.esd = true;
    page.overrides.extend([
        override_with(
            FieldRef::Header {
                field: HeaderField::Hsf,
            },
            "未勾选",
        ),
        override_with(
            FieldRef::Header {
                field: HeaderField::Esd,
            },
            "勾选",
        ),
        override_with(
            FieldRef::Operation {
                operation_id: "OP2".into(),
            },
            "Other / 无新增投料=true",
        ),
    ]);
    project.route[0].kind = OperationKind::Other;
    project.route[0].no_new_material = true;
    store.put_project(&project, &[page])?;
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
    assert_eq!(target.review_state(ID)?.gates[0].gate, SignGate::Ready);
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
    let route = read_route(&source)?;
    let mut imported = project()?;
    imported.id = IMPORTED.into();
    imported.route = route.operations;
    let original = store.create_project(
        ProductDraft {
            project: imported,
            bom: Vec::new(),
            matches: MatchReport {
                lines: Vec::new(),
                unmatched_occurrences: Vec::new(),
            },
            allocations: Vec::new(),
            findings: route.findings,
        },
        &[SourceFile {
            name: "route.csv",
            path: &source,
        }],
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
    assert_eq!(reopened.page(IMPORTED, "OP2")?, legacy_page);
    assert_eq!(fs::read(archived)?, archive_contents);
    assert_eq!(
        fs::read(reopened.project_file(IMPORTED, "sources/route.csv")?)?,
        fs::read(source)?
    );
    Ok(())
}
