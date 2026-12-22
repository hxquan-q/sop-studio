//! 批量取各零件沿实测轴退出整机的阻挡，再反推整机装配顺序。
//! 每条阻挡都有同一直线上两件的实体表面作见证；没有阻挡只表示所取检查线未见。
use super::*;
use assembly_materials::graph_route::{Registration, order};
use std::collections::{BTreeMap, BTreeSet, HashMap};

mod solve;
use solve::{Action, Joint, Problem, Step};

/// 每件在每条轴上至少要有的命中线数，及为此最多尝试的次数。
const OWN_LINES: usize = 8;
const MAX_TRIES: usize = 24;
/// 求出的每一步，移出件与仍在位的件在投影重叠区内至少要有的检查线数。
const PAIR_LINES: usize = 24;
/// 一批的正反射线须在单次检查时限内完成。
const BATCH: usize = 16;
const MAX_AXES: usize = 3;
const TOUCH_MM: f64 = 0.001;
/// 不超过此深度的原位重叠多来自压缩件和简化建模。按两件的相对位置定阻挡侧，另列待核。
const SHALLOW_MM: f64 = 0.5;
const LISTED: usize = 16;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Query {
    graph_id: String,
    #[serde(default)]
    offset: usize,
}

pub(super) fn schema() -> Value {
    object(
        json!({"graphId":text("cad_assembly_graph({includeParts:true}) 返回的当前 graphId"),"offset":{"type":"integer","minimum":0,"description":"按 next 翻页；sequenceId 变化后从 0 重取"}}),
        &["graphId"],
    )
}

/// 只含几何事实和由此求出的顺序，不含工序登记；登记变化后只需重新核对先后。
pub(crate) struct Scan {
    inspection: Value,
    parts: Vec<Part>,
    axes: Vec<[f64; 3]>,
    skipped_axes: usize,
    /// 未参与求解的实例数。
    loose: usize,
    relations: Relations,
    rays: usize,
    warnings: usize,
    /// 命中的实体没有实例路径，未计入阻挡。
    unmapped: usize,
    /// 求解后补查过的零件对数。
    pairs: usize,
    steps: Vec<Step>,
    joints: Vec<Joint>,
    /// 各紧固关系在装配组清单中的下标。
    joint_groups: Vec<usize>,
}

struct Part {
    path: String,
    name: String,
    min: [f64; 3],
    max: [f64; 3],
}

#[derive(Clone, Copy)]
enum Item {
    Part(usize),
    /// 装配组清单中的下标。
    Fastener(usize),
    /// 未归入装配组的紧固件或身份有冲突的实例，不知道紧固对象，不参与求解。
    Loose(usize),
}

/// 方向编号 `2k` 沿第 k 条轴的正向退出，`2k + 1` 沿反向。
struct Relations {
    blockers: Vec<Vec<BTreeSet<usize>>>,
    fastened: Vec<Vec<BTreeSet<usize>>>,
    loose: Vec<Vec<BTreeSet<usize>>>,
    lines: Vec<Vec<usize>>,
    overlaps: BTreeMap<(usize, usize), f64>,
}

impl Relations {
    fn new(parts: usize, axes: usize) -> Self {
        Self {
            blockers: vec![vec![BTreeSet::new(); parts]; 2 * axes],
            fastened: vec![vec![BTreeSet::new(); parts]; 2 * axes],
            loose: vec![vec![BTreeSet::new(); parts]; 2 * axes],
            lines: vec![vec![0; parts]; axes],
            overlaps: BTreeMap::new(),
        }
    }

