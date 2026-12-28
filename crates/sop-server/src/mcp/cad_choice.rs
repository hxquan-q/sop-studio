use std::collections::{BTreeMap, HashSet};

use serde::Serialize;
use sop_ingest::{BomLine, only_unsettled_shown, unsettled_claim};

use super::assembly_materials::registered_paths;
use super::cad_preview::bom_views::difference_text;
use super::{bom_rows, ingest};
use sop_model::{
    Actor, AnswerChoice, AskOption, BomLineReview, BomMatchState, CadRenderQuestion,
    CadSelectionQuestion, ChatEvent, EventBody, FieldRef, Finding, MaterialLine, Page, Quantity,
    Severity, TurnOutcome, ViewPurpose,
};
use sop_store::{IngestRecord, NO_CANDIDATES, Result, Store, StoreError};

pub(super) fn scope(
    store: &Store,
    project_id: &str,
    page: &Page,
    record: &IngestRecord,
    material_seq: u32,
    rows: &[BomLineReview],
) -> Result<Option<CadSelectionQuestion>> {
    let Some(material) = page.materials.iter().find(|m| m.seq == material_seq) else {
        return Ok(None);
    };
    let Quantity::Count { value: count } = material.qty_page else {
        return Ok(None);
    };
    let Some(bom_line) = record.material_line(material) else {
        return Ok(None);
    };
    let occurrences = settled(rows, bom_line.row);
    if count == 0 || occurrences.len() < 2 || !registered(material, bom_line.row, rows).is_empty() {
        return Ok(None);
    }
    let sha = match store.step_source(project_id) {
        Ok((_, file)) => file.sha256,
        Err(StoreError::NotFound(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(Some(selection_scope(
        project_id,
        page,
        record,
        material,
        bom_line,
        sha,
        occurrences,
    )?))
}

pub(super) fn reliable(candidate: &sop_ingest::MatchCandidate, contested: bool) -> bool {
    candidate.effective_body_count() > 0 && !contested && candidate.basis.is_sure()
}

/// BOM 行已对上或经工程师确认时认定的 STEP 实例；其他状态没有可用的实例。
pub(super) fn settled(rows: &[BomLineReview], bom_row: u32) -> Vec<String> {
    let mut paths: Vec<_> = rows
        .iter()
        .filter(|row| row.bom_row == bom_row && row.state.is_settled())
        .flat_map(|row| &row.candidates)
        .flat_map(|group| &group.occurrences)
        .filter_map(|path| sop_render::canonical_occurrence_path(path).ok())
        .collect();
    paths.sort_unstable();
    paths.dedup();
    paths
}

/// 能对回 BOM 行的物料，页上登记的实例只认该行现在认定的，工程师确认过页面草稿也一样。
pub(super) fn registered(
    material: &MaterialLine,
    bom_row: u32,
    rows: &[BomLineReview],
) -> Vec<String> {
    let settled = settled(rows, bom_row);
    let mut paths = registered_paths(material);
    paths.retain(|path| settled.contains(path));
    paths
}

pub(super) fn unsettled(row: &BomLineReview, action: &str) -> StoreError {
    let detail = if row.state == BomMatchState::NotFound {
        NO_CANDIDATES.to_owned()
    } else {
        format!(
            "{}。请工程师在「项目设置 → 资料」复核",
            difference_text(row)
        )
    };
    let expired = if row.expired {
        "原裁定因 STEP 原件或 BOM 行有变已失效；"
    } else {
        ""
    };
    StoreError::Invalid(format!(
        "BOM 第 {} 行和 STEP 还没对上：{expired}{detail}后再{action}",
        row.bom_row
    ))
}

fn not_settled_for(target: &str, bom_row: u32, settled: &[String]) -> StoreError {
    const LISTED: usize = 8;
    let mut list = settled[..settled.len().min(LISTED)].join("、");
    if settled.len() > LISTED {
        list.push_str(&format!(" 等 {} 件", settled.len()));
    }
    StoreError::Invalid(format!(
        "{target} 不是 BOM 第 {bom_row} 行认定的实例，该行认定的是 {list}。要画其他实例，由工程师在工序页手动出图"
    ))
}

fn selection_scope(
    project_id: &str,
    page: &Page,
    record: &IngestRecord,
    material: &MaterialLine,
    bom_line: &BomLine,
    step_sha256: String,
    occurrences: Vec<String>,
) -> Result<CadSelectionQuestion> {
    let allocated_count = match material.qty_page {
        Quantity::Count { value } if value > 1 => Some(value),
        _ => None,
    };
    Ok(CadSelectionQuestion {
        project_id: project_id.to_owned(),
        operation_id: page.operation_id.clone(),
        page_id: page.id.clone(),
        material_seq: material.seq,
        bom_row: bom_line.row,
        allocated_count,
        bom_evidence_sha256: sop_store::sha256_hex(&serde_json::to_vec(&(
            bom_line,
            record.bom_source.as_ref().map(|source| &source.sha256),
        ))?),
        step_sha256,
        occurrences,
    })
}

pub(super) fn options(scope: &CadSelectionQuestion) -> Vec<AskOption> {
    scope
        .occurrences
        .iter()
        .map(|id| AskOption {
            label: format!("STEP 实例 {id}"),
            sources: Vec::new(),
        })
        .collect()
}

pub(super) fn source_matches(store: &Store, expected: &CadSelectionQuestion) -> bool {
    let Ok((path, file)) = store.step_source(&expected.project_id) else {
        return false;
    };
    file.sha256 == expected.step_sha256
        && sop_ingest::file_sha256(&path).is_ok_and(|actual| actual == expected.step_sha256)
}

pub(crate) fn validate_scope(
    store: &Store,
    cid: &str,
    expected: &CadSelectionQuestion,
) -> Result<()> {
    let stale = || {
        StoreError::Conflict("工序选件依据已改变，请重新核对当前工序、BOM 和 STEP 后提问".into())
    };
    let conversation = store.conversation(cid)?;
    if conversation.project_id.as_deref() != Some(expected.project_id.as_str()) {
        return Err(stale());
    }
    let page = store
        .page(&expected.project_id, &expected.page_id)
        .map_err(|e| match e {
            StoreError::NotFound(_) => stale(),
            e => e,
        })?;
    let Some(record) = ingest(store, &expected.project_id)? else {
        return Err(stale());
    };
    if scope(
        store,
        &expected.project_id,
        &page,
        &record,
        expected.material_seq,
        &bom_rows(store, &expected.project_id)?,
    )?
    .as_ref()
        != Some(expected)
        || !source_matches(store, expected)
    {
        return Err(stale());
    }
    Ok(())
}

fn latest_question<'a>(
    events: &'a [ChatEvent],
    target: &CadSelectionQuestion,
) -> Option<(&'a str, &'a CadSelectionQuestion, u64)> {
    events.iter().rev().find_map(|event| match &event.body {
        EventBody::Ask {
            question_id,
            cad_selection: Some(scope),
            ..
        } if event.actor == Actor::Studio
            && scope.project_id == target.project_id
            && scope.operation_id == target.operation_id
            && scope.page_id == target.page_id
            && scope.material_seq == target.material_seq =>
        {
            Some((question_id.as_str(), scope, event.seq))
        }
        _ => None,
    })
}

pub(crate) fn is_latest(
    events: &[ChatEvent],
    question_id: &str,
    expected: &CadSelectionQuestion,
) -> bool {
    latest_question(events, expected)
        .is_some_and(|(id, scope, _)| id == question_id && scope == expected)
}

pub(crate) fn pending_question(
    store: &Store,
    cid: &str,
    qid: &str,
) -> Result<CadSelectionQuestion> {
    let events = store.events(cid, 0)?;
    let (scope, asked_in) = events
        .iter()
        .find_map(|event| match &event.body {
            EventBody::Ask {
                question_id,
                cad_selection: Some(scope),
                ..
            } if event.actor == Actor::Studio && question_id == qid => {
                Some((scope, event.turn_id.as_deref()))
            }
            _ => None,
        })
        .ok_or_else(|| StoreError::NotFound("没有这条 Studio 选件问题".into()))?;
    let turns = store.turns(cid)?;
    let current_turn = match turns
        .last()
        .filter(|turn| Some(turn.id.as_str()) == asked_in)
    {
        Some(turn) => match &turn.outcome {
            None => !store.turn_stop_requested(&turn.id)?,
            Some(TurnOutcome::Completed) => true,
            _ => false,
        },
        None => false,
    };
    if !current_turn
        || !is_latest(&events, qid, scope)
        || events.iter().any(|event| {
            matches!(&event.body, EventBody::Answer { question_id, .. } if question_id == qid)
        })
    {
        return Err(StoreError::Conflict("选件问题已不再等待答复".into()));
    }
    validate_scope(store, cid, scope)?;
    Ok(scope.clone())
}

pub(crate) fn render_question_candidate(
    store: &Store,
    cid: &str,
    turn_id: &str,
    expected: &CadSelectionQuestion,
) -> Option<CadRenderQuestion> {
    let events = store.events(cid, 0).ok()?;
    let (qid, scope, asked_at) = latest_question(&events, expected)?;
    if scope != expected
        || !events
            .iter()
            .any(|event| event.seq == asked_at && event.turn_id.as_deref() == Some(turn_id))
    {
        return None;
    }
    Some(CadRenderQuestion {
        question_id: qid.to_owned(),
        project_id: scope.project_id.clone(),
        operation_id: scope.operation_id.clone(),
        page_id: scope.page_id.clone(),
        material_seq: scope.material_seq,
    })
}

pub(crate) fn render_question_available(
    store: &Store,
    cid: &str,
    turn_id: &str,
    target: &CadRenderQuestion,
) -> bool {
    if !store
        .turns(cid)
        .is_ok_and(|turns| turns.last().is_some_and(|turn| turn.id == turn_id))
    {
        return false;
    }
    pending_question(store, cid, &target.question_id).is_ok_and(|scope| {
        scope.project_id == target.project_id
            && scope.operation_id == target.operation_id
            && scope.page_id == target.page_id
            && scope.material_seq == target.material_seq
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ConfirmedOccurrence {
    question_id: String,
    occurrence: String,
}

pub(super) fn confirmed(
    store: &Store,
    cid: &str,
    expected: &CadSelectionQuestion,
) -> Result<Option<ConfirmedOccurrence>> {
    Ok(recorded_choice(&store.events(cid, 0)?, expected)
        .filter(|_| source_matches(store, expected)))
}

fn recorded_choice(
    events: &[ChatEvent],
    expected: &CadSelectionQuestion,
) -> Option<ConfirmedOccurrence> {
    let (question, scope, asked_at) = latest_question(events, expected)?;
    if scope != expected {
        return None;
    }
    events.iter().find_map(|event| match &event.body {
        EventBody::Answer {
            question_id,
            answer: AnswerChoice::Choice { index },
        } if event.seq > asked_at
            && question_id == question
            && matches!(event.actor, Actor::Engineer { .. }) =>
        {
            let index = usize::try_from(*index).ok()?;
            Some(ConfirmedOccurrence {
                question_id: question.to_owned(),
                occurrence: scope.occurrences.get(index)?.clone(),
            })
        }
        _ => None,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RenderedMaterial {
    scope: CadSelectionQuestion,
    registered: Vec<String>,
    confirmed: Option<ConfirmedOccurrence>,
}

/// 队列与挂图使用同一个检查，不能用图位或焦点的变化掩盖过期依据。
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RenderSelectionProof(Vec<RenderedMaterial>);

impl RenderSelectionProof {
    pub(crate) fn needs_publish_digest(&self) -> bool {
        !self.0.is_empty() && self.0.iter().all(|row| row.confirmed.is_none())
    }

    pub(crate) fn sources(&self) -> impl Iterator<Item = sop_model::Source> + '_ {
        self.0.iter().filter_map(|row| {
            row.confirmed.as_ref().map(|choice| sop_model::Source {
                kind: sop_model::SourceKind::Engineer,
                reference: format!("工序选件 {}：{}", choice.question_id, choice.occurrence),
                note: Some(format!("归档 BOM 第 {} 行", row.scope.bom_row)),
            })
        })
    }
}

/// 只专门分类可由现有结构化问答解决的单焦点阻塞。
pub(crate) enum RenderCheck {
    Ready(RenderSelectionProof),
    NeedsConfirmation(CadSelectionQuestion),
}

/// 决定图里看得见哪些实例的部分。
pub(crate) struct Scene<'a> {
    pub(crate) purpose: ViewPurpose,
    pub(crate) focus: &'a [sop_render::FocusTarget],
    pub(crate) context: &'a [String],
    pub(crate) hidden: &'a [String],
}

pub(crate) fn check_render(
    store: &Store,
    cid: &str,
    project_id: &str,
    page: &Page,
    step_sha256: &str,
    scene: Scene<'_>,
) -> Result<RenderCheck> {
    let Scene {
        purpose,
        focus,
        context,
        hidden,
    } = scene;
    if store.conversation(cid)?.project_id.as_deref() != Some(project_id) {
        return Err(StoreError::Conflict(
            "对话已不在这个项目，请重新核对工序".into(),
        ));
    }
    if focus.is_empty() && hidden.is_empty() {
        return Ok(RenderCheck::Ready(RenderSelectionProof::default()));
    }
    let Some(record) = ingest(store, project_id)? else {
        return Ok(RenderCheck::Ready(RenderSelectionProof::default()));
    };
    let targets: HashSet<_> = focus.iter().map(|part| part.occurrence.as_str()).collect();
    let rows = bom_rows(store, project_id)?;
    // 整机图显示没藏的全部零件，其他图只显示焦点和参照件。
    let shown: Vec<&str> = targets
        .iter()
        .copied()
        .chain(context.iter().map(String::as_str))
        .collect();
    let shown = (purpose != ViewPurpose::Overview).then_some(&shown[..]);
    if !hidden.is_empty()
        && let Some(row) = only_unsettled_shown(&rows, &record.matches, shown, hidden)
    {
        return Err(unsettled(row, "出图"));
    }
    if focus.is_empty() {
        return Ok(RenderCheck::Ready(RenderSelectionProof::default()));
    }
    let mut allowed = HashSet::new();
    let mut ambiguous = Vec::new();
    for material in &page.materials {
        let Some(line) = record.material_line(material) else {
            allowed.extend(registered_paths(material));
            continue;
        };
        let registered = registered(material, line.row, &rows);
        let possible = settled(&rows, line.row);
        allowed.extend(possible.iter().cloned());
        if possible.len() > 1 && matches!(material.qty_page, Quantity::Count { value: 1.. }) {
            let scope = selection_scope(
                project_id,
                page,
                &record,
                material,
                line,
                step_sha256.to_owned(),
                possible,
            )?;
            ambiguous.push(RenderedMaterial {
                scope,
                registered,
                confirmed: None,
            });
        }
    }
    // 有导入记录时，争用或弱证据可能令候选全部落选；没有待选问题不代表焦点可用。
    if let Some(&target) = targets.iter().find(|&&target| !allowed.contains(target)) {
        let waiting = page.materials.iter().find_map(|material| {
            let line = record.material_line(material)?;
            let named = registered_paths(material).iter().any(|path| path == target);
            rows.iter().find(|row| {
                row.bom_row == line.row
                    && !row.state.is_settled()
                    && (named
                        || unsettled_claim(
                            std::slice::from_ref(*row),
                            &record.matches,
                            target,
                            hidden,
                        )
                        .is_some())
            })
        });
        if let Some(row) = waiting {
            return Err(unsettled(row, "出图"));
        }
        let misplaced = page.materials.iter().find_map(|material| {
            let line = record.material_line(material)?;
            registered_paths(material)
                .iter()
                .any(|path| path == target)
                .then_some(line.row)
        });
        if let Some(row) = misplaced {
            return Err(not_settled_for(target, row, &settled(&rows, row)));
        }
        return Err(StoreError::Invalid(
            "焦点不在本工序已登记或归档 BOM 的可靠 STEP 实例中；参照件用 context，其他焦点请工程师在工序页指认".into(),
        ));
    }
    if let Some(row) = targets
        .iter()
        .find_map(|target| unsettled_claim(&rows, &record.matches, target, hidden))
    {
        return Err(unsettled(row, "出图"));
    }
    let mut events = None;
    for row in &mut ambiguous {
        let selected: Vec<_> = row
            .scope
            .occurrences
            .iter()
            .filter(|path| targets.contains(path.as_str()))
            .collect();
        if selected.is_empty() {
            continue;
        }
        if selected.iter().any(|path| is_hidden(path, hidden)) {
            return Err(StoreError::Invalid(
                "选中的焦点不能用 hidden 隐藏，也不能隐藏其上级装配".into(),
            ));
        }
        let count = row.scope.allocated_count.unwrap_or(1) as usize;
        if resolved_without_choice(&row.scope.occurrences, &row.registered, &selected, count) {
            continue;
        }
        if !row.registered.is_empty() || selected.len() != 1 {
            return Err(StoreError::Invalid(
                "这张图的实例组合未确定；请工程师在工序页明确指认后出图，不能按候选顺序选取部分实体".into(),
            ));
        }
        if events.is_none() {
            events = Some(store.events(cid, 0)?);
        }
        let choice = events
            .as_deref()
            .and_then(|events| recorded_choice(events, &row.scope))
            .filter(|choice| choice.occurrence.as_str() == selected[0].as_str());
        if choice.is_none() {
            return Ok(RenderCheck::NeedsConfirmation(row.scope.clone()));
        }
        row.confirmed = choice;
    }
    if let Some(row) = ambiguous.iter().find(|row| row.confirmed.is_some())
        && !source_matches(store, &row.scope)
    {
        return Err(StoreError::Conflict(
            "归档 STEP 与指认依据不一致，请恢复原件后核对选件".into(),
        ));
    }
    ambiguous.sort_unstable_by_key(|row| row.scope.material_seq);
    Ok(RenderCheck::Ready(RenderSelectionProof(ambiguous)))
}

fn is_hidden(path: &str, hidden: &[String]) -> bool {
    hidden.iter().any(|hide| {
        path.strip_prefix(hide.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

/// 参照件是待复核的候选时照常出图，告诉 Agent 是哪几行的；归属相同的参照件并成一条。
pub(crate) fn waiting_context(
    store: &Store,
    project_id: &str,
    page_id: &str,
    view_id: &str,
    context: &[String],
    hidden: &[String],
) -> Result<Vec<Finding>> {
    if context.is_empty() {
        return Ok(Vec::new());
    }
    let Some(record) = ingest(store, project_id)? else {
        return Ok(Vec::new());
    };
    let rows = bom_rows(store, project_id)?;
    let mut waiting = BTreeMap::<Vec<u32>, Vec<&str>>::new();
    for path in context.iter().filter(|path| !is_hidden(path, hidden)) {
        let Some(row) = unsettled_claim(&rows, &record.matches, path, hidden) else {
            continue;
        };
        let mut claimants: Vec<u32> = rows
            .iter()
            .filter(|row| !row.state.is_settled() && row.occurrences().any(|id| id == path))
            .map(|row| row.bom_row)
            .collect();
        // 归属来自上级或里面的候选。
        if claimants.is_empty() {
            claimants.push(row.bom_row);
        }
        waiting.entry(claimants).or_default().push(path);
    }
    Ok(waiting
        .into_iter()
        .zip(1..)
        .map(|((claimants, paths), index)| Finding {
            id: format!("render:{view_id}:waiting-context-{index}"),
            severity: Severity::Review,
            page_id: Some(page_id.to_owned()),
            target: FieldRef::Panel {
                id: view_id.to_owned(),
            },
            message: format!(
                "参照件 {} 对应 BOM 第 {} 行的待复核候选，只能用来定位，不能当作已对上的零件；请工程师在「项目设置 → 资料」复核",
                paths.join("、"),
                claimants
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join("、")
            ),
            expected: None,
            actual: None,
            sources: Vec::new(),
        })
        .collect())
}

fn resolved_without_choice(
    possibilities: &[String],
    registered: &[String],
    selected: &[&String],
    count: usize,
) -> bool {
    if !registered.is_empty() {
        return selected.len() <= count && selected.iter().all(|path| registered.contains(path));
    }
    selected.len() == possibilities.len() && count == possibilities.len()
}

#[cfg(test)]
pub(super) fn judged(
    bom_row: u32,
    state: sop_model::BomMatchState,
    occurrences: &[&str],
) -> BomLineReview {
    BomLineReview {
        bom_row,
        part_no: format!("P{bom_row}"),
        name: format!("物料{bom_row}"),
        drawing_no: None,
        specification: None,
        qty_product: None,
        bom_evidence_sha256: String::new(),
        state,
        candidates: vec![sop_model::BomCandidateGroup {
            component: "件".into(),
            count: occurrences.len() as u32,
            occurrences: occurrences.iter().map(|path| (*path).to_owned()).collect(),
            reason: "图号一致".into(),
        }],
        count: occurrences.len() as u32,
        differences: Vec::new(),
        decisions: Vec::new(),
        expired: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_registration_counts_only_while_its_bom_row_is_settled() {
        use sop_model::BomMatchState::{Confirmed, NeedsReview};
        let material = MaterialLine {
            seq: 1,
            part_no: "P4".into(),
            name: "物料4".into(),
            role: sop_model::MaterialRole::Direct,
            qty_page: Quantity::Count { value: 1 },
            qty_product: None,
            occurrences: vec!["1/2".into()],
            sources: Vec::new(),
        };
        let paths = |row, state| registered(&material, row, &[judged(4, state, &["1/2"])]);
        assert_eq!(paths(4, Confirmed), ["1/2"]);
        assert!(paths(4, NeedsReview).is_empty());
        assert!(paths(5, Confirmed).is_empty());
    }

    #[test]
    fn the_nearest_claim_decides_and_any_settled_row_wins() {
        use sop_model::BomMatchState::{Matched, NeedsReview};
        let rows = [
            judged(4, NeedsReview, &["1", "2/1"]),
            judged(5, NeedsReview, &["3", "4/1", "5/1", "6/1", "7/1"]),
            judged(6, Matched, &["1/2", "2", "3", "7/2"]),
        ];
        let part = |id: &str, bodies: usize| sop_ingest::Occurrence {
            occurrence_id: id.into(),
            path: vec![id.into()],
            component_name: String::new(),
            bodies: vec!["体".into(); bodies],
            subtree_body_count: 0,
        };
        let report = sop_ingest::MatchReport {
            lines: Vec::new(),
            unmatched_occurrences: vec![
                part("4", 0),
                part("4/1", 1),
                part("5", 1),
                part("5/1", 1),
                part("6", 0),
                part("6/1", 1),
                part("6/2", 1),
                part("7", 0),
            ],
            absorbed: Vec::new(),
        };
        let hiding = |path, hidden: &[&str]| {
            let hidden: Vec<_> = hidden.iter().map(|id| (*id).to_owned()).collect();
            unsettled_claim(&rows, &report, path, &hidden).map(|row| row.bom_row)
        };
        let claim = |path| hiding(path, &[]);
        assert_eq!(claim("4"), Some(5), "里面只有没对上的候选");
        assert_eq!(claim("5"), None, "自己还有实体");
        assert_eq!(claim("6"), None, "里面还有别的零件");
        assert_eq!(hiding("6", &["6/2"]), Some(5), "别的零件被藏起来");
        assert_eq!(claim("7"), None, "里面有对上的零件");
        assert_eq!(claim("1"), Some(4));
        assert_eq!(claim("1/3"), Some(4), "候选的下级也算候选");
        assert_eq!(claim("1/2/5"), None);
        assert_eq!(claim("2"), None);
        assert_eq!(claim("2/1"), Some(4), "上级对上了，下级仍按自己那一行");
        assert_eq!(claim("3"), None, "另一行已经认定");
        assert_eq!(claim("9"), None, "没有行提到它");
    }

    #[test]
    fn a_long_list_of_settled_instances_is_cut() {
        let paths: Vec<_> = (1..=10).map(|n| format!("2/{n}")).collect();
        let short = not_settled_for("4", 2, &paths[..2]).to_string();
        assert!(short.contains("认定的是 2/1、2/2。"), "{short}");
        let long = not_settled_for("4", 2, &paths).to_string();
        assert!(long.contains("2/8 等 10 件"), "{long}");
        assert!(!long.contains("2/9"), "{long}");
    }

    #[test]
    fn all_allocated_is_not_the_same_as_focusing_on_all_instances() {
        let a = "2/4".to_owned();
        let b = "2/5".to_owned();
        let candidates = [a.clone(), b.clone()];
        assert!(resolved_without_choice(&candidates, &[], &[&a, &b], 2));
        assert!(!resolved_without_choice(&candidates, &[], &[&a], 2));
        assert!(!resolved_without_choice(&candidates, &[], &[&a, &b], 1));
        assert!(resolved_without_choice(
            &candidates,
            std::slice::from_ref(&b),
            &[&b],
            1
        ));
        assert!(!resolved_without_choice(
            &candidates,
            std::slice::from_ref(&b),
            &[&a],
            2
        ));
    }

    #[test]
    fn a_newer_scoped_question_supersedes_only_its_own_page_and_material() {
        let initial = CadSelectionQuestion {
            project_id: "fixture".into(),
            operation_id: "assemble".into(),
            page_id: "a".into(),
            material_seq: 1,
            bom_row: 2,
            allocated_count: None,
            bom_evidence_sha256: "original-bom".into(),
            step_sha256: "original-step".into(),
            occurrences: vec!["2/4".into(), "2/5".into()],
        };
        let event = |seq: u64, actor, scope: Option<CadSelectionQuestion>| ChatEvent {
            conversation_id: "fixture-chat".into(),
            seq,
            turn_id: None,
            at: String::new(),
            actor,
            body: EventBody::Ask {
                question_id: format!("q{seq}"),
                prompt: String::new(),
                options: Vec::new(),
                findings: Vec::new(),
                cad_selection: scope,
            },
        };
        let other = CadSelectionQuestion {
            page_id: "b".into(),
            ..initial.clone()
        };
        let mut events = vec![
            event(1, Actor::Studio, Some(initial.clone())),
            event(2, Actor::Studio, Some(other)),
            event(3, Actor::Studio, None),
        ];
        assert!(is_latest(&events, "q1", &initial));
        let changed = CadSelectionQuestion {
            bom_evidence_sha256: "changed-bom".into(),
            ..initial.clone()
        };
        events.push(event(4, Actor::Studio, Some(changed.clone())));
        assert!(!is_latest(&events, "q1", &initial));
        assert!(is_latest(&events, "q4", &changed));
    }
}
