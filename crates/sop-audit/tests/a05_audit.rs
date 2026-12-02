//! 用真实夹具核对复审器：修订 1 是生成件，应通过；修订 2 是从 Excel 收回的文件，
//! 其差异和阻断项须与 `review.json` 登记的完全一致。
//!
//! 夹具含真实资料，不进仓库。运行：`cargo test -p sop-audit --test a05_audit -- --ignored`。
//! 夹具目录取 `SOP_FIXTURE_DIR`，未设置时取 `apps/web/fixtures`。

use std::error::Error;
use std::path::{Path, PathBuf};
use std::{env, fs};

use sop_model::{CompanyLibrary, Page, ReviewHistory, Verdict};

type TestResult = Result<(), Box<dyn Error>>;

fn fixture_dir() -> PathBuf {
    env::var_os("SOP_FIXTURE_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/web/fixtures"),
        PathBuf::from,
    )
}

fn pages(dir: &Path) -> Result<Vec<Page>, Box<dyn Error>> {
    let mut out = Vec::new();
    let mut paths: Vec<PathBuf> = fs::read_dir(dir.join("pages"))?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    paths.sort();
    for p in paths {
        if p.extension().is_some_and(|e| e == "json") {
            out.push(serde_json::from_str(&fs::read_to_string(&p)?)?);
        }
    }
    Ok(out)
}

struct Fixture {
    library: CompanyLibrary,
    pages: Vec<Page>,
    review: ReviewHistory,
    dir: PathBuf,
}

fn fixture() -> Result<Fixture, Box<dyn Error>> {
    let dir = fixture_dir();
    Ok(Fixture {
        library: serde_json::from_str(&fs::read_to_string(dir.join("library.json"))?)?,
        pages: pages(&dir)?,
        review: serde_json::from_str(&fs::read_to_string(dir.join("review.json"))?)?,
        dir,
    })
}

fn revision(f: &Fixture, n: u32) -> Result<Vec<u8>, Box<dyn Error>> {
    Ok(fs::read(f.dir.join(format!("revisions/{n}.xlsx")))?)
}

#[test]
#[ignore = "需要本地真实夹具"]
fn audits_match_registered_results() -> TestResult {
    let f = fixture()?;
    let mut problems = Vec::new();
    for expected in &f.review.audits {
        let bytes = revision(&f, expected.revision)?;
        let actual = sop_audit::audit(&f.library, &f.pages, expected.revision, &bytes)?;
        let (want, got) = (
            serde_json::to_value(expected)?,
            serde_json::to_value(&actual)?,
        );
        if want != got {
            problems.push(format!(
                "修订 {} 的复审结果不同\n期望 {}\n实际 {}",
                expected.revision,
                serde_json::to_string_pretty(&want)?,
                serde_json::to_string_pretty(&got)?,
            ));
        }
    }
    assert!(
        f.review.audits.iter().any(|a| a.verdict == Verdict::Pass),
        "夹具里应有一份通过的修订"
    );
    assert!(problems.is_empty(), "{}", problems.join("\n\n"));
    Ok(())
}

#[test]
#[ignore = "需要本地真实夹具"]
fn diffs_match_registered_changes() -> TestResult {
    let f = fixture()?;
    let mut problems = Vec::new();
    for expected in &f.review.diffs {
        let (a, b) = (revision(&f, expected.from)?, revision(&f, expected.to)?);
        let actual = sop_audit::diff(&f.library, &f.pages, (expected.from, &a), (expected.to, &b))?;
        let (want, got) = (
            serde_json::to_value(expected)?,
            serde_json::to_value(&actual)?,
        );
        if want != got {
            problems.push(format!(
                "修订 {}→{} 的差异不同\n期望 {}\n实际 {}",
                expected.from,
                expected.to,
                serde_json::to_string_pretty(&want)?,
                serde_json::to_string_pretty(&got)?,
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n\n"));
    Ok(())
}

#[test]
#[ignore = "需要本地真实夹具"]
fn identical_files_have_no_diff() -> TestResult {
    let f = fixture()?;
    let bytes = revision(&f, 1)?;
    let d = sop_audit::diff(&f.library, &f.pages, (1, &bytes), (1, &bytes))?;
    assert!(d.changes.is_empty(), "同一文件不应有差异：{:?}", d.changes);
    Ok(())
}
