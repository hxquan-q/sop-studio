//! 逐行判定生产 BOM 和 STEP 实例对不对得上。工具、接口和界面都只用这里的结论。

use std::collections::BTreeSet;

use sop_model::{
    BomCandidateGroup, BomDifference, BomDifferenceField, BomLineReview, BomMatchState, BomReview,
    BomReviewDecision, BomReviewVerdict, MaterialProposal, UnassignedComponent,
};

use super::*;

#[cfg(test)]
mod tests;

/// Agent 草稿没有图号依据，与仅名称相同的候选同级。
const DRAFT_RANK: u32 = 4;

/// 早于查找线索的归档，没有候选的行按现在的规则补上；当前规则写的归档补完不变。
pub fn refresh_matches(bom: &[BomLine], report: &mut MatchReport) {
    let matched: HashSet<u32> = report
        .lines
        .iter()
        .filter(|line| !line.candidates.is_empty())
        .map(|line| line.row)
        .collect();
    let used: HashSet<&str> = report
        .lines
        .iter()
        .flat_map(|line| &line.candidates)
        .map(|candidate| candidate.occurrence_id.as_str())
        .collect();
    let open: Vec<BomLine> = bom
        .iter()
        .filter(|line| !matched.contains(&line.row))
        .cloned()
        .collect();
    let free: Vec<Occurrence> = report
        .unmatched_occurrences
        .iter()
        .filter(|occurrence| !used.contains(occurrence.occurrence_id.as_str()))
        .cloned()
        .collect();
    let (fresh, _) = match_bom(&open, &free, &[]);
    let hit: HashSet<&str> = {
        let unmatched: HashSet<&str> = fresh
            .unmatched_occurrences
            .iter()
            .map(|occurrence| occurrence.occurrence_id.as_str())
            .collect();
        free.iter()
            .map(|occurrence| occurrence.occurrence_id.as_str())
            .filter(|id| !unmatched.contains(id))
            .collect()
    };
    report
        .unmatched_occurrences
        .retain(|occurrence| !hit.contains(occurrence.occurrence_id.as_str()));
    for line in fresh.lines {
        if !line.candidates.is_empty() {
            replace_line(report, line);
        }
    }
}

fn replace_line(report: &mut MatchReport, line: BomMatch) {
    match report.lines.iter_mut().find(|old| old.row == line.row) {
        Some(old) => *old = line,
        None => report.lines.push(line),
    }
}

/// 把工程师的裁定落到匹配结果上：确认的实例成为该行唯一的依据，否认的实例连同下级不再是候选。
/// 因此不属于任何行的实例放回未匹配清单。
pub fn apply_reviews(report: &mut MatchReport, reviews: &[BomReview]) {
    let before: Vec<MatchCandidate> = report
        .lines
        .iter()
        .filter(|line| reviews.iter().any(|review| review.bom_row == line.row))
        .flat_map(|line| &line.candidates)
        .cloned()
        .collect();
    let confirmed: Vec<BomMatch> = reviews
        .iter()
        .map(|review| BomMatch {
            row: review.bom_row,
            candidates: review
                .decisions
                .iter()
                .filter(|decision| decision.verdict == BomReviewVerdict::Confirmed)
                .flat_map(|decision| confirmed_candidates(report, decision))
                .collect(),
        })
        .filter(|line| !line.candidates.is_empty())
        .collect();
    for review in reviews {
        let rejected: HashSet<&str> = review.occurrences(BomReviewVerdict::Rejected).collect();
        if let Some(line) = report.lines.iter_mut().find(|l| l.row == review.bom_row) {
            line.candidates
                .retain(|candidate| !covered(&rejected, &candidate.occurrence_id));
        }
    }
    let taken: HashSet<&str> = confirmed
        .iter()
        .flat_map(|line| &line.candidates)
        .map(|candidate| candidate.occurrence_id.as_str())
        .collect();
    report
        .unmatched_occurrences
        .retain(|occurrence| !taken.contains(occurrence.occurrence_id.as_str()));
    for line in confirmed {
        replace_line(report, line);
    }
    release(report, before);
}

