//! 对同一局部轴线的实测内点做整数格平移，不改变文档和装配约束。
use super::*;
use sop_render::{BoreLayer, SceneBodies};
use std::collections::{BTreeMap, BTreeSet};

mod world;

const SLICES: usize = 48;
const RINGS: usize = 16;
pub(super) const MAX_PARTS: usize = 5;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Query {
    graph_id: String,
    interface_id: Option<String>,
    site: Option<usize>,
    queue_index: Option<usize>,
    include_world: Option<bool>,
}

pub(super) fn schema() -> Value {
    object(
        json!({"graphId":text("含非紧固件的当前装配图 graphId"),"queueIndex":{"type":"integer","minimum":0,"description":"按全机试移队列选一处，首项为 0，自动检查整机邻件。不与 interfaceId 或 site 同传。"},"interfaceId":text("手选时与 site 同传，使用 cad_route_draft 中 partAction 的关系号"),"site":{"type":"integer","minimum":0,"description":"同一关系的 partInterface 孔位索引，合并该孔位的多个截面"},"includeWorld":{"type":"boolean","description":"从整机筛选双向试移范围内的邻件，并比较单件及预装组合。自动选点默认开启，手选默认只核对孔位参与件。"}}),
        &["graphId"],
    )
}

pub(super) fn execute(
    app: AppState,
    ctx: Ctx,
    seat: ToolCaller,
    q: Query,
    ready: oneshot::Sender<()>,
    signals: CallSignals,
) -> ApiResult<Output> {
    let include_world = match (&q.interface_id, q.site, q.queue_index) {
        (Some(_), Some(_), None) => q.include_world.unwrap_or(false),
        (None, None, Some(_)) => q.include_world.unwrap_or(true),
        _ => {
            return Err(ApiError::bad_request(
                "传 queueIndex 自动选点，或同时传 interfaceId 和 site 手选，不能混用",
            ));
        }
    };
    let pid = ctx.project()?;
    let stale = || {
        ApiError::bad_request(
            "请先用 cad_assembly_graph({includeParts:true}) 获取当前装配图，再核对草稿关系号",
        )
    };
    let mut slot = app
        .render_session
        .session
        .try_lock()
        .map_err(|_| ApiError::bad_request("SolidCraft 正忙，请在当前检查结束后核对"))?;
    let session = slot
        .as_mut()
        .filter(|s| !s.renderer.is_broken())
        .ok_or_else(stale)?;
    let page = session
        .assembly_graph
        .as_ref()
        .filter(|p| p.project == pid && p.meta["parts"].is_array())
        .ok_or_else(stale)?;
    let current = || -> ApiResult<graph::Checked> {
        if !source(&app, &ctx)?.0.matches(&session.sha256) {
            return Err(stale());
        }
        verify_fit(
            &app,
            pid,
            &session.sha256,
            (graph_key(true), 0),
            &page.evidence,
        )?;
        let checked = graph::check(&app, &ctx, page.meta.clone())?;
        if checked.id != q.graph_id {
            return Err(stale());
        }
        Ok(checked)
    };
    if let Some(cached) = session.insertion_path.as_ref().filter(|v| {
        v["graphId"] == q.graph_id
            && v["world"].is_object() == include_world
            && match q.queue_index {
                Some(i) => v["queueIndex"] == i,
                None => {
                    v["interfaceId"].as_str() == q.interface_id.as_deref()
                        && v["site"].as_u64() == q.site.map(|n| n as u64)
                }
            }
    }) {
        let _ = ready.send(());
        current()?;
        return Ok(Output::json(cached.clone()));
    }
    let checked = current()?;
    let parts = route_draft::parts::actions(&checked, &mut [])?;
    let total = route_draft::parts::queue_len(&parts);
    if q.queue_index.is_some_and(|i| i >= total) {
        return Err(ApiError::bad_request(format!(
            "此图有 {total} 个可选试移任务，queueIndex 从 0 起，当前索引无对应任务"
        )));
    }
    let sections: Vec<_> = parts
        .iter()
        .filter(|r| {
            r["kind"] == "partInterface"
                && match q.queue_index {
                    Some(i) => r["queueIndex"] == i,
                    None => {
                        r["interfaceId"].as_str() == q.interface_id.as_deref()
                            && r["site"].as_u64() == q.site.map(|n| n as u64)
                    }
                }
        })
        .collect();
    let first = sections
        .first()
        .ok_or_else(|| ApiError::bad_request("关系号与孔位不对应，请核对 partInterface"))?;
    let mut paths = BTreeSet::new();
    for r in &sections {
        for v in [&r["a"], &r["b"]]
            .into_iter()
            .chain(r["intermediate"].as_array().into_iter().flatten())
        {
            paths.insert(v.as_str().ok_or_else(stale)?);
        }
    }
    if paths.len() > MAX_PARTS {
        return Err(ApiError::bad_request("此孔位超过五件，请按局部装配另核"));
    }
    let axis = <[f64; 3]>::deserialize(&first["axis"]).map_err(|_| stale())?;
    let origin = <[f64; 3]>::deserialize(&first["point"]).map_err(|_| stale())?;
    let (state, scope) = (app.clone(), ctx.clone());
    let cancelled = Arc::new(move || {
        signals.aborted.load(Ordering::Acquire)
            || !state.store.lock().is_ok_and(|store| {
                if signals.handed_off.load(Ordering::Acquire) {
                    scope.still_open(&store).is_ok()
                        && store
                            .conversation(&scope.cid)
                            .is_ok_and(|c| c.project_id == scope.project_id)
                } else {
                    seat.is_current(&state, &store, &scope)
                }
            })
    });
    let stop = Arc::clone(&cancelled);
    let mut report = session
        .renderer
        .with_cancellation(
            move || stop(),
            |renderer| scan(renderer, &paths, axis, origin, &sections, include_world),
        )
        .map_err(engine_error)?;
    current()?;
    report["graphId"] = json!(q.graph_id);
    report["stepSha256"] = json!(session.sha256);
    report["interfaceId"] = first["interfaceId"].clone();
    report["site"] = first["site"].clone();
    report["queueIndex"] = first["queueIndex"].clone();
    report["queueTotal"] = json!(total);
    report["nextQueueIndex"] = json!(
        first["queueIndex"]
            .as_u64()
            .map(|n| n + 1)
            .filter(|n| *n < total as u64)
    );
    if include_world {
        world::check_order(&mut report["world"], &checked.route)?;
    }
    report["pathId"] = json!(sop_store::sha256_hex(report.to_string().as_bytes()));
    if report.to_string().len() > PAGE_BYTES {
        return Err(ApiError::bad_request(if include_world {
            "整机试移证据超过单页，请改用 includeWorld:false 做局部核对"
        } else {
            "局部试移证据超过单页，请另选参与件较少的孔位"
        }));
    }
    let cached = report.clone();
    if cancelled() {
        return Err(ApiError::bad_request("试移已取消，未替换上次结果"));
    }
    session.insertion_path = Some(cached);
    let _ = ready.send(());
    Ok(Output::json(report))
}

