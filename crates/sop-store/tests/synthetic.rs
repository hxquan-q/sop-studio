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
use sop_model::{
    CompanyLibrary, FieldRef, FileChange, MaterialAttr, Page, Project, ProposalState, Quantity,
    SignGate, SignRole, TextSection, WorkState,
};
use sop_store::{ProjectImport, ProposalDraft, Store, StoreError};
use sop_writer::{BookSheetInput, DirMedia, write_book};
use support::{layout, page, template, tools};
use tempfile::TempDir;

type TestResult = Result<(), Box<dyn Error>>;

const ID: &str = "demo";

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
