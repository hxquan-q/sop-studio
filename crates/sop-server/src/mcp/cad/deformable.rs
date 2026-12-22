//! 可变形件的确认只由工程师在 Studio 卡片上点选，Agent 只能提出。
use super::*;
use sop_model::SourceKind;
use std::collections::{BTreeMap, BTreeSet};

const DEFORMABLE: &str = "是可变形件";
const HARD: &str = "不是，按硬零件处理";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    graph_id: String,
    occurrences: BTreeSet<String>,
    reason: String,
    #[serde(default)]
    recheck: bool,
}

pub(super) fn schema() -> Value {
    object(
        json!({
            "graphId": text("cad_assembly_graph({includeParts:true}) 返回的当前 graphId"),
            "occurrences": {
                "type": "array",
                "minItems": 1,
                "maxItems": 24,
                "uniqueItems": true,
                "items": text("装配图 eligibleParts 中的完整实例路径，一次只提同一类零件"),
            },
            "reason": text("提出依据，写明名称或物料依据，以及为什么需要越过重叠"),
            "recheck": {"type":"boolean","description":"工程师要改正原先的答复时传 true，重新发卡"},
        }),
        &["graphId", "occurrences", "reason"],
    )
}

fn options(occurrences: &BTreeSet<String>, sha: &str) -> Vec<AskOption> {
    let source = |path: &String| Source {
        kind: SourceKind::Cad,
        reference: path.clone(),
        note: Some(format!("SHA256 {sha}")),
    };
    vec![
        AskOption {
            label: DEFORMABLE.into(),
            sources: occurrences.iter().map(source).collect(),
        },
        AskOption {
            label: HARD.into(),
            sources: Vec::new(),
        },
    ]
}

/// 选项是否为当前 STEP 的确认卡，是则给出所列实例。
fn listed<'a>(options: &'a [AskOption], sha: &str) -> Option<Vec<&'a str>> {
    let [yes, no] = options else { return None };
    if yes.label != DEFORMABLE || no.label != HARD {
        return None;
    }
    let note = format!("SHA256 {sha}");
    let current = |s: &Source| s.kind == SourceKind::Cad && s.note.as_ref() == Some(&note);
    let sources = yes.sources.iter();
    sources
        .map(|s| current(s).then_some(s.reference.as_str()))
        .collect()
}

/// 工程师对各实例最近一次的答复。只认 Studio 发出的卡片和工程师的点选。
fn verdicts(events: &[ChatEvent], sha: &str) -> BTreeMap<String, bool> {
    let mut cards = BTreeMap::new();
    let mut found = BTreeMap::new();
    for event in events {
        match (&event.actor, &event.body) {
            (
                Actor::Studio,
                EventBody::Ask {
                    question_id,
                    options,
                    ..
                },
            ) => {
                if let Some(paths) = listed(options, sha) {
                    cards.insert(question_id, paths);
                }
            }
            (
                Actor::Engineer { .. },
                EventBody::Answer {
                    question_id,
                    answer: AnswerChoice::Choice { index },
                },
            ) => {
                for path in cards.get(question_id).into_iter().flatten() {
                    found.insert((*path).to_owned(), *index == 0);
                }
            }
            _ => (),
        }
    }
    found
}

/// 当前对话中工程师就这份 STEP 确认的可变形件。
pub(super) fn confirmed(
    app: &AppState,
    ctx: &Ctx,
    step_sha256: &str,
) -> ApiResult<BTreeSet<String>> {
    let store = app
        .store
        .lock()
        .map_err(|_| ApiError::internal("项目存储不可用"))?;
    let verdicts = verdicts(&store.events(&ctx.cid, 0)?, step_sha256);
    Ok(verdicts.into_iter().filter(|v| v.1).map(|v| v.0).collect())
}

