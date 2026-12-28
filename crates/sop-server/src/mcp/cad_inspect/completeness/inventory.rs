use super::*;
use sop_model::Quantity;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn rows(
    record: Option<&IngestRecord>,
    scene: &SceneBodies,
    sites: &BTreeMap<String, BTreeSet<usize>>,
    stack_count: usize,
    matches: &materials::Matches,
) -> Vec<Value> {
    let Some(record) = record else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for line in &record.bom {
        let Some(role) = specification::bom_role(line) else {
            continue;
        };
        let role_conflict = specification::role_conflict(line, role);
        let expected = match line.qty_product {
            Some(Quantity::Count { value }) => Some(value as usize),
            _ => None,
        };
        let mut model = BTreeSet::new();
        let mut uncertain = BTreeSet::new();
        for (candidate, contested) in ranked_candidates(record, line.row) {
            if matches!(candidate.basis, sop_ingest::MatchBasis::Similar { .. }) {
                continue;
            }
            let path = candidate.occurrence_id.as_str();
            if cad_choice::reliable(candidate, contested)
                && scene.direct_bodies(path).next().is_some()
            {
                model.insert(path);
            } else {
                uncertain.insert(path);
            }
        }
        uncertain.retain(|path| !model.contains(path));
        let match_status = match (model.is_empty(), uncertain.is_empty()) {
            (true, true) => "unmatched",
            (true, false) => "uncertain",
            (false, false) => "partial",
            (false, true) => "reliable",
        };
        let count_status = match expected {
            None => "unknownExpected",
            Some(_) if model.is_empty() => "noReliableInstances",
            Some(_) if !uncertain.is_empty() => "uncertain",
            Some(n) if model.len() < n => "fewer",
            Some(n) if model.len() > n => "more",
            Some(_) => "equal",
        };

        // 孔串只是位置线索。跨串和同串重叠可能同时出现，不能从两个总数的差推断。
        let mut by_site: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
        let mut located = 0usize;
        let mut multi_site = 0usize;
        let mut examples = BTreeMap::new();
        if let Some(path) = uncertain.first() {
            examples.insert("uncertain", json!(path));
        }
        for &path in &model {
            let Some(ids) = sites.get(path).filter(|ids| !ids.is_empty()) else {
                examples.entry("unlocated").or_insert_with(|| json!(path));
                continue;
            };
            located += 1;
            examples.entry("located").or_insert_with(|| json!(path));
            if ids.len() > 1 {
                multi_site += 1;
                examples.entry("multiSite").or_insert_with(
                    || json!({"occurrence":path,"sites":ids.iter().take(2).collect::<Vec<_>>()}),
                );
            }
            for &id in ids {
                by_site.entry(id).or_default().push(path);
            }
        }
        let shared = by_site.iter().filter(|(_, paths)| paths.len() > 1);
        if let Some((id, paths)) = shared.clone().next() {
            examples.insert(
                "multiInstance",
                json!({"site":id,"occurrences":&paths[..2]}),
            );
        }
        rows.push(json!({
            "kind":"inventory","bomRow":line.row,"role":(!role_conflict).then_some(role),"roleConflict":role_conflict,"expectedCount":expected,
            "matching":materials::summary(line,matches.by_row.get(&line.row).map_or(&[],Vec::as_slice),expected),
            "modelInstances":model.len(),"locatedInstances":located,"observedSites":by_site.len(),
            "stackSites":by_site.range(..stack_count).count(),"singleBoreSites":by_site.range(stack_count..).count(),
            "matchStatus":match_status,"uncertainCandidates":uncertain.len(),"countStatus":count_status,
            "multiSiteInstances":multi_site,"multiInstanceSites":shared.count(),"examples":examples,
        }));
    }
    rows
}