/// 空出来的实例放回未匹配清单；上级仍归某行的随上级，不算未匹配，另记在 `absorbed`。
fn release(report: &mut MatchReport, candidates: Vec<MatchCandidate>) {
    let held: HashSet<&str> = report
        .lines
        .iter()
        .flat_map(|line| &line.candidates)
        .map(|candidate| candidate.occurrence_id.as_str())
        .collect();
    let mut listed: HashSet<String> = report
        .unmatched_occurrences
        .iter()
        .map(|occurrence| occurrence.occurrence_id.clone())
        .collect();
    let (absorbed, freed): (Vec<_>, Vec<_>) = candidates
        .into_iter()
        .filter(|candidate| {
            !held.contains(candidate.occurrence_id.as_str())
                && listed.insert(candidate.occurrence_id.clone())
        })
        .map(|candidate| Occurrence {
            occurrence_id: candidate.occurrence_id,
            path: candidate.path,
            component_name: candidate.component,
            // 候选只存了几何体个数，名称留空。
            bodies: vec![String::new(); candidate.body_count],
            subtree_body_count: candidate.subtree_body_count,
        })
        .partition(|occurrence| covered(&held, &occurrence.occurrence_id));
    report.unmatched_occurrences.extend(freed);
    report.absorbed.extend(absorbed);
}

fn confirmed_candidates(report: &MatchReport, decision: &BomReviewDecision) -> Vec<MatchCandidate> {
    let basis = MatchBasis::Confirmed {
        by: decision.by.clone(),
        at: decision.at.clone(),
    };
    let mut wanted: HashSet<&str> = decision.occurrences.iter().map(String::as_str).collect();
    let listed = report
        .lines
        .iter()
        .flat_map(|line| &line.candidates)
        .cloned();
    listed
        .chain(
            report
                .unmatched_occurrences
                .iter()
                .map(|occurrence| MatchCandidate::new(occurrence, basis.clone())),
        )
        .filter(|candidate| wanted.remove(candidate.occurrence_id.as_str()))
        .map(|candidate| MatchCandidate {
            rank: basis.rank(),
            basis: basis.clone(),
            ..candidate
        })
        .collect()
}

/// 一行的判定结论。
#[derive(Debug, Clone, PartialEq)]
pub struct Judgement {
    pub state: BomMatchState,
    pub candidates: Vec<BomCandidateGroup>,
    /// 全部候选的件数，上下级重复的只算最外层。
    pub count: u32,
    pub differences: Vec<BomDifference>,
}

/// 按层级序号从本行往上到顶层的行。
fn lineage(bom: &[BomLine], row: u32) -> Vec<&BomLine> {
    let mut next = bom.iter().find(|line| line.row == row);
    let mut lines = Vec::new();
    while let Some(line) = next {
        lines.push(line);
        next = line
            .parent_sequence
            .as_deref()
            .and_then(|sequence| bom.iter().find(|up| up.sequence == sequence));
    }
    lines
}

/// 两行是同一零件的不同加工状态或替代件：它们自己或共同的上级行也有这个实例，不算争用。
pub fn same_part(bom: &[BomLine], report: &MatchReport, a: u32, b: u32, occurrence: &str) -> bool {
    let above = lineage(bom, b);
    lineage(bom, a).iter().any(|line| {
        above.iter().any(|other| other.row == line.row)
            && report
                .lines
                .iter()
                .filter(|entry| entry.row == line.row)
                .flat_map(|entry| &entry.candidates)
                .any(|candidate| candidate.occurrence_id == occurrence)
    })
}

struct Pick {
    occurrence: String,
    component: String,
    rank: u32,
    primary: bool,
    confirmed: bool,
    reason: String,
    differences: Vec<BomDifference>,
}

