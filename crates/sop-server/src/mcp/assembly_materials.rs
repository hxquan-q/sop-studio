//! 只读列出工序页各物料的实例依据：已登记路径、可靠候选、争用、关联草稿和待指认状态。

use super::*;
use sop_model::{FieldRef, MaterialAttr, Quantity};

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
            let source = archived_material(&record, m).map(|l| l.row);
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

fn is_weak_basis(basis: &MatchBasis) -> bool {
    matches!(
        basis,
        MatchBasis::Drawing {
            needs_confirmation: true,
            ..
        } | MatchBasis::Name { .. }
            | MatchBasis::Similar { .. }
    )
}

#[derive(Default)]
struct CandidateLists {
    reliable: Vec<String>,
    weak: Vec<Value>,
    weak_total: usize,
    contested: Vec<Value>,
    contested_total: usize,
}

/// 与 cad_choice::choices 同一口径：有实体（或含子件实体的子装配）、未争用、完整图号或受控别名。
fn candidates(record: &IngestRecord, row: u32) -> CandidateLists {
    let mut lists = CandidateLists::default();
    for (candidate, is_contested) in ranked_candidates(record, row) {
        if candidate.effective_body_count() > 0 {
            if is_contested {
                lists.contested.push(candidate_entry(candidate));
            } else if is_weak_basis(&candidate.basis) {
                lists.weak.push(candidate_entry(candidate));
            }
        }
        if cad_choice::reliable(candidate, is_contested)
            && let Ok(path) = sop_render::canonical_occurrence_path(&candidate.occurrence_id)
        {
            lists.reliable.push(path);
        }
    }
    lists.reliable.sort_unstable();
    lists.reliable.dedup();
    lists.weak_total = lists.weak.len();
    lists.contested_total = lists.contested.len();
    lists.weak.truncate(LISTED_CANDIDATES);
    lists.contested.truncate(LISTED_CANDIDATES);
    lists
}

fn designation_draft<'a>(targets: impl IntoIterator<Item = &'a FieldRef>, part_no: &str) -> bool {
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

/// 本行 STEP 候选的分级结果，决定没有可靠实例时的 reason。
#[derive(Debug, Clone, Copy)]
struct Found<'a> {
    reliable: &'a [String],
    weak: bool,
    contested: bool,
}

