//! 只读列出工序页各物料的实例依据：已登记路径、可靠候选、争用、关联草稿和待指认状态。

use super::*;
use sop_ingest::unsettled_claim;
use sop_model::{BomLineReview, BomMatchState, FieldRef, MaterialAttr, Quantity};

pub(super) mod graph_route;
pub(super) mod group_route;

const LISTED_CANDIDATES: usize = 24;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Args {
    page_id: String,
    #[serde(default)]
    offset: usize,
}

pub(super) fn schema() -> Value {
    object(
        json!({
            "pageId": text("页编号"),
            "offset": {"type":"integer","minimum":0,"description":"从第几项物料起，默认 0；上次结果有 next 时传 next"},
        }),
        &["pageId"],
    )
}

pub(super) fn may_read(role: &SeatRole, operation_id: &str) -> bool {
    match role {
        SeatRole::Main => true,
        SeatRole::Sub(info) => {
            let operations = match &info.scope {
                SubAgentScope::Draft { operation_ids }
                | SubAgentScope::Review { operation_ids } => operation_ids,
            };
            operations.iter().any(|id| id == operation_id)
        }
    }
}

pub(super) fn registered_paths(material: &MaterialLine) -> Vec<String> {
    let mut paths: Vec<_> = material
        .occurrences
        .iter()
        .filter_map(|path| sop_render::canonical_occurrence_path(path).ok())
        .collect();
    paths.sort_unstable();
    paths.dedup();
    paths
}

/// 工序和角色权限会变化，不能随 CAD 检查页缓存。分料只确定物料行，实例须另有登记。
pub(super) fn allocation(
    store: &Store,
    ctx: &Ctx,
    row: u32,
    items: &Value,
) -> sop_store::Result<Value> {
    let pid = ctx.project()?;
    ctx.still_open(store)?;
    let record = require_ingest(store, pid)?;
    let mut paths = std::collections::BTreeSet::new();
    for item in items.as_array().into_iter().flatten() {
        if let Some(p) = item["occurrence"].as_str() {
            paths.insert(p);
        }
        for link in item["materialLinks"].as_array().into_iter().flatten() {
            if link["possibleRows"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|r| r == row))
                && let Some(p) = link["occurrence"].as_str()
            {
                paths.insert(p);
            }
        }
    }
    let mut links = Vec::new();
    let mut total = 0;
    let mut used = 0;
    for page in store.pages(pid)? {
        if !may_read(&ctx.role, &page.operation_id) {
            continue;
        }
        for m in &page.materials {
            let source = record.material_line(m).map(|l| l.row);
            let registered = registered_paths(m);
            let current = registered
                .iter()
                .filter(|p| paths.contains(p.as_str()))
                .collect::<Vec<_>>();
            if source != Some(row) && current.is_empty() {
                continue;
            }
            let entry = json!({"operationId":page.operation_id,"pageId":page.id,"materialSeq":m.seq,"bomRow":source,
                "qtyPage":m.qty_page,"registeredCount":registered.len(),"registeredOnThisPage":current,
                "basis":if source!=Some(row){"otherSourceReview"}else if current.is_empty(){"bomLineOnly"}else{"registeredOccurrence"}});
            total += 1;
            used += entry.to_string().len() + 1;
            if used <= 6000 {
                links.push(entry);
            }
        }
    }
    Ok(json!({"total":total,"truncated":total>links.len(),"items":links}))
}

pub(super) fn basis_name(basis: &MatchBasis) -> &'static str {
    match basis {
        MatchBasis::Drawing {
            needs_confirmation: false,
            ..
        } => "exactDrawing",
        MatchBasis::Drawing {
            needs_confirmation: true,
            ..
        } => "partialDrawing",
        MatchBasis::ControlledAlias { .. } => "controlledAlias",
        MatchBasis::Name { .. } => "nameOnly",
        MatchBasis::Similar { .. } => "similarText",
        MatchBasis::Confirmed { .. } => "engineerConfirmed",
    }
}

fn candidate_entry(candidate: &MatchCandidate) -> Value {
    json!({
        "occurrence": candidate.occurrence_id,
        "basis": basis_name(&candidate.basis),
        "bodyCount": candidate.body_count,
        "subtreeBodyCount": candidate.effective_body_count(),
        "isAssembly": candidate.is_assembly(),
        "rank": candidate.rank,
        "path": candidate.path.join(" / "),
        "component": candidate.component,
    })
}