fn difference(
    field: BomDifferenceField,
    bom: Option<&str>,
    model: impl Into<Option<String>>,
) -> BomDifference {
    BomDifference {
        field,
        bom: bom.map(str::to_owned),
        model: model.into(),
    }
}

fn component_label<'a>(component: &'a str, path: &'a [String], id: &'a str) -> &'a str {
    if component.is_empty() {
        path.last().map_or(id, |name| placement_name(name))
    } else {
        component
    }
}

fn candidate_labels(candidate: &MatchCandidate) -> impl Iterator<Item = &str> {
    std::iter::once(candidate.component.as_str()).chain(candidate.path.last().map(String::as_str))
}

fn part_name_key(label: &str, part_no: &str) -> Option<String> {
    let name = name_key(label);
    let generic = [
        "零件",
        "部件",
        "零部件",
        "组件",
        "装配",
        "装配体",
        "总成",
        "放置",
        "实例",
        "实体",
        "几何体",
        "未命名",
        "默认",
        "未知",
        "未指定",
    ];
    (name.chars().nth(1).is_some()
        && name.chars().all(similar::is_han)
        && !generic.contains(&name.as_str())
        && name != name_key(part_no))
    .then_some(name)
}

fn drawing_conflicts(
    line: &BomLine,
    number: &str,
    candidate: &MatchCandidate,
) -> Vec<BomDifference> {
    let (stem, revision) = revision_of(number).unwrap_or((number, ""));
    let name = part_name_key(&line.name, &line.part_no);
    let mut found = Vec::new();
    for raw in candidate_labels(candidate) {
        let label = without_instance_number(raw);
        // “支架 (左)”中的方向是名称，只有 “支架 (2)”末尾的数字是重复序号。
        let label = label
            .rsplit_once(" (")
            .filter(|(_, suffix)| {
                suffix
                    .strip_suffix(')')
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
            .map_or(label, |(base, _)| base);
        let label = without_export_version(label);
        if let Some(drawing) = leading_drawing(label)
            && !same_part_no(drawing, number)
            && !same_part_no(drawing, &line.part_no)
        {
            let (model_stem, model_revision) = revision_of(drawing).unwrap_or((drawing, ""));
            if !same_part_no(model_stem, stem) {
                found.push(difference(
                    BomDifferenceField::DrawingNo,
                    Some(number),
                    drawing.to_owned(),
                ));
            } else if model_revision.len() == 1 && !model_revision.eq_ignore_ascii_case(revision) {
                found.push(difference(
                    BomDifferenceField::Revision,
                    (!revision.is_empty()).then_some(revision),
                    model_revision.to_owned(),
                ));
            }
        }
        if let Some(name) = &name
            && let Some(model) = part_name_key(label, &line.part_no)
            && model != *name
        {
            found.push(difference(
                BomDifferenceField::Name,
                Some(&line.name),
                label.to_owned(),
            ));
        }
    }
    found
}

/// 图号主体相同时版次差在哪。标签里找不到同主体图号的（图号写在几何体上）整串对照。
fn drawing_differences(
    line: &BomLine,
    number: &str,
    candidate: &MatchCandidate,
    component: &str,
) -> Vec<BomDifference> {
    let (stem, revision) = revision_of(number).unwrap_or((number, ""));
    let model = candidate_labels(candidate)
        .map(|label| without_export_version(placement_name(label)))
        .map(|label| revision_of(label).unwrap_or((label, "")))
        .find(|(model_stem, _)| key(model_stem) == key(stem));
    let mut found = Vec::new();
    // 单个字母才是版次，更长的尾缀说不清是什么，整串对照。
    let model = model.filter(|(_, model_revision)| model_revision.len() <= 1);
    if line.drawing_no.is_none() || model.is_none() {
        found.push(difference(
            BomDifferenceField::DrawingNo,
            line.drawing_no.as_deref(),
            component.to_owned(),
        ));
    }
    if let Some((_, model_revision)) = model
        && !model_revision.eq_ignore_ascii_case(revision)
    {
        let text = |revision: &str| (!revision.is_empty()).then(|| revision.to_owned());
        found.push(difference(
            BomDifferenceField::Revision,
            text(revision).as_deref(),
            text(model_revision),
        ));
    }
    if found.is_empty() {
        found.push(difference(
            BomDifferenceField::DrawingNo,
            Some(number),
            component.to_owned(),
        ));
    }
    found
}

fn pick(line: &BomLine, candidate: &MatchCandidate) -> Pick {
    let component = component_label(
        &candidate.component,
        &candidate.path,
        &candidate.occurrence_id,
    );
    let drawing = || {
        difference(
            BomDifferenceField::DrawingNo,
            line.drawing_no.as_deref(),
            component.to_owned(),
        )
    };
    let (reason, differences) = match &candidate.basis {
        MatchBasis::Confirmed { by, .. } => (format!("{by}已确认"), Vec::new()),
        MatchBasis::Drawing {
            drawing_no,
            needs_confirmation: false,
        } => {
            let differences = drawing_conflicts(line, drawing_no, candidate);
            let reason = if differences.is_empty() {
                "图号一致"
            } else {
                "图号命中，STEP 标注有冲突"
            };
            (reason.to_owned(), differences)
        }
        MatchBasis::ControlledAlias { alias } => {
            (format!("命中受控别名 {}", alias.from), Vec::new())
        }
        MatchBasis::Drawing { drawing_no, .. } => (
            if line.drawing_no.is_some() {
                "图号主体相同".to_owned()
            } else {
                format!("规格开头写有图号 {drawing_no}")
            },
            drawing_differences(line, drawing_no, candidate, component),
        ),
        MatchBasis::Name { name } => (
            "名称相同".to_owned(),
            // 图纸只写了名称，BOM 里的规格无从核对。
            std::iter::once(drawing())
                .chain(
                    line.specification
                        .as_deref()
                        .filter(|_| *name == line.name)
                        .map(|text| {
                            difference(BomDifferenceField::Specification, Some(text), None)
                        }),
                )
                .collect(),
        ),
        MatchBasis::Similar { name, size } => (
            match (name, size) {
                (true, true) => "名称写法和尺寸相符",
                (true, false) => "名称写法相符",
                (false, true) => "尺寸相符",
                (false, false) => "标准号相符",
            }
            .to_owned(),
            std::iter::once(drawing())
                .chain((!name).then(|| {
                    difference(
                        BomDifferenceField::Name,
                        Some(&line.name),
                        component.to_owned(),
                    )
                }))
                .collect(),
        ),
    };
    Pick {
        occurrence: candidate.occurrence_id.clone(),
        component: component.to_owned(),
        rank: candidate.rank,
        primary: candidate.basis.is_sure(),
        confirmed: matches!(candidate.basis, MatchBasis::Confirmed { .. }),
        reason,
        differences,
    }
}

fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(|(end, _)| &path[..end])
}

/// 实例本身或它的某个上级在 `roots` 里。
fn covered(roots: &HashSet<&str>, path: &str) -> bool {
    roots.contains(path) || ancestors(path).any(|up| roots.contains(up))
}

/// 同一零件的上级节点已在列时，下级不另算一件。
fn outermost<'a>(paths: impl IntoIterator<Item = &'a str>) -> HashSet<&'a str> {
    let all: HashSet<&str> = paths.into_iter().collect();
    all.iter()
        .copied()
        .filter(|path| !ancestors(path).any(|up| all.contains(up)))
        .collect()
}