    /// `spans` 是一条线上各实例首末表面沿轴的位置。只对两件取的线看不到其他实例，
    /// 不计入命中线数，否则会被当成整机未见阻挡的依据。
    fn add(&mut self, axis: usize, spans: &[(Item, [f64; 2])], whole: bool) {
        for (i, &(item, a)) in spans.iter().enumerate() {
            let Item::Part(p) = item else { continue };
            self.lines[axis][p] += usize::from(whole);
            for (j, &(other, b)) in spans.iter().enumerate() {
                if i == j {
                    continue;
                }
                let depth = a[1].min(b[1]) - a[0].max(b[0]);
                let above = b[0] > a[0] && b[1] > a[1];
                let below = b[0] < a[0] && b[1] < a[1];
                let apart = depth <= SHALLOW_MM && (above || below);
                for (side, hit) in [(0, above), (1, below)] {
                    if !apart || hit {
                        match other {
                            Item::Part(q) => self.blockers[2 * axis + side][p].insert(q),
                            Item::Fastener(g) => self.fastened[2 * axis + side][p].insert(g),
                            Item::Loose(n) => self.loose[2 * axis + side][p].insert(n),
                        };
                    }
                }
                if let Item::Part(q) = other
                    && p < q
                    && apart
                    && depth > TOUCH_MM
                {
                    let seen = self.overlaps.entry((p, q)).or_insert(depth);
                    *seen = seen.max(depth);
                }
            }
        }
    }
}

