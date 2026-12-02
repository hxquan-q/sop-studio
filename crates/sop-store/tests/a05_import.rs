//! 真实 A05 夹具的导入：导入后旧修订和署名保留，回收的修订按当前配方重审为拦截，
//! 拦截的修订不能署名；同一目录再导入一次不产生任何变化。
//!
//! 夹具含真实资料，不进仓库。运行：`cargo test -p sop-store --test a05_import -- --ignored`。
//! 夹具目录取 `SOP_FIXTURE_DIR`，未设置时取 `apps/web/fixtures`。

use std::env;
use std::error::Error;
use std::path::PathBuf;

use sop_model::{SignGate, SignRole, Verdict};
use sop_store::{ProjectImport, Store, StoreError};
use tempfile::TempDir;

type TestResult = Result<(), Box<dyn Error>>;

fn fixture_dir() -> PathBuf {
    env::var_os("SOP_FIXTURE_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/web/fixtures"),
        PathBuf::from,
    )
}

#[test]
#[ignore = "需要本地真实夹具"]
fn imported_return_is_blocked_and_reimport_is_unchanged() -> TestResult {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path())?;
    let report = store.import(&fixture_dir(), false)?;
    let mut problems = Vec::new();
    if report.project != ProjectImport::Created {
        problems.push(format!("首次导入应新建项目：{:?}", report.project));
    }
    if (report.revisions_added, report.signatures) != (2, 2) {
        problems.push(format!(
            "应导入 2 个修订和 2 个署名：{} / {}",
            report.revisions_added, report.signatures
        ));
    }
    if !report.dropped.is_empty() {
        problems.push(format!("不应丢弃记录：{:?}", report.dropped));
    }

    let id = report.project_id.clone();
    let state = store.review_state(&id)?;
    let verdicts: Vec<Verdict> = state.history.audits.iter().map(|a| a.verdict).collect();
    if verdicts != [Verdict::Pass, Verdict::Blocked] {
        problems.push(format!("重审结论应为通过、拦截：{verdicts:?}"));
    }
    let gate = state.gates.iter().find(|g| g.revision == 2).map(|g| g.gate);
    if gate != Some(SignGate::Blocked) {
        problems.push(format!("修订 2 应被拦截：{gate:?}"));
    }
    let rev2 = store.revision(&id, 2)?;
    if !matches!(
        store.sign(&id, 2, &rev2.file.sha256, "测试", SignRole::Rechecker),
        Err(StoreError::Conflict(_))
    ) {
        problems.push("拦截的修订不应能署名".into());
    }

    let again = store.import(&fixture_dir(), false)?;
    if again.project != ProjectImport::Unchanged
        || (again.revisions_added, again.signatures, again.files_copied) != (0, 0, 0)
    {
        problems.push(format!("重复导入应无变化：{again:?}"));
    }
    if store.review(&id)?.signatures.len() != 2 {
        problems.push("重复导入后署名数应仍为 2".into());
    }
    assert!(problems.is_empty(), "{problems:#?}");
    Ok(())
}
