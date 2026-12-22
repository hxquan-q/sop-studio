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
/// 两条线在两个方向上的间距都不到零件外形的这一比例时，只算一条。
const SPACING: f64 = 0.05;
/// 求出的每一步，移出件与仍在位的件在投影重叠区内至少要有的检查线数。
const PAIR_LINES: usize = 24;
/// 一批的正反射线须在单次检查时限内完成。
const BATCH: usize = 16;
const MAX_AXES: usize = 3;
const TOUCH_MM: f64 = 0.001;
/// 不超过此深度的原位重叠多来自压缩件和简化建模。按两件的相对位置定阻挡侧，另列待核。
const SHALLOW_MM: f64 = 0.5;
/// 阻挡带不宽于此值时多为过盈或擦边。其他办法都拆不开时才越过，另列待核。
const NARROW_MM: f64 = 0.2;
/// 量阻挡带宽度时，检查线周围取的方向数，及每个方向上边界的二分次数。
const BEARINGS: usize = 16;
const HALVINGS: usize = 5;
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
    /// `axes` 末尾为拆不开或要越过窄接触的零件补查的正交轴数。
    added_axes: usize,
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

/// 一条检查线上各实例首末表面沿轴的位置。
type Line = Vec<(Item, [f64; 2])>;

/// `(k, a, b)`：沿第 k 条轴，`b` 挡住 `a` 的正向退出，也就是 `a` 挡住 `b` 的反向退出。
type Side = (usize, usize, usize);

/// 一处阻挡：检查线位置，及两件首末表面沿轴的位置。
type Witness = ([f64; 2], [[f64; 2]; 2]);

fn side(d: usize, a: usize, b: usize) -> Side {
    if d.is_multiple_of(2) {
        (d / 2, a, b)
    } else {
        (d / 2, b, a)
    }
}

/// 同一条线上 `b` 是否挡住 `a` 的正向和反向退出。浅重叠只挡一侧。
fn blocks(a: [f64; 2], b: [f64; 2]) -> [bool; 2] {
    let depth = a[1].min(b[1]) - a[0].max(b[0]);
    let above = b[0] > a[0] && b[1] > a[1];
    let below = b[0] < a[0] && b[1] < a[1];
    let apart = depth <= SHALLOW_MM && (above || below);
    [!apart || above, !apart || below]
}

/// 方向编号 `2k` 沿第 k 条轴的正向退出，`2k + 1` 沿反向。
struct Relations {
    blockers: Vec<Vec<BTreeSet<usize>>>,
    fastened: Vec<Vec<BTreeSet<usize>>>,
    loose: Vec<Vec<BTreeSet<usize>>>,
    /// 各轴上命中每件、彼此分开的整机线位置。
    lines: Vec<Vec<Vec<[f64; 2]>>>,
    /// 各轴上按目标数取线的零件。补查的轴只取需要的零件，其余零件不据此移出。
    sampled: Vec<BTreeSet<usize>>,
    /// 各轴上每件已试到的取线序号。再次取线时接着试。
    tries: Vec<Vec<usize>>,
    /// 各轴上已取过整机线的位置，不重复取。
    taken: Vec<Vec<[f64; 2]>>,
    overlaps: BTreeMap<(usize, usize), f64>,
    /// 见到阻挡、还没量过宽度的检查线。
    witnesses: BTreeMap<Side, Vec<Witness>>,
    /// 量过的阻挡带宽度上限。`None` 表示不是窄接触。
    widths: BTreeMap<Side, Option<f64>>,
}

impl Relations {
    fn new(parts: usize, axes: usize) -> Self {
        Self {
            blockers: vec![vec![BTreeSet::new(); parts]; 2 * axes],
            fastened: vec![vec![BTreeSet::new(); parts]; 2 * axes],
            loose: vec![vec![BTreeSet::new(); parts]; 2 * axes],
            lines: vec![vec![Vec::new(); parts]; axes],
            sampled: vec![(0..parts).collect(); axes],
            tries: vec![vec![0; parts]; axes],
            taken: vec![Vec::new(); axes],
            overlaps: BTreeMap::new(),
            witnesses: BTreeMap::new(),
            widths: BTreeMap::new(),
        }
    }