/// 去掉上下级重复的候选。有图号等可靠依据的优先：只是名称相同的上级不能盖过图号一致的下级。
fn without_nested(picks: &mut Vec<Pick>) {
    let of = |primary: bool| {
        picks
            .iter()
            .filter(move |p| p.primary == primary)
            .map(|p| p.occurrence.as_str())
    };
    let primary = outermost(of(true));
    let containers: HashSet<&str> = primary.iter().flat_map(|path| ancestors(path)).collect();
    let others =
        outermost(of(false).filter(|path| !containers.contains(path) && !covered(&primary, path)));
    let kept: HashSet<String> = primary
        .into_iter()
        .chain(others)
        .map(str::to_owned)
        .collect();
    picks.retain(|p| kept.contains(&p.occurrence));
}

struct Judge<'a> {
    bom: &'a [BomLine],
    report: &'a MatchReport,
    proposals: &'a [MaterialProposal],
    /// 实例是哪些行的候选，依据多强。
    holders: HashMap<&'a str, Vec<(u32, u32)>>,
    components: HashMap<&'a str, &'a str>,
}

impl<'a> Judge<'a> {
    fn new(bom: &'a [BomLine], report: &'a MatchReport, proposals: &'a [MaterialProposal]) -> Self {
        let mut holders = HashMap::<&str, Vec<(u32, u32)>>::new();
        let mut components = HashMap::new();
        for line in &report.lines {
            for c in line
                .candidates
                .iter()
                .filter(|c| c.effective_body_count() > 0)
            {
                holders
                    .entry(&c.occurrence_id)
                    .or_default()
                    .push((line.row, c.rank));
                components.insert(
                    c.occurrence_id.as_str(),
                    component_label(&c.component, &c.path, &c.occurrence_id),
                );
            }
        }
        for o in &report.unmatched_occurrences {
            components.insert(
                o.occurrence_id.as_str(),
                component_label(&o.component_name, &o.path, &o.occurrence_id),
            );
        }
        Self {
            bom,
            report,
            proposals,
            holders,
            components,
        }
    }

