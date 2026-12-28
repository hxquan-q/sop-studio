//! 规格候选与可靠图号匹配分列。以完整放置路径归属位置，数量只在候选产生后比较。
use super::*;
use specification::Spec;

#[derive(Default)]
pub(super) struct Matches {
    pub by_row: BTreeMap<u32, Vec<Value>>,
    pub by_path: BTreeMap<String, Vec<u32>>,
}

fn signature(groups: &fasteners::Groups, name: &str, kind: Role) -> Result<Option<Spec>, ()> {
    let product = groups.products.get(name);
    if product.is_some_and(|p| p.incomplete) {
        return Err(());
    }
    let labels = product
        .into_iter()
        .flat_map(|p| p.labels.iter().map(String::as_str));
    // 不把带多个代号的组件编码当规格。含明确称谓的名称即使没有数字，也要核对头型。
    let named = specification::has_head(name)
        || sop_ingest::fastener::role(name).is_some()
        || joint::bom_metric(name).is_some();
    Spec::labels(kind, labels.chain(named.then_some(name)))
}

// 取该实际放置上与孔轴重合的最长外凸圆柱，实测直径仅作交叉核对。
fn shaft<'a>(
    groups: &'a fasteners::Groups,
    path: &str,
    ids: &BTreeSet<usize>,
    sites: &[Site<'_>],
) -> Option<(usize, &'a str, f64, f64)> {
    ids.iter()
        .flat_map(|&id| {
            let stack = sites[id].stack;
            groups.cylinders(path).filter_map(move |c| {
                let a = c.align(stack.start, stack.axis)?;
                if stack.layers.iter().any(|l| l.body == c.body)
                    || !stack
                        .layers
                        .iter()
                        .any(|l| l.t[1].min(a.t[1]) - l.t[0].max(a.t[0]) > 1e-6)
                {
                    return None;
                }
                Some((id, c.body.as_str(), a.diameter_mm, a.t[1] - a.t[0]))
            })
        })
        .max_by(|a, b| a.3.total_cmp(&b.3))
}

pub(super) fn identify(
    renderer: &mut Renderer,
    scene: &SceneBodies,
    groups: &fasteners::Groups,
    record: Option<&IngestRecord>,
    locations: &BTreeMap<String, BTreeSet<usize>>,
    sites: &[Site<'_>],
) -> Result<Matches, RenderError> {
    let mut out = Matches::default();
    let Some(record) = record else { return Ok(out) };
    let mut specs = BTreeMap::new();
    let mut claimed: HashMap<&str, BTreeSet<u32>> = HashMap::new();
    let mut disputed: HashMap<&str, BTreeSet<u32>> = HashMap::new();
    for line in &record.bom {
        if let Some(spec) = Spec::bom(line) {
            specs.insert(line.row, spec);
        }
        for (c, contested) in ranked_candidates(record, line.row) {
            if matches!(c.basis, sop_ingest::MatchBasis::Similar { .. }) {
                continue;
            }
            claimed
                .entry(&c.occurrence_id)
                .or_default()
                .insert(line.row);
            if contested && specification::bom_role(line).is_some() {
                disputed
                    .entry(&c.occurrence_id)
                    .or_default()
                    .insert(line.row);
            }
        }
    }
    let mut sampled = HashSet::new();
    for (path, name) in scene.components() {
        if scene.direct_bodies(path).next().is_none() {
            continue;
        }
        let reliable = groups.bom_row(path);
        let kind = groups.role(path);
        let declared = kind.map_or(Ok(None), |k| signature(groups, name, k));
        let step = declared.ok().flatten();
        let mut rows = Vec::new();
        if let Some(step) = step {
            rows.extend(
                specs
                    .iter()
                    .filter_map(|(row, s)| s.matches(step).then_some(*row)),
            );
        }
        if let Some(row) = reliable
            && !rows.contains(&row)
        {
            rows.push(row);
        }
        if let Some(contested) = disputed.get(path) {
            rows.extend(contested);
            rows.sort_unstable();
            rows.dedup();
        }
        if rows.is_empty() {
            continue;
        }
        let ids = locations.get(path);
        let rod = kind
            .filter(|k| k.has_shaft())
            .and_then(|_| shaft(groups, path, ids?, sites));
        let mut sample = None;
        if let Some((id, body, _, _)) = rod
            && step.and_then(Spec::comparable_length).is_some()
            && sampled.len() < 16
            && sampled.insert(name)
        {
            sample = joint::sample_length(renderer, groups, sites[id].stack, path, body)?;
        }
        for &row in &rows {
            let spec = specs.get(&row).copied();
            let mut reasons = Vec::new();
            if declared.is_err() || groups.conflicted(path) {
                reasons.push("conflictingIdentity");
            }
            if let (Some(s), Some(t)) = (spec, step)
                && !s.matches(t)
            {
                reasons.push("designationDifference");
            }
            if let (Some((_, _, d, _)), Some(s)) = (rod, spec)
                && (s.diameter_mm - d).abs() > 0.001
            {
                reasons.push("diameterDifference");
            }
            if let (Some(actual), Some(expected)) = (sample, spec.and_then(Spec::comparable_length))
                && (actual - expected).abs() > 0.001
            {
                reasons.push("lengthDifference");
            }
            let other = claimed
                .get(path)
                .into_iter()
                .flatten()
                .copied()
                .filter(|r| *r != row)
                .collect::<Vec<_>>();
            let contested = rows.len() > 1 || !other.is_empty();
            let status = if reliable == Some(row) {
                "reliable"
            } else if contested {
                "contested"
            } else if !reasons.is_empty() {
                "conflict"
            } else {
                "candidate"
            };
            let mut item = json!({"kind":"instance","bomRow":row,"occurrence":path,"status":status,"review":reasons,
                "stepSpec":step,"siteCount":ids.map_or(0,BTreeSet::len),"sites":ids.into_iter().flatten().take(16).collect::<Vec<_>>(),
                "evidence":groups.identity(path)});
            if let Some((id, _, d, span)) = rod {
                item["geometry"] = json!({"site":id,"cylinderDiameterMm":d,"cylindricalSpanMm":span,"underHeadLengthMm":sample});
            }
            if contested {
                item["otherRows"] = json!(
                    rows.iter()
                        .copied()
                        .chain(other)
                        .filter(|r| *r != row)
                        .collect::<BTreeSet<_>>()
                );
            }
            out.by_row.entry(row).or_default().push(item);
        }
        out.by_path.insert(path.to_owned(), rows);
    }
    Ok(out)
}

pub(super) fn summary(line: &BomLine, items: &[Value], expected: Option<usize>) -> Value {
    let count = |status: &str| items.iter().filter(|x| x["status"] == status).count();
    let contested = count("contested");
    let conflicting = items
        .iter()
        .filter(|x| x["review"].as_array().is_some_and(|v| !v.is_empty()))
        .count();
    let located = items.iter().filter(|x| x["siteCount"] != 0).count();
    let delta = expected
        .filter(|_| !items.is_empty() && contested == 0 && count("conflict") == 0)
        .map(|n| items.len() as i64 - n as i64);
    let samples = items
        .iter()
        .filter(|x| x["geometry"]["underHeadLengthMm"].is_number())
        .take(3)
        .map(
            |x| json!({"occurrence":x["occurrence"],"geometry":x["geometry"],"review":x["review"]}),
        )
        .collect::<Vec<_>>();
    json!({"spec":Spec::bom(line),"reliable":count("reliable"),"candidates":count("candidate"),"contested":contested,"conflicts":conflicting,
        "located":located,"unlocated":items.len()-located,"deltaVsExpected":delta,"samples":samples})
}
