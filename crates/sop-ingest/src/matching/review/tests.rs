use sop_model::Actor;

use super::super::tests::{line, occurrence};
use super::*;

fn drawn(row: u32, drawing: &str, name: &str, qty: u32) -> BomLine {
    BomLine {
        drawing_no: Some(drawing.into()),
        qty_product: Some(Quantity::Count { value: qty }),
        ..line(row, name, None)
    }
}

fn judge(bom: &[BomLine], parts: &[Occurrence]) -> Vec<Judgement> {
    judge_bom(bom, &match_bom(bom, parts, &[]).0, &[], &[])
}

fn fields(judged: &Judgement) -> Vec<(BomDifferenceField, Option<&str>, Option<&str>)> {
    judged
        .differences
        .iter()
        .map(|d| (d.field, d.bom.as_deref(), d.model.as_deref()))
        .collect()
}

fn decision(verdict: BomReviewVerdict, occurrences: &[&str]) -> BomReviewDecision {
    BomReviewDecision {
        verdict,
        occurrences: occurrences.iter().map(|id| (*id).to_owned()).collect(),
        by: "王工".into(),
        at: "2026-01-01T00:00:00Z".into(),
    }
}

fn review(bom_row: u32, decisions: Vec<BomReviewDecision>) -> BomReview {
    BomReview {
        bom_row,
        bom_evidence_sha256: String::new(),
        step_sha256: String::new(),
        decisions,
    }
}

#[test]
fn only_an_exact_drawing_with_the_right_count_is_matched() {
    use BomDifferenceField as Field;
    let bom = [
        drawn(2, "ABC1234-A", "盖板", 2),
        drawn(3, "ABC2234-A", "底座", 1),
        drawn(4, "ABC3234", "支架", 1),
        drawn(5, "ABC4234-A", "压块", 3),
        line(6, "垫块", Some("ABC5234 铝")),
        drawn(7, "ABC6234", "标签", 1),
    ];
    let parts = [
        occurrence("1", "ABC1234-A_V100", "a:1"),
        occurrence("2", "ABC1234-A_V100", "a:2"),
        occurrence("3", "ABC2234-D_V100", "b:1"),
        occurrence("4", "ABC3234-B_V100", "c:1"),
        occurrence("5", "ABC4234-A", "d:1"),
        occurrence("6", "ABC5234", "e:1"),
    ];
    let judged = judge(&bom, &parts);
    let states: Vec<_> = judged.iter().map(|j| j.state).collect();
    use BomMatchState::{Matched, NeedsReview, NotFound};
    assert_eq!(
        states,
        [
            Matched,
            NeedsReview,
            NeedsReview,
            NeedsReview,
            NeedsReview,
            NotFound
        ]
    );
    assert_eq!(judged[0].candidates[0].occurrences, ["1", "2"]);
    assert!(judged[0].differences.is_empty());
    assert_eq!(
        fields(&judged[1]),
        [(Field::Revision, Some("A"), Some("D"))]
    );
    assert_eq!(fields(&judged[2]), [(Field::Revision, None, Some("B"))]);
    assert_eq!(fields(&judged[3]), [(Field::Count, Some("3"), Some("1"))]);
    assert_eq!(
        fields(&judged[4]),
        [(Field::DrawingNo, None, Some("ABC5234"))]
    );
    assert!(judged[5].candidates.is_empty());
}

#[test]
fn conflicting_component_and_placement_beat_an_exact_body_label() {
    let bom = [drawn(2, "D1234-A", "支架", 1)];
    let mut part = occurrence("9", "D1234-B", "端盖:1");
    part.bodies = vec!["D1234-A".to_owned()];
    let rows = judge(&bom, &[part]);
    assert_eq!(rows[0].state, BomMatchState::NeedsReview);
    assert!(fields(&rows[0]).contains(&(BomDifferenceField::Revision, Some("A"), Some("B"))));
    assert!(fields(&rows[0]).contains(&(BomDifferenceField::Name, Some("支架"), Some("端盖"))));
}