    /// 归档给本行的全部候选，上下级重复的都在。
    fn listed(&self, line: &BomLine) -> Vec<Pick> {
        self.report
            .lines
            .iter()
            .filter(|entry| entry.row == line.row)
            .flat_map(|entry| &entry.candidates)
            .filter(|candidate| candidate.effective_body_count() > 0)
            .map(|candidate| pick(line, candidate))
            .collect()
    }

    /// 最外层件数对不上、而同样依据的下级某一层件数正好时，把那一层单列出来供工程师选。
    fn lower_level(&self, line: &BomLine, expected: usize, kept: &[Pick]) -> Vec<Pick> {
        let mut listed = self.listed(line);
        for rank in kept.iter().map(|p| p.rank) {
            let mut left: HashSet<&str> = listed
                .iter()
                .filter(|p| p.rank == rank)
                .map(|p| p.occurrence.as_str())
                .collect();
            let mut level = outermost(left.iter().copied());
            while !level.is_empty() && level.len() != expected {
                left.retain(|path| !level.contains(path));
                level = outermost(left.iter().copied());
            }
            level.retain(|path| kept.iter().all(|p| p.occurrence != *path));
            if level.is_empty() {
                continue;
            }
            let level: HashSet<String> = level.into_iter().map(str::to_owned).collect();
            listed.retain(|p| level.contains(&p.occurrence));
            for p in &mut listed {
                p.reason.push_str("，上级候选里的零件");
            }
            return listed;
        }
        Vec::new()
    }

    /// 本行自己的候选，加上 Agent 草稿提出的实例。
    fn own(&self, line: &BomLine) -> Vec<Pick> {
        let mut picks = self.listed(line);
        without_nested(&mut picks);
        let Some(draft) = self.proposals.iter().find(|p| p.bom_row == line.row) else {
            return picks;
        };
        let reason = format!("Agent 关联草稿：{}", draft.reason);
        for id in &draft.occurrences {
            if let Some(same) = picks.iter_mut().find(|p| &p.occurrence == id) {
                same.reason = format!("{}；{reason}", same.reason);
                continue;
            }
            let component = self.components.get(id.as_str()).copied().unwrap_or(id);
            picks.push(Pick {
                occurrence: id.clone(),
                component: component.to_owned(),
                rank: DRAFT_RANK,
                primary: false,
                confirmed: false,
                reason: reason.clone(),
                differences: vec![difference(
                    BomDifferenceField::DrawingNo,
                    line.drawing_no.as_deref(),
                    component.to_owned(),
                )],
            });
        }
        picks
    }

