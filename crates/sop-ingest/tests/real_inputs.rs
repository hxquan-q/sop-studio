//! 用本地真实路线、生产 BOM 和 SolidCraft 输出复跑完整导入。
//! 设置 SOP_INGEST_ROUTE、SOP_INGEST_BOM、SOP_INGEST_ASSEMBLY、SOP_INGEST_EXPECT 后
//! 运行 `cargo test -p sop-ingest --test real_inputs -- --ignored --nocapture`。

use std::{collections::BTreeMap, env, error::Error, fs, path::PathBuf};

use serde::Deserialize;
use sop_ingest::{MatchBasis, ProjectMeta, import_project, read_occurrences};
use sop_model::{OperationKind, Quantity, WorkState};

type TestResult = Result<(), Box<dyn Error>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Expected {
    operations: usize,
    key_stations: usize,
    unique_operation_code: String,
    leaf_occurrences: usize,
    bom_quantities: BTreeMap<String, u32>,
}

fn fixture(key: &str) -> Result<PathBuf, Box<dyn Error>> {
    Ok(PathBuf::from(
        env::var(key).map_err(|_| format!("请用 {key} 指定真实夹具"))?,
    ))
}

#[test]
#[ignore = "需要本地真实夹具"]
fn imports_real_inputs() -> TestResult {
    let route = fixture("SOP_INGEST_ROUTE")?;
    let bom = fixture("SOP_INGEST_BOM")?;
    let json = fs::read(fixture("SOP_INGEST_ASSEMBLY")?)?;
    let expected: Expected = serde_json::from_slice(&fs::read(fixture("SOP_INGEST_EXPECT")?)?)?;
    let occurrences = read_occurrences(&json)?;
    let draft = import_project(
        ProjectMeta {
            id: "real-import".into(),
            name: "本地导入验收".into(),
            model: "fixture".into(),
            revision: "0".into(),
        },
        &route,
        &bom,
        &json,
        &[],
    )?;

    let mut problems = Vec::new();
    let ops = &draft.project.route;
    let key_count = ops.iter().filter(|op| op.key_station).count();
    let unique = ops
        .iter()
        .filter(|op| op.code == expected.unique_operation_code)
        .count();
    let leaves = occurrences
        .iter()
        .filter(|item| !item.bodies.is_empty())
        .count();
    for (name, actual, wanted) in [
        ("工序", ops.len(), expected.operations),
        ("关键工序", key_count, expected.key_stations),
        ("指定工序出现次数", unique, 1),
        ("带直属几何体的装配实例", leaves, expected.leaf_occurrences),
    ] {
        if actual != wanted {
            problems.push(format!("{name}：期待 {wanted}，实际 {actual}"));
        }
        println!("{name}：{actual}");
    }
    if !draft.allocations.is_empty()
        || ops.iter().any(|op| {
            !op.no_new_material && !matches!(op.state, WorkState::NeedsConfirmation { .. })
        })
        || ops.iter().any(|op| op.kind != OperationKind::Other)
    {
        problems.push("薄路线不应自动分料或推断工序类别".into());
    }
    if !draft.project.book.is_empty() || !draft.project.views.is_empty() {
        problems.push("原始资料导入不应自行生成页面或视图".into());
    }
    for (part, wanted) in expected.bom_quantities {
        let actual: Vec<_> = draft
            .bom
            .iter()
            .filter(|line| line.part_no == part)
            .map(|line| (line.row, line.qty_product.as_ref()))
            .collect();
        let row = actual.first().map(|(row, _)| row);
        let accepted =
            matches!(actual.as_slice(), [(_, Some(Quantity::Count { value }))] if *value == wanted);
        let candidates = draft
            .matches
            .lines
            .iter()
            .find(|line| Some(&line.row) == row)
            .map(|line| line.candidates.len());
        if !accepted {
            problems.push(format!("{part}：整机用量期待 {wanted} 件，实际 {actual:?}"));
        }
        println!("{part}：整机用量期望 {wanted}，实际 {actual:?}，实例候选 {candidates:?}");
    }

    // 多个实例匹配同一料号并不是歧义。只有同一实例在最佳证据级别命中多个 BOM 行才算。
    let mut best: BTreeMap<&str, (u32, usize)> = BTreeMap::new();
    for item in draft.matches.lines.iter().flat_map(|line| &line.candidates) {
        let entry = best.entry(&item.occurrence_id).or_insert((item.rank, 0));
        if item.rank < entry.0 {
            *entry = (item.rank, 0);
        }
        if item.rank == entry.0 {
            entry.1 += 1;
        }
    }
    let unmatched = &draft.matches.unmatched_occurrences;
    let ambiguous = best.values().filter(|(_, hits)| *hits > 1).count();
    let empty_lines = draft
        .matches
        .lines
        .iter()
        .filter(|line| line.candidates.is_empty())
        .count();
    let name_only = draft
        .matches
        .lines
        .iter()
        .flat_map(|line| &line.candidates)
        .filter(|candidate| matches!(candidate.basis, MatchBasis::Name { .. }))
        .count();
    let similar = draft
        .matches
        .lines
        .iter()
        .flat_map(|line| &line.candidates)
        .filter(|candidate| matches!(candidate.basis, MatchBasis::Similar { .. }))
        .count();
    let count_review = draft
        .findings
        .iter()
        .filter(|item| item.id.ends_with(":count"))
        .count();
    println!(
        "BOM {} 行，无候选 {empty_lines} 行，数量待核 {count_review} 行；实例共 {}，未匹配 {}（带直属几何体 {}），有歧义 {ambiguous}，仅名称的候选关系 {name_only}，写法相近的线索 {similar}",
        draft.bom.len(),
        occurrences.len(),
        unmatched.len(),
        unmatched
            .iter()
            .filter(|part| !part.bodies.is_empty())
            .count(),
    );
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    Ok(())
}