#[test]
fn exact_body_cannot_override_another_drawing_and_names_keep_their_side() {
    let bom = [drawn(2, "D1234-A", "支架 (左)", 1)];
    let mut part = occurrence("9", "D1234-A", "支架 (左):1");
    part.bodies = vec!["D1234-A".to_owned()];
    assert_eq!(
        judge(&bom, std::slice::from_ref(&part))[0].state,
        BomMatchState::Matched
    );
    part.component_name = "D5678-B_V101".into();
    let rows = judge(&bom, std::slice::from_ref(&part));
    assert_eq!(rows[0].state, BomMatchState::NeedsReview);
    assert_eq!(
        fields(&rows[0]),
        [(
            BomDifferenceField::DrawingNo,
            Some("D1234-A"),
            Some("D5678-B")
        )]
    );
    part.component_name = "D1234-B (左)".into();
    let rows = judge(&bom, std::slice::from_ref(&part));
    assert_eq!(
        fields(&rows[0]),
        [(BomDifferenceField::Revision, Some("A"), Some("B"))]
    );
    part.component_name = "D1234-A".into();
    part.path[1] = "支架 (右):1".into();
    let rows = judge(&bom, &[part]);
    assert_eq!(
        fields(&rows[0]),
        [(
            BomDifferenceField::Name,
            Some("支架 (左)"),
            Some("支架 (右)")
        )]
    );
}

#[test]
fn a_conflicting_component_name_can_be_confirmed_by_an_engineer() {
    let bom = [drawn(2, "D1234-A", "支架", 1)];
    let parts = [occurrence("9", "端盖_V100", "D1234-A:1")];
    let mut report = match_bom(&bom, &parts, &[]).0;
    let rows = judge_bom(&bom, &report, &[], &[]);
    assert_eq!(rows[0].state, BomMatchState::NeedsReview);
    assert_eq!(
        fields(&rows[0]),
        [(BomDifferenceField::Name, Some("支架"), Some("端盖"))]
    );

    let reviews = [review(
        2,
        vec![decision(BomReviewVerdict::Confirmed, &["9"])],
    )];
    apply_reviews(&mut report, &reviews);
    let rows = judge_bom(&bom, &report, &[], &reviews);
    assert_eq!(rows[0].state, BomMatchState::Confirmed);
    assert!(rows[0].differences.is_empty());
}

#[test]
fn an_exact_component_does_not_hide_a_conflicting_placement_revision() {
    let bom = [drawn(2, "D1234-A", "支架", 1)];
    let parts = [occurrence("9", "D1234-A", "d12.34-B_V100:1")];
    let mut report = match_bom(&bom, &parts, &[]).0;
    let rows = judge_bom(&bom, &report, &[], &[]);
    assert_eq!(rows[0].state, BomMatchState::NeedsReview);
    assert_eq!(
        fields(&rows[0]),
        [(BomDifferenceField::Revision, Some("A"), Some("B"))]
    );

    report.lines[0].candidates[0].component.clear();
    let old = judge_bom(&bom, &report, &[], &[]);
    assert_eq!(old[0].state, BomMatchState::NeedsReview);
    assert_eq!(old[0].differences, rows[0].differences);
}

#[test]
fn a_counted_match_hides_weak_clues_but_not_a_conflicting_exact_drawing() {
    let bom = [drawn(2, "D1234-A", "支架", 1)];
    let mut parts = [
        occurrence("1", "D1234-A", "支架:1"),
        occurrence("2", "支架", "放置:2"),
    ];
    let rows = judge(&bom, &parts);
    assert_eq!(rows[0].state, BomMatchState::Matched);
    assert_eq!(rows[0].count, 1);

    parts[1] = occurrence("2", "D1234-A", "端盖:2");
    let rows = judge(&bom, &parts);
    assert_eq!(rows[0].state, BomMatchState::NeedsReview);
    assert_eq!(rows[0].count, 2);
    assert!(fields(&rows[0]).contains(&(BomDifferenceField::Name, Some("支架"), Some("端盖"))));
}

#[test]
fn ambiguous_labels_are_not_independent_part_names_or_revisions() {
    for (name, component, placement) in [
        ("支架", "零件", "放置:1"),
        ("支架", "实体", "组件:1"),
        ("零件", "端盖", "端盖:1"),
        ("支架", "PART2", "BRACKET:1"),
        ("支架", "D1234", "D1234_NOTE:1"),
        ("支架", "D1234-a_V200", "支_架:1"),
    ] {
        let bom = [drawn(2, "D1234-A", name, 1)];
        let mut part = occurrence("9", component, placement);
        part.path[0] = "端盖:1".into();
        part.bodies = vec!["D1234-A".to_owned()];
        let rows = judge(&bom, &[part]);
        assert_eq!(rows[0].state, BomMatchState::Matched, "{component}");
    }
}