    /// 本行和子行都没有实例时，看它是不是上级行同一零件的加工状态或替代件。
    fn inherited(&self, line: &BomLine, reviews: &[BomReview]) -> Vec<Pick> {
        let blank = line.name.contains("毛坯")
            || line
                .specification
                .as_ref()
                .is_some_and(|text| text.contains("毛坯"));
        let has_children = self.bom.iter().any(|child| {
            child.row != line.row
                && lineage(self.bom, child.row)
                    .iter()
                    .any(|up| up.row == line.row)
                && !self.own(child).is_empty()
        });
        if has_children {
            return Vec::new();
        }
        let Some((up, picks)) = lineage(self.bom, line.row)
            .into_iter()
            .skip(1)
            .map(|up| (up, self.own(up)))
            .find(|(_, picks)| !picks.is_empty())
            .filter(|(up, _)| blank || up.name == line.name)
        else {
            return Vec::new();
        };
        let rejected: HashSet<&str> = reviews
            .iter()
            .filter(|review| review.bom_row == line.row)
            .flat_map(|review| review.occurrences(BomReviewVerdict::Rejected))
            .collect();
        picks
            .into_iter()
            .filter(|p| !covered(&rejected, &p.occurrence))
            .map(|p| Pick {
                primary: false,
                confirmed: false,
                reason: format!("与第 {} 行是同一零件的加工状态或替代件", up.row),
                differences: vec![difference(
                    BomDifferenceField::DrawingNo,
                    line.drawing_no.as_deref(),
                    p.component.clone(),
                )],
                ..p
            })
            .collect()
    }

    fn contesting_rows(&self, row: u32, picks: &[Pick]) -> BTreeSet<u32> {
        let mut rows = BTreeSet::new();
        for p in picks {
            let holders = self.holders.get(p.occurrence.as_str());
            for &(other, rank) in holders.into_iter().flatten() {
                if other != row
                    && rank <= p.rank
                    && !rows.contains(&other)
                    && !same_part(self.bom, self.report, row, other, &p.occurrence)
                {
                    rows.insert(other);
                }
            }
        }
        rows.extend(
            picks
                .iter()
                .filter_map(|p| confirmed_elsewhere(self.bom, self.report, row, &p.occurrence))
                .map(|(other, _)| other),
        );
        rows.extend(
            self.proposals
                .iter()
                .filter(|draft| {
                    draft.bom_row != row
                        && picks
                            .iter()
                            .any(|p| draft.occurrences.contains(&p.occurrence))
                })
                .map(|draft| draft.bom_row),
        );
        rows
    }

