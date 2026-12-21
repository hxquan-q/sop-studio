//! 几何组可缓存，工序依据只从本次可读的路线和工序页提取。
use super::*;
use sop_model::Operation;
use std::collections::HashSet;

// 几何分页另占最多 48 KB，留出 MCP 转义余量。
const EXTRA_BYTES: usize = 16_000;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Group<'a> {
    #[serde(borrow)]
    target: Option<&'a str>,
    target_bom_rows: Vec<u32>,
    #[serde(borrow)]
    target_names: Vec<&'a str>,
    #[serde(borrow)]
    members: HashSet<&'a str>,
    member_count: usize,
    #[serde(borrow)]
    materials: Vec<Material<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Material<'a> {
    bom_row: Option<u32>,
    status: &'a str,
    #[serde(borrow)]
    occurrences: Vec<&'a str>,
}

struct Line<'a> {
    page: &'a str,
    seq: u32,
    row: Option<u32>,
    restated: bool,
    paths: Vec<String>,
}

fn generic(term: &str) -> bool {
    matches!(
        term,
        "整机" | "总成" | "零件" | "部件" | "组件" | "零部件" | "紧固件" | "标准件"
    )
}

// 只去掉首尾的装配动作，不从工序中间截取任意共同子串。
pub(in crate::mcp) fn name_hint(op: &Operation, names: &[&str]) -> Option<Value> {
    if !matches!(
        op.kind,
        OperationKind::Assembly | OperationKind::Prefabrication | OperationKind::Other
    ) {
        return None;
    }
    let name = op.name.trim();
    let term = ["装配", "安装", "组装", "预装", "装入"]
        .into_iter()
        .find_map(|verb| name.strip_prefix(verb).or_else(|| name.strip_suffix(verb)))
        .unwrap_or(name)
        .trim();
    let len = term.chars().count();
    if len < 2
        || generic(term)
        || !term.chars().any(char::is_alphabetic)
        || [
            "不装",
            "不安",
            "不投",
            "不含",
            "未装",
            "免装",
            "禁止",
            "严禁",
            "取消",
            "无需",
            "拆卸",
            "检验",
            "检查",
            "测试",
            "调试",
            "无新增",
            "无投料",
        ]
        .into_iter()
        .any(|s| name.contains(s))
    {
        return None;
    }
    if names.iter().any(|n| n.trim() == term) {
        return Some(json!({"kind":"targetName","term":term}));
    }
    if term == name || len < 3 || !term.chars().all(|c| matches!(c, '一'..='鿿')) {
        return None;
    }
    let (target, bytes) = names
        .iter()
        .map(|n| {
            let target = n.trim();
            let bytes = term
                .chars()
                .rev()
                .zip(target.chars().rev())
                .take_while(|(a, b)| a == b)
                .map(|(c, _)| c.len_utf8())
                .sum::<usize>();
            (target, bytes)
        })
        .max_by_key(|(_, bytes)| *bytes)?;
    let (qualifier, suffix) = term.split_at(term.len() - bytes);
    if suffix.chars().count() < 3 || generic(suffix) {
        return None;
    }
    Some(json!({
        "kind":"nameSuffix","term":suffix,"strength":"weak",
        "operationQualifier":qualifier,"targetQualifier":&target[..target.len()-bytes],
        "review":"限定词待复核，不作为工序投料依据"
    }))
}