struct Samples<'a> {
    path: &'a str,
    inside: Vec<bool>,
    count: usize,
}

fn scan(
    renderer: &mut Renderer,
    paths: &BTreeSet<&str>,
    axis: [f64; 3],
    origin: [f64; 3],
    sections: &[&Value],
    include_world: bool,
) -> Result<Value, RenderError> {
    let scene = renderer.scene_bodies()?;
    let norm = axis.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !norm.is_finite() || norm == 0. {
        return Err(RenderError::Invalid("试移轴线无效".into()));
    }
    let axis = axis.map(|v| v / norm);
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut radius = 0_f64;
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for &p in paths {
        if scene.bodies(p)?.len() != scene.direct_bodies(p).count() {
            return Err(RenderError::Invalid(
                "选中实例含子件，请按独立零件核对".into(),
            ));
        }
        let bounds = renderer.access_bounds(p)?;
        for i in 0..3 {
            min[i] = min[i].min(bounds.min[i]);
            max[i] = max[i].max(bounds.max[i]);
        }
        // 仅用世界盒确定采样域，不用盒交叠判碰撞。
        for mask in 0..8 {
            let d = [0, 1, 2].map(|i| {
                if mask & (1 << i) == 0 {
                    bounds.min[i] - origin[i]
                } else {
                    bounds.max[i] - origin[i]
                }
            });
            let t = (0..3).map(|i| d[i] * axis[i]).sum::<f64>();
            lo = lo.min(t);
            hi = hi.max(t);
            radius = radius.max(
                (0..3)
                    .map(|i| (d[i] - t * axis[i]).powi(2))
                    .sum::<f64>()
                    .sqrt(),
            );
        }
    }
    let pitch = (hi - lo) / (SLICES - 1) as f64;
    if !(pitch.is_finite() && pitch > 0. && radius.is_finite() && radius > 0.) {
        return Err(RenderError::Invalid("无法建立轴向采样域".into()));
    }
    let mut radii: Vec<_> = (1..=RINGS)
        .map(|i| radius * i as f64 / RINGS as f64)
        .collect();
    for s in sections {
        for k in ["outerDiameterMm", "boreDiameterMm", "sampleRadiusMm"] {
            if let Some(d) = s[k].as_f64() {
                let r = if k == "sampleRadiusMm" { d } else { d * 0.5 };
                radii.extend([r * 0.95, r * 1.05]);
            }
        }
    }
    radii.sort_by(f64::total_cmp);
    radii.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    if radii.len() > 48 {
        return Err(RenderError::Invalid("同孔截面过多，请另核局部几何".into()));
    }
    let layer = BoreLayer {
        start: origin,
        axis,
        t: [lo, hi],
        diameter_mm: radius * 2.,
    };
    let stride = 1 + 4 * radii.len();
    let mut points = Vec::new();
    for i in 0..SLICES {
        let t = lo + i as f64 * pitch;
        points.push([0, 1, 2].map(|k| origin[k] + axis[k] * t));
        for &r in &radii {
            points.extend(layer.ring(t, r)?);
        }
    }
    let mut parts = Vec::new();
    for &path in paths {
        let mut inside = vec![false; points.len()];
        for body in scene.direct_bodies(path) {
            for (hit, v) in inside
                .iter_mut()
                .zip(renderer.interior_samples(body, &points)?)
            {
                *hit |= v;
            }
        }
        let count = inside.iter().filter(|v| **v).count();
        parts.push(Samples {
            path,
            inside,
            count,
        });
    }
    let grid = Grid {
        points,
        stride,
        pitch,
        axis,
    };
    let mut pairs = Vec::new();
    for (i, a) in parts.iter().enumerate() {
        for b in &parts[i + 1..] {
            let baseline = baseline_check(renderer, &scene, a.path, b.path)?;
            for (moving, fixed) in [(a, b), (b, a)] {
                pairs.push(compare(moving, fixed, &grid, &grid.points, &baseline));
            }
        }
    }
    let mut report = json!({"kind":"insertionPath","scope":"interfaceOnly","axis":axis,"origin":origin,"pitchMm":pitch,"travelMm":pitch*(SLICES-1) as f64,"radiiMm":radii,"pointsPerPart":grid.points.len(),"slices":SLICES,"participants":paths,"pairs":pairs,"partialInterface":sections.iter().any(|r|r["partial"]==true),"note":"仅核对所列实例。以最终位置为零，正负试移为退出方向，装入沿其反向。双内点证明该姿态重叠，未命中不证明可达；未核整机或连续路径，不据此直接排工序。"});
    if include_world {
        report["scope"] = json!("world");
        report["world"] = world::scan(renderer, &scene, &grid, &parts, &pairs, min, max)?;
        report["note"] = json!(
            "按整机世界盒筛邻件，仅比较所列行程内的离散直移。固定件已在位时，反向直入的阻挡仅作条件性后装复核。先查原位，组合不代表可预装，未命中不证明可达。"
        );
    }
    Ok(report)
}