#[test]
fn names_and_spellings_are_only_reasons_to_look() {
    use BomDifferenceField as Field;
    let bom = [
        line(2, "内六角螺钉", Some("M6×20")),
        BomLine {
            drawing_no: Some("XYZ9001".into()),
            ..line(3, "隔热垫", Some("Ø6x21.5"))
        },
        BomLine {
            drawing_no: Some("XYZ9002".into()),
            ..line(4, "圆柱销", Some("Ø5x31"))
        },
    ];
    let parts = [
        occurrence("1", "内六角螺钉", "s:1"),
        occurrence("2", "GEREDIAN_6X21_5", "j:1"),
        occurrence("3", "PIN_5X31", "p:1"),
    ];
    let judged = judge(&bom, &parts);
    assert!(judged.iter().all(|j| j.state == BomMatchState::NeedsReview));
    assert_eq!(
        fields(&judged[0]),
        [
            (Field::DrawingNo, None, Some("内六角螺钉")),
            (Field::Specification, Some("M6×20"), None),
        ]
    );
    assert_eq!(
        fields(&judged[1]),
        [(Field::DrawingNo, Some("XYZ9001"), Some("GEREDIAN_6X21_5"))]
    );
    assert_eq!(
        fields(&judged[2]),
        [
            (Field::DrawingNo, Some("XYZ9002"), Some("PIN_5X31")),
            (Field::Name, Some("圆柱销"), Some("PIN_5X31")),
        ]
    );
}

#[test]
fn another_part_claiming_the_same_instance_is_contested_but_a_process_state_is_not() {
    let child = BomLine {
        sequence: "2.1".into(),
        parent_sequence: Some("2".into()),
        ..drawn(3, "ABC1234-A", "盖板", 1)
    };
    let parts = [occurrence("1", "ABC1234-A", "a:1")];
    let bom = [drawn(2, "ABC1234-A", "盖板", 1), child];
    assert!(
        judge(&bom, &parts)
            .iter()
            .all(|j| j.state == BomMatchState::Matched)
    );

    let bom = [
        drawn(2, "ABC1234-A", "盖板", 1),
        drawn(3, "ABC1234-A", "盖板", 1),
    ];
    let judged = judge(&bom, &parts);
    assert_eq!(judged[0].state, BomMatchState::NeedsReview);
    assert_eq!(
        fields(&judged[0]),
        [(BomDifferenceField::Contested, None, Some("第 3 行"))]
    );
}

#[test]
fn a_blank_borrows_its_parent_part_for_review_until_the_engineer_rejects_it() {
    let bom = [
        drawn(2, "ABC1234-A", "盖板", 1),
        BomLine {
            sequence: "2.1".into(),
            parent_sequence: Some("2".into()),
            ..drawn(3, "ABC7777", "盖板毛坯", 1)
        },
    ];
    let parts = [occurrence("1", "ABC1234-A", "a:1")];
    let mut report = match_bom(&bom, &parts, &[]).0;
    let judged = judge_bom(&bom, &report, &[], &[]);
    assert_eq!(judged[0].state, BomMatchState::Matched);
    assert_eq!(judged[1].state, BomMatchState::NeedsReview);
    assert_eq!(judged[1].candidates[0].occurrences, ["1"]);
    assert!(judged[1].candidates[0].reason.contains("第 2 行"));

    let rejected = [review(
        3,
        vec![decision(BomReviewVerdict::Rejected, &["1"])],
    )];
    let judged = judge_bom(&bom, &report, &[], &rejected);
    assert_eq!(judged[1].state, BomMatchState::NotFound);

    let confirmed = [review(
        3,
        vec![decision(BomReviewVerdict::Confirmed, &["1"])],
    )];
    apply_reviews(&mut report, &confirmed);
    let judged = judge_bom(&bom, &report, &[], &confirmed);
    assert_eq!(judged[0].state, BomMatchState::Matched);
    assert_eq!(judged[1].state, BomMatchState::Confirmed);
}