fn member_conflict(group: &Group<'_>, path: &str, row: Option<u32>) -> Option<&'static str> {
    // 逐实例核对混料组，不能按 members 的顺序分摊行号。
    let m = group
        .materials
        .iter()
        .find(|m| m.occurrences.contains(&path))?;
    match m.status {
        "conflict" | "contested" => Some("materialConflict"),
        "reliable" if row.is_some() && m.bom_row != row => Some("otherBomRow"),
        _ => None,
    }
}

fn infer(
    group: &Group<'_>,
    route: &[&Operation],
    lines: &HashMap<&str, Vec<Line<'_>>>,
) -> (&'static str, Vec<Value>) {
    let mut candidates = Vec::new();
    let mut registered = HashSet::new();
    let mut conflict = false;
    for op in route {
        let mut basis = Vec::new();
        let mut priority = 2;
        let excluded = op.no_new_material
            || matches!(op.kind, OperationKind::Inspection | OperationKind::Testing);
        let mut restated = false;
        for line in lines.get(op.id.as_str()).into_iter().flatten() {
            if line.restated {
                restated |= (line.paths.is_empty()
                    && line.row.is_some_and(|r| group.target_bom_rows.contains(&r)))
                    || line.paths.iter().any(|p| {
                        group.target == Some(p.as_str()) || group.members.contains(p.as_str())
                    });
                continue;
            }
            let target_row = group.target.is_some()
                && line.row.is_some_and(|r| group.target_bom_rows.contains(&r));
            let source = || json!({"pageId":line.page,"materialSeq":line.seq,"bomRow":line.row});
            for path in &line.paths {
                let target = group.target == Some(path.as_str());
                if !target && !group.members.contains(path.as_str()) {
                    continue;
                }
                let duplicate = !registered.insert(path);
                if excluded {
                    conflict = true;
                    continue;
                }
                let issue = if duplicate {
                    Some("duplicateOccurrence")
                } else if target {
                    (line.row.is_some() && !group.target_bom_rows.is_empty() && !target_row)
                        .then_some("otherBomRow")
                } else {
                    member_conflict(group, path, line.row)
                };
                let mut evidence = source();
                evidence["kind"] = json!(if target {
                    "registeredTarget"
                } else {
                    "registeredMember"
                });
                evidence["occurrence"] = json!(path);
                if let Some(issue) = issue {
                    evidence["registrationConflict"] = json!(issue);
                    conflict = true;
                }
                basis.push(evidence);
                priority = 0;
            }
            if target_row && line.paths.is_empty() && !excluded {
                let mut evidence = source();
                evidence["kind"] = json!("targetAllocation");
                basis.push(evidence);
                priority = priority.min(1);
            }
        }
        if group.target.is_some()
            && !excluded
            && !restated
            && let Some(hint) = name_hint(op, &group.target_names)
        {
            if basis.is_empty() && hint["kind"] == "nameSuffix" {
                priority = 3;
            }
            basis.push(hint);
        }
        if !basis.is_empty() {
            candidates.push((
                priority,
                json!({"operationId":op.id,"name":op.name,"basis":basis}),
            ));
        }
    }
    candidates.sort_by_key(|(priority, _)| *priority);
    let status = if conflict {
        "conflict"
    } else if candidates.len() > 1 {
        "ambiguous"
    } else if group.member_count > group.members.len() {
        "partial"
    } else if candidates.is_empty() {
        "unresolved"
    } else {
        "candidate"
    };
    (
        status,
        candidates.into_iter().map(|(_, item)| item).collect(),
    )
}

pub(in crate::mcp) fn attach(
    store: &Store,
    ctx: &Ctx,
    result: &mut Value,
) -> sop_store::Result<()> {
    let groups: Vec<_> = result["items"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .filter(|item| item["kind"] == "assemblyGroup")
        .collect();
    if groups.is_empty() {
        return Ok(());
    }
    let pid = ctx.project()?;
    ctx.still_open(store)?;
    let project = store.project(pid)?;
    let route: Vec<_> = project
        .route
        .iter()
        .filter(|op| may_read(&ctx.role, &op.id))
        .collect();
    let pages = store.pages(pid)?;
    let record = ingest(store, pid)?;
    let mut lines = HashMap::<&str, Vec<Line<'_>>>::new();
    for page in &pages {
        if !may_read(&ctx.role, &page.operation_id) {
            continue;
        }
        for m in &page.materials {
            let row = record
                .as_ref()
                .and_then(|r| archived_material(r, m))
                .map(|l| l.row);
            lines.entry(&page.operation_id).or_default().push(Line {
                page: &page.id,
                seq: m.seq,
                row,
                restated: matches!(m.role, MaterialRole::Restated { .. }),
                paths: registered_paths(m),
            });
        }
    }
    let mut remaining = EXTRA_BYTES;
    let mut groups = groups.into_iter();
    while let Some(item) = groups.next() {
        let (status, candidates) = infer(&Group::deserialize(&*item)?, &route, &lines);
        // 按完整候选判定状态。为后续每组留出状态与截断标记，避免长列表掩盖其他组。
        let reserve = groups.len()
            * r#","operationStatus":"ambiguousTruncated","operationCandidates":[]"#.len();
        let budget = remaining.saturating_sub(reserve);
        remaining -= annotate(item, status, candidates, budget);
    }
    Ok(())
}

fn annotate(item: &mut Value, status: &str, mut candidates: Vec<Value>, budget: usize) -> usize {
    let mut used = r#","operationStatus":"","operationCandidates":[]"#.len() + status.len();
    let total = candidates.len();
    let marker = r#","operationCandidatesTruncated":true"#.len();
    let mut keep = 0;
    for candidate in &candidates {
        let extra = candidate.to_string().len() + usize::from(keep > 0);
        let reserve = if keep + 1 < total { marker } else { 0 };
        if used + extra + reserve > budget {
            break;
        }
        used += extra;
        keep += 1;
    }
    item["operationStatus"] = json!(status);
    if keep < total {
        candidates.truncate(keep);
        if used + marker <= budget {
            item["operationCandidatesTruncated"] = json!(true);
            used += marker;
        } else {
            item["operationStatus"] = json!(format!("{status}Truncated"));
            used += "Truncated".len();
        }
    }
    item["operationCandidates"] = Value::Array(candidates);
    used
}

#[cfg(test)]
mod tests {
    use super::*;

    fn operation(id: &str, name: &str) -> Operation {
        Operation {
            id: id.into(),
            code: id.into(),
            name: name.into(),
            kind: OperationKind::Other,
            no_new_material: false,
            key_station: false,
            state: WorkState::Draft,
        }
    }

    #[test]
    fn route_hints_need_a_target_and_a_specific_material_operation() -> serde_json::Result<()> {
        let input = json!({
            "target":"1/4","targetNames":["左侧支撑板"],"targetBomRows":[4],
            "members":["1/5"],"memberCount":1,
            "materials":[{"bomRow":5,"status":"reliable","occurrences":["1/5"]}]
        });
        let mut group = Group::deserialize(&input)?;
        let mut excluded = operation("B", "安装支撑板");
        excluded.no_new_material = true;
        let route = [
            &operation("A", "装配支撑板"),
            &excluded,
            &operation("C", "不装配支撑板"),
            &operation("D", "装配支撑"),
        ];
        let (status, candidates) = infer(&group, &route, &HashMap::new());
        assert_eq!(status, "candidate");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0]["operationId"], "A");
        assert_eq!(candidates[0]["basis"][0]["term"], "支撑板");
        let lines = HashMap::from([(
            "A",
            vec![Line {
                page: "P",
                seq: 1,
                row: Some(4),
                restated: false,
                paths: vec![],
            }],
        )]);
        group.member_count = 2;
        let (status, candidates) = infer(&group, &route, &lines);
        assert_eq!(status, "partial");
        assert_eq!(candidates[0]["basis"][0]["kind"], "targetAllocation");
        group.member_count = 1;
        let restated = HashMap::from([(
            "A",
            vec![Line {
                page: "P",
                seq: 1,
                row: None,
                restated: true,
                paths: vec!["1/4".into()],
            }],
        )]);
        assert!(infer(&group, &route, &restated).1.is_empty());
        group.target = None;
        assert_eq!(infer(&group, &route, &lines).0, "unresolved");
        Ok(())
    }

    #[test]
    fn different_qualifiers_only_give_a_weak_suffix_hint() -> serde_json::Result<()> {
        let input = json!({
            "target":"1/4","targetNames":["左侧支撑板"],"targetBomRows":[],
            "members":["1/5"],"memberCount":1,"materials":[]
        });
        let group = Group::deserialize(&input)?;
        let route = [
            &operation("A", "装配右端支撑板"),
            &operation("B", "装配右端支撑板附件"),
            &operation("C", "装配右端撑板"),
            &operation("D", "不安装右端支撑板"),
        ];
        let (_, candidates) = infer(&group, &route, &HashMap::new());
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0]["operationId"], "A");
        let hint = &candidates[0]["basis"][0];
        assert_eq!(hint["kind"], "nameSuffix");
        assert_eq!(hint["term"], "支撑板");
        assert_eq!(hint["strength"], "weak");
        assert_eq!(hint["operationQualifier"], "右端");
        assert_eq!(hint["targetQualifier"], "左侧");
        Ok(())
    }

    #[test]
    fn late_member_with_competing_rows_is_not_a_clean_registration() -> serde_json::Result<()> {
        let members = (1..=2000)
            .map(|i| format!("1/2/3/4/{i}"))
            .collect::<Vec<_>>();
        let input = json!({"target":null,"targetNames":[],"targetBomRows":[],"members":members,"memberCount":members.len(),
            "materials":[{"bomRow":5,"status":"reliable","occurrences":members[..1999]},
                         {"bomRow":null,"status":"contested","occurrences":[members[1999]],"possibleRows":[6,7],"reviews":[{"bomRow":6,"reasons":["lengthMismatch"]}]}]});
        assert!(input.to_string().len() > 40_000);
        let lines = HashMap::from([(
            "A",
            vec![Line {
                page: "P",
                seq: 1,
                row: Some(6),
                restated: false,
                paths: vec![members[1999].clone()],
            }],
        )]);
        let (status, items) = infer(
            &Group::deserialize(&input)?,
            &[&operation("A", "总装")],
            &lines,
        );
        assert_eq!(status, "conflict");
        assert_eq!(
            items[0]["basis"][0]["registrationConflict"],
            "materialConflict"
        );
        Ok(())
    }

    #[test]
    fn registrations_preserve_ambiguity_even_if_the_list_is_cut() -> serde_json::Result<()> {
        let input = json!({
            "target":null,"targetNames":[],"targetBomRows":[],
            "members":["1/5","2/5"],"memberCount":2,
            "materials":[{"bomRow":5,"status":"reliable","occurrences":["1/5","2/5"]}]
        });
        let group = Group::deserialize(&input)?;
        let route = [&operation("A", "预装"), &operation("B", "总装")];
        let line = |path: &str| Line {
            page: "P",
            seq: 1,
            row: Some(5),
            restated: false,
            paths: vec![path.into()],
        };
        let mut lines = HashMap::from([("A", vec![line("1/5")]), ("B", vec![line("2/5")])]);
        let (status, candidates) = infer(&group, &route, &lines);
        assert_eq!(status, "ambiguous");
        assert_eq!(candidates.len(), 2);
        let mut item = input.clone();
        let used = annotate(&mut item, status, candidates, 100);
        assert_eq!(item["operationStatus"], "ambiguous");
        assert_eq!(item["operationCandidatesTruncated"], true);
        assert_eq!(item.to_string().len() - input.to_string().len(), used);
        assert!(used <= 100);
        lines.insert("B", vec![line("1/5")]);
        let (status, duplicate) = infer(&group, &route, &lines);
        assert_eq!(status, "conflict");
        assert_eq!(
            duplicate[1]["basis"][0]["registrationConflict"],
            "duplicateOccurrence"
        );
        let mut other = line("2/5");
        other.row = Some(6);
        lines.insert("B", vec![other]);
        assert_eq!(infer(&group, &route, &lines).0, "conflict");
        let mut excluded = operation("B", "总装");
        excluded.no_new_material = true;
        let (status, candidates) = infer(&group, &[&excluded], &lines);
        assert_eq!(status, "conflict");
        assert!(candidates.is_empty());
        Ok(())
    }
}