fn resolution(
    registered: bool,
    step_available: bool,
    has_line: bool,
    qty: &Quantity,
    found: Found<'_>,
    has_proposal: bool,
    designated: bool,
) -> Resolution {
    let Found {
        reliable,
        weak: has_weak,
        contested: has_contested,
    } = found;
    if registered {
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
    // 草稿即使只有一个实例或正好全量分配，也要等工程师指认，不能按已选处理。
    if has_proposal {
        return Resolution {
            status: "draft",
            pending: count.is_some(),
            reason: None,
        };
    }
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
        0 => insufficient(if has_weak {
            "onlyWeakCandidates"
        } else if has_contested {
            "noReliableInstance"
        } else {
            "noCandidates"
        }),
        n if n < count as usize => insufficient("tooFewReliableInstances"),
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
    let drafts = store.page_drafts(pid, &a.page_id)?;
    let mut items = Vec::with_capacity(page.materials.len());
    for material in &page.materials {
        let registered = registered_paths(material);
        let line = record
            .as_ref()
            .and_then(|record| archived_material(record, material));
        let proposal =
            line.and_then(|line| proposals.iter().find(|draft| draft.bom_row == line.row));
        let lists = match (step_available, record.as_ref(), line) {
            (true, Some(record), Some(line)) => candidates(record, line.row),
            _ => CandidateLists::default(),
        };
        let scope = match (step_available, record.as_ref(), line) {
            (true, Some(record), Some(_)) => {
                cad_choice::scope(store, pid, page, record, material.seq, &proposals)?
            }
            _ => None,
        };
        let confirmed = match &scope {
            Some(scope) => cad_choice::confirmed(store, &ctx.cid, scope)?,
            None => None,
        };
        let state = resolution(
            !registered.is_empty(),
            step_available,
            line.is_some(),
            &material.qty_page,
            Found {
                reliable: &lists.reliable,
                weak: lists.weak_total > 0,
                contested: lists.contested_total > 0,
            },
            proposal.is_some(),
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
            "drawingNo": line.and_then(|line| line.drawing_no.as_deref()),
            "specification": line.and_then(|line| line.specification.as_deref()),
            "occurrences": registered,
            "reliable": reliable,
            "weak": weak,
            "weakTotal": weak_total,
            "contested": contested,
            "contestedTotal": contested_total,
            "designationDraft": designation_draft(
                drafts.iter().map(|draft| &draft.target),
                &material.part_no,
            ),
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

        let seven = candidates(&record, 7);
        assert_eq!(seven.reliable, paths(&["2/2"]));
        assert_eq!(seven.weak_total, 1);
        assert_eq!(seven.weak.len(), 1);
        assert_eq!(seven.weak[0]["occurrence"], "2/4");
        assert_eq!(seven.weak[0]["basis"], "nameOnly");
        assert_eq!(seven.weak[0]["bodyCount"], 1);
        assert_eq!(seven.weak[0]["rank"], 4);
        assert_eq!(seven.weak[0]["path"], "装配 / 垫片");
        assert_eq!(seven.contested_total, 1);
        assert_eq!(seven.contested.len(), 1);
        assert_eq!(seven.contested[0]["occurrence"], "2/3");
        assert_eq!(seven.contested[0]["basis"], "exactDrawing");
        assert_eq!(seven.contested[0]["bodyCount"], 1);
        assert_eq!(seven.contested[0]["rank"], 2);
        assert_eq!(seven.contested[0]["path"], "2/3");

        let eight = candidates(&record, 8);
        assert_eq!(eight.reliable, paths(&["2/3"]));
        assert_eq!(eight.contested_total, 1);
        assert_eq!(eight.contested.len(), 1);
        assert_eq!(eight.contested[0]["occurrence"], "2/2");
        assert_eq!(eight.contested[0]["path"], "2/2");
        assert_eq!(eight.weak_total, 1);
        assert_eq!(eight.weak.len(), 1);
        assert_eq!(eight.weak[0]["occurrence"], "2/6");
        assert_eq!(eight.weak[0]["basis"], "partialDrawing");
        assert_eq!(eight.weak[0]["rank"], 3);
        assert_eq!(eight.weak[0]["path"], "2/6");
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

        let one = candidates(&record, 1);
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

        let one = candidates(&record, 1);
        assert_eq!(one.weak_total, 0);
        assert_eq!(one.contested_total, 30);
        assert_eq!(one.contested.len(), 24);

        let two = candidates(&record, 2);
        assert_eq!(two.reliable.len(), 30);
        assert_eq!(two.contested_total, 0);

        let three = candidates(&record, 3);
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
        let one = Quantity::Count { value: 1 };
        let two = Quantity::Count { value: 2 };
        let zero = Quantity::Count { value: 0 };
        let measured = Quantity::Measured {
            value: 1.0,
            unit: "g".into(),
        };
        let a = "2/4".to_owned();
        let b = "2/5".to_owned();

        let at = |status, pending, reason| Resolution {
            status,
            pending,
            reason,
        };
        assert_eq!(
            resolution(
                true,
                false,
                false,
                &one,
                Found {
                    reliable: &[],
                    weak: false,
                    contested: false
                },
                true,
                true
            ),
            at("registered", false, None)
        );
        assert_eq!(
            resolution(
                false,
                true,
                true,
                &one,
                Found {
                    reliable: &[],
                    weak: false,
                    contested: false
                },
                false,
                true
            ),
            at("designated", false, None)
        );
        assert_eq!(
            resolution(
                false,
                true,
                true,
                &one,
                Found {
                    reliable: &[],
                    weak: false,
                    contested: false
                },
                true,
                false
            ),
            at("draft", true, None)
        );
        assert_eq!(
            resolution(
                false,
                true,
                true,
                &zero,
                Found {
                    reliable: &[],
                    weak: false,
                    contested: false
                },
                true,
                false
            ),
            at("draft", false, None)
        );
        assert_eq!(
            resolution(
                false,
                false,
                true,
                &one,
                Found {
                    reliable: &[],
                    weak: false,
                    contested: false
                },
                false,
                false
            ),
            at("insufficient", false, Some("stepUnavailable"))
        );
        assert_eq!(
            resolution(
                false,
                true,
                false,
                &one,
                Found {
                    reliable: &[],
                    weak: false,
                    contested: false
                },
                false,
                false
            ),
            at("insufficient", false, Some("noBomRow"))
        );
        assert_eq!(
            resolution(
                false,
                true,
                true,
                &measured,
                Found {
                    reliable: &[],
                    weak: false,
                    contested: false
                },
                false,
                false
            ),
            at("insufficient", false, Some("notCounted"))
        );
        assert_eq!(
            resolution(
                false,
                true,
                true,
                &zero,
                Found {
                    reliable: &[],
                    weak: false,
                    contested: false
                },
                false,
                false
            ),
            at("insufficient", false, Some("zeroAllocated"))
        );
        assert_eq!(
            resolution(
                false,
                true,
                true,
                &one,
                Found {
                    reliable: &[],
                    weak: false,
                    contested: false
                },
                false,
                false
            ),
            at("insufficient", false, Some("noCandidates"))
        );
        assert_eq!(
            resolution(
                false,
                true,
                true,
                &one,
                Found {
                    reliable: &[],
                    weak: false,
                    contested: true
                },
                false,
                false
            ),
            at("insufficient", false, Some("noReliableInstance"))
        );
        assert_eq!(
            resolution(
                false,
                true,
                true,
                &one,
                Found {
                    reliable: &[],
                    weak: true,
                    contested: false
                },
                false,
                false
            ),
            at("insufficient", false, Some("onlyWeakCandidates"))
        );
        assert_eq!(
            resolution(
                false,
                true,
                true,
                &one,
                Found {
                    reliable: &[],
                    weak: true,
                    contested: true
                },
                false,
                false
            ),
            at("insufficient", false, Some("onlyWeakCandidates"))
        );
        assert_eq!(
            resolution(
                false,
                true,
                true,
                &one,
                Found {
                    reliable: &paths(&["2/4"]),
                    weak: false,
                    contested: false
                },
                false,
                false
            ),
            at("uniqueReliable", false, None)
        );
        assert_eq!(
            resolution(
                false,
                true,
                true,
                &two,
                Found {
                    reliable: &paths(&["2/4", "2/5"]),
                    weak: false,
                    contested: false
                },
                false,
                false
            ),
            at("allAllocated", false, None)
        );
        assert_eq!(
            resolution(
                false,
                true,
                true,
                &one,
                Found {
                    reliable: &paths(&["2/4", "2/5"]),
                    weak: false,
                    contested: false
                },
                false,
                false
            ),
            at("needsDesignation", true, None)
        );
        assert_eq!(
            resolution(
                false,
                true,
                true,
                &two,
                Found {
                    reliable: std::slice::from_ref(&a),
                    weak: false,
                    contested: false
                },
                false,
                false
            ),
            insufficient("tooFewReliableInstances")
        );
        assert_eq!(
            resolution(
                false,
                true,
                true,
                &one,
                Found {
                    reliable: &[a, b],
                    weak: false,
                    contested: false
                },
                false,
                false
            )
            .status,
            "needsDesignation"
        );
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