#[test]
fn confirmation_replaces_the_candidates_and_contests_other_rows() {
    let bom = [line(2, "垫片", None), line(3, "垫片", None)];
    let parts = [
        occurrence("1", "垫片", "a:1"),
        occurrence("2", "弹簧", "b:1"),
    ];
    let mut report = match_bom(&bom, &parts, &[]).0;
    let reviews = [review(
        2,
        vec![decision(BomReviewVerdict::Confirmed, &["1"])],
    )];
    apply_reviews(&mut report, &reviews);
    let judged = judge_bom(&bom, &report, &[], &reviews);
    assert_eq!(judged[0].state, BomMatchState::Confirmed);
    assert!(judged[0].differences.is_empty());
    assert_eq!(judged[1].state, BomMatchState::NeedsReview);
    assert!(
        judged[1]
            .differences
            .iter()
            .any(|d| d.field == BomDifferenceField::Contested)
    );
    assert_eq!(
        unassigned_components(&report, &[]),
        [UnassignedComponent {
            component: "弹簧".into(),
            count: 1
        }]
    );
}

fn draft(bom_row: u32, occurrences: &[&str]) -> MaterialProposal {
    MaterialProposal {
        id: "d".into(),
        project_id: "p".into(),
        bom_row,
        bom_evidence_sha256: String::new(),
        step_sha256: String::new(),
        occurrences: occurrences.iter().map(|id| (*id).to_owned()).collect(),
        reason: "外径相同".into(),
        actor: Actor::Studio,
        conversation_id: "c".into(),
        at: String::new(),
    }
}

#[test]
fn an_agent_draft_still_needs_review() {
    let bom = [line(2, "垫片", None)];
    let parts = [occurrence("1", "PART_X", "a:1")];
    let report = match_bom(&bom, &parts, &[]).0;
    let judged = judge_bom(&bom, &report, &[draft(2, &["1"])], &[]);
    assert_eq!(judged[0].state, BomMatchState::NeedsReview);
    assert_eq!(judged[0].candidates[0].reason, "Agent 关联草稿：外径相同");
}

#[test]
fn an_agent_draft_is_listed_beside_the_row_candidates() {
    use BomDifferenceField as Field;
    let bom = [drawn(2, "ABC1234-A", "盖板", 1)];
    let parts = [
        occurrence("1", "ABC1234-D", "a:1"),
        occurrence("2", "OTHER", "b:1"),
    ];
    let report = match_bom(&bom, &parts, &[]).0;
    let judged = judge_bom(&bom, &report, &[draft(2, &["2"])], &[]);
    assert_eq!(judged[0].state, BomMatchState::NeedsReview);
    let components: Vec<_> = judged[0].candidates.iter().map(|g| &g.component).collect();
    assert_eq!(components, ["ABC1234-D", "OTHER"]);
    assert_eq!(
        fields(&judged[0]),
        [
            (Field::Revision, Some("A"), Some("D")),
            (Field::DrawingNo, Some("ABC1234-A"), Some("OTHER")),
            (Field::Count, Some("1"), Some("2")),
        ]
    );
    let same = judge_bom(&bom, &report, &[draft(2, &["1"])], &[]);
    assert_eq!(same[0].count, 1);
    assert_eq!(
        same[0].candidates[0].reason,
        "图号主体相同；Agent 关联草稿：外径相同"
    );
}

#[test]
fn archives_without_clues_are_filled_in_and_current_ones_stay_the_same() {
    let bom = [
        drawn(2, "ABC1234-A", "盖板", 1),
        line(3, "隔热垫", Some("Ø6x21.5")),
        line(4, "包装箱", None),
    ];
    let parts = [
        occurrence("1", "ABC1234-A", "a:1"),
        occurrence("2", "GEREDIAN_6X21_5", "j:1"),
        occurrence("3", "OTHER", "o:1"),
    ];
    let current = match_bom(&bom, &parts, &[]).0;
    let mut same = current.clone();
    refresh_matches(&bom, &mut same);
    assert_eq!(same, current);

    let mut old = current.clone();
    old.lines[1].candidates.clear();
    refresh_matches(&bom, &mut old);
    assert_eq!(old, current);
}