#[derive(Default)]
struct CandidateLists {
    reliable: Vec<String>,
    weak: Vec<Value>,
    weak_total: usize,
    contested: Vec<Value>,
    contested_total: usize,
}

/// 可靠实例只取该行的判定结论；其余有实体的候选分为争用和待核。
fn candidates(record: &IngestRecord, rows: &[BomLineReview], row: u32) -> CandidateLists {
    let mut lists = CandidateLists {
        reliable: cad_choice::settled(rows, row),
        ..CandidateLists::default()
    };
    for (candidate, is_contested) in ranked_candidates(record, row) {
        if candidate.effective_body_count() == 0
            || lists.reliable.contains(&candidate.occurrence_id)
        {
            continue;
        }
        if is_contested {
            lists.contested.push(candidate_entry(candidate));
        } else {
            lists.weak.push(candidate_entry(candidate));
        }
    }
    lists.weak_total = lists.weak.len();
    lists.contested_total = lists.contested.len();
    lists.weak.truncate(LISTED_CANDIDATES);
    lists.contested.truncate(LISTED_CANDIDATES);
    lists
}

pub(super) fn designation_draft<'a>(
    targets: impl IntoIterator<Item = &'a FieldRef>,
    part_no: &str,
) -> bool {
    targets.into_iter().any(|target| {
        matches!(
            target,
            FieldRef::Material { part_no: target_part_no, attr: MaterialAttr::Occurrences }
                if target_part_no.as_str() == part_no
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Resolution {
    status: &'static str,
    pending: bool,
    reason: Option<&'static str>,
}

fn insufficient(reason: &'static str) -> Resolution {
    Resolution {
        status: "insufficient",
        pending: false,
        reason: Some(reason),
    }
}

/// `registered` 为假表示页上登记的实例有的已不被 BOM 判定认可。
fn resolution(
    registered: Option<bool>,
    step_available: bool,
    has_line: bool,
    qty: &Quantity,
    (match_state, reliable): (Option<BomMatchState>, &[String]),
    designated: bool,
) -> Resolution {
    if match_state == Some(BomMatchState::NeedsReview) {
        return Resolution {
            status: "needsReview",
            pending: true,
            reason: None,
        };
    }
    if registered == Some(true) {
        return Resolution {
            status: "registered",
            pending: false,
            reason: None,
        };
    }
    if designated {
        return Resolution {
            status: "designated",
            pending: false,
            reason: None,
        };
    }
    let count = match qty {
        Quantity::Count { value } if *value > 0 => Some(*value),
        _ => None,
    };
    if !step_available {
        return insufficient("stepUnavailable");
    }
    if !has_line {
        return insufficient("noBomRow");
    }
    let Some(count) = count else {
        return insufficient(if matches!(qty, Quantity::Count { .. }) {
            "zeroAllocated"
        } else {
            "notCounted"
        });
    };
    match reliable.len() {
        0 => insufficient("noCandidates"),
        n if n < count as usize => insufficient("tooFewReliableInstances"),
        _ if registered == Some(false) => Resolution {
            status: "needsDesignation",
            pending: true,
            reason: None,
        },
        1 => Resolution {
            status: "uniqueReliable",
            pending: false,
            reason: None,
        },
        n if n == count as usize => Resolution {
            status: "allAllocated",
            pending: false,
            reason: None,
        },
        _ => Resolution {
            status: "needsDesignation",
            pending: true,
            reason: None,
        },
    }
}

pub(super) fn run(store: &Store, ctx: &Ctx, args: Value) -> sop_store::Result<Output> {
    let a: Args = parse(args)?;
    let pid = ctx.project()?;
    let current = store.versioned_page(pid, &a.page_id)?;
    let page = &current.page;
    if !may_read(&ctx.role, &page.operation_id) {
        return Err(StoreError::Invalid(
            "此子 Agent 没有领到该工序，不能读取其装配用料".into(),
        ));
    }
    let step_available = match store.step_source(pid) {
        Ok(_) => true,
        Err(StoreError::NotFound(_)) => false,
        Err(e) => return Err(e),
    };
    let record = ingest(store, pid)?;
    let proposals = if step_available {
        store.material_proposals(pid)?
    } else {
        Vec::new()
    };
    let rows = bom_rows(store, pid)?;
    let drafts = store.page_drafts(pid, &a.page_id)?;
    let mut items = Vec::with_capacity(page.materials.len());
    for material in &page.materials {
        let registered = registered_paths(material);
        let line = record
            .as_ref()
            .and_then(|record| record.material_line(material));
        let proposal =
            line.and_then(|line| proposals.iter().find(|draft| draft.bom_row == line.row));
        // 没有自己的 BOM 行时，登记的实例可能还是未对上行的候选。
        let review = match line {
            Some(line) => rows.iter().find(|row| row.bom_row == line.row),
            None => record.as_ref().and_then(|record| {
                registered
                    .iter()
                    .find_map(|path| unsettled_claim(&rows, &record.matches, path, &[]))
            }),
        };
        let drafted =
            designation_draft(drafts.iter().map(|draft| &draft.target), &material.part_no);
        let lists = match (step_available, record.as_ref(), line) {
            (true, Some(record), Some(line)) => candidates(record, &rows, line.row),
            _ => CandidateLists::default(),
        };
        let scope = match (step_available, record.as_ref(), line) {
            (true, Some(record), Some(_)) => {
                cad_choice::scope(store, pid, page, record, material.seq, &rows)?
            }
            _ => None,
        };
        let confirmed = match &scope {
            Some(scope) => cad_choice::confirmed(store, &ctx.cid, scope)?,
            None => None,
        };
        let state = resolution(
            (!registered.is_empty()).then(|| {
                line.is_none_or(|line| {
                    cad_choice::registered(material, line.row, &rows) == registered
                })
            }),
            step_available,
            line.is_some(),
            &material.qty_page,
            (review.map(|review| review.state), &lists.reliable),
            confirmed.is_some(),
        );
        let CandidateLists {
            reliable,
            weak,
            weak_total,
            contested,
            contested_total,
        } = lists;
        items.push(json!({
            "seq": material.seq,
            "partNo": material.part_no,
            "name": material.name,
            "role": &material.role,
            "qtyPage": &material.qty_page,
            "qtyProduct": &material.qty_product,
            "bomRow": line.map(|line| line.row),
            "reviewRow": review.map(|review| review.bom_row),
            "drawingNo": line.and_then(|line| line.drawing_no.as_deref()),
            "specification": line.and_then(|line| line.specification.as_deref()),
            "matchState": review.map(|review| review.state),
            "differences": review.map(|review| &review.differences),
            "occurrences": registered,
            "reliable": reliable,
            "weak": weak,
            "weakTotal": weak_total,
            "contested": contested,
            "contestedTotal": contested_total,
            "designationDraft": drafted,
            "materialProposal": proposal,
            "cadSelection": &confirmed,
            "status": state.status,
            "pending": state.pending,
            "reason": state.reason,
        }));
    }
    Ok(Output::json(json!({
        "pageId": page.id,
        "operationId": page.operation_id,
        "version": current.version,
        "stepAvailable": step_available,
        "materials": chunk(items, a.offset),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::cad_choice::judged;
    use sop_ingest::{BomMatch, MatchCandidate, MatchReport};

    fn paths(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn exact() -> MatchBasis {
        MatchBasis::Drawing {
            drawing_no: "D-1".into(),
            needs_confirmation: false,
        }
    }

    fn partial() -> MatchBasis {
        MatchBasis::Drawing {
            drawing_no: "D-1".into(),
            needs_confirmation: true,
        }
    }

    fn candidate(
        occurrence: &str,
        rank: u32,
        basis: MatchBasis,
        body_count: usize,
    ) -> MatchCandidate {
        MatchCandidate {
            occurrence_id: occurrence.into(),
            path: vec![occurrence.into()],
            component: String::new(),
            body_count,
            subtree_body_count: body_count,
            basis,
            rank,
        }
    }

    fn record(lines: Vec<BomMatch>) -> IngestRecord {
        IngestRecord {
            sources: Vec::new(),
            bom: Vec::new(),
            bom_fields: Vec::new(),
            bom_sheets: Vec::new(),
            allocations: Vec::new(),
            findings: Vec::new(),
            bom_source: None,
            reference_assessment: None,
            matches: MatchReport {
                lines,
                unmatched_occurrences: Vec::new(),
                absorbed: Vec::new(),
            },
        }
    }

    #[test]
    fn candidates_keep_only_reliable_paths_and_report_contests() {
        let mut named = candidate("2/4", 4, MatchBasis::Name { name: "件".into() }, 1);
        named.path = vec!["装配".into(), "垫片".into()];
        let record = record(vec![
            BomMatch {
                row: 7,
                candidates: vec![
                    candidate("2/2", 1, exact(), 1),
                    candidate("2/3", 2, exact(), 1),
                    named,
                    candidate("2/5", 3, exact(), 0),
                ],
            },
            BomMatch {
                row: 8,
                candidates: vec![
                    candidate("2/3", 1, exact(), 1),
                    candidate("2/2", 2, exact(), 1),
                    candidate("2/6", 3, partial(), 1),
                ],
            },
        ]);

        let rows = [
            judged(7, BomMatchState::Matched, &["2/2"]),
            judged(8, BomMatchState::NeedsReview, &["2/2", "2/3", "2/6"]),
        ];
        let listed = |entries: &[Value]| -> Vec<(String, String)> {
            entries
                .iter()
                .map(|e| [&e["occurrence"], &e["basis"]].map(|v| v.as_str().unwrap_or_default()))
                .map(|[occurrence, basis]| (occurrence.to_owned(), basis.to_owned()))
                .collect()
        };
        let pair = |occurrence: &str, basis: &str| (occurrence.to_owned(), basis.to_owned());

        let seven = candidates(&record, &rows, 7);
        assert_eq!(seven.reliable, paths(&["2/2"]));
        assert_eq!(seven.weak_total, 1);
        assert_eq!(listed(&seven.weak), [pair("2/4", "nameOnly")]);
        assert_eq!(seven.weak[0]["bodyCount"], 1);
        assert_eq!(seven.weak[0]["rank"], 4);
        assert_eq!(seven.weak[0]["path"], "装配 / 垫片");
        assert_eq!(seven.contested_total, 1);
        assert_eq!(listed(&seven.contested), [pair("2/3", "exactDrawing")]);

        // 图号一致但整行没对上，不能列为可靠。
        let eight = candidates(&record, &rows, 8);
        assert!(eight.reliable.is_empty());
        assert_eq!(listed(&eight.contested), [pair("2/2", "exactDrawing")]);
        assert_eq!(
            listed(&eight.weak),
            [pair("2/3", "exactDrawing"), pair("2/6", "partialDrawing")]
        );
    }

    #[test]
    fn weak_excludes_contested_and_empty_candidates() {
        let record = record(vec![
            BomMatch {
                row: 1,
                candidates: vec![
                    candidate("3/1", 4, MatchBasis::Name { name: "件".into() }, 1),
                    candidate("3/2", 3, partial(), 0),
                    candidate("3/3", 1, exact(), 1),
                ],
            },
            BomMatch {
                row: 2,
                candidates: vec![candidate(
                    "3/1",
                    4,
                    MatchBasis::Name { name: "件".into() },
                    1,
                )],
            },
        ]);

        let rows = [judged(1, BomMatchState::Matched, &["3/3"])];
        let one = candidates(&record, &rows, 1);
        assert_eq!(one.reliable, paths(&["3/3"]));
        assert_eq!(one.weak_total, 0);
        assert!(one.weak.is_empty());
        assert_eq!(one.contested_total, 1);
        assert_eq!(one.contested[0]["occurrence"], "3/1");
        assert_eq!(one.contested[0]["basis"], "nameOnly");
    }

    #[test]
    fn candidate_lists_cap_at_24_and_keep_totals() {
        let shared: Vec<String> = (0..30).map(|i| format!("7/{i}")).collect();
        let own: Vec<String> = (0..30).map(|i| format!("8/{i}")).collect();
        let weak = |id: &str| candidate(id, 4, MatchBasis::Name { name: "件".into() }, 1);
        let record = record(vec![
            BomMatch {
                row: 1,
                candidates: shared.iter().map(|id| weak(id)).collect(),
            },
            BomMatch {
                row: 2,
                candidates: shared
                    .iter()
                    .map(|id| candidate(id, 1, exact(), 1))
                    .collect(),
            },
            BomMatch {
                row: 3,
                candidates: own.iter().map(|id| weak(id)).collect(),
            },
        ]);

        let one = candidates(&record, &[], 1);
        assert_eq!(one.weak_total, 0);
        assert_eq!(one.contested_total, 30);
        assert_eq!(one.contested.len(), 24);

        let three = candidates(&record, &[], 3);
        assert_eq!(three.weak_total, 30);
        assert_eq!(three.weak.len(), 24);
        assert_eq!(three.contested_total, 0);
    }

    #[test]
    fn designation_draft_matches_only_this_material_occurrences_target() {
        let target = |part_no: &str, attr: MaterialAttr| FieldRef::Material {
            part_no: part_no.into(),
            attr,
        };
        assert!(designation_draft(
            &[target("P-1", MaterialAttr::Occurrences)],
            "P-1"
        ));
        assert!(!designation_draft(
            &[target("P-2", MaterialAttr::Occurrences)],
            "P-1"
        ));
        assert!(!designation_draft(
            &[target("P-1", MaterialAttr::PartNo)],
            "P-1"
        ));
        assert!(designation_draft(
            &[
                target("P-1", MaterialAttr::Name),
                target("P-1", MaterialAttr::Occurrences),
            ],
            "P-1"
        ));
    }

    #[test]
    fn resolution_matches_the_render_entry_states() {
        use BomMatchState::{Confirmed, Matched, NeedsReview, NotFound};
        let count = |value| Quantity::Count { value };
        let measured = Quantity::Measured {
            value: 1.0,
            unit: "g".into(),
        };
        let at = |status, pending| Resolution {
            status,
            pending,
            reason: None,
        };
        let none: &[&str] = &[];

        let resolve = |registered, state, reliable: &[&str], designated| {
            resolution(
                registered,
                true,
                true,
                &count(1),
                (Some(state), &paths(reliable)),
                designated,
            )
        };
        // 判定先于页上的登记和对话里的选件。
        for state in [Matched, Confirmed] {
            assert_eq!(
                resolve(Some(true), state, &["2/4"], false),
                at("registered", false)
            );
            assert_eq!(
                resolve(None, state, &["2/4", "2/5"], true),
                at("designated", false)
            );
            assert_eq!(
                resolve(Some(false), state, &["2/4"], false),
                at("needsDesignation", true)
            );
        }
        for registered in [None, Some(true), Some(false)] {
            assert_eq!(
                resolve(registered, NeedsReview, none, true),
                at("needsReview", true)
            );
        }
        assert_eq!(
            resolve(Some(false), NotFound, none, false),
            insufficient("noCandidates")
        );
        for (step, line, qty, state, reliable, wanted) in [
            (
                false,
                true,
                count(1),
                None,
                none,
                insufficient("stepUnavailable"),
            ),
            (true, false, count(1), None, none, insufficient("noBomRow")),
            (
                true,
                true,
                measured,
                Some(Matched),
                &["2/4"][..],
                insufficient("notCounted"),
            ),
            (
                true,
                true,
                count(0),
                Some(Matched),
                &["2/4"],
                insufficient("zeroAllocated"),
            ),
            (
                true,
                true,
                count(1),
                Some(NotFound),
                none,
                insufficient("noCandidates"),
            ),
            (
                true,
                true,
                count(1),
                Some(NeedsReview),
                none,
                at("needsReview", true),
            ),
            (
                true,
                true,
                count(1),
                Some(Matched),
                &["2/4"],
                at("uniqueReliable", false),
            ),
            (
                true,
                true,
                count(2),
                Some(Matched),
                &["2/4", "2/5"],
                at("allAllocated", false),
            ),
            (
                true,
                true,
                count(1),
                Some(Confirmed),
                &["2/4", "2/5"],
                at("needsDesignation", true),
            ),
            (
                true,
                true,
                count(2),
                Some(Confirmed),
                &["2/4"],
                insufficient("tooFewReliableInstances"),
            ),
        ] {
            assert_eq!(
                resolution(None, step, line, &qty, (state, &paths(reliable)), false),
                wanted,
                "{state:?} {qty:?}"
            );
        }
    }

    #[test]
    fn sub_agents_only_read_their_operations() {
        let sub = |scope| {
            SeatRole::Sub(SubAgentInfo {
                id: "s1".into(),
                turn_id: "t1".into(),
                task_id: "task".into(),
                scope,
                brief: String::new(),
                state: sop_model::SubAgentState::Running,
            })
        };
        assert!(may_read(&SeatRole::Main, "OP2"));
        assert!(may_read(
            &sub(SubAgentScope::Draft {
                operation_ids: vec!["OP2".into()],
            }),
            "OP2"
        ));
        assert!(!may_read(
            &sub(SubAgentScope::Draft {
                operation_ids: vec!["OP2".into()],
            }),
            "OP9"
        ));
        assert!(may_read(
            &sub(SubAgentScope::Review {
                operation_ids: vec!["OP2".into()],
            }),
            "OP2"
        ));
        assert!(!may_read(
            &sub(SubAgentScope::Review {
                operation_ids: vec!["OP2".into()],
            }),
            "OP9"
        ));
    }
}
