//! 沿杆头向外检查。精确射线只证明命中，不把采样间隙解释成完整工具可通过。
use super::*;
use process::tool_envelope::{self, Envelope};
use std::collections::{BTreeMap, HashSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Query {
    pub inspection_id: String,
    pub group_id: usize,
    #[serde(default)]
    strategy: Strategy,
    #[serde(default)]
    offset: usize,
    occurrence: Option<String>,
    pub tool: Option<tool_envelope::Reference>,
}

impl Query {
    pub(super) fn graph_page(group_id: usize, offset: usize) -> Self {
        Self {
            inspection_id: String::new(),
            group_id,
            strategy: Strategy::CrossBalanced,
            offset,
            occurrence: None,
            tool: None,
        }
    }
}

pub(super) fn schema() -> Value {
    let mut props = super::schema("cad_tightening_route")["properties"].clone();
    if let Some(obj) = props.as_object_mut() {
        obj.remove("page");
    }
    props["occurrence"] = text("可选，只查组内一根螺钉的完整路径，不能同时翻页");
    props["offset"] = json!({"type":"integer","minimum":0,"description":"按 next 续取，保持同组、策略与工具原格"});
    props["tool"] = tool_envelope::schema();
    object(props, &["inspectionId", "groupId"])
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Group {
    point_count: usize,
    point_occurrences: Vec<String>,
    points: Vec<[f64; 3]>,
    view_direction: [f64; 3],
    hosts: HashSet<String>,
    members: HashSet<String>,
}

struct Location<'a> {
    path: &'a str,
    origin: [f64; 3],
    number: Option<usize>,
}

fn probes(origin: [f64; 3], axes: [[f64; 3]; 2], tool: Option<&Envelope>) -> Vec<[f64; 3]> {
    let mut points = vec![origin];
    if let Some(t) = tool {
        for fraction in [0.5, 1.] {
            for i in 0..8 {
                let (sin, cos) = (f64::from(i) * std::f64::consts::FRAC_PI_4).sin_cos();
                points.push([0, 1, 2].map(|j| {
                    origin[j]
                        + fraction * t.diameter_mm / 2. * (axes[0][j] * cos + axes[1][j] * sin)
                }));
            }
        }
    }
    points
}

pub(super) fn inspect(
    renderer: &mut Renderer,
    row: &Value,
    host_groups: &Value,
    q: &Query,
    tool: Option<&Envelope>,
) -> Result<Value, RenderError> {
    let g = Group::deserialize(row).map_err(|e| RenderError::Protocol(e.to_string()))?;
    if row["basis"] != "headSide"
        || g.point_count == 0
        || g.point_count != g.points.len()
        || g.point_count != g.point_occurrences.len()
    {
        return Err(RenderError::Invalid(
            "需要完整且有杆头方向的装配组，请重新核对 cad_assembly_groups".into(),
        ));
    }
    let numbers = tightening::numbers(row, q.strategy)?;
    let direction = g.view_direction.map(|x| -x);
    // 只有坐标轴平行时，世界包围盒端面才是精确的轴向外界。斜装件不能用盒角代替杆头。
    let dim = direction
        .iter()
        .position(|v| v.abs() == 1.)
        .filter(|&i| (0..3).all(|j| j == i || direction[j] == 0.))
        .ok_or_else(|| {
            RenderError::Invalid(
                "斜装件缺少可核实的头部轴向外界，不能沿世界盒角判定接近空间".into(),
            )
        })?;
    let axes = sop_render::view_axes(direction);
    let mut selection: Vec<_> = g.point_occurrences.iter().zip(&g.points).collect();
    selection.sort_by_key(|(p, _)| numbers.get(*p));
    if let Some(path) = &q.occurrence {
        if q.offset != 0 {
            return Err(RenderError::Invalid("指定实例时不传 offset".into()));
        }
        selection.retain(|(p, _)| *p == path);
        if selection.is_empty() {
            return Err(RenderError::Invalid("实例不在本组杆件清单中".into()));
        }
    }
    let total = selection.len();
    let size = if tool.is_some() { 4 } else { 48 };
    let mut locations = Vec::new();
    let mut origins = Vec::new();
    let mut skipped = Vec::new();
    for (index, (path, point)) in selection.into_iter().skip(q.offset).take(size).enumerate() {
        let number = numbers.get(path).copied();
        let origin = match renderer.access_bounds(path).and_then(|bounds| {
            let mut origin = *point;
            origin[dim] = if direction[dim] > 0. {
                bounds.max[dim]
            } else {
                bounds.min[dim]
            };
            if (0..3)
                .any(|i| origin[i] < bounds.min[i] - 0.001 || origin[i] > bounds.max[i] + 0.001)
                || (origin[dim] - point[dim]) * direction[dim] <= 0.
            {
                return Err(RenderError::Invalid(
                    "装配轴线与紧固件外界不一致，请核对实例".into(),
                ));
            }
            Ok(origin)
        }) {
            Ok(origin) => origin,
            Err(RenderError::Invalid(reason)) if q.occurrence.is_none() => {
                skipped.push((index, json!({"occurrence":path,"number":number,"origin":null,"status":"unchecked","reason":reason,"obstacles":[]})));
                continue;
            }
            Err(error) => return Err(error),
        };
        origins.extend(probes(origin, axes, tool));
        locations.push(Location {
            path,
            origin,
            number,
        });
    }
    let per = if tool.is_some() { 17 } else { 1 };
    let (hits, warnings) = if origins.is_empty() {
        (vec![], 0)
    } else {
        renderer.access_rays(&origins, direction)?
    };
    let mut items = Vec::new();
    let mut dependencies = BTreeMap::<&str, Vec<&str>>::new();
    let mut blocked = 0;
    let mut unknown = 0;
    for (location, batch) in locations.iter().zip(hits.chunks(per)) {
        let mut found = BTreeMap::<Option<&str>, (usize, usize, f64, [f64; 3])>::new();
        for (ray, entries) in batch.iter().enumerate() {
            for hit in entries {
                let distance = hit.depth;
                let path = hit.occurrence.as_deref();
                if path == Some(location.path) || tool.is_some_and(|t| distance > t.length_mm) {
                    continue;
                }
                let e = found.entry(path).or_insert((0, ray, distance, hit.point));
                e.0 += 1;
                if distance < e.2 {
                    e.1 = ray;
                    e.2 = distance;
                    e.3 = hit.point;
                }
            }
        }
        let mut obstacles = Vec::new();
        for (path, (count, ray, distance, point)) in found {
            let related = |p: &str, paths: &HashSet<String>| {
                paths
                    .iter()
                    .any(|r| cad_preview::within(p, r) || cad_preview::within(r, p))
            };
            let relation = match path {
                None => "unmappedReview",
                Some(p) if related(p, &g.hosts) => "hostReview",
                Some(p) if related(p, &g.members) => "sameGroupReview",
                Some(p) => {
                    dependencies.entry(p).or_default().push(location.path);
                    "installAfterCandidate"
                }
            };
            obstacles.push(json!({"occurrence":path,"relation":relation,"hitCount":count,"nearestRay":ray,"distanceMm":distance,"point":point}));
        }
        let status = if !obstacles.is_empty() {
            blocked += 1;
            "obstructionObserved"
        } else if warnings > 0 {
            unknown += 1;
            "unchecked"
        } else if tool.is_some() {
            "noSampleHit"
        } else {
            "noAxisHit"
        };
        items.push(json!({"occurrence":location.path,"number":location.number,"origin":location.origin,"status":status,"obstacles":obstacles}));
    }
    // 按原位置补回未发射的杆件，翻页仍按完整清单前进。
    unknown += skipped.len();
    for (index, item) in skipped {
        items.insert(index, item);
    }
    let end = q.offset + items.len();
    let edges = dependencies
        .into_iter()
        .map(|(path, fasteners)| {
            let mut edge = json!({"tightenFirst":fasteners,"installAfterCandidate":path});
            if let Some(groups) = host_groups[path].as_array() {
                edge["relatedHostGroups"] = json!(&groups[..groups.len().min(16)]);
                edge["relatedHostGroupCount"] = json!(groups.len());
            }
            edge
        })
        .collect::<Vec<_>>();
    let result = json!({"inspectionId":q.inspection_id,"groupId":q.group_id,"target":row["target"],"strategy":q.strategy,"groupWarnings":row["warnings"],"direction":direction,
        "mode":if tool.is_some(){"sampledCylinder"}else{"axisOnly"},"tool":tool.map(|t|json!({"diameterMm":t.diameter_mm,"lengthMm":t.length_mm,"evidence":t.evidence})),
        "raysPerPoint":per,"offset":q.offset,"total":total,"next":(end<total).then_some(end),"items":items,"dependencies":edges,
        "pageSummary":{"checkedPositions":locations.len(),"withObstacles":blocked,"uncheckedPositions":unknown,"kernelWarnings":warnings},
        "note":"按当前显示实体，从紧固件头侧最外界向外查。无工具原格仅查无长度限制的轴线；有原格查指定长度内中心和半径 50%、100% 两圈各八线。命中是阻挡线索，未命中不证明可通过。宿主和同组件须另核；其他实例仅提示先紧固后安装的候选，非确定工序。"});
    Ok(result)
}
