//! 校验本地夹具：每个字段都被类型识别（写回后与原文一致），且页面、工序、视图、
//! 图与标注之间的引用都能对上。
//!
//! 夹具含真实资料，不进仓库。运行：`cargo test -p sop-model -- --ignored`。
//! 夹具目录取 `SOP_FIXTURE_DIR`，未设置时取 `apps/web/fixtures`。

use std::collections::BTreeSet;
use std::error::Error;
use std::path::PathBuf;
use std::{env, fs};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sop_model::{CompanyLibrary, Page, Project, ReviewHistory};

type TestResult = Result<(), Box<dyn Error>>;

fn fixture_dir() -> PathBuf {
    env::var_os("SOP_FIXTURE_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/web/fixtures"),
        PathBuf::from,
    )
}

fn read<T: DeserializeOwned + Serialize>(path: PathBuf) -> Result<T, Box<dyn Error>> {
    let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let text = fs::read_to_string(&path).map_err(|e| fail(&e))?;
    let raw: Value = serde_json::from_str(&text).map_err(|e| fail(&e))?;
    let typed: T = serde_json::from_value(raw.clone()).map_err(|e| fail(&e))?;
    let back = serde_json::to_value(&typed).map_err(|e| fail(&e))?;
    match first_difference(&raw, &back, "$") {
        None => Ok(typed),
        Some(at) => Err(fail(&format!(
            "{at} 写回后与原文不一致（字段名拼错、多余字段或空值写法）"
        ))
        .into()),
    }
}

/// 找出两份 JSON 第一处不同的位置。数字按数值比较，`28` 与 `28.0` 视为相同。
fn first_difference(a: &Value, b: &Value, at: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => x
            .keys()
            .chain(y.keys().filter(|k| !x.contains_key(*k)))
            .find_map(|k| match (x.get(k), y.get(k)) {
                (Some(l), Some(r)) => first_difference(l, r, &format!("{at}.{k}")),
                _ => Some(format!("{at}.{k}")),
            }),
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .enumerate()
            .find_map(|(i, (l, r))| first_difference(l, r, &format!("{at}[{i}]"))),
        (Value::Number(x), Value::Number(y)) if x.as_f64() == y.as_f64() => None,
        _ if a == b => None,
        _ => Some(at.to_owned()),
    }
}

#[test]
#[ignore = "需要本地夹具"]
fn fixtures_are_consistent() -> TestResult {
    let dir = fixture_dir();
    if !dir.is_dir() {
        return Err(format!("夹具目录不存在：{}", dir.display()).into());
    }

    let project: Project = read(dir.join("project.json"))?;
    let library: CompanyLibrary = read(dir.join("library.json"))?;
    let review: ReviewHistory = read(dir.join("review.json"))?;

    let mut pages = Vec::new();
    for entry in fs::read_dir(dir.join("pages"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            pages.push(read::<Page>(path)?);
        }
    }
    if pages.is_empty() {
        return Err("pages 目录里没有页面".into());
    }

    let operations: BTreeSet<&str> = project.route.iter().map(|op| op.id.as_str()).collect();
    let views: BTreeSet<&str> = project.views.iter().map(|v| v.id.as_str()).collect();
    let layouts: BTreeSet<&str> = library.layouts.iter().map(|l| l.id.as_str()).collect();
    let revisions: BTreeSet<u32> = review.revisions.iter().map(|r| r.number).collect();

    let mut errors = Vec::new();
    for sheet in &project.book {
        if let Some(op) = &sheet.operation_id
            && !operations.contains(op.as_str())
        {
            errors.push(format!("工作表 {} 指向不存在的工序 {op}", sheet.sheet_name));
        }
    }
    for page in &pages {
        if !operations.contains(page.operation_id.as_str()) {
            errors.push(format!(
                "页面 {} 指向不存在的工序 {}",
                page.id, page.operation_id
            ));
        }
        if !layouts.contains(page.layout_id.as_str()) {
            errors.push(format!(
                "页面 {} 指向不存在的版式 {}",
                page.id, page.layout_id
            ));
        }
        let panels: BTreeSet<&str> = page.panels.iter().map(|p| p.id.as_str()).collect();
        for panel in &page.panels {
            if !views.contains(panel.view_id.as_str()) {
                errors.push(format!(
                    "图 {} 指向不存在的视图 {}",
                    panel.id, panel.view_id
                ));
            }
            if !dir.join(&panel.image).is_file() {
                errors.push(format!("图 {} 的文件不存在：{}", panel.id, panel.image));
            }
        }
        for callout in &page.callouts {
            if !panels.contains(callout.panel_id.as_str()) {
                errors.push(format!(
                    "标注 {} 指向不存在的图 {}",
                    callout.id, callout.panel_id
                ));
            }
        }
    }
    for diff in &review.diffs {
        for number in [diff.from, diff.to] {
            if !revisions.contains(&number) {
                errors.push(format!("差异引用了不存在的修订 {number}"));
            }
        }
    }
    for audit in &review.audits {
        if !revisions.contains(&audit.revision) {
            errors.push(format!("审计引用了不存在的修订 {}", audit.revision));
        }
    }
    for signature in &review.signatures {
        match review
            .revisions
            .iter()
            .find(|r| r.number == signature.revision)
        {
            Some(revision) if revision.file.sha256 == signature.sha256 => {}
            Some(_) => errors.push(format!("修订 {} 的署名摘要与文件不符", signature.revision)),
            None => errors.push(format!("署名引用了不存在的修订 {}", signature.revision)),
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n").into())
    }
}