    fn add_axis(&mut self, parts: usize, sampled: BTreeSet<usize>) {
        for sets in [&mut self.blockers, &mut self.fastened, &mut self.loose] {
            sets.extend(vec![vec![BTreeSet::new(); parts]; 2]);
        }
        self.lines.push(vec![Vec::new(); parts]);
        self.sampled.push(sampled);
        self.tries.push(vec![0; parts]);
        self.taken.push(Vec::new());
    }

    /// 沿第 `k` 条轴命中该零件的线数。没有按目标数取线的零件不作依据，记为 0。
    fn seen(&self, k: usize, part: usize) -> usize {
        if self.sampled[k].contains(&part) {
            self.lines[k][part].len()
        } else {
            0
        }
    }

    /// 下一批取线位置，先查投影小的零件。都取够或试满后为空。
    fn next_points(&mut self, frame: &Frame) -> Vec<[f64; 2]> {
        let k = frame.k;
        let size = |i: usize| -> f64 { frame.areas[i].iter().map(|[lo, hi]| hi - lo).product() };
        let mut queue: Vec<_> = self.sampled[k]
            .iter()
            .copied()
            .filter(|&i| self.lines[k][i].len() < OWN_LINES && self.tries[k][i] < MAX_TRIES)
            .collect();
        queue.sort_by(|&a, &b| size(a).total_cmp(&size(b)));
        let mut points = Vec::new();
        for i in queue {
            if points.len() >= BATCH {
                break;
            }
            while self.tries[k][i] < MAX_TRIES {
                let at = sample(frame.areas[i], self.tries[k][i] + 1);
                let same = |other: &[f64; 2]| (0..2).all(|n| (at[n] - other[n]).abs() <= TOUCH_MM);
                let known = self.taken[k].iter().any(same);
                // 离同批的线太近时留到下一批：那条线可能从这一件的中空处穿过。
                if !known && frame.crowded(i, at, &points) {
                    break;
                }
                self.tries[k][i] += 1;
                if !known && !frame.crowded(i, at, &self.lines[k][i]) {
                    self.taken[k].push(at);
                    points.push(at);
                    break;
                }
            }
        }
        points
    }

    /// 已确认的窄接触。后来又见到、还没量过的阻挡不算。
    fn contacts(&self) -> impl Iterator<Item = (Side, f64)> {
        self.widths
            .iter()
            .filter(|(side, _)| !self.witnesses.contains_key(side))
            .filter_map(|(&side, width)| Some((side, (*width)?)))
    }

    /// 把一条整机线计入命中的零件。离已计入的线太近时，对该件不算新的依据。
    fn count(&mut self, frame: &Frame, at: [f64; 2], spans: &[(Item, [f64; 2])]) {
        for (item, _) in spans {
            if let Item::Part(p) = *item {
                let lines = &mut self.lines[frame.k][p];
                if !frame.crowded(p, at, lines) {
                    lines.push(at);
                }
            }
        }
    }