    fn judge(&self, line: &BomLine, reviews: &[BomReview]) -> Judgement {
        let mut picks = self.own(line);
        if picks.is_empty() {
            picks = self.inherited(line, reviews);
        }
        let expected = match line.qty_product {
            Some(Quantity::Count { value }) => Some(value),
            _ => None,
        };
        let primary = picks.iter().filter(|p| p.primary).count();
        let counted = primary > 0 && expected.is_none_or(|value| value as usize == primary);
        if counted {
            picks.retain(|p| p.primary);
        }
        let sure = counted && picks.iter().all(|p| p.differences.is_empty());
        let mut contested = self.contesting_rows(line.row, &picks);
        let state = if picks.is_empty() {
            BomMatchState::NotFound
        } else if picks.iter().all(|p| p.confirmed) {
            BomMatchState::Confirmed
        } else if sure && contested.is_empty() {
            BomMatchState::Matched
        } else {
            BomMatchState::NeedsReview
        };
        let count = outermost(picks.iter().map(|p| p.occurrence.as_str())).len() as u32;
        if state == BomMatchState::NeedsReview
            && let Some(expected) = expected.filter(|value| *value != count)
        {
            let lower = self.lower_level(line, expected as usize, &picks);
            contested.extend(self.contesting_rows(line.row, &lower));
            picks.extend(lower);
        }
        let mut differences = Vec::new();
        if state == BomMatchState::NeedsReview {
            for item in picks.iter().flat_map(|p| &p.differences) {
                if !differences.contains(item) {
                    differences.push(item.clone());
                }
            }
        }
        // 工程师只确认了一部分实例时，件数差仍要看得到。
        if matches!(state, BomMatchState::NeedsReview | BomMatchState::Confirmed)
            && let Some(value) = expected.filter(|value| *value != count)
        {
            differences.push(difference(
                BomDifferenceField::Count,
                Some(&value.to_string()),
                count.to_string(),
            ));
        }
        if state == BomMatchState::NeedsReview && !contested.is_empty() {
            let rows: Vec<String> = contested.iter().map(u32::to_string).collect();
            differences.push(difference(
                BomDifferenceField::Contested,
                None,
                format!("第 {} 行", rows.join("、")),
            ));
        }
        let mut candidates = Vec::<BomCandidateGroup>::new();
        for p in picks {
            if let Some(group) = candidates
                .iter_mut()
                .find(|group| group.component == p.component && group.reason == p.reason)
            {
                group.count += 1;
                group.occurrences.push(p.occurrence);
            } else {
                candidates.push(BomCandidateGroup {
                    component: p.component,
                    count: 1,
                    occurrences: vec![p.occurrence],
                    reason: p.reason,
                });
            }
        }
        Judgement {
            state,
            candidates,
            count,
            differences,
        }
    }
}

/// 逐行判定，顺序同 `bom`。`report` 已经过 [`refresh_matches`] 和 [`apply_reviews`]。
pub fn judge_bom(
    bom: &[BomLine],
    report: &MatchReport,
    proposals: &[MaterialProposal],
    reviews: &[BomReview],
) -> Vec<Judgement> {
    let judge = Judge::new(bom, report, proposals);
    bom.iter().map(|line| judge.judge(line, reviews)).collect()
}

/// 每个实例由谁认领：有对上的行认定它时为空，否则是把它当候选的其中一行。
fn claims(rows: &[BomLineReview]) -> HashMap<&str, Option<&BomLineReview>> {
    let mut claims = HashMap::new();
    for row in rows {
        let waiting = (!row.state.is_settled()).then_some(row);
        for id in row.occurrences() {
            let kept = claims.entry(id).or_insert(waiting);
            *kept = kept.filter(|_| waiting.is_some());
        }
    }
    claims
}

/// 按最近一级有行提到的节点算，那里没对上时返回那一行。
fn waiting_at<'a>(
    claims: &HashMap<&str, Option<&'a BomLineReview>>,
    path: &str,
) -> Option<&'a BomLineReview> {
    std::iter::successors(Some(path), |at| at.rsplit_once('/').map(|(up, _)| up))
        .find_map(|at| claims.get(at).copied())
        .flatten()
}

/// 实例是没对上的行的候选时返回其中一行，有对上的行认定它时为空；没有行提到它时按最近一级上级算。
/// 里面露出来的全是没对上的候选时，画它就等于画候选。`hidden` 是出图时藏起来的实例。
pub fn unsettled_claim<'a>(
    rows: &'a [BomLineReview],
    report: &MatchReport,
    path: &str,
    hidden: &[String],
) -> Option<&'a BomLineReview> {
    waiting_at(&claims(rows), path)
        .or_else(|| only_unsettled_shown(rows, report, Some(&[path]), hidden))
}