#[test]
fn an_exact_drawing_below_a_same_named_assembly_is_still_matched() {
    let bom = [drawn(2, "ABC1234-A", "齿轮箱", 1)];
    let parts = [
        occurrence("1", "齿轮箱", "a:1"),
        occurrence("1/1", "ABC1234-A", "b:1"),
    ];
    let judged = judge(&bom, &parts);
    assert_eq!(judged[0].state, BomMatchState::Matched);
    assert_eq!(judged[0].candidates[0].occurrences, ["1/1"]);
}

/// 装配节点和里面两件零件同图号。
fn nested_same_drawing() -> [Occurrence; 3] {
    [
        occurrence("1", "ABC1234-A", "a:1"),
        occurrence("1/1", "ABC1234-A", "a:1"),
        occurrence("1/2", "ABC1234-A", "a:2"),
    ]
}

#[test]
fn a_lower_level_that_fits_the_count_is_listed_as_its_own_group() {
    let groups = |qty| {
        let judged = judge(
            &[drawn(2, "ABC1234-A", "盖板", qty)],
            &nested_same_drawing(),
        );
        let groups: Vec<_> = judged[0]
            .candidates
            .iter()
            .map(|group| group.occurrences.clone())
            .collect();
        (judged[0].state, judged[0].count, groups)
    };
    assert_eq!(
        groups(1),
        (BomMatchState::Matched, 1, vec![vec!["1".to_owned()]])
    );
    assert_eq!(
        groups(2),
        (
            BomMatchState::NeedsReview,
            1,
            vec![vec!["1".to_owned()], vec!["1/1".into(), "1/2".into()]]
        )
    );
    assert_eq!(
        groups(3),
        (BomMatchState::NeedsReview, 1, vec![vec!["1".to_owned()]])
    );
}

#[test]
fn confirming_the_lower_level_keeps_other_rows_from_taking_the_upper_one() {
    let bom = [
        drawn(2, "ABC1234-A", "盖板", 2),
        drawn(3, "ABC1234-A", "盖板", 1),
    ];
    let mut report = match_bom(&bom, &nested_same_drawing(), &[]).0;
    let reviews = [review(
        2,
        vec![decision(BomReviewVerdict::Confirmed, &["1/1", "1/2"])],
    )];
    apply_reviews(&mut report, &reviews);
    let judged = judge_bom(&bom, &report, &[], &reviews);
    assert_eq!(judged[0].state, BomMatchState::Confirmed);
    assert!(judged[0].differences.is_empty());
    assert_eq!(judged[1].state, BomMatchState::NeedsReview);
    assert_eq!(
        fields(&judged[1]),
        [(BomDifferenceField::Contested, None, Some("第 2 行"))]
    );

    // 上级是另一个零件，或两行本来就是上下级，都不算争用。
    let assembly = [
        drawn(2, "ABC1234-A", "盖板", 2),
        drawn(3, "ABC9000-A", "盖板组件", 1),
    ];
    let mut parts = nested_same_drawing();
    parts[0] = occurrence("1", "ABC9000-A", "a:1");
    let mut report = match_bom(&assembly, &parts, &[]).0;
    apply_reviews(&mut report, &reviews);
    let judged = judge_bom(&assembly, &report, &[], &reviews);
    assert_eq!(judged[1].state, BomMatchState::Matched);
}

#[test]
fn rejecting_an_instance_covers_what_is_inside_it_and_frees_both() {
    let bom = [line(2, "垫片", None)];
    let parts = [
        occurrence("1", "垫片", "a:1"),
        occurrence("1/1", "垫片", "b:1"),
        occurrence("2", "垫片", "c:1"),
    ];
    let mut report = match_bom(&bom, &parts, &[]).0;
    let reviews = [review(
        2,
        vec![decision(BomReviewVerdict::Rejected, &["1"])],
    )];
    apply_reviews(&mut report, &reviews);
    let judged = judge_bom(&bom, &report, &[], &reviews);
    assert_eq!(judged[0].candidates.len(), 1);
    assert_eq!(judged[0].candidates[0].occurrences, ["2"]);
    let mut freed: Vec<_> = report
        .unmatched_occurrences
        .iter()
        .map(|o| (o.occurrence_id.as_str(), o.effective_body_count()))
        .collect();
    freed.sort_unstable();
    assert_eq!(freed, [("1", 1), ("1/1", 1)]);
    assert_eq!(unassigned_components(&report, &[])[0].count, 1);
}