    /// `spans` 是一条线上各实例首末表面沿轴的位置。
    fn add(&mut self, axis: usize, at: [f64; 2], spans: &[(Item, [f64; 2])]) {
        for (i, &(item, a)) in spans.iter().enumerate() {
            let Item::Part(p) = item else { continue };
            for (j, &(other, b)) in spans.iter().enumerate() {
                if i == j {
                    continue;
                }
                let hit = blocks(a, b);
                for d in [0, 1].into_iter().filter(|&d| hit[d]) {
                    match other {
                        Item::Part(q) => self.blockers[2 * axis + d][p].insert(q),
                        Item::Fastener(g) => self.fastened[2 * axis + d][p].insert(g),
                        Item::Loose(n) => self.loose[2 * axis + d][p].insert(n),
                    };
                }
                let Item::Part(q) = other else { continue };
                if hit[0] && self.widths.get(&(axis, p, q)) != Some(&None) {
                    self.witnesses
                        .entry((axis, p, q))
                        .or_default()
                        .push((at, [a, b]));
                }
                let depth = a[1].min(b[1]) - a[0].max(b[0]);
                if p < q && hit[0] != hit[1] && depth > TOUCH_MM {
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

/// 单位方向，首个非零分量取正。
fn unit(axis: [f64; 3]) -> Option<[f64; 3]> {
    let norm = along(axis, axis).sqrt();
    if !norm.is_finite() || norm == 0. {
        return None;
    }
    let sign = axis.iter().find(|v| v.abs() > 1e-6 * norm)?.signum();
    Some(axis.map(|v| v / norm * sign + 0.))
}

/// 与已查各轴都垂直的一条轴。
fn perpendicular(axes: &[[f64; 3]]) -> Option<[f64; 3]> {
    match *axes {
        [a] => unit(sop_render::view_axes(a)[0]),
        [a, b] => unit([
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]),
        _ => None,
    }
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
        let axis = unit(axis).ok_or_else(|| RenderError::Protocol("装配图轴线无效".into()))?;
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
        added_axes: 0,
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
    refine(renderer, &mut result, &index, &scene, frames)?;
    // 只留量全了的窄接触。
    let unmeasured = std::mem::take(&mut result.relations.witnesses);
    result
        .relations
        .widths
        .retain(|side, _| !unmeasured.contains_key(side));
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
                hosts.all(|&n| (0..self.axes.len()).any(|k| self.relations.seen(k, n) > 0))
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
            // 没量过的先当作可以越过，用到时再量。
            contacts: (0..relations.blockers.len())
                .map(|d| {
                    let narrow = |a, b| relations.widths.get(&side(d, a, b)) != Some(&None);
                    let parts = relations.blockers[d].iter().enumerate();
                    parts
                        .map(|(a, set)| set.iter().copied().filter(|&b| narrow(a, b)).collect())
                        .collect()
                })
                .collect(),
            observed: (0..relations.blockers.len())
                .map(|d| {
                    let parts = 0..self.parts.len();
                    parts.map(|n| relations.seen(d / 2, n) > 0).collect()
                })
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

    /// 就零件 `n` 的外形而言，`at` 离 `others` 中的某条线太近。
    fn crowded(&self, n: usize, at: [f64; 2], others: &[[f64; 2]]) -> bool {
        let gap = self.areas[n].map(|[lo, hi]| (SPACING * (hi - lo)).max(TOUCH_MM));
        others
            .iter()
            .any(|other| (0..2).all(|i| (at[i] - other[i]).abs() <= gap[i]))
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
    loop {
        let points = scan.relations.next_points(frame);
        if points.is_empty() {
            return Ok(());
        }
        cast(renderer, scan, index, frame, &points, None)?;
    }
}

/// 整机取线会漏掉很小的阻挡。对求出的每一步，在移出件与在位件的投影重叠区补线，
/// 有新阻挡就重新求解，直到所用的零件对都查过。要越过的阻挡先量宽度，不窄就换一种拆法。
/// 仍拆不开或要越过窄接触的零件，再查一条与已查各轴垂直的轴。
fn refine(
    renderer: &mut Renderer,
    scan: &mut Scan,
    index: &HashMap<String, Item>,
    scene: &sop_render::SceneBodies,
    mut frames: Vec<Frame>,
) -> Result<(), RenderError> {
    let mut checked = BTreeSet::new();
    loop {
        scan.steps = solve::solve(scan.problem());
        let mut crossed = BTreeSet::new();
        for step in &scan.steps {
            let Action::Place { parts, exit, .. } = &step.action else {
                continue;
            };
            for &a in parts {
                for &b in step
                    .crossed
                    .intersection(&scan.relations.blockers[*exit][a])
                {
                    crossed.insert(side(*exit, a, b));
                }
            }
        }
        crossed.retain(|side| scan.relations.witnesses.contains_key(side));
        if !crossed.is_empty() {
            for side in crossed {
                measure(renderer, scan, index, scene, &frames[side.0], side)?;
            }
            continue;
        }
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
            let stuck = stuck(&scan.steps);
            // 顺序变化后新出现的零件，先在已补查的轴上取线。
            let missed = (scan.axes.len() - scan.added_axes..scan.axes.len())
                .find(|&k| !stuck.is_subset(&scan.relations.sampled[k]));
            if let Some(k) = missed {
                scan.relations.sampled[k].extend(stuck);
                trace(renderer, scan, index, &frames[k])?;
                continue;
            }
            let axis = perpendicular(&scan.axes).filter(|_| !stuck.is_empty());
            let Some(axis) = axis else { return Ok(()) };
            let frame = Frame::new(scan.axes.len(), axis, &scan.parts);
            scan.axes.push(axis);
            scan.added_axes += 1;
            scan.relations.add_axis(scan.parts.len(), stuck);
            trace(renderer, scan, index, &frame)?;
            frames.push(frame);
            continue;
        }
        for (frame, a, b, area) in pending {
            // 整机线多挤在小件的位置上，不能抵作这一对的均匀取线。
            let points: Vec<_> = (1..=PAIR_LINES).map(|n| sample(area, n)).collect();
            let bodies = pair_bodies(scene, &scan.parts, a, b);
            for points in points.chunks(BATCH) {
                cast(renderer, scan, index, frame, points, Some(&bodies))?;
            }
        }
    }
}

/// 拆不开的零件，以及要越过窄接触才能装入的零件和被越过的在位件。
fn stuck(steps: &[Step]) -> BTreeSet<usize> {
    let mut found = BTreeSet::new();
    for step in steps {
        match &step.action {
            Action::Locked(parts) => found.extend(parts),
            Action::Place { parts, .. } if !step.crossed.is_empty() => {
                found.extend(parts.iter().chain(&step.crossed));
            }
            _ => (),
        }
    }
    found
}

fn pair_bodies<'a>(
    scene: &'a sop_render::SceneBodies,
    parts: &[Part],
    a: usize,
    b: usize,
) -> Vec<&'a str> {
    [a, b]
        .iter()
        .flat_map(|&n| scene.direct_bodies(&parts[n].path))
        .collect()
}

/// 量这一侧各条未量过的检查线，有一处不窄就不算窄接触。
fn measure(
    renderer: &mut Renderer,
    scan: &mut Scan,
    index: &HashMap<String, Item>,
    scene: &sop_render::SceneBodies,
    frame: &Frame,
    side: Side,
) -> Result<(), RenderError> {
    let (_, a, b) = side;
    let bodies = pair_bodies(scene, &scan.parts, a, b);
    let mut widest = scan
        .relations
        .widths
        .get(&side)
        .copied()
        .unwrap_or(Some(0.));
    for witness in scan.relations.witnesses.remove(&side).unwrap_or_default() {
        let found = width(witness, |points| {
            let spans = shoot(renderer, scan, index, frame, points, Some(&bodies))?;
            let span = |line: &[(Item, [f64; 2])], n| {
                line.iter()
                    .find(|(item, _)| matches!(item, Item::Part(p) if *p == n))
                    .map(|(_, span)| *span)
            };
            Ok(spans.iter().map(|l| [span(l, a), span(l, b)]).collect())
        })?;
        widest = widest.zip(found).map(|(x, y)| x.max(y));
        if widest.is_none() {
            break;
        }
    }
    scan.relations.widths.insert(side, widest);
    Ok(())
}

/// 阻挡带在 `at` 处的宽度上限，取各对相反方向中最窄的；超过 `NARROW_MM` 时没有值。
/// `probe` 返回各位置上两件首末表面沿轴的范围。过盈和擦边是两件的边缘相叠：绕检查线
/// 一圈，带外由甲件和乙件的实体各占连续一段，且跨过两件边缘的方向最窄。细杆、薄壁或薄筋挡路时只有一件延伸出去，
/// 或两件交替出现，不算窄接触。
fn width(
    (at, [a0, b0]): Witness,
    mut probe: impl FnMut(&[[f64; 2]]) -> Result<Vec<[Option<[f64; 2]>; 2]>, RenderError>,
) -> Result<Option<f64>, RenderError> {
    /// 带外仍处在阻挡位置的是哪一件。
    #[derive(Clone, Copy, PartialEq)]
    enum Beyond {
        /// 还没离开阻挡带，或两件都在。
        Unclear,
        First,
        Second,
        Neither,
    }
    struct Bearing {
        toward: [f64; 2],
        /// 仍被挡住的最远处和已离开阻挡带的最近处。
        near: f64,
        far: f64,
        beyond: Beyond,
    }
    let mut bearings: Vec<_> = (0..BEARINGS)
        .map(|n| {
            let (y, x) = (std::f64::consts::TAU * n as f64 / BEARINGS as f64).sin_cos();
            Bearing {
                toward: [x, y],
                near: 0.,
                far: 2. * NARROW_MM,
                beyond: Beyond::Unclear,
            }
        })
        .collect();
    for _ in 0..=HALVINGS {
        let points: Vec<_> = bearings
            .iter()
            .map(|l| {
                let t = (l.near + l.far) / 2.;
                [at[0] + t * l.toward[0], at[1] + t * l.toward[1]]
            })
            .collect();
        for (l, [a, b]) in bearings.iter_mut().zip(probe(&points)?) {
            let t = (l.near + l.far) / 2.;
            if a.zip(b).is_some_and(|(a, b)| blocks(a, b)[0]) {
                l.near = t;
                continue;
            }
            l.far = t;
            let first = a.is_some_and(|a| blocks(a, b0)[0]);
            let second = b.is_some_and(|b| blocks(a0, b)[0]);
            l.beyond = match (first, second) {
                (true, true) => Beyond::Unclear,
                (true, false) => Beyond::First,
                (false, true) => Beyond::Second,
                (false, false) => Beyond::Neither,
            };
        }
        let (one, other) = bearings.split_at(BEARINGS / 2);
        let mut across = one.iter().zip(other);
        if across.all(|(l, r)| l.near + r.near >= NARROW_MM) {
            return Ok(None);
        }
    }
    let ring: Vec<_> = bearings
        .iter()
        .map(|l| l.beyond)
        .filter(|b| *b != Beyond::Neither)
        .collect();
    let arcs = |part: Beyond| {
        let next = ring.iter().cycle().skip(1);
        ring.iter()
            .zip(next)
            .filter(|(b, n)| **b == part && **n != part)
            .count()
    };
    if arcs(Beyond::First) != 1 || arcs(Beyond::Second) != 1 {
        return Ok(None);
    }
    let (one, other) = bearings.split_at(BEARINGS / 2);
    let narrowest = |pick: fn(Beyond, Beyond) -> bool| {
        one.iter()
            .zip(other)
            .filter(|(l, r)| pick(l.beyond, r.beyond))
            .map(|(l, r)| l.far + r.far)
            .min_by(f64::total_cmp)
    };
    let edges = narrowest(|l, r| {
        matches!(
            (l, r),
            (Beyond::First, Beyond::Second) | (Beyond::Second, Beyond::First)
        )
    });
    // 同一件从两侧延伸出去的方向更窄时，量到的是另一件的壁厚。
    let wall = narrowest(|l, r| l == r && matches!(l, Beyond::First | Beyond::Second));
    Ok(edges.filter(|w| *w <= NARROW_MM && wall.is_none_or(|t| *w <= t)))
}

/// 同一条线供命中的所有零件共用。
fn cast(
    renderer: &mut Renderer,
    scan: &mut Scan,
    index: &HashMap<String, Item>,
    frame: &Frame,
    points: &[[f64; 2]],
    bodies: Option<&[&str]>,
) -> Result<(), RenderError> {
    let lines = shoot(renderer, scan, index, frame, points, bodies)?;
    for (&at, spans) in points.iter().zip(&lines) {
        scan.relations.add(frame.k, at, spans);
        // 只对两件取的线看不到其他实例，不能当作整机未见阻挡的依据。
        if bodies.is_none() {
            scan.relations.count(frame, at, spans);
        }
    }
    Ok(())
}

/// 检查线从整机外贯穿到另一侧，正反各取一次最近表面，得到各实例首末表面沿轴的位置。
fn shoot(
    renderer: &mut Renderer,
    scan: &mut Scan,
    index: &HashMap<String, Item>,
    frame: &Frame,
    points: &[[f64; 2]],
    bodies: Option<&[&str]>,
) -> Result<Vec<Line>, RenderError> {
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
    let mut lines = Vec::with_capacity(points.len());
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
        let spans = spans.into_iter();
        lines.push(
            spans
                .filter_map(|(path, span)| Some((*index.get(path)?, span)))
                .collect(),
        );
    }
    Ok(lines)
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
    let mut crossing = 0;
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
                row["ownLines"] = json!(parts.iter().map(|&p| relations.seen(d / 2, p)).min());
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
        if !step.crossed.is_empty() {
            row["narrowContacts"] = json!(paths(&mut step.crossed.iter().copied()));
            crossing += 1;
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
    let mut contacts = 0;
    for ((k, a, b), width) in relations.contacts() {
        contacts += 1;
        rows.push(json!({"kind":"sequenceContact","a":scan.parts[a].path,"b":scan.parts[b].path,"names":[scan.parts[a].name,scan.parts[b].name],"exitDirection":exit(2 * k),"widthMm":width}));
    }
    let mut enclosed = 0;
    let mut sparse = 0;
    for (n, part) in scan.parts.iter().enumerate() {
        let mut open = 0;
        let mut directions = Vec::new();
        for d in 0..relations.blockers.len() {
            let lines = relations.seen(d / 2, n);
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
        let mut lines = relations.lines.iter().zip(&relations.sampled);
        sparse += usize::from(lines.any(|(l, s)| s.contains(&n) && l[n].len() < OWN_LINES));
        rows.push(json!({"kind":"partPath","occurrence":part.path,"name":part.name,"openDirections":open,"directions":directions}));
    }
    let summary = json!({"parts":scan.parts.len(),"axes":scan.axes,"skippedAxes":scan.skipped_axes,"addedAxes":scan.added_axes,"rays":scan.rays,"kernelWarnings":scan.warnings,"unmappedHits":scan.unmapped,"partsBelowLineTarget":sparse,"partsWithoutOpenDirection":enclosed,"steps":steps.len(),"actions":counts,"lockedParts":locked_parts,"unsampledParts":unsampled,"largestLockedSet":largest_locked,"shallowOverlaps":relations.overlaps.len(),"narrowContacts":contacts,"stepsOverContacts":crossing,"pairsRechecked":scan.pairs,"groupsWithoutHostPart":groups.len()-joint_groups.len(),"fastenStepsWithoutAccessCheck":unchecked_access,"fastenStepsCovered":covered,"unassignedInstances":scan.loose,"routeStatus":statuses});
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
        "按最终位置反向逐件直线移出求得，是几何候选顺序，不是工序。阻挡有同线实体见证；noBlockObserved 只表示所取检查线未见阻挡，不证明能通过，也不含斜向、转动和柔性装入。mustPrecede 只在所选装入方向下成立。access 不是 axisOnly 的紧固步骤未查杆头通道，其时点只按宿主就位推得。prefit 以外的步骤带 coveredBy 时，按所列时点够不着紧固件。unsampled 不判断先后。带 narrowContacts 的步骤要越过所列在位件的窄接触才能装入，须核对过盈配合、柔性或建模。locked 须人工定拆解方式，不得按清单顺序当成先后。同一 sequenceId 才能合并各页。"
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
            [0.; 2],
            &[
                (Item::Part(0), [0., 5.]),
                (Item::Part(1), [4.7, 9.]),
                (Item::Part(2), [6., 6.2]),
                (Item::Fastener(7), [9., 12.]),
            ],
        );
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
    }

    type Spans = [Option<[f64; 2]>; 2];

    /// 截面形状 `shape` 绕原点转过 `turn` 后，在 `at` 处量宽度。
    fn section(turn: f64, at: [f64; 2], shape: impl Fn([f64; 2]) -> Spans) -> Option<f64> {
        let (s, c) = turn.sin_cos();
        let [Some(a), Some(b)] = shape(at) else {
            return None;
        };
        assert!(blocks(a, b)[0]);
        let origin = [at[0] * c - at[1] * s, at[0] * s + at[1] * c];
        width((origin, [a, b]), |points| {
            let back = |[u, v]: &[f64; 2]| shape([u * c + v * s, v * c - u * s]);
            Ok(points.iter().map(back).collect())
        })
        .unwrap_or_default()
    }

    #[test]
    fn only_a_thin_overlap_of_two_edges_is_a_narrow_contact() {
        let (body, top, below, above) = ([0., 5.], [2., 6.], [-9., -6.], [10., 12.]);
        let within = |x: f64, w: f64| x.abs() <= w / 2.;
        for turn in [0., 0.4, 1.2, 2.5] {
            // 边缘相交：带内侧只有甲件，外侧只有乙件。
            let edge = |w: f64| {
                section(turn, [w * 0.7, 0.], |[x, _]| {
                    [(x <= w).then_some(body), (x >= 0.).then_some(top)]
                })
            };
            // 台阶过盈：两侧都能见到两件，但各有一件已错开。
            let stepped = |w: f64| {
                section(turn, [w * 0.7, 0.], |[x, _]| {
                    let a = if x <= w { body } else { above };
                    [Some(a), Some(if x >= 0. { top } else { below })]
                })
            };
            // 半径 3 mm 的轴压入孔。
            let press = |w: f64| {
                section(turn, [3. - w * 0.4, 0.], |[x, y]| {
                    let r = x.hypot(y);
                    [(r <= 3.).then_some(body), (r >= 3. - w).then_some(top)]
                })
            };
            for found in [edge(0.12), stepped(0.12), press(0.12)] {
                assert!(
                    found.is_some_and(|w| (0.12..=NARROW_MM).contains(&w)),
                    "{found:?}"
                );
            }
            assert_eq!([edge(0.3), stepped(0.3), press(0.3)], [None; 3]);
            // 薄筋挡住整件，或自身是薄壁被整件挡住。
            let rib = |[x, _]: [f64; 2]| {
                let other = if within(x, 0.12) { top } else { below };
                [Some(body), Some(other)]
            };
            assert_eq!(section(turn, [0.02, 0.], rib), None);
            let wall = |[x, _]: [f64; 2]| [within(x, 0.12).then_some(body), Some(top)];
            assert_eq!(section(turn, [0.02, 0.], wall), None);
            // 两片薄壁相交，检查线在正中或靠近一端。
            for (w, at) in [(0.12, [0.02, 0.01]), (0.5, [0.2, 0.01])] {
                let cross = |[x, y]: [f64; 2]| {
                    [within(y, 0.12).then_some(body), within(x, w).then_some(top)]
                };
                assert_eq!(section(turn, at, cross), None);
            }
        }
    }

    fn part(size: f64) -> Part {
        Part {
            path: String::new(),
            name: String::new(),
            min: [0.; 3],
            max: [size; 3],
        }
    }

    #[test]
    fn sampling_again_continues_instead_of_repeating_positions() {
        let mut r = Relations::new(2, 1);
        r.sampled[0] = BTreeSet::from([0]);
        let frame = Frame::new(0, [0., 0., 1.], &[part(1.), part(2.)]);
        let mut first = Vec::new();
        while let Some(&point) = r.next_points(&frame).first() {
            first.push(point);
        }
        assert_eq!(first.len(), MAX_TRIES);
        // 新加入的零件接着取线，试满的不再取。
        r.sampled[0].insert(1);
        assert_eq!(r.next_points(&frame).len(), 1);
        assert_eq!(r.tries[0][0], MAX_TRIES);
    }

    #[test]
    fn stacked_parts_of_similar_outline_get_separate_lines() {
        for step in [0., 0.1, 0.5] {
            let parts: Vec<_> = (0..6).map(|n| part(100. + step * f64::from(n))).collect();
            let frame = Frame::new(0, [0., 0., 1.], &parts);
            let mut r = Relations::new(parts.len(), 1);
            let line: Vec<_> = (0..parts.len())
                .map(|n| (Item::Part(n), [n as f64, n as f64 + 1.]))
                .collect();
            let mut all: Vec<[f64; 2]> = Vec::new();
            loop {
                let points = r.next_points(&frame);
                if points.is_empty() {
                    break;
                }
                for at in points {
                    assert!(!frame.crowded(0, at, &all), "{at:?}");
                    all.push(at);
                    r.count(&frame, at, &line);
                }
            }
            assert!((0..parts.len()).all(|n| r.seen(0, n) >= OWN_LINES));
        }
        // 附近的线都从中空处穿过时，这一件仍要取自己的线。
        let parts = [part(100.), part(100.3)];
        let frame = Frame::new(0, [0., 0., 1.], &parts);
        let mut r = Relations::new(2, 1);
        let mut own = 0;
        loop {
            let points = r.next_points(&frame);
            if points.is_empty() {
                break;
            }
            for at in points {
                own += usize::from(at == sample(frame.areas[1], r.tries[0][1]));
                r.count(&frame, at, &[(Item::Part(0), [0., 1.])]);
            }
        }
        assert_eq!(
            (own, r.tries[0][1], r.seen(0, 1)),
            (MAX_TRIES, MAX_TRIES, 0)
        );
        // 紧挨着的第二条线不算新的依据。
        let mut r = Relations::new(1, 1);
        let frame = Frame::new(0, [0., 0., 1.], &[part(100.)]);
        let line = [(Item::Part(0), [0., 1.])];
        for (at, seen) in [([50., 50.], 1), ([50.5, 50.], 1), ([60., 50.], 2)] {
            r.count(&frame, at, &line);
            assert_eq!(r.seen(0, 0), seen);
        }
    }

    #[test]
    fn a_contact_with_unmeasured_blocks_is_not_confirmed() {
        let mut r = Relations::new(2, 1);
        let deep = [(Item::Part(0), [0., 5.]), (Item::Part(1), [2., 9.])];
        r.widths.insert((0, 0, 1), Some(0.1));
        r.widths.insert((0, 1, 0), None);
        assert_eq!(r.contacts().count(), 1);
        r.add(0, [0.; 2], &deep);
        assert_eq!(r.contacts().count(), 0);
        // 已知不窄的一侧不再留待量位置。
        assert_eq!(r.witnesses.len(), 1);
    }

    #[test]
    fn added_axis_is_perpendicular_to_those_already_checked() {
        assert_eq!(
            perpendicular(&[[0., 0., 1.], [0., 1., 0.]]),
            Some([1., 0., 0.])
        );
        let one = perpendicular(&[[0., 0., 1.]]);
        assert!(one.is_some_and(|a| along(a, [0., 0., 1.]).abs() < 1e-9));
        assert_eq!(
            perpendicular(&[[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]),
            None
        );
        // 只对补查的零件计命中线。
        let mut r = Relations::new(2, 1);
        r.add_axis(2, BTreeSet::from([1]));
        let line = [(Item::Part(0), [0., 1.]), (Item::Part(1), [2., 3.])];
        r.add(1, [0.; 2], &line);
        let frame = Frame::new(1, [1., 0., 0.], &[part(1.), part(1.)]);
        r.count(&frame, [0.5; 2], &line);
        assert_eq!([r.seen(1, 0), r.seen(1, 1)], [0, 1]);
        // 之后加入的零件沿用已命中的线。
        r.sampled[1].insert(0);
        assert_eq!(r.seen(1, 0), 1);
        assert_eq!(r.blockers[2][0], BTreeSet::from([1]));
    }

    #[test]
    fn fasteners_left_out_of_the_solve_count_as_unplaced_blockers() {
        // 组 0 的宿主都有检查线，组 1 的宿主 2 没有，组 2 没有宿主零件。
        let mut relations = Relations::new(3, 1);
        relations.lines[0] = vec![vec![[0.; 2]], vec![[0.; 2]], Vec::new()];
        relations.fastened[0][0] = BTreeSet::from([0, 1, 2]);
        let joint = |hosts: [usize; 2]| Joint {
            hosts: BTreeSet::from(hosts),
            covers: BTreeSet::new(),
        };
        let scan = Scan {
            inspection: Value::Null,
            parts: Vec::new(),
            axes: vec![[0., 0., 1.]],
            skipped_axes: 0,
            added_axes: 0,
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