struct Grid {
    points: Vec<[f64; 3]>,
    stride: usize,
    pitch: f64,
    axis: [f64; 3],
}

fn baseline_check(
    renderer: &mut Renderer,
    scene: &SceneBodies,
    a: &str,
    b: &str,
) -> Result<Value, RenderError> {
    match (scene.bodies(a)?, scene.bodies(b)?) {
        ([left], [right]) => {
            let report = renderer.inspect_interference(left, right)?;
            let check = cad_inspect::pair_result(left, right, report)?;
            Ok(json!({"status":check["status"],"volumeMm3":check["volumeMm3"]}))
        }
        _ => Ok(json!({"status":"multiBodyUnchecked"})),
    }
}

fn compare(
    a: &Samples<'_>,
    b: &Samples<'_>,
    grid: &Grid,
    fixed_points: &[[f64; 3]],
    baseline_check: &Value,
) -> Value {
    let axis = grid.axis;
    let pad = (fixed_points.len() - grid.points.len()) / 2;
    let witness = |k: isize| {
        a.inside.iter().enumerate().find_map(|(i, inside)| {
            let j = (i+pad).checked_add_signed(k * grid.stride as isize)?;
            (*inside && *b.inside.get(j)?).then(|| {
                json!({"movingPoint":grid.points[i],"fixedPoint":fixed_points[j],"offsetMm":k as f64*grid.pitch})
            })
        })
    };
    let baseline = witness(0);
    let mut trials = Vec::new();
    for sign in [1_isize, -1] {
        let mut first = None;
        let mut hits = Vec::new();
        for i in 1..SLICES {
            if let Some(w) = witness(sign * i as isize) {
                if first.is_none() {
                    first = Some(w);
                }
                hits.push(i);
            }
        }
        trials.push(json!({"exitDirection":axis.map(|v|v*sign as f64),"insertionDirection":axis.map(|v|-v*sign as f64),"hitSteps":hits,"firstWitness":first}));
    }
    for t in &mut trials {
        let hit = !t["firstWitness"].is_null();
        let status = if baseline.is_some() || baseline_check["status"] == "overlap" {
            "baselineOverlap"
        } else if a.count == 0 || b.count == 0 {
            "insufficientSamples"
        } else if hit && baseline_check["status"] != "noOverlapReported" {
            "baselineUnchecked"
        } else if hit {
            "shiftOverlap"
        } else {
            "noSampleHit"
        };
        t["status"] = json!(status);
    }
    json!({"moving":a.path,"fixed":b.path,"movingInteriorPoints":a.count,"fixedInteriorPoints":b.count,"baseline":baseline,"baselineCheck":baseline_check,"trials":trials})
}