#[test]
fn a_partial_confirmation_keeps_the_count_difference_and_frees_the_rest() {
    let bom = [BomLine {
        qty_product: Some(Quantity::Count { value: 2 }),
        ..line(2, "垫片", None)
    }];
    let parts = [
        occurrence("1", "垫片", "a:1"),
        occurrence("2", "垫片", "b:1"),
        occurrence("2/1", "垫片", "c:1"),
    ];
    let mut report = match_bom(&bom, &parts, &[]).0;
    let reviews = [review(
        2,
        vec![decision(BomReviewVerdict::Confirmed, &["1"])],
    )];
    apply_reviews(&mut report, &reviews);
    let judged = judge_bom(&bom, &report, &[], &reviews);
    assert_eq!(judged[0].state, BomMatchState::Confirmed);
    assert_eq!(
        fields(&judged[0]),
        [(BomDifferenceField::Count, Some("2"), Some("1"))]
    );
    assert_eq!(unassigned_components(&report, &[])[0].count, 1);
}

fn reviewed(bom: &[BomLine], report: &MatchReport) -> Vec<BomLineReview> {
    judge_bom(bom, report, &[], &[])
        .into_iter()
        .zip(bom)
        .map(|(judged, line)| BomLineReview {
            bom_row: line.row,
            part_no: line.part_no.clone(),
            name: line.name.clone(),
            drawing_no: line.drawing_no.clone(),
            specification: line.specification.clone(),
            qty_product: line.qty_product.clone(),
            bom_evidence_sha256: String::new(),
            state: judged.state,
            candidates: judged.candidates,
            count: judged.count,
            differences: judged.differences,
            decisions: Vec::new(),
            expired: false,
        })
        .collect()
}

fn node(id: &str, name: &str, bodies: usize) -> Occurrence {
    Occurrence {
        bodies: vec!["体".into(); bodies],
        subtree_body_count: bodies.max(1),
        ..occurrence(id, name, name)
    }
}

/// 工程师否认 `rejected` 后，第 2 行仍待复核；返回画 `shown`（为空即整机）、藏 `hidden` 时拦下的行。
fn after_rejecting(
    bom: &[BomLine],
    parts: &[Occurrence],
    rejected: &[&str],
) -> impl Fn(Option<&str>, &[&str]) -> Option<u32> + use<> {
    let mut report = match_bom(bom, parts, &[]).0;
    let reviews = [review(
        2,
        vec![decision(BomReviewVerdict::Rejected, rejected)],
    )];
    apply_reviews(&mut report, &reviews);
    let rows = reviewed(bom, &report);
    assert_eq!(rows[0].state, BomMatchState::NeedsReview);
    move |shown, hidden| {
        let hidden: Vec<_> = hidden.iter().map(|id| (*id).to_owned()).collect();
        match shown {
            Some(path) => unsettled_claim(&rows, &report, path, &hidden),
            None => only_unsettled_shown(&rows, &report, None, &hidden),
        }
        .map(|row| row.bom_row)
    }
}

/// 装配候选里的零件被否认后仍随装配待复核，画面只剩它也是在画候选。
#[test]
fn a_rejected_part_inside_a_candidate_still_shows_the_candidate() {
    let bom = [drawn(2, "ABC1200", "支架", 3)];
    let mut parts = vec![
        node("2", "机芯", 0),
        node("2/6", "ABC1200", 0),
        node("2/6/1", "ABC1200", 1),
    ];
    let claim = after_rejecting(&bom, &parts, &["2/6/1"]);
    assert_eq!(claim(Some("2"), &[]), Some(2));
    assert_eq!(claim(None, &[]), Some(2));

    parts.extend([node("2/7", "销", 1), node("5", "外壳", 1)]);
    let claim = after_rejecting(&bom, &parts, &["2/6/1"]);
    assert_eq!(claim(Some("2"), &[]), None, "还有没人认领的销");
    assert_eq!(claim(Some("2"), &["2/7"]), Some(2));
    assert_eq!(claim(None, &["2/7", "5"]), Some(2));
    assert_eq!(claim(None, &["2/7"]), None, "还有没人认领的外壳");
    assert_eq!(claim(None, &["2/6", "5"]), None, "候选藏掉了");
}