/// 图里看得见的实体全是没对上行的候选时返回其中一行。`shown` 是显示的节点，为空即整机。
/// 有哪些实体看 [`MatchReport::solids`]，归谁、对没对上看裁定后的 `rows`。
pub fn only_unsettled_shown<'a>(
    rows: &'a [BomLineReview],
    report: &MatchReport,
    shown: Option<&[&str]>,
    hidden: &[String],
) -> Option<&'a BomLineReview> {
    let claims = claims(rows);
    let shown: Option<HashSet<&str>> = shown.map(|roots| roots.iter().copied().collect());
    let hidden: HashSet<&str> = hidden.iter().map(String::as_str).collect();
    let visible =
        |id: &str| shown.as_ref().is_none_or(|roots| covered(roots, id)) && !covered(&hidden, id);
    // 对上的节点没藏掉里面任何东西时按它自己算；藏过就要看里面还剩什么。
    let opened: HashSet<&str> = hidden.iter().flat_map(|id| ancestors(id)).collect();
    if claims
        .iter()
        .any(|(id, waiting)| waiting.is_none() && visible(id) && !opened.contains(id))
    {
        return None;
    }
    let mut first = None;
    for id in report.solids().filter(|id| visible(id)) {
        let row = waiting_at(&claims, id)?;
        first.get_or_insert(row);
    }
    first
}

/// 别的行确认过这个实例，或确认过它的上级、下级而那一件也是本行的候选：两行说的是同一处零件。
/// 返回那一行和它确认的实例。同一零件的不同加工状态不算。
pub fn confirmed_elsewhere<'a>(
    bom: &[BomLine],
    report: &'a MatchReport,
    row: u32,
    path: &str,
) -> Option<(u32, &'a str)> {
    let own = |id: &str| {
        report
            .lines
            .iter()
            .filter(|line| line.row == row)
            .flat_map(|line| &line.candidates)
            .any(|candidate| candidate.occurrence_id == id)
    };
    report
        .lines
        .iter()
        .filter(|line| line.row != row)
        .flat_map(|line| line.candidates.iter().map(|c| (line.row, c)))
        .filter(|(_, c)| matches!(c.basis, MatchBasis::Confirmed { .. }))
        .map(|(other, c)| (other, c.occurrence_id.as_str()))
        .find(|&(other, id)| {
            let nested =
                || ancestors(id).any(|up| up == path) || ancestors(path).any(|up| up == id);
            (id == path || (nested() && own(id))) && !same_part(bom, report, row, other, id)
        })
}

/// 没有归到任何 BOM 行的组件定义和件数。
pub fn unassigned_components(
    report: &MatchReport,
    proposals: &[MaterialProposal],
) -> Vec<UnassignedComponent> {
    let claimed: HashSet<&str> = report
        .lines
        .iter()
        .flat_map(|line| &line.candidates)
        .map(|candidate| candidate.occurrence_id.as_str())
        .chain(
            proposals
                .iter()
                .flat_map(|draft| &draft.occurrences)
                .map(String::as_str),
        )
        .collect();
    let containers: HashSet<&str> = claimed.iter().flat_map(|path| ancestors(path)).collect();
    let mut components = BTreeMap::<&str, Vec<&str>>::new();
    for occurrence in &report.unmatched_occurrences {
        let path = occurrence.occurrence_id.as_str();
        if occurrence.effective_body_count() > 0
            && !containers.contains(path)
            && !claimed.contains(path)
            && !ancestors(path).any(|up| claimed.contains(up))
        {
            components
                .entry(component_label(
                    &occurrence.component_name,
                    &occurrence.path,
                    path,
                ))
                .or_default()
                .push(path);
        }
    }
    components
        .into_iter()
        .map(|(component, paths)| UnassignedComponent {
            component: component.to_owned(),
            count: outermost(paths).len() as u32,
        })
        .collect()
}