fn along(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// 孔口、嵌套截面和装配组的轴线，按出现次数取前几条互不平行的。
fn axes(graph: &Value) -> Result<(Vec<[f64; 3]>, usize), RenderError> {
    let list = |key: &str| graph[key].as_array().into_iter().flatten();
    let mut found: Vec<([f64; 3], usize)> = Vec::new();
    for value in list("parts")
        .map(|r| &r["axis"])
        .chain(list("groups").map(|g| &g["viewDirection"]))
    {
        let axis = <[f64; 3]>::deserialize(value)
            .map_err(|_| RenderError::Protocol("装配图缺少轴线".into()))?;
        let norm = along(axis, axis).sqrt();
        if !norm.is_finite() || norm == 0. {
            return Err(RenderError::Protocol("装配图轴线无效".into()));
        }
        let sign = axis.iter().find(|v| v.abs() > 1e-6 * norm).copied();
        let axis = axis.map(|v| v / norm * sign.unwrap_or(1.).signum());
        match found.iter_mut().find(|(a, _)| along(*a, axis) > 1. - 1e-6) {
            Some(entry) => entry.1 += 1,
            None => found.push((axis, 1)),
        }
    }
    found.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let skipped = found.len().saturating_sub(MAX_AXES);
    Ok((
        found.into_iter().take(MAX_AXES).map(|(a, _)| a).collect(),
        skipped,
    ))
}

fn scan(renderer: &mut Renderer, graph: &Value) -> Result<Scan, RenderError> {
    let (axes, skipped_axes) = axes(graph)?;
    if axes.is_empty() {
        return Err(RenderError::Invalid(
            "装配图没有可用的孔轴或装配组轴线，不能确定检查方向".into(),
        ));
    }
    let mut index = HashMap::new();
    for (g, group) in graph["groups"].as_array().into_iter().flatten().enumerate() {
        for path in group["members"].as_array().into_iter().flatten() {
            if let Some(path) = path.as_str() {
                index.insert(path.to_owned(), Item::Fastener(g));
            }
        }
    }
    let eligible: BTreeSet<_> = graph["eligibleParts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut loose = 0;
    let scene = renderer.scene_bodies()?;
    let mut parts = Vec::new();
    for (path, name) in scene.components() {
        if index.contains_key(path) || scene.direct_bodies(path).next().is_none() {
            continue;
        }
        if !eligible.contains(path) {
            index.insert(path.to_owned(), Item::Loose(loose));
            loose += 1;
            continue;
        }
        let bounds = renderer.access_bounds(path)?;
        parts.push(Part {
            path: path.to_owned(),
            name: name.to_owned(),
            min: bounds.min,
            max: bounds.max,
        });
    }
    if parts.len() < 2 {
        return Err(RenderError::Invalid(
            "除紧固件外不足两个带实体的实例，无需求解装配顺序".into(),
        ));
    }
    for (i, part) in parts.iter().enumerate() {
        index.insert(part.path.clone(), Item::Part(i));
    }
    let mut result = Scan {
        inspection: graph["inspectionId"].clone(),
        relations: Relations::new(parts.len(), axes.len()),
        parts,
        axes,
        skipped_axes,
        loose,
        rays: 0,
        warnings: 0,
        unmapped: 0,
        pairs: 0,
        steps: Vec::new(),
        joints: Vec::new(),
        joint_groups: Vec::new(),
    };
    let mut frames = Vec::new();
    for (k, &axis) in result.axes.clone().iter().enumerate() {
        let frame = Frame::new(k, axis, &result.parts);
        trace(renderer, &mut result, &index, &frame)?;
        frames.push(frame);
    }
    (result.joints, result.joint_groups) = joints(graph, &result.parts)?;
    refine(renderer, &mut result, &index, &scene, &frames)?;
    Ok(result)
}

/// 装配组的宿主与遮挡件。宿主都不参与求解的组不约束顺序。
fn joints(graph: &Value, parts: &[Part]) -> Result<(Vec<Joint>, Vec<usize>), RenderError> {
    let part_of: HashMap<_, _> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| (p.path.as_str(), i))
        .collect();
    let mut covers = BTreeMap::<u64, BTreeSet<usize>>::new();
    for edge in graph["edges"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["relation"] == "tightenBeforeInstall")
    {
        let (Some(id), Some(after)) = (edge["groupId"].as_u64(), edge["after"].as_str()) else {
            return Err(RenderError::Protocol("装配图遮挡关系缺少组号或实例".into()));
        };
        if let Some(&i) = part_of.get(after) {
            covers.entry(id).or_default().insert(i);
        }
    }
    let mut joints = Vec::new();
    let mut groups = Vec::new();
    for (g, group) in graph["groups"].as_array().into_iter().flatten().enumerate() {
        let hosts: BTreeSet<_> = group["hosts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| part_of.get(p.as_str()?).copied())
            .collect();
        if hosts.is_empty() {
            continue;
        }
        let id = group["groupId"]
            .as_u64()
            .ok_or_else(|| RenderError::Protocol("装配图缺少组号".into()))?;
        joints.push(Joint {
            hosts,
            covers: covers.remove(&id).unwrap_or_default(),
        });
        groups.push(g);
    }
    Ok((joints, groups))
}

impl Scan {
    /// 该方向上未归组的实例，以及没有宿主零件或有宿主未取到检查线的紧固组，不参与求解。
    fn unplaced(&self, d: usize, part: usize) -> usize {
        let solved = |g: &usize| {
            let joint = self.joint_groups.iter().position(|known| known == g);
            joint.is_some_and(|j| {
                let mut hosts = self.joints[j].hosts.iter();
                hosts.all(|&n| self.relations.lines.iter().any(|l| l[n] > 0))
            })
        };
        let groups = &self.relations.fastened[d][part];
        self.relations.loose[d][part].len() + groups.iter().filter(|g| !solved(g)).count()
    }

    fn problem(&self) -> Problem {
        let relations = &self.relations;
        let joint_of: HashMap<_, _> = self
            .joint_groups
            .iter()
            .enumerate()
            .map(|(j, &g)| (g, j))
            .collect();
        Problem {
            size: self
                .parts
                .iter()
                .map(|p| (0..3).map(|i| p.max[i] - p.min[i]).product())
                .collect(),
            blockers: relations.blockers.clone(),
            observed: (0..relations.blockers.len())
                .map(|d| relations.lines[d / 2].iter().map(|n| *n > 0).collect())
                .collect(),
            unplaced: (0..relations.blockers.len())
                .map(|d| (0..self.parts.len()).map(|n| self.unplaced(d, n)).collect())
                .collect(),
            joints: self.joints.clone(),
            fastened: relations
                .fastened
                .iter()
                .map(|parts| {
                    parts
                        .iter()
                        .map(|gs| gs.iter().filter_map(|g| joint_of.get(g).copied()).collect())
                        .collect()
                })
                .collect(),
        }
    }
}

/// 一条轴的投影坐标系，及各零件世界盒在其中的范围。
struct Frame {
    k: usize,
    axis: [f64; 3],
    across: [[f64; 3]; 2],
    areas: Vec<[[f64; 2]; 2]>,
    along: Vec<[f64; 2]>,
}

impl Frame {
    fn new(k: usize, axis: [f64; 3], parts: &[Part]) -> Self {
        // 斜轴时世界盒的投影偏大，只影响取线范围。
        let extent = |part: &Part, direction: [f64; 3]| {
            (0..3).fold([0., 0.], |[lo, hi]: [f64; 2], i| {
                let (a, b) = (direction[i] * part.min[i], direction[i] * part.max[i]);
                [lo + a.min(b), hi + a.max(b)]
            })
        };
        let across = sop_render::view_axes(axis);
        Self {
            k,
            axis,
            across,
            areas: parts.iter().map(|p| across.map(|d| extent(p, d))).collect(),
            along: parts.iter().map(|p| extent(p, axis)).collect(),
        }
    }

    /// `b` 有一部分在 `a` 的退出一侧时，两件投影的重叠区。
    fn shared(&self, a: usize, b: usize, forward: bool) -> Option<[[f64; 2]; 2]> {
        let ahead = if forward {
            self.along[b][1] > self.along[a][0] + TOUCH_MM
        } else {
            self.along[b][0] < self.along[a][1] - TOUCH_MM
        };
        let area = [0, 1].map(|i| {
            let ([a0, a1], [b0, b1]) = (self.areas[a][i], self.areas[b][i]);
            [a0.max(b0), a1.min(b1)]
        });
        (ahead && area.iter().all(|[lo, hi]| hi - lo > TOUCH_MM)).then_some(area)
    }
}

/// 区域内第 `n` 个取线位置。二维低差异序列，避开正中的孔和轴心。
fn sample(area: [[f64; 2]; 2], n: usize) -> [f64; 2] {
    let at = |[a, b]: [f64; 2], step: f64| a + (0.5 + n as f64 * step).fract() * (b - a);
    [
        at(area[0], 0.754_877_666_246_692_7),
        at(area[1], 0.569_840_290_998_053_2),
    ]
}

/// 先查投影小的零件，经过大件的线随之计入大件。
fn trace(
    renderer: &mut Renderer,
    scan: &mut Scan,
    index: &HashMap<String, Item>,
    frame: &Frame,
) -> Result<(), RenderError> {
    let size = |i: usize| -> f64 { frame.areas[i].iter().map(|[lo, hi]| hi - lo).product() };
    let mut queue: Vec<_> = (0..frame.areas.len()).collect();
    queue.sort_by(|&a, &b| size(a).total_cmp(&size(b)));
    let mut tries = vec![0; queue.len()];
    loop {
        let mut points = Vec::new();
        for &i in &queue {
            if points.len() >= BATCH {
                break;
            }
            if scan.relations.lines[frame.k][i] < OWN_LINES && tries[i] < MAX_TRIES {
                tries[i] += 1;
                points.push(sample(frame.areas[i], tries[i]));
            }
        }
        if points.is_empty() {
            return Ok(());
        }
        cast(renderer, scan, index, frame, &points, None)?;
    }
}

/// 整机取线会漏掉很小的阻挡。对求出的每一步，在移出件与在位件的投影重叠区补线，
/// 有新阻挡就重新求解，直到所用的零件对都查过。
fn refine(
    renderer: &mut Renderer,
    scan: &mut Scan,
    index: &HashMap<String, Item>,
    scene: &sop_render::SceneBodies,
    frames: &[Frame],
) -> Result<(), RenderError> {
    let mut checked = BTreeSet::new();
    loop {
        scan.steps = solve::solve(scan.problem());
        let mut pending = Vec::new();
        let mut present = BTreeMap::<usize, BTreeSet<usize>>::new();
        for step in &scan.steps {
            let present = present.entry(step.assembly).or_default();
            match &step.action {
                Action::Base(n) => {
                    present.insert(*n);
                }
                Action::Locked(parts) => present.extend(parts),
                Action::Tighten(_) | Action::Prefit(_) | Action::Unsampled(_) => (),
                Action::Place { parts, exit, .. } => {
                    let frame = &frames[exit / 2];
                    for &a in parts {
                        for &b in present.iter() {
                            if let Some(area) = frame.shared(a, b, exit.is_multiple_of(2))
                                && checked.insert((frame.k, a.min(b), a.max(b)))
                            {
                                pending.push((frame, a, b, area));
                            }
                        }
                    }
                    present.extend(parts);
                }
            }
        }
        if pending.is_empty() {
            scan.pairs = checked.len();
            return Ok(());
        }
        for (frame, a, b, area) in pending {
            // 整机线多挤在小件的位置上，不能抵作这一对的均匀取线。
            let points: Vec<_> = (1..=PAIR_LINES).map(|n| sample(area, n)).collect();
            let bodies: Vec<_> = [a, b]
                .iter()
                .flat_map(|&n| scene.direct_bodies(&scan.parts[n].path))
                .collect();
            for points in points.chunks(BATCH) {
                cast(renderer, scan, index, frame, points, Some(&bodies))?;
            }
        }
    }
}

/// 检查线从整机外贯穿到另一侧，正反各取一次最近表面。同一条线供命中的所有零件共用。
fn cast(
    renderer: &mut Renderer,
    scan: &mut Scan,
    index: &HashMap<String, Item>,
    frame: &Frame,
    points: &[[f64; 2]],
    bodies: Option<&[&str]>,
) -> Result<(), RenderError> {
    let [lo, hi] = frame
        .along
        .iter()
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[a, b], [c, d]| {
            [a.min(*c), b.max(*d)]
        });
    let (axis, [e, f]) = (frame.axis, frame.across);
    // 起点留出一倍总长，不落在伸出零件外的紧固件内部。
    let margin = hi - lo + 1.;
    let probes: Vec<_> = points
        .iter()
        .flat_map(|[u, v]| {
            let point = |t: f64| [0, 1, 2].map(|j| e[j] * u + f[j] * v + axis[j] * t);
            [
                (point(lo - margin), axis),
                (point(hi + margin), axis.map(|x| -x)),
            ]
        })
        .collect();
    let (hits, warnings) = match bodies {
        Some(bodies) => renderer.body_rays(&probes, bodies)?,
        None => renderer.interface_rays(&probes)?,
    };
    scan.rays += probes.len();
    scan.warnings += warnings;
    for pair in hits.chunks(2) {
        let mut spans = BTreeMap::<&str, [f64; 2]>::new();
        for hit in pair.iter().flatten() {
            let Some(path) = hit.occurrence.as_deref() else {
                scan.unmapped += 1;
                continue;
            };
            let t = along(hit.point, axis);
            let span = spans.entry(path).or_insert([t, t]);
            *span = [span[0].min(t), span[1].max(t)];
        }
        let spans: Vec<_> = spans
            .into_iter()
            .filter_map(|(path, span)| Some((*index.get(path)?, span)))
            .collect();
        scan.relations.add(frame.k, &spans, bodies.is_none());
    }
    Ok(())
}

pub(super) struct Report {
    pub id: String,
    pub rows: Vec<Value>,
    pub summary: Value,
}

/// 几何顺序不随登记变化，这里按当前工序登记核对先后并列出证据。
pub(super) fn report(scan: &Scan, checked: &graph::Checked) -> ApiResult<Report> {
    if scan.inspection != checked.graph["inspectionId"] {
        return Err(ApiError::bad_request(
            "装配图已重查，请重新调用 cad_assembly_sequence",
        ));
    }
    let groups: Vec<_> = checked.graph["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    let joint_groups: Vec<_> = scan
        .joint_groups
        .iter()
        .map(|&g| groups.get(g).copied())
        .collect::<Option<_>>()
        .ok_or_else(|| ApiError::internal("装配组与几何依据不对应"))?;
    let (steps, relations) = (&scan.steps, &scan.relations);
    let paths = |set: &mut dyn Iterator<Item = usize>| -> Vec<&str> {
        set.map(|i| scan.parts[i].path.as_str()).collect()
    };
    let exit = |d: usize| scan.axes[d / 2].map(|v| if d.is_multiple_of(2) { v } else { -v });
    let registrations = &checked.route.registrations;
    let mut rows = Vec::new();
    let mut counts = BTreeMap::<&str, usize>::new();
    let mut statuses = BTreeMap::<&str, usize>::new();
    let mut locked_parts = 0;
    let mut largest_locked = 0;
    let mut unchecked_access = 0;
    let mut unsampled = 0;
    let mut covered = 0;
    for (i, step) in steps.iter().enumerate() {
        let mut row = json!({"kind":"sequenceStep","step":i+1,"assembly":step.assembly,"mustPrecede":paths(&mut step.later.iter().copied())});
        let (kind, members) = match &step.action {
            Action::Base(n) => ("base", vec![*n]),
            Action::Locked(parts) => {
                locked_parts += parts.len();
                largest_locked = largest_locked.max(parts.len());
                ("locked", parts.clone())
            }
            Action::Place {
                parts,
                exit: d,
                free,
            } => {
                row["insertionDirection"] = json!(exit(*d).map(|v| if v == 0. { 0. } else { -v }));
                row["openDirections"] = json!(free);
                row["unplacedBlockers"] =
                    json!(parts.iter().map(|&p| scan.unplaced(*d, p)).sum::<usize>());
                row["ownLines"] = json!(parts.iter().map(|&p| relations.lines[d / 2][p]).min());
                let mut issues = Vec::new();
                for &a in parts {
                    for &b in step.later.intersection(&relations.blockers[*d][a]) {
                        let (a, b) = (&scan.parts[a].path, &scan.parts[b].path);
                        let status = order(registrations.get(a), registrations.get(b));
                        *statuses.entry(status).or_default() += 1;
                        if matches!(status, "inverted" | "conflict") {
                            issues.push(json!({"before":a,"after":b,"routeStatus":status}));
                        }
                    }
                }
                row["routeIssueCount"] = json!(issues.len());
                issues.truncate(LISTED);
                row["routeIssues"] = json!(issues);
                (
                    if parts.len() > 1 {
                        "placeAssembly"
                    } else {
                        "place"
                    },
                    parts.clone(),
                )
            }
            Action::Unsampled(parts) => {
                unsampled = parts.len();
                ("unsampled", parts.clone())
            }
            Action::Tighten(j) | Action::Prefit(j) => {
                let group = joint_groups[*j];
                unchecked_access += usize::from(group["access"] != "axisOnly");
                for key in [
                    "groupId",
                    "basis",
                    "memberCount",
                    "target",
                    "access",
                    "warnings",
                ] {
                    row[key] = group[key].clone();
                }
                let kind = if matches!(step.action, Action::Prefit(_)) {
                    "prefit"
                } else if group["basis"] == "accessoryOnly" {
                    "fitAccessory"
                } else {
                    "fasten"
                };
                (kind, scan.joints[*j].hosts.iter().copied().collect())
            }
        };
        *counts.entry(kind).or_default() += 1;
        row["action"] = json!(kind);
        if !step.hidden.is_empty() {
            row["coveredBy"] = json!(paths(&mut step.hidden.iter().copied()));
            covered += usize::from(kind != "prefit");
        }
        if let Some(inner) = step.inner {
            row["subassembly"] = json!(inner);
        }
        row["names"] = json!(
            members
                .iter()
                .map(|&n| &scan.parts[n].name)
                .collect::<BTreeSet<_>>()
        );
        if matches!(kind, "base" | "place" | "locked" | "unsampled") {
            let mut operations = BTreeMap::new();
            for &n in &members {
                if let Some(Registration::At { position, .. }) =
                    registrations.get(&scan.parts[n].path)
                {
                    operations.insert(&scan.parts[n].path, &checked.route.operations[*position].id);
                }
            }
            row["registeredOperations"] = json!(operations);
        }
        row["parts"] = json!(paths(&mut members.into_iter()));
        rows.push(row);
    }
    for (&(a, b), depth) in &relations.overlaps {
        rows.push(json!({"kind":"sequenceOverlap","a":scan.parts[a].path,"b":scan.parts[b].path,"names":[scan.parts[a].name,scan.parts[b].name],"depthMm":depth}));
    }
    let mut enclosed = 0;
    let mut sparse = 0;
    for (n, part) in scan.parts.iter().enumerate() {
        let mut open = 0;
        let mut directions = Vec::new();
        for d in 0..relations.blockers.len() {
            let lines = relations.lines[d / 2][n];
            let blockers = &relations.blockers[d][n];
            let fasteners = &relations.fastened[d][n];
            let loose = &relations.loose[d][n];
            let status = if !blockers.is_empty() || !fasteners.is_empty() || !loose.is_empty() {
                "blocked"
            } else if lines == 0 {
                "notSampled"
            } else {
                open += 1;
                "noBlockObserved"
            };
            let ids: Vec<_> = fasteners
                .iter()
                .take(LISTED)
                .map(|&g| &groups[g]["groupId"])
                .collect();
            directions.push(json!({"exitDirection":exit(d),"status":status,"lines":lines,"blockerCount":blockers.len(),"blockers":paths(&mut blockers.iter().copied().take(LISTED)),"fastenerGroupCount":fasteners.len(),"fastenerGroups":ids,"unassignedCount":loose.len()}));
        }
        enclosed += usize::from(open == 0);
        sparse += usize::from(relations.lines.iter().any(|l| l[n] < OWN_LINES));
        rows.push(json!({"kind":"partPath","occurrence":part.path,"name":part.name,"openDirections":open,"directions":directions}));
    }
    let summary = json!({"parts":scan.parts.len(),"axes":scan.axes,"skippedAxes":scan.skipped_axes,"rays":scan.rays,"kernelWarnings":scan.warnings,"unmappedHits":scan.unmapped,"partsBelowLineTarget":sparse,"partsWithoutOpenDirection":enclosed,"steps":steps.len(),"actions":counts,"lockedParts":locked_parts,"unsampledParts":unsampled,"largestLockedSet":largest_locked,"shallowOverlaps":relations.overlaps.len(),"pairsRechecked":scan.pairs,"groupsWithoutHostPart":groups.len()-joint_groups.len(),"fastenStepsWithoutAccessCheck":unchecked_access,"fastenStepsCovered":covered,"unassignedInstances":scan.loose,"routeStatus":statuses});
    let digest = serde_json::to_vec(&(&checked.id, &summary, &rows))
        .map_err(|_| ApiError::internal("不能标识装配顺序"))?;
    Ok(Report {
        id: sop_store::sha256_hex(&digest),
        rows,
        summary,
    })
}

pub(super) fn execute(
    app: AppState,
    ctx: Ctx,
    seat: ToolCaller,
    q: Query,
    ready: oneshot::Sender<()>,
    signals: CallSignals,
) -> ApiResult<Output> {
    let mut slot = app
        .render_session
        .session
        .try_lock()
        .map_err(|_| ApiError::bad_request("SolidCraft 正忙，请在当前检查结束后核对"))?;
    let session = slot
        .as_mut()
        .filter(|s| !s.renderer.is_broken())
        .ok_or_else(graph::stale)?;
    let page = graph::with_parts(&ctx, session.assembly_graph.as_ref())?;
    let current = || graph::current(&app, &ctx, &session.sha256, page, &q.graph_id);
    let known = session
        .assembly_sequence
        .as_ref()
        .is_some_and(|s| s.inspection == page.meta["inspectionId"]);
    let mut ready = Some(ready);
    if known && let Some(ready) = ready.take() {
        let _ = ready.send(());
    }
    let mut checked = current()?;
    if !known {
        let cancelled = watch_call(&app, &ctx, seat, signals);
        let stop = Arc::clone(&cancelled);
        let found = session
            .renderer
            .with_cancellation(move || stop(), |renderer| scan(renderer, &page.meta))
            .map_err(engine_error)?;
        checked = current()?;
        if cancelled() {
            return Err(ApiError::bad_request("装配顺序求解已取消，未保存结果"));
        }
        session.assembly_sequence = Some(found);
        if let Some(ready) = ready.take() {
            let _ = ready.send(());
        }
    }
    let scan = session
        .assembly_sequence
        .as_ref()
        .ok_or_else(|| ApiError::internal("缺少装配顺序的几何依据"))?;
    let Report { id, rows, summary } = report(scan, &checked)?;
    let mut page = chunk(rows, q.offset);
    page["kind"] = json!("assemblySequence");
    page["draft"] = json!(true);
    page["sequenceId"] = json!(id);
    page["graphId"] = json!(q.graph_id);
    page["stepSha256"] = json!(session.sha256);
    page["summary"] = summary;
    page["note"] = json!(
        "按最终位置反向逐件直线移出求得，是几何候选顺序，不是工序。阻挡有同线实体见证；noBlockObserved 只表示所取检查线未见阻挡，不证明能通过，也不含斜向、转动和柔性装入。mustPrecede 只在所选装入方向下成立。access 不是 axisOnly 的紧固步骤未查杆头通道，其时点只按宿主就位推得。prefit 以外的步骤带 coveredBy 时，按所列时点够不着紧固件。unsampled 不判断先后。locked 须人工定拆解方式，不得按清单顺序当成先后。同一 sequenceId 才能合并各页。"
    );
    Ok(Output::json(page))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shallow_overlap_blocks_one_side_but_enclosure_blocks_both() {
        let mut r = Relations::new(3, 1);
        r.add(
            0,
            &[
                (Item::Part(0), [0., 5.]),
                (Item::Part(1), [4.7, 9.]),
                (Item::Part(2), [6., 6.2]),
                (Item::Fastener(7), [9., 12.]),
            ],
            true,
        );
        r.add(0, &[(Item::Part(0), [0., 5.])], false);
        assert_eq!(r.blockers[0][0], BTreeSet::from([1, 2]));
        assert!(r.blockers[1][0].is_empty());
        assert_eq!(r.blockers[1][1], BTreeSet::from([0, 2]));
        // 薄件在另一件的首末表面之间，两侧都被挡住。
        assert_eq!(r.blockers[0][2], BTreeSet::from([1]));
        assert_eq!(r.blockers[1][2], BTreeSet::from([0, 1]));
        assert_eq!(r.fastened[0][1], BTreeSet::from([7]));
        assert!(r.fastened[1][1].is_empty());
        assert_eq!(r.overlaps.len(), 1);
        assert!((r.overlaps[&(0, 1)] - 0.3).abs() < 1e-9);
        assert_eq!(r.lines[0], [1, 1, 1]);
    }

    #[test]
    fn fasteners_left_out_of_the_solve_count_as_unplaced_blockers() {
        // 组 0 的宿主都有检查线，组 1 的宿主 2 没有，组 2 没有宿主零件。
        let mut relations = Relations::new(3, 1);
        relations.lines[0] = vec![1, 1, 0];
        relations.fastened[0][0] = BTreeSet::from([0, 1, 2]);
        let joint = |hosts: [usize; 2]| Joint {
            hosts: BTreeSet::from(hosts),
            covers: BTreeSet::new(),
        };
        let scan = Scan {
            inspection: Value::Null,
            parts: Vec::new(),
            axes: Vec::new(),
            skipped_axes: 0,
            loose: 0,
            relations,
            rays: 0,
            warnings: 0,
            unmapped: 0,
            pairs: 0,
            steps: Vec::new(),
            joints: vec![joint([0, 1]), joint([1, 2])],
            joint_groups: vec![0, 1],
        };
        assert_eq!(scan.unplaced(0, 0), 2);
    }
}