pub(super) fn execute(app: &AppState, ctx: &Ctx, args: Value) -> ApiResult<Output> {
    let req: Request = parse(args)?;
    ctx.may_write()?;
    let reason = req.reason.trim();
    if reason.is_empty() {
        return Err(ApiError::bad_request("reason 要写明提出可变形件的依据"));
    }
    let occurrences = req.occurrences;
    if occurrences.is_empty() || occurrences.len() > 24 {
        return Err(ApiError::bad_request(
            "occurrences 去重后要列 1 至 24 个实例",
        ));
    }
    let (sha, names) = {
        let mut slot = app
            .render_session
            .session
            .try_lock()
            .map_err(|_| ApiError::bad_request("SolidCraft 正忙，请在当前检查结束后核对"))?;
        let session = slot
            .as_mut()
            .filter(|s| !s.renderer.is_broken())
            .ok_or_else(graph::stale)?;
        let page = graph::with_parts(ctx, session.assembly_graph.as_ref())?;
        let checked = graph::current(app, ctx, &session.sha256, page, &req.graph_id)?;
        let eligible: BTreeSet<_> = checked.graph["eligibleParts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if let Some(missing) = occurrences.iter().find(|p| !eligible.contains(p.as_str())) {
            return Err(ApiError::bad_request(format!(
                "实例 {missing} 不在当前装配图的 eligibleParts 里"
            )));
        }
        let scene = session.renderer.scene_bodies().map_err(engine_error)?;
        let names: BTreeMap<String, String> = scene
            .components()
            .map(|(path, name)| (path.to_owned(), name.to_owned()))
            .collect();
        (session.sha256.clone(), names)
    };
    let store = app
        .store
        .lock()
        .map_err(|_| ApiError::internal("项目存储不可用"))?;
    ctx.still_open(&store)?;
    let events = store.events(&ctx.cid, 0)?;
    let ask = if req.recheck {
        occurrences
    } else {
        let known = verdicts(&events, &sha);
        let denied: BTreeSet<_> = occurrences
            .iter()
            .filter(|path| known.get(*path) == Some(&false))
            .cloned()
            .collect();
        if !denied.is_empty() {
            return Ok(Output::json(json!({
                "denied": denied,
                "note": "工程师已答复这些实例不是可变形件，按硬零件处理；只提其余的件，工程师要改正时才传 recheck:true。",
            })));
        }
        let (confirmed, rest): (BTreeSet<_>, BTreeSet<_>) = occurrences
            .into_iter()
            .partition(|path| known.contains_key(path));
        if rest.is_empty() {
            return Ok(Output::json(json!({
                "confirmed": confirmed,
                "note": "工程师已确认这些实例是可变形件。直接调用 cad_assembly_sequence。",
            })));
        }
        rest
    };
    let mut grouped = BTreeMap::<String, Vec<&str>>::new();
    for path in &ask {
        let name = names.get(path).map_or_else(|| path.clone(), Clone::clone);
        grouped.entry(name).or_default().push(path);
    }
    let listed: Vec<_> = grouped
        .iter()
        .map(|(name, paths)| format!("「{name}」{} 件（{}）", paths.len(), paths.join("、")))
        .collect();
    let prompt = format!(
        "以下装配实例是否为装配时会变形的零件（如热缩套管、密封圈、塞子）：{}？共 {} 件。若是，求解整机装配顺序时可越过它们与相邻零件的重叠，相关步骤仍列为待核；若不是，按硬零件处理。Agent 依据：{reason}",
        listed.join("；"),
        ask.len(),
    );
    let options = options(&ask, &sha);
    let waiting = events.iter().rev().find_map(|event| match &event.body {
        EventBody::Ask {
            question_id,
            options: known,
            ..
        } if event.actor == Actor::Studio
            && event.turn_id.as_deref() == Some(ctx.turn_id.as_str())
            && *known == options =>
        {
            Some(question_id)
        }
        _ => None,
    });
    let waiting = waiting.filter(|id| {
        !events
            .iter()
            .any(|e| matches!(&e.body, EventBody::Answer { question_id, .. } if question_id == *id))
    });
    let note = "已请工程师在对话里确认这些实例是否为装配时会变形的零件。现在结束这一轮；工程师答复后重新调用 cad_assembly_sequence。";
    if let Some(id) = waiting {
        return Ok(Output::json(json!({"questionId":id,"note":note})));
    }
    let asked = events
        .iter()
        .filter(|event| matches!(event.body, EventBody::Ask { .. }))
        .count();
    let question_id = format!("q{}", asked + 1);
    store.append_event(
        &ctx.cid,
        Some(&ctx.turn_id),
        &Actor::Studio,
        EventBody::Ask {
            question_id: question_id.clone(),
            prompt,
            options,
            findings: Vec::new(),
            cad_selection: None,
        },
    )?;
    Ok(Output::json(json!({"questionId":question_id,"note":note})))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "current";

    fn card(
        seq: u64,
        actor: Actor,
        question_id: &str,
        occurrences: &[&str],
        sha: &str,
    ) -> ChatEvent {
        let paths = occurrences.iter().map(|p| (*p).to_owned()).collect();
        ChatEvent {
            conversation_id: "c".into(),
            seq,
            turn_id: None,
            actor,
            at: String::new(),
            body: EventBody::Ask {
                question_id: question_id.into(),
                prompt: String::new(),
                options: options(&paths, sha),
                findings: Vec::new(),
                cad_selection: None,
            },
        }
    }

    fn confirmed(events: &[ChatEvent], sha: &str) -> BTreeSet<String> {
        let verdicts = verdicts(events, sha).into_iter();
        verdicts.filter(|v| v.1).map(|v| v.0).collect()
    }

    fn answer(seq: u64, actor: Actor, question_id: &str, answer: AnswerChoice) -> ChatEvent {
        ChatEvent {
            conversation_id: "c".into(),
            seq,
            turn_id: None,
            actor,
            at: String::new(),
            body: EventBody::Answer {
                question_id: question_id.into(),
                answer,
            },
        }
    }

    fn engineer() -> Actor {
        Actor::Engineer { name: None }
    }

    fn agent() -> Actor {
        Actor::Agent {
            model: sop_model::ModelRef {
                provider_id: "test".into(),
                model: "test".into(),
            },
        }
    }

    #[test]
    fn deformable_confirmation_requires_a_studio_card_and_an_engineer_answer() {
        let events = vec![
            card(1, agent(), "q1", &["2"], SHA),
            answer(2, engineer(), "q1", AnswerChoice::Choice { index: 0 }),
            card(3, Actor::Studio, "q2", &["3"], SHA),
            answer(4, agent(), "q2", AnswerChoice::Choice { index: 0 }),
        ];
        assert!(confirmed(&events, SHA).is_empty());
    }

    #[test]
    fn deformable_confirmation_requires_current_digest_and_a_later_answer() {
        let events = vec![
            answer(1, engineer(), "q1", AnswerChoice::Choice { index: 0 }),
            card(2, Actor::Studio, "q1", &["2"], SHA),
            card(3, Actor::Studio, "q2", &["3"], "old"),
            answer(4, engineer(), "q2", AnswerChoice::Choice { index: 0 }),
            card(5, Actor::Studio, "q3", &["4"], SHA),
            answer(6, engineer(), "q3", AnswerChoice::Choice { index: 0 }),
        ];
        assert_eq!(confirmed(&events, SHA), BTreeSet::from(["4".to_owned()]));
    }

    #[test]
    fn deformable_confirmation_ignores_skip_and_other_and_removes_on_denial() {
        let mut events = vec![
            card(1, Actor::Studio, "q1", &["2"], SHA),
            answer(2, engineer(), "q1", AnswerChoice::Skipped),
            card(3, Actor::Studio, "q2", &["3"], SHA),
            answer(
                4,
                engineer(),
                "q2",
                AnswerChoice::Other {
                    text: "再看看".into(),
                },
            ),
            card(5, Actor::Studio, "q3", &["4"], SHA),
            answer(6, engineer(), "q3", AnswerChoice::Choice { index: 0 }),
        ];
        assert_eq!(confirmed(&events, SHA), BTreeSet::from(["4".to_owned()]));
        events.push(answer(
            7,
            engineer(),
            "q3",
            AnswerChoice::Choice { index: 1 },
        ));
        assert!(confirmed(&events, SHA).is_empty());
    }

    #[test]
    fn deformable_confirmation_merges_cards_in_answer_order() {
        let events = vec![
            card(1, Actor::Studio, "q1", &["2"], SHA),
            answer(2, engineer(), "q1", AnswerChoice::Choice { index: 0 }),
            card(3, Actor::Studio, "q2", &["3"], SHA),
            answer(4, engineer(), "q2", AnswerChoice::Choice { index: 0 }),
            card(5, Actor::Studio, "q3", &["2", "4"], SHA),
            answer(6, engineer(), "q3", AnswerChoice::Choice { index: 1 }),
        ];
        assert_eq!(confirmed(&events, SHA), BTreeSet::from(["3".to_owned()]));
    }
}