/// 被否认的兄弟件没有候选上级，仍是图里看得见的零件。
#[test]
fn a_rejected_sibling_still_counts_as_another_part() {
    let mut bom = vec![
        drawn(2, "ABC1200", "支架", 3),
        drawn(3, "ABC5000", "支架组件", 1),
    ];
    let mut parts = [
        node("2", "ABC5000", 0),
        node("2/6", "ABC1200", 1),
        node("2/7", "ABC1200", 1),
        node("2/8", "销", 1),
    ];
    let claim = after_rejecting(&bom, &parts, &["2/7"]);
    assert_eq!(claim(Some("2"), &["2/8"]), None, "对上的组件里还有 2/7");
    assert_eq!(claim(None, &["2/8"]), None);
    assert_eq!(claim(Some("2"), &["2/7", "2/8"]), Some(2));

    // 上级只是名称相同，判定时已让位给图号一致的下级，不属于任何行。
    bom.pop();
    bom[0].name = "机芯".into();
    parts[0] = node("2", "机芯", 0);
    let claim = after_rejecting(&bom, &parts[..3], &["2/7"]);
    assert_eq!(claim(Some("2"), &[]), None, "2/7 没人认领");
    assert_eq!(claim(Some("2"), &["2/6"]), None);
    assert_eq!(claim(Some("2"), &["2/7"]), Some(2));
}

/// 藏掉零件后按还看得见的实体判断，焦点或整机里只剩没对上的候选就停下。
#[test]
fn hiding_the_rest_leaves_only_the_unsettled_candidate() {
    let bom = [
        drawn(2, "ABC1200", "支架", 3),
        drawn(3, "ABC5000", "支架组件", 1),
        drawn(4, "ABC7000", "压板", 1),
    ];
    let parts = [
        node("1", "机芯", 0),
        node("1/2", "ABC5000", 0),
        node("1/2/6", "ABC1200", 1),
        node("1/2/7", "销组", 0),
        node("1/2/7/1", "销", 1),
        node("4", "ABC7000", 1),
        node("5", "外壳", 1),
    ];
    let (report, _) = match_bom(&bom, &parts, &[]);
    let rows = reviewed(&bom, &report);
    use BomMatchState::{Matched, NeedsReview};
    let states: Vec<_> = rows.iter().map(|row| row.state).collect();
    assert_eq!(states, [NeedsReview, Matched, Matched]);

    let owned = |ids: &[&str]| -> Vec<String> { ids.iter().map(|id| (*id).to_owned()).collect() };
    let focus = |path: &str, hidden: &[&str]| {
        unsettled_claim(&rows, &report, path, &owned(hidden)).map(|row| row.bom_row)
    };
    assert_eq!(focus("1/2", &[]), None, "整个对上的组件");
    assert_eq!(focus("1/2", &["1/2/7"]), Some(2), "藏掉兄弟件");
    assert_eq!(focus("1/2", &["1/2/7/1"]), Some(2), "藏掉兄弟件的下级");
    assert_eq!(focus("1/2", &["1/2/6"]), None, "剩下的不是候选");
    assert_eq!(focus("1/2", &["5"]), None, "藏的不在焦点里");
    assert_eq!(focus("1", &["1/2/7"]), Some(2), "再上一级也一样");

    let view = |shown: Option<&[&str]>, hidden: &[&str]| {
        only_unsettled_shown(&rows, &report, shown, &owned(hidden)).map(|row| row.bom_row)
    };
    assert_eq!(view(None, &["1/2/7", "4", "5"]), Some(2));
    assert_eq!(view(None, &["5"]), None, "只藏外壳");
    assert_eq!(view(None, &["1/2/7", "5"]), None, "还有对上的压板");
    assert_eq!(view(None, &["1/2/7", "4"]), None, "还有没人认领的外壳");
    assert_eq!(view(None, &["4", "5"]), None, "只剩整个对上的组件");
    assert_eq!(
        view(Some(&["4", "1/2/6"]), &["4"]),
        Some(2),
        "焦点藏掉，只剩参照件"
    );
    assert_eq!(view(Some(&["4", "1/2/6"]), &["5"]), None);
}
