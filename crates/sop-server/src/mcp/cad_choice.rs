use super::{archived_material, ingest, ranked_candidates};
use sop_model::{
    Actor, AnswerChoice, AskOption, CadSelectionQuestion, ChatEvent, EventBody, Page, Quantity,
};
use sop_store::{IngestRecord, Result, Store, StoreError};

pub(super) fn scope(
    store: &Store,
    project_id: &str,
    page: &Page,
    record: &IngestRecord,
    material_seq: u32,
) -> Result<Option<CadSelectionQuestion>> {
    let Some(material) = page.materials.iter().find(|m| m.seq == material_seq) else {
        return Ok(None);
    };
    if material.qty_page != (Quantity::Count { value: 1 }) || !material.occurrences.is_empty() {
        return Ok(None);
    }
    let Some(bom_line) = archived_material(record, material) else {
        return Ok(None);
    };
    let mut occurrences: Vec<_> = ranked_candidates(record, bom_line.row)
        .into_iter()
        .filter(|(c, contested)| {
            c.body_count > 0
                && !contested
                && matches!(
                    c.basis,
                    sop_ingest::MatchBasis::Drawing {
                        needs_confirmation: false,
                        ..
                    } | sop_ingest::MatchBasis::ControlledAlias { .. }
                )
        })
        .map(|(c, _)| c.occurrence_id.clone())
        .collect();
    occurrences.sort_unstable();
    occurrences.dedup();
    if occurrences.len() < 2 {
        return Ok(None);
    }
    let sha = match store.step_source(project_id) {
        Ok((_, file)) => file.sha256,
        Err(StoreError::NotFound(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(Some(CadSelectionQuestion {
        project_id: project_id.to_owned(),
        operation_id: page.operation_id.clone(),
        page_id: page.id.clone(),
        material_seq,
        bom_row: bom_line.row,
        bom_evidence_sha256: sop_store::sha256_hex(&serde_json::to_vec(&(
            bom_line,
            record.bom_source.as_ref().map(|source| &source.sha256),
        ))?),
        step_sha256: sha,
        occurrences,
    }))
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

pub(super) fn confirmed(
    store: &Store,
    cid: &str,
    expected: &CadSelectionQuestion,
) -> Result<Option<serde_json::Value>> {
    let events = store.events(cid, 0)?;
    let Some((question, scope, asked_at)) = latest_question(&events, expected) else {
        return Ok(None);
    };
    if scope != expected {
        return Ok(None);
    }
    let selected = events.iter().find_map(|event| match &event.body {
        EventBody::Answer {
            question_id,
            answer: AnswerChoice::Choice { index },
        } if event.seq > asked_at
            && question_id == question
            && matches!(event.actor, Actor::Engineer { .. }) =>
        {
            usize::try_from(*index)
                .ok()
                .and_then(|index| scope.occurrences.get(index))
        }
        _ => None,
    });
    Ok(selected
        .filter(|_| source_matches(store, expected))
        .map(|occurrence| serde_json::json!({"questionId":question,"occurrence":occurrence})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_scoped_question_supersedes_only_its_own_page_and_material() {
        let initial = CadSelectionQuestion {
            project_id: "fixture".into(),
            operation_id: "assemble".into(),
            page_id: "a".into(),
            material_seq: 1,
            bom_row: 2,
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
