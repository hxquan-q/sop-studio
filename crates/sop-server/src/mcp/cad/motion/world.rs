use super::*;
use crate::mcp::cad_preview::within;

// 一次整机检查最多为 48 对移动件与邻体采样，另受 MCP 单页证据上限约束。
const MAX_COMPARISONS: usize = 48;
const SLACK: f64 = 0.001;

pub(super) fn scan(
    renderer: &mut Renderer,
    scene: &SceneBodies,
    grid: &Grid,
    parts: &[Samples<'_>],
    local: &[Value],
    mut min: [f64; 3],
    mut max: [f64; 3],
) -> Result<Value, RenderError> {
    for k in 0..3 {
        let margin = grid.axis[k].abs() * grid.pitch * (SLICES - 1) as f64 + SLACK;
        min[k] -= margin;
        max[k] += margin;
    }
    let mut boxes = renderer.bodies_within(min, max)?;
    let body_count = boxes.len();
    for part in parts {
        for name in scene.direct_bodies(part.path) {
            boxes
                .remove(name)
                .ok_or_else(|| RenderError::Protocol("整机筛查遗漏试移实体".into()))?;
        }
    }
    if boxes.len() * parts.len() > MAX_COMPARISONS {
        return Err(RenderError::Invalid(
            "整机试移超过 48 对邻体比较，请改用局部核对".into(),
        ));
    }
    let mut groups = BTreeMap::new();
    for (name, bounds) in &boxes {
        let path = scene.occurrence(name)?;
        groups
            .entry(path)
            .or_insert_with(Vec::new)
            .push((name, bounds));
    }
    let (points, used) = extended(grid, parts);
    let mut neighbors = Vec::new();
    let mut pairs = Vec::new();
    for (path, bodies) in groups {
        let mut inside = vec![false; points.len()];
        let mut tested = 0;
        for &(name, (lo, hi)) in &bodies {
            let indices: Vec<_> = used
                .iter()
                .copied()
                .filter(|&i| {
                    (0..3).all(|k| points[i][k] >= lo[k] - SLACK && points[i][k] <= hi[k] + SLACK)
                })
                .collect();
            let query: Vec<_> = indices.iter().map(|&i| points[i]).collect();
            tested += query.len();
            for (i, hit) in indices
                .into_iter()
                .zip(renderer.interior_samples(name, &query)?)
            {
                inside[i] |= hit;
            }
        }
        let count = inside.iter().filter(|v| **v).count();
        neighbors.push(
            json!({"path":path,"bodies":bodies.len(),"testedPoints":tested,"interiorPoints":count}),
        );
        let fixed = Samples {
            path,
            inside,
            count,
        };
        for a in parts {
            // 原位交集可能落在采样线之间。未命中的成员也要独立求交，避免组合误荐后装。
            let baseline = baseline_check(renderer, scene, a.path, path)?;
            pairs.push(compare(a, &fixed, grid, &points, &baseline));
        }
    }
    let plans = plans(parts, local, &pairs)?;
    Ok(
        json!({"min":min,"max":max,"bodyCount":body_count,"neighbors":neighbors,"pairs":pairs,"plans":plans}),
    )
}

// 同一节距向两侧各延伸一段完整行程，原网格居中。仅分类至少一个移动内点可抵达的格点。
fn extended(grid: &Grid, parts: &[Samples<'_>]) -> (Vec<[f64; 3]>, Vec<usize>) {
    let pad = (SLICES - 1) * grid.stride;
    let mut points = Vec::with_capacity(grid.points.len() + 2 * pad);
    for row in 0..3 * SLICES - 2 {
        let base = row.clamp(SLICES - 1, 2 * SLICES - 2);
        let offset = (row as f64 - base as f64) * grid.pitch;
        let start = (base - (SLICES - 1)) * grid.stride;
        for p in &grid.points[start..start + grid.stride] {
            points.push([0, 1, 2].map(|k| p[k] + offset * grid.axis[k]));
        }
    }
    let mut used = vec![false; points.len()];
    for a in parts {
        for (i, hit) in a.inside.iter().enumerate() {
            if *hit {
                for j in (i..=i + 2 * pad).step_by(grid.stride) {
                    used[j] = true;
                }
            }
        }
    }
    (
        points,
        used.iter()
            .enumerate()
            .filter_map(|(i, v)| v.then_some(i))
            .collect(),
    )
}

// 条件边只在该方向和组合内成立，不并入整机无条件依赖图。
pub(super) fn check_order(
    world: &mut Value,
    route: &assembly_materials::graph_route::Route,
) -> ApiResult<()> {
    use assembly_materials::graph_route::{Registration, order};
    let invalid = || ApiError::internal("预装方案缺少实例或方向");
    let mut registered = BTreeMap::new();
    for plan in world["plans"].as_array_mut().ok_or_else(invalid)? {
        let members = plan["members"].as_array().ok_or_else(invalid)?.clone();
        for trial in plan["trials"].as_array_mut().ok_or_else(invalid)? {
            let mut edges = Vec::new();
            for fixed in trial["installAfterCandidates"]
                .as_array()
                .ok_or_else(invalid)?
            {
                let b = fixed.as_str().ok_or_else(invalid)?;
                for member in &members {
                    let a = member.as_str().ok_or_else(invalid)?;
                    for path in [a, b] {
                        if let Some(Registration::At { position, .. }) =
                            route.registrations.get(path)
                        {
                            registered.insert(path.to_owned(), &route.operations[*position].id);
                        }
                    }
                    edges.push(json!({"before":a,"after":b,"routeStatus":order(route.registrations.get(a),route.registrations.get(b))}));
                }
            }
            trial["conditionalOrder"] = json!(edges);
        }
    }
    world["registeredOperations"] = json!(registered);
    Ok(())
}

// 同孔最多五件。组合刚性共移，内部只检查原位；其他参与件仍是静止件。
fn plans(
    parts: &[Samples<'_>],
    local: &[Value],
    external: &[Value],
) -> Result<Vec<Value>, RenderError> {
    let mut result = Vec::new();
    for mask in 1..1usize << parts.len() {
        let members: Vec<_> = parts
            .iter()
            .enumerate()
            .filter_map(|(i, p)| (mask & (1 << i) != 0).then_some(p.path))
            .collect();
        let mut internal_overlap = Vec::new();
        let mut internal_unchecked = Vec::new();
        let mut outside = Vec::new();
        for pair in local.iter().chain(external) {
            let a = pair["moving"]
                .as_str()
                .ok_or_else(|| RenderError::Protocol("试移证据缺少实例路径".into()))?;
            let b = pair["fixed"]
                .as_str()
                .ok_or_else(|| RenderError::Protocol("试移证据缺少实例路径".into()))?;
            if !members.contains(&a) {
                continue;
            }
            if !members.contains(&b) {
                outside.push((b, pair));
            } else if a < b {
                if pair["trials"][0]["status"] == "baselineOverlap" {
                    internal_overlap.push([a, b]);
                } else if pair["baselineCheck"]["status"] != "noOverlapReported" {
                    internal_unchecked.push([a, b]);
                }
            }
        }
        let mut trials = Vec::new();
        for i in 0..2 {
            let mut after = BTreeSet::new();
            let mut review = BTreeSet::new();
            let mut overlap = BTreeSet::new();
            let mut insufficient = BTreeSet::new();
            for &(b, pair) in &outside {
                match pair["trials"][i]["status"].as_str() {
                    Some("shiftOverlap") if !members.iter().any(|a| within(a, b)) => {
                        after.insert(b);
                    }
                    Some("baselineOverlap") => {
                        overlap.insert(b);
                    }
                    Some("insufficientSamples") => {
                        insufficient.insert(b);
                    }
                    Some("noSampleHit") => (),
                    _ => {
                        review.insert(b);
                    }
                }
            }
            for &(b, pair) in &outside {
                if after.contains(b)
                    && pair["baselineCheck"]["status"] != "noOverlapReported"
                    && !overlap.contains(b)
                {
                    review.insert(b);
                }
            }
            after.retain(|b| !overlap.contains(b) && !review.contains(b));
            trials.push(json!({"insertionDirection":local[0]["trials"][i]["insertionDirection"],"installAfterCandidates":after,"baselineOverlap":overlap,"review":review,"insufficientSamples":insufficient}));
        }
        result.push(json!({"members":members,"internalOverlap":internal_overlap,"internalUnchecked":internal_unchecked,"trials":trials}));
    }
    Ok(result)
}
