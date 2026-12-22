//! 批量取各零件沿实测轴退出整机的阻挡，再反推整机装配顺序。
//! 每条阻挡都有同一直线上两件的实体表面作见证；没有阻挡只表示所取检查线未见。
use super::*;
use assembly_materials::graph_route::{Registration, order};
use sop_render::Tube;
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
/// 与同款零件结论不一致时，每对每轴最多加密到的检查线序号。
const SIBLING_LINES: usize = 240;
/// 同款件挡住这一对的见证线不超过此数时，阻挡区小，24 条线可能全部漏掉。
const RARE_HITS: usize = 3;
/// 一批的正反射线须在单次检查时限内完成。
const BATCH: usize = 16;
const MAX_AXES: usize = 3;
const TOUCH_MM: f64 = 0.001;
/// 不超过此深度的原位重叠多来自压缩件和简化建模。按两件的相对位置定阻挡侧，另列待核。
const SHALLOW_MM: f64 = 0.5;
/// 阻挡带不宽于此值时多为过盈或擦边。其他办法都拆不开时才越过，另列待核。
const NARROW_MM: f64 = 0.2;
/// 已确认可变形件的浅重叠和阻挡带宽度上限。
const SOFT_MM: f64 = 1.0;
/// 量阻挡带宽度时，检查线周围取的方向数，及每个方向上边界的二分次数。
const BEARINGS: usize = 16;
const HALVINGS: usize = 5;
/// 直管沿自身轴线取的整机线数，在壁厚中间排成一圈。
const TUBE_LINES: usize = 48;
/// 量直管须胀开多少时，逐圈检查的半径间隔和圈上的线距。
const RING_MM: f64 = 0.1;
const ARC_MM: f64 = 0.2;
/// 见证线比内孔半径小这么多才算在内孔以内。识别直管时内外圆的轴线可相差 0.01 mm。
const BORE_MM: f64 = 0.02;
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
#[derive(Clone)]
pub(crate) struct Scan {
    inspection: Value,
    parts: Vec<Part>,
    axes: Vec<[f64; 3]>,
    skipped_axes: usize,
    /// 为拆不开或要越过窄接触的零件补查的正交轴数，在 `axes` 中从 `ortho_start` 起。
    added_axes: usize,
    ortho_start: usize,
    /// 未参与求解的实例数。
    loose: usize,
    relations: Relations,
    rays: usize,
    warnings: usize,
    /// 命中的实体没有实例路径，未计入阻挡。
    unmapped: usize,
    steps: Vec<Step>,
    joints: Vec<Joint>,
    /// 各紧固关系在装配组清单中的下标。
    joint_groups: Vec<usize>,
    index: HashMap<String, Item>,
    /// 与 `axes` 对应的投影坐标系。
    frames: Vec<Frame>,
    /// 求解后补查过的零件对。
    checked: BTreeSet<Pair>,
    /// 与同款零件结论不一致而加密补查过的零件对，及已取到的线序号。
    siblings: BTreeMap<Pair, usize>,
    /// 工程师确认的可变形件。
    soft: BTreeSet<usize>,
    /// `soft` 中的直管。
    tubes: BTreeMap<usize, Tube>,
    /// 沿自身轴线取过线的直管。
    traced: BTreeSet<usize>,
}

#[derive(Clone)]
struct Part {
    path: String,
    name: String,
    /// 直属实体名。
    bodies: Vec<String>,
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

/// `(k, a, b)`：第 k 条轴上的一对零件，`a < b`。
type Pair = (usize, usize, usize);

fn pair(k: usize, a: usize, b: usize) -> Pair {
    (k, a.min(b), a.max(b))
}

/// 一侧阻挡的见证线按一套上限量到的结果。
#[derive(Clone, Copy, Default)]
struct Gauge {
    /// 已量过的见证线数。
    done: usize,
    /// 按可变形件上限只算浅重叠的，最大重叠深度。
    depth: f64,
    /// 阻挡带的最大宽度上限。
    width: f64,
    /// 直管从管内件上抽出时，内孔半径须增加的量。
    expansion: f64,
    /// 有一处超过上限，这一侧不能越过。
    failed: bool,
}

impl Gauge {
    fn take(
        &mut self,
        witness: Witness,
        soft: bool,
        mut probe: impl FnMut(&[[f64; 2]]) -> Result<Vec<[Option<[f64; 2]>; 2]>, RenderError>,
    ) -> Result<(), RenderError> {
        let (_, [a, b]) = witness;
        let shallow = if soft { SOFT_MM } else { SHALLOW_MM };
        self.done += 1;
        if !blocks(a, b, shallow)[0] {
            self.depth = self.depth.max(a[1].min(b[1]) - a[0].max(b[0]));
            return Ok(());
        }
        // 可变形件按 1 mm 找边界会探到小件另一侧，先按原上限量。
        if let Some(width) = width(witness, SHALLOW_MM, NARROW_MM, &mut probe)? {
            self.width = self.width.max(width);
            return Ok(());
        }
        if !soft {
            self.failed = true;
            return Ok(());
        }
        match width(witness, SOFT_MM, SOFT_MM, probe)? {
            Some(width) => self.width = self.width.max(width),
            None => self.failed = true,
        }
        Ok(())
    }

    /// 接着量余下的见证线。不能越过时，再看直管胀开后能否从管内件上抽出：管内件的棱角
    /// 可能穿过管壁，不是两件边缘相叠，阻挡带宽度不适用。
    fn settle(
        &mut self,
        witnesses: &[Witness],
        soft: bool,
        bores: &[Bore],
        mut probe: impl FnMut(&[[f64; 2]]) -> Result<Vec<[Option<[f64; 2]>; 2]>, RenderError>,
    ) -> Result<(), RenderError> {
        // 内孔以内的见证线说明那里有直管自己的材料，胀开让不出位置，之前按胀开放行的要重量。
        let within = |bore: &Bore, (at, _): &Witness| bore.radius(*at) < bore.inner - BORE_MM;
        let fresh = &witnesses[self.done..];
        if fresh.iter().any(|w| bores.iter().any(|b| within(b, w))) {
            *self = Self::default();
        }
        for &witness in &witnesses[self.done..] {
            self.take(witness, soft, &mut probe)?;
            if self.failed {
                break;
            }
        }
        for bore in bores {
            if !self.failed || witnesses.iter().any(|w| within(bore, w)) {
                continue;
            }
            let Some(expansion) = bore.expansion(&mut probe)? else {
                continue;
            };
            *self = Self {
                expansion,
                ..Self::default()
            };
            // 胀开解释不了更靠外的阻挡，例如直管自身的凸缘被挡住。逐圈取线可能漏过棱尖，留一圈余量。
            let reach = bore.inner + expansion + RING_MM;
            for &witness in witnesses {
                if !self.failed && bore.radius(witness.0) > reach {
                    self.take(witness, soft, &mut probe)?;
                }
            }
            self.done = witnesses.len();
        }
        Ok(())
    }
}

fn side(d: usize, a: usize, b: usize) -> Side {
    if d.is_multiple_of(2) {
        (d / 2, a, b)
    } else {
        (d / 2, b, a)
    }
}

/// 同一条线上 `b` 是否挡住 `a` 的正向和反向退出。重叠不超过 `shallow` 时只挡一侧。
fn blocks(a: [f64; 2], b: [f64; 2], shallow: f64) -> [bool; 2] {
    let depth = a[1].min(b[1]) - a[0].max(b[0]);
    let above = b[0] > a[0] && b[1] > a[1];
    let below = b[0] < a[0] && b[1] < a[1];
    let apart = depth <= shallow && (above || below);
    [!apart || above, !apart || below]
}

/// 方向编号 `2k` 沿第 k 条轴的正向退出，`2k + 1` 沿反向。
#[derive(Clone)]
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
    witnesses: BTreeMap<Side, Vec<Witness>>,
    /// 先后为按普通上限和按可变形件上限量到的结果。
    gauges: [BTreeMap<Side, Gauge>; 2],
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
            gauges: Default::default(),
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

    fn gauge(&self, side: Side, soft: &BTreeSet<usize>) -> Gauge {
        let soft = soft.contains(&side.1) || soft.contains(&side.2);
        let known = self.gauges[usize::from(soft)].get(&side);
        known.copied().unwrap_or_default()
    }

    /// 还有见证线没量，且已量的都没有超过上限。
    fn unmeasured(&self, side: Side, soft: &BTreeSet<usize>) -> bool {
        let gauge = self.gauge(side, soft);
        !gauge.failed && gauge.done < self.witnesses.get(&side).map_or(0, Vec::len)
    }

    /// 见证线全部量过、可以越过的侧。
    fn contacts(&self, soft: &BTreeSet<usize>) -> impl Iterator<Item = (Side, Gauge)> {
        self.witnesses.iter().filter_map(|(&side, witnesses)| {
            let gauge = self.gauge(side, soft);
            (!gauge.failed && gauge.done == witnesses.len()).then_some((side, gauge))
        })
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
                let hit = blocks(a, b, SHALLOW_MM);
                for d in [0, 1].into_iter().filter(|&d| hit[d]) {
                    match other {
                        Item::Part(q) => self.blockers[2 * axis + d][p].insert(q),
                        Item::Fastener(g) => self.fastened[2 * axis + d][p].insert(g),
                        Item::Loose(n) => self.loose[2 * axis + d][p].insert(n),
                    };
                }
                let Item::Part(q) = other else { continue };
                if hit[0] {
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

fn parallel(a: [f64; 3], b: [f64; 3]) -> bool {
    along(a, b).abs() > 1. - 1e-9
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

/// 已确认的可变形件中的直管。
fn tubes(renderer: &mut Renderer, scan: &Scan) -> Result<BTreeMap<usize, Tube>, RenderError> {
    if scan.soft.is_empty() {
        return Ok(BTreeMap::new());
    }
    let paths = scan.soft.iter().map(|&n| scan.parts[n].path.clone());
    let scene = renderer.scene_bodies()?;
    let found = renderer.tubes(&scene, &paths.collect())?;
    Ok(found
        .into_iter()
        .filter_map(|tube| match scan.index.get(&tube.occurrence) {
            Some(Item::Part(n)) => Some((*n, tube)),
            _ => None,
        })
        .collect())
}

fn scan(
    renderer: &mut Renderer,
    graph: &Value,
    soft: &BTreeSet<String>,
) -> Result<Scan, RenderError> {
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
            bodies: scene.direct_bodies(path).map(str::to_owned).collect(),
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
        ortho_start: axes.len(),
        parts,
        axes,
        skipped_axes,
        added_axes: 0,
        loose,
        rays: 0,
        warnings: 0,
        unmapped: 0,
        steps: Vec::new(),
        joints: Vec::new(),
        joint_groups: Vec::new(),
        index,
        frames: Vec::new(),
        checked: BTreeSet::new(),
        siblings: BTreeMap::new(),
        soft: BTreeSet::new(),
        tubes: BTreeMap::new(),
        traced: BTreeSet::new(),
    };
    result.soft = result.deformable(soft);
    result.tubes = tubes(renderer, &result)?;
    for (k, &axis) in result.axes.clone().iter().enumerate() {
        let frame = Frame::new(k, axis, &result.parts);
        trace(renderer, &mut result, &frame)?;
        result.frames.push(frame);
    }
    (result.joints, result.joint_groups) = joints(graph, &result.parts)?;
    refine(renderer, &mut result)?;
    Ok(result)
}

/// 名单变化后沿用已取的检查线重新求解。出错或取消时原结果不变。
fn resolve(
    renderer: &mut Renderer,
    scan: &Scan,
    soft: &BTreeSet<String>,
) -> Result<Scan, RenderError> {
    let mut result = scan.clone();
    result.soft = result.deformable(soft);
    result.tubes = tubes(renderer, &result)?;
    // 一对中另一件也确认时，这一侧的结果随直管是否确认而变，须重新量。
    let changed = |n: &usize| scan.tubes.contains_key(n) != result.tubes.contains_key(n);
    result.relations.gauges[1].retain(|(_, a, b), _| !changed(a) && !changed(b));
    refine(renderer, &mut result)?;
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
    /// 名单中参与求解的零件。
    fn deformable(&self, soft: &BTreeSet<String>) -> BTreeSet<usize> {
        let parts = self.parts.iter().enumerate();
        parts
            .filter(|(_, part)| soft.contains(&part.path))
            .map(|(n, _)| n)
            .collect()
    }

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
                    let narrow = |a, b| !relations.gauge(side(d, a, b), &self.soft).failed;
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
#[derive(Clone)]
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

    fn flat(&self, point: [f64; 3]) -> [f64; 2] {
        self.across.map(|d| along(point, d))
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
fn trace(renderer: &mut Renderer, scan: &mut Scan, frame: &Frame) -> Result<(), RenderError> {
    loop {
        let points = scan.relations.next_points(frame);
        if points.is_empty() {
            return Ok(());
        }
        cast(renderer, scan, frame, &points, None)?;
    }
}

/// 整机取线会漏掉很小的阻挡。对求出的每一步，在移出件与在位件的投影重叠区补线，
/// 有新阻挡就重新求解，直到所用的零件对都查过。要越过的阻挡先量宽度，不窄就换一种拆法。
/// 仍拆不开或要越过窄接触的零件，再查一条与已查各轴垂直的轴。
/// 没被某件挡住、同款件却被它挡住的零件，另行加密。
fn refine(renderer: &mut Renderer, scan: &mut Scan) -> Result<(), RenderError> {
    let mut frames = std::mem::take(&mut scan.frames);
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
        crossed.retain(|&side| scan.relations.unmeasured(side, &scan.soft));
        if !crossed.is_empty() {
            for side in crossed {
                measure(renderer, scan, &frames[side.0], side)?;
            }
            continue;
        }
        let mut pending = Vec::new();
        walk_places(&scan.steps, &frames, |frame, a, b, exit| {
            if let Some(area) = frame.shared(a, b, exit.is_multiple_of(2))
                && scan.checked.insert(pair(frame.k, a, b))
            {
                pending.push((frame, a, b, area));
            }
        });
        if !pending.is_empty() {
            for (frame, a, b, area) in pending {
                // 整机线多挤在小件的位置上，不能抵作这一对的均匀取线。
                let points: Vec<_> = (1..=PAIR_LINES).map(|n| sample(area, n)).collect();
                for points in points.chunks(BATCH) {
                    cast(renderer, scan, frame, points, Some([a, b]))?;
                }
            }
            continue;
        }
        let mut siblings = BTreeMap::new();
        walk_places(&scan.steps, &frames, |frame, a, b, exit| {
            if let Some((area, start)) = sibling_overlap(
                frame,
                &scan.relations,
                &scan.parts,
                exit,
                a,
                b,
                &scan.siblings,
            ) {
                siblings
                    .entry(pair(frame.k, a, b))
                    .or_insert((frame, a, b, area, exit, start));
            }
        });
        if !siblings.is_empty() {
            for (key, (frame, a, b, area, exit, start)) in siblings {
                let points: Vec<_> = (start..=SIBLING_LINES).map(|n| sample(area, n)).collect();
                let mut last = start - 1;
                for points in points.chunks(BATCH) {
                    cast(renderer, scan, frame, points, Some([a, b]))?;
                    last += points.len();
                    if scan.relations.blockers[exit][a].contains(&b) {
                        break;
                    }
                }
                scan.siblings.insert(key, last);
            }
            continue;
        }
        let stuck = stuck(&scan.steps);
        // 顺序变化后新出现的零件，先在已补查的正交轴上取线。
        let missed = (scan.ortho_start..scan.ortho_start + scan.added_axes)
            .find(|&k| !stuck.is_subset(&scan.relations.sampled[k]));
        if let Some(k) = missed {
            scan.relations.sampled[k].extend(stuck);
            trace(renderer, scan, &frames[k])?;
            continue;
        }
        let axis = perpendicular(&scan.axes).filter(|_| !stuck.is_empty());
        if let Some(axis) = axis {
            let frame = Frame::new(scan.axes.len(), axis, &scan.parts);
            scan.axes.push(axis);
            scan.added_axes += 1;
            scan.relations.add_axis(scan.parts.len(), stuck);
            trace(renderer, scan, &frame)?;
            frames.push(frame);
            continue;
        }
        // 直管的轴线可能不在已查各轴中。只有这根直管沿它取线，其他零件不据此移出。
        let tube = stuck
            .iter()
            .filter(|n| !scan.traced.contains(n))
            .find_map(|n| Some((*n, scan.tubes.get(n)?.clone())));
        let Some((n, tube)) = tube else { break };
        let [p, q] = tube.ends;
        let axis = unit([0, 1, 2].map(|i| q[i] - p[i]))
            .ok_or_else(|| RenderError::Protocol("直管长度无效".into()))?;
        let known = scan.axes.iter().position(|&a| parallel(a, axis));
        let k = known.unwrap_or(scan.axes.len());
        if known.is_none() {
            scan.axes.push(axis);
            scan.relations.add_axis(scan.parts.len(), BTreeSet::new());
            frames.push(Frame::new(k, axis, &scan.parts));
        }
        scan.traced.insert(n);
        scan.relations.sampled[k].insert(n);
        // 管壁很薄，按外形取线多半落空，改在壁厚中间取一圈。
        let frame = &frames[k];
        let radius = (tube.bore_radius + tube.outer_radius) / 2.;
        for points in ring(frame.flat(p), radius, TUBE_LINES).chunks(BATCH) {
            cast(renderer, scan, frame, points, None)?;
        }
    }
    scan.frames = frames;
    Ok(())
}

/// 按步骤顺序逐子装配维护在位件，对每一步的移出件与在位件调用 `visit`。
fn walk_places<'a>(
    steps: &[Step],
    frames: &'a [Frame],
    mut visit: impl FnMut(&'a Frame, usize, usize, usize),
) {
    let mut present = BTreeMap::<usize, BTreeSet<usize>>::new();
    for step in steps {
        let present = present.entry(step.assembly).or_default();
        match &step.action {
            Action::Base(n) => {
                present.insert(*n);
            }
            Action::Locked(parts) => present.extend(parts),
            Action::Tighten(_) | Action::Prefit(_) | Action::Unsampled(_) => (),
            Action::Place { parts, exit, .. } => {
                let frame = &frames[*exit / 2];
                for &a in parts {
                    for &b in present.iter() {
                        visit(frame, a, b, *exit);
                    }
                }
                present.extend(parts);
            }
        }
    }
}

/// `a` 沿 `exit` 没被 `b` 挡住，但 `a` 的同名件被 `b` 挡住，或 `a` 被 `b` 的同名件挡住，且见证线
/// 很少时，返回两件投影重叠区和下一条要取的线序号；每对每轴从已取序号之后接着取。
fn sibling_overlap(
    frame: &Frame,
    relations: &Relations,
    parts: &[Part],
    exit: usize,
    a: usize,
    b: usize,
    checked: &BTreeMap<Pair, usize>,
) -> Option<([[f64; 2]; 2], usize)> {
    if relations.blockers[exit][a].contains(&b) {
        return None;
    }
    let known = checked.get(&pair(frame.k, a, b));
    let last = known.copied().unwrap_or(PAIR_LINES);
    let start = last + 1;
    if start > SIBLING_LINES {
        return None;
    }
    let area = frame.shared(a, b, exit.is_multiple_of(2))?;
    let rare = |key: Side| {
        let hits = relations.witnesses.get(&key).map_or(0, Vec::len);
        (1..=RARE_HITS).contains(&hits)
    };
    let same = |o: usize, n: usize| !parts[n].name.is_empty() && parts[o].name == parts[n].name;
    let missed = (0..parts.len())
        .any(|o| same(o, a) && rare(side(exit, o, b)) || same(o, b) && rare(side(exit, a, o)));
    missed.then_some((area, start))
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

/// 量这一侧还没量过的检查线，有一处超过上限就不能越过。
fn measure(
    renderer: &mut Renderer,
    scan: &mut Scan,
    frame: &Frame,
    side: Side,
) -> Result<(), RenderError> {
    let (_, a, b) = side;
    let soft = scan.soft.contains(&a) || scan.soft.contains(&b);
    let mut gauge = scan.relations.gauge(side, &scan.soft);
    let witnesses = scan.relations.witnesses.get(&side).cloned();
    let bores: Vec<_> = [(a, true, b), (b, false, a)]
        .into_iter()
        .filter_map(|(n, forward, other)| Bore::along(scan.tubes.get(&n)?, frame, forward, other))
        .collect();
    gauge.settle(&witnesses.unwrap_or_default(), soft, &bores, |points| {
        let lines = shoot(renderer, scan, frame, points, Some([a, b]))?;
        let span = |line: &[(Item, [f64; 2])], n| {
            line.iter()
                .find(|(item, _)| matches!(item, Item::Part(p) if *p == n))
                .map(|(_, span)| *span)
        };
        Ok(lines.iter().map(|l| [span(l, a), span(l, b)]).collect())
    })?;
    scan.relations.gauges[usize::from(soft)].insert(side, gauge);
    Ok(())
}

/// 阻挡带在 `at` 处的宽度上限，取各对相反方向中最窄的；超过 `limit` 时没有值。
/// `probe` 返回各位置上两件首末表面沿轴的范围。过盈和擦边是两件的边缘相叠：绕检查线
/// 一圈，带外由甲件和乙件的实体各占连续一段，且跨过两件边缘的方向最窄。细杆、薄壁或薄筋
/// 挡路时只有一件延伸出去，或两件交替出现，不算窄接触。
fn width(
    (at, [a0, b0]): Witness,
    shallow: f64,
    limit: f64,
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
                far: 2. * limit,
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
            if a.zip(b).is_some_and(|(a, b)| blocks(a, b, shallow)[0]) {
                l.near = t;
                continue;
            }
            l.far = t;
            let first = a.is_some_and(|a| blocks(a, b0, shallow)[0]);
            let second = b.is_some_and(|b| blocks(a0, b, shallow)[0]);
            l.beyond = match (first, second) {
                (true, true) => Beyond::Unclear,
                (true, false) => Beyond::First,
                (false, true) => Beyond::Second,
                (false, false) => Beyond::Neither,
            };
        }
        let (one, other) = bearings.split_at(BEARINGS / 2);
        let mut across = one.iter().zip(other);
        if across.all(|(l, r)| l.near + r.near >= limit) {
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
    Ok(edges.filter(|w| *w <= limit && wall.is_none_or(|t| *w <= t)))
}

/// 直管在与其平行的检查轴上的位置。
struct Bore {
    center: [f64; 2],
    ends: [f64; 2],
    inner: f64,
    outer: f64,
    /// 直管是被挡的一件，朝轴的正向移动；否则朝反向移动。
    forward: bool,
    /// 另一件的投影范围，在此以外取线不会命中它。
    area: [[f64; 2]; 2],
}

impl Bore {
    fn along(tube: &Tube, frame: &Frame, forward: bool, other: usize) -> Option<Self> {
        let [p, q] = tube.ends;
        let axis = unit([0, 1, 2].map(|i| q[i] - p[i]))?;
        let [p1, q1] = [p, q].map(|end| along(end, frame.axis));
        parallel(axis, frame.axis).then(|| Self {
            center: frame.flat(p),
            ends: [p1.min(q1), p1.max(q1)],
            inner: tube.bore_radius,
            outer: tube.outer_radius,
            forward,
            area: frame.areas[other],
        })
    }

    fn radius(&self, at: [f64; 2]) -> f64 {
        (at[0] - self.center[0]).hypot(at[1] - self.center[1])
    }

    /// 从管内件上抽出时内孔半径须增加的量。另一件不在管内或超过上限时没有值。
    /// `probe` 返回各位置上被挡件和阻挡件首末表面沿轴的范围。
    fn expansion(
        &self,
        mut probe: impl FnMut(&[[f64; 2]]) -> Result<Vec<[Option<[f64; 2]>; 2]>, RenderError>,
    ) -> Result<Option<f64>, RenderError> {
        let split = |[a, b]: [_; 2]| if self.forward { [a, b] } else { [b, a] };
        let mut held = false;
        for (part, lines) in [(0., 1), (0.5, BATCH), (0.75, BATCH), (0.95, BATCH)] {
            for spans in probe(&ring(self.center, part * self.inner, lines))? {
                let [tube, other] = split(spans);
                // 圆柱面会跨过断开处合并，两端细、中间粗的实心件也会被认成直管。
                if tube.is_some() {
                    return Ok(None);
                }
                held |= other.is_some_and(|[lo, hi]: [f64; 2]| {
                    hi.min(self.ends[1]) - lo.max(self.ends[0]) > TOUCH_MM
                });
            }
        }
        if !held {
            return Ok(None);
        }
        // 由内向外逐圈查，找到能容下整个壁厚的净空。
        let wall = ((self.outer - self.inner) / RING_MM).ceil() as usize;
        let (mut start, mut n) = (0, 0);
        while n <= start + wall {
            let radius = self.inner + n as f64 * RING_MM;
            let lines = (std::f64::consts::TAU * radius / ARC_MM).ceil() as usize;
            let mut points = ring(self.center, radius, lines);
            points
                .retain(|at| (0..2).all(|i| self.area[i][0] <= at[i] && at[i] <= self.area[i][1]));
            for points in points.chunks(BATCH) {
                let blocked = probe(points)?.into_iter().any(|spans| {
                    let [_, other] = split(spans);
                    let hit = other.map(|other| blocks(self.ends, other, SOFT_MM));
                    hit.is_some_and(|hit| hit[usize::from(!self.forward)])
                });
                if blocked {
                    start = n + 1;
                    break;
                }
            }
            if start as f64 * RING_MM > SOFT_MM + TOUCH_MM {
                return Ok(None);
            }
            n += 1;
        }
        Ok(Some(start as f64 * RING_MM))
    }
}

/// 绕 `center` 一圈均匀分布的取线位置。
fn ring(center: [f64; 2], radius: f64, lines: usize) -> Vec<[f64; 2]> {
    (0..lines)
        .map(|n| {
            let (y, x) = (std::f64::consts::TAU * n as f64 / lines as f64).sin_cos();
            [center[0] + radius * x, center[1] + radius * y]
        })
        .collect()
}

/// 同一条线供命中的所有零件共用。
fn cast(
    renderer: &mut Renderer,
    scan: &mut Scan,
    frame: &Frame,
    points: &[[f64; 2]],
    pair: Option<[usize; 2]>,
) -> Result<(), RenderError> {
    let lines = shoot(renderer, scan, frame, points, pair)?;
    for (&at, spans) in points.iter().zip(&lines) {
        scan.relations.add(frame.k, at, spans);
        // 只对两件取的线看不到其他实例，不能当作整机未见阻挡的依据。
        if pair.is_none() {
            scan.relations.count(frame, at, spans);
        }
    }
    Ok(())
}

/// 检查线从整机外贯穿到另一侧，正反各取一次最近表面，得到各实例首末表面沿轴的位置。
fn shoot(
    renderer: &mut Renderer,
    scan: &mut Scan,
    frame: &Frame,
    points: &[[f64; 2]],
    pair: Option<[usize; 2]>,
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
    let (hits, warnings) = match pair {
        Some(pair) => {
            let bodies = pair.iter().flat_map(|&n| &scan.parts[n].bodies);
            let bodies: Vec<_> = bodies.map(String::as_str).collect();
            renderer.body_rays(&probes, &bodies)?
        }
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
                .filter_map(|(path, span)| Some((*scan.index.get(path)?, span)))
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
pub(super) fn report(
    scan: &Scan,
    checked: &graph::Checked,
    soft: &BTreeSet<String>,
) -> ApiResult<Report> {
    if scan.soft != scan.deformable(soft) {
        return Err(ApiError::bad_request(
            "可变形件的确认有变化，请重新调用 cad_assembly_sequence",
        ));
    }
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
    for ((k, a, b), gauge) in relations.contacts(&scan.soft) {
        contacts += 1;
        let measured = |mm: f64| (mm > 0.).then_some(mm);
        let mut row = json!({"kind":"sequenceContact","a":scan.parts[a].path,"b":scan.parts[b].path,"names":[scan.parts[a].name,scan.parts[b].name],"exitDirection":exit(2 * k),"widthMm":measured(gauge.width)});
        if scan.soft.contains(&a) || scan.soft.contains(&b) {
            row["deformable"] = json!(paths(
                &mut [a, b].into_iter().filter(|n| scan.soft.contains(n))
            ));
            row["depthMm"] = json!(measured(gauge.depth));
        }
        if let Some(mm) = measured(gauge.expansion) {
            row["expansionMm"] = json!(mm);
        }
        rows.push(row);
    }
    let ortho_end = scan.ortho_start + scan.added_axes;
    let mut enclosed = 0;
    let mut sparse = 0;
    for (n, part) in scan.parts.iter().enumerate() {
        let mut open = 0;
        let mut directions = Vec::new();
        for d in 0..relations.blockers.len() {
            // 直管的轴线只对直管自己取线。
            if d / 2 >= ortho_end && !relations.sampled[d / 2].contains(&n) {
                continue;
            }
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
    let summary = json!({"parts":scan.parts.len(),"deformableParts":scan.soft.len(),"axes":scan.axes,"skippedAxes":scan.skipped_axes,"addedAxes":scan.added_axes,"tubeAxes":scan.axes.len()-ortho_end,"rays":scan.rays,"kernelWarnings":scan.warnings,"unmappedHits":scan.unmapped,"partsBelowLineTarget":sparse,"partsWithoutOpenDirection":enclosed,"steps":steps.len(),"actions":counts,"lockedParts":locked_parts,"unsampledParts":unsampled,"largestLockedSet":largest_locked,"shallowOverlaps":relations.overlaps.len(),"narrowContacts":contacts,"stepsOverContacts":crossing,"pairsRechecked":scan.checked.len(),"siblingPairsRechecked":scan.siblings.len(),"groupsWithoutHostPart":groups.len()-joint_groups.len(),"fastenStepsWithoutAccessCheck":unchecked_access,"fastenStepsCovered":covered,"unassignedInstances":scan.loose,"routeStatus":statuses});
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
    let soft = deformable::confirmed(&app, &ctx, &session.sha256)?;
    let known = session
        .assembly_sequence
        .as_ref()
        .filter(|s| s.inspection == page.meta["inspectionId"]);
    let cached = known.is_some_and(|s| s.soft == s.deformable(&soft));
    let mut ready = Some(ready);
    if cached && let Some(ready) = ready.take() {
        let _ = ready.send(());
    }
    let mut checked = current()?;
    if !cached {
        let cancelled = watch_call(&app, &ctx, seat, signals);
        let stop = Arc::clone(&cancelled);
        let found = session
            .renderer
            .with_cancellation(
                move || stop(),
                |renderer| match known {
                    Some(known) => resolve(renderer, known, &soft),
                    None => scan(renderer, &page.meta, &soft),
                },
            )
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
    let Report { id, rows, summary } = report(scan, &checked, &soft)?;
    let mut page = chunk(rows, q.offset);
    page["kind"] = json!("assemblySequence");
    page["draft"] = json!(true);
    page["sequenceId"] = json!(id);
    page["graphId"] = json!(q.graph_id);
    page["stepSha256"] = json!(session.sha256);
    page["summary"] = summary;
    page["note"] = json!(
        "按最终位置反向逐件直线移出求得，是几何候选顺序，不是工序。阻挡有同线实体见证；noBlockObserved 只表示所取检查线未见阻挡，不证明能通过，也不含斜向、转动和柔性装入。mustPrecede 只在所选装入方向下成立。access 不是 axisOnly 的紧固步骤未查杆头通道，其时点只按宿主就位推得。prefit 以外的步骤带 coveredBy 时，按所列时点够不着紧固件。unsampled 不判断先后。带 narrowContacts 的步骤要越过所列在位件的窄接触才能装入，须核对过盈配合、柔性或建模；涉及已确认可变形件的，sequenceContact 带 deformable 和按 1 mm 上限量到的深度或宽度，仍须核对压缩量；expansionMm 是套管沿自身轴线套入时内孔半径须增加的量，须核对热缩前的内径。locked 须人工定拆解方式，不得按清单顺序当成先后。同一 sequenceId 才能合并各页。"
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

    /// 截面形状 `shape` 绕原点转过 `turn` 后，在 `at` 处量一条见证线。
    fn gauge(turn: f64, at: [f64; 2], shape: impl Fn([f64; 2]) -> Spans, soft: bool) -> Gauge {
        let (s, c) = turn.sin_cos();
        let mut gauge = Gauge::default();
        let [Some(a), Some(b)] = shape(at) else {
            return gauge;
        };
        assert!(blocks(a, b, SHALLOW_MM)[0]);
        let origin = [at[0] * c - at[1] * s, at[0] * s + at[1] * c];
        let taken = gauge.take((origin, [a, b]), soft, |points| {
            let back = |[u, v]: &[f64; 2]| shape([u * c + v * s, v * c - u * s]);
            Ok(points.iter().map(back).collect())
        });
        assert!(taken.is_ok());
        gauge
    }

    fn section(turn: f64, at: [f64; 2], shape: impl Fn([f64; 2]) -> Spans) -> Option<f64> {
        let gauge = gauge(turn, at, shape, false);
        (!gauge.failed).then_some(gauge.width)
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
            bodies: Vec::new(),
            min: [0.; 3],
            max: [size; 3],
        }
    }

    fn named(name: &str, min: [f64; 3], max: [f64; 3]) -> Part {
        Part {
            path: String::new(),
            name: name.into(),
            bodies: Vec::new(),
            min,
            max,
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
        r.add(0, [0.; 2], &deep);
        let count = |r: &Relations| r.contacts(&BTreeSet::new()).count();
        assert_eq!(count(&r), 0);
        let narrow = Gauge {
            done: 1,
            width: 0.1,
            ..Gauge::default()
        };
        let wide = Gauge {
            failed: true,
            ..narrow
        };
        r.gauges[0] = BTreeMap::from([((0, 0, 1), narrow), ((0, 1, 0), wide)]);
        assert_eq!(count(&r), 1);
        // 新见到的阻挡还没量，不能沿用原来的结论。
        r.add(0, [0.; 2], &deep);
        assert_eq!(count(&r), 0);
        assert!(r.unmeasured((0, 0, 1), &BTreeSet::new()));
        assert!(!r.unmeasured((0, 1, 0), &BTreeSet::new()));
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
            ortho_start: 1,
            loose: 0,
            relations,
            rays: 0,
            warnings: 0,
            unmapped: 0,
            steps: Vec::new(),
            joints: vec![joint([0, 1]), joint([1, 2])],
            joint_groups: vec![0, 1],
            index: HashMap::new(),
            frames: Vec::new(),
            checked: BTreeSet::new(),
            siblings: BTreeMap::new(),
            soft: BTreeSet::new(),
            tubes: BTreeMap::new(),
            traced: BTreeSet::new(),
        };
        assert_eq!(scan.unplaced(0, 0), 2);
    }

    #[test]
    fn deformable_parts_get_wider_limits_but_not_a_free_pass() {
        let (body, top, below, above) = ([0., 5.], [2., 6.], [-9., -6.], [10., 12.]);
        for turn in [0., 0.4, 1.2, 2.5] {
            let edge = |w: f64| {
                move |[x, _]: [f64; 2]| [(x <= w).then_some(body), (x >= 0.).then_some(top)]
            };
            let stepped = |[x, _]: [f64; 2]| {
                let a = if x <= 0.5 { body } else { above };
                [Some(a), Some(if x >= 0. { top } else { below })]
            };
            for soft in [false, true] {
                let found = [
                    gauge(turn, [0.35, 0.], edge(0.5), soft),
                    gauge(turn, [0.35, 0.], stepped, soft),
                ];
                for g in found {
                    assert_eq!(g.failed, !soft);
                    assert!(!soft || (0.5..0.6).contains(&g.width), "{}", g.width);
                }
            }
            // 阻挡带超过 1 mm，或前方隔着一段距离有整面阻挡。
            assert!(gauge(turn, [1., 0.], edge(1.5), true).failed);
            assert!(gauge(turn, [0.; 2], |_| [Some(body), Some([7., 12.])], true).failed);
            // 半径 0.59 mm 的实心圆件压入孔，带宽 0.138 mm。
            // 1 mm 上限会探到圆件另一侧，仍要保留原上限量到的宽度。
            let press = |[x, y]: [f64; 2]| {
                let r = x.hypot(y);
                [
                    (r <= 0.59).then_some(body),
                    (r >= 0.59 - 0.138).then_some(top),
                ]
            };
            for soft in [false, true] {
                let g = gauge(turn, [0.59 - 0.138 * 0.4, 0.], press, soft);
                assert!(
                    !g.failed && (0.13..=0.15).contains(&g.width),
                    "soft={soft} turn={turn} width={}",
                    g.width
                );
            }
        }
        // 端面整面压缩，深度不超过上限时不看宽度。
        for (depth, soft, failed) in [(0.65, false, true), (0.65, true, false), (1.2, true, true)] {
            let g = gauge(0., [0.; 2], |_| [Some(body), Some([-3., depth])], soft);
            assert_eq!(g.failed, failed);
            assert!(failed || g.depth == depth && g.width == 0.);
        }
    }

    #[test]
    fn changing_the_confirmed_parts_keeps_both_results() {
        let side = (0, 0, 1);
        let mut r = Relations::new(2, 1);
        r.add(
            0,
            [0.; 2],
            &[(Item::Part(0), [0., 5.]), (Item::Part(1), [-3., 0.65])],
        );
        let done = Gauge {
            done: 1,
            ..Gauge::default()
        };
        let hard = Gauge {
            failed: true,
            ..done
        };
        r.gauges = [
            BTreeMap::from([(side, hard)]),
            BTreeMap::from([(side, done)]),
        ];
        for soft in [vec![0], vec![1], vec![0, 1]] {
            assert_eq!(r.contacts(&soft.into_iter().collect()).count(), 1);
        }
        assert_eq!(r.contacts(&BTreeSet::from([2])).count(), 0);
        assert!(r.gauge(side, &BTreeSet::new()).failed);
    }

    #[test]
    fn sibling_overlap_selects_only_conflicting_pairs() {
        let witness = ([0.; 2], [[0.; 2]; 2]);
        let mut parts = vec![
            named("sleeve", [0., 0., 0.], [1., 1., 1.]),
            named("sleeve", [0., 0., 2.], [1., 1., 3.]),
            named("housing", [0.2, 0.2, 2.], [0.8, 0.8, 3.]),
            named("other", [0., 0., 2.], [1., 1., 3.]),
        ];
        let frame = Frame::new(0, [0., 0., 1.], &parts);
        let mut r = Relations::new(parts.len(), 1);
        let check = |r: &Relations, parts: &[Part], checked: &BTreeMap<Pair, usize>| {
            sibling_overlap(&frame, r, parts, 0, 0, 2, checked)
        };
        let none = BTreeMap::new();

        // 同款件的见证线在 1 至 RARE_HITS 条时选中，再多就不选。
        for hits in [1, RARE_HITS] {
            r.witnesses.insert(side(0, 1, 2), vec![witness; hits]);
            assert!(check(&r, &parts, &none).is_some());
        }
        r.witnesses
            .insert(side(0, 1, 2), vec![witness; RARE_HITS + 1]);
        assert_eq!(check(&r, &parts, &none), None);
        // 同款件被别的件挡住。
        r.witnesses.remove(&side(0, 1, 2));
        r.witnesses.insert(side(0, 1, 3), vec![witness]);
        assert_eq!(check(&r, &parts, &none), None);
        // 同款件在相反方向被挡住。
        r.witnesses.remove(&side(0, 1, 3));
        r.witnesses.insert(side(1, 1, 2), vec![witness]);
        assert_eq!(check(&r, &parts, &none), None);
        r.witnesses.insert(side(0, 1, 2), vec![witness]);
        // 名称不同。
        parts[1].name = "other".into();
        assert_eq!(check(&r, &parts, &none), None);
        // 名称为空。
        parts[1].name = "sleeve".into();
        parts[0].name.clear();
        parts[1].name.clear();
        assert_eq!(check(&r, &parts, &none), None);
        // 这一对在这条轴上已取满。
        parts[0].name = "sleeve".into();
        parts[1].name = "sleeve".into();
        let full = BTreeMap::from([((0, 0, 2), SIBLING_LINES)]);
        assert_eq!(check(&r, &parts, &full), None);
        // a 自己已被这个件挡住。
        r.blockers[0][0].insert(2);
        assert_eq!(check(&r, &parts, &none), None);

        // a 被在位件 b 的同名件挡住。两个方向都查，避免把挡与被挡弄反。
        for exit in [0, 1] {
            let mut r = Relations::new(parts.len(), 1);
            let picked = |r: &Relations| sibling_overlap(&frame, r, &parts, exit, 2, 1, &none);
            for (hits, found) in [(1, true), (RARE_HITS, true), (RARE_HITS + 1, false)] {
                r.witnesses.insert(side(exit, 2, 0), vec![witness; hits]);
                assert_eq!(picked(&r).is_some(), found);
            }
            // 反过来是 a 挡住同名件，与 a 的退出无关。
            r.witnesses = BTreeMap::from([(side(exit, 0, 2), vec![witness])]);
            assert_eq!(picked(&r), None);
        }
    }

    #[test]
    fn sibling_recheck_resumes_from_last_line_in_other_direction() {
        let witness = ([0.; 2], [[0.; 2]; 2]);
        let parts = vec![
            named("sleeve", [0., 0., 0.], [1., 1., 1.]),
            named("sleeve", [0., 0., 2.], [1., 1., 3.]),
            named("housing", [0.2, 0.2, 0.5], [0.8, 0.8, 3.]),
        ];
        let frame = Frame::new(0, [0., 0., 1.], &parts);
        let mut r = Relations::new(parts.len(), 1);
        r.witnesses.insert(side(0, 1, 2), vec![witness]);
        let mut checked = BTreeMap::new();

        let start = sibling_overlap(&frame, &r, &parts, 0, 0, 2, &checked).map(|(_, n)| n);
        assert_eq!(start, Some(PAIR_LINES + 1));

        // 正向在第 40 条之后见到阻挡并停止，记下已取到的序号。
        checked.insert((0, 0, 2), 40);
        r.blockers[0][0].insert(2);
        assert_eq!(sibling_overlap(&frame, &r, &parts, 0, 0, 2, &checked), None);

        // 反向仍选中，从上次的下一条接着取。
        r.witnesses.insert(side(1, 1, 2), vec![witness]);
        let start = sibling_overlap(&frame, &r, &parts, 1, 0, 2, &checked).map(|(_, n)| n);
        assert_eq!(start, Some(41));

        checked.insert((0, 0, 2), SIBLING_LINES);
        assert_eq!(sibling_overlap(&frame, &r, &parts, 1, 0, 2, &checked), None);
    }

    #[test]
    fn subassembly_and_whole_machine_keep_separate_present_sets() {
        let parts = vec![part(1.), part(1.), part(1.), part(1.)];
        let frames = vec![Frame::new(0, [0., 0., 1.], &parts)];
        let step = |assembly: usize, action: Action| Step {
            action,
            assembly,
            inner: None,
            later: BTreeSet::new(),
            hidden: BTreeSet::new(),
            crossed: BTreeSet::new(),
        };
        let steps = vec![
            step(1, Action::Base(2)),
            step(
                1,
                Action::Place {
                    parts: vec![3],
                    exit: 0,
                    free: 1,
                },
            ),
            step(0, Action::Base(0)),
            step(
                0,
                Action::Place {
                    parts: vec![1],
                    exit: 0,
                    free: 1,
                },
            ),
        ];
        let mut pairs = Vec::new();
        walk_places(&steps, &frames, |_, a, b, _| pairs.push((a, b)));
        assert_eq!(pairs, [(3, 2), (1, 0)]);
    }

    type Shape<'a> = &'a dyn Fn(f64, f64) -> Option<[f64; 2]>;

    /// 沿轴从 0 到 `length` 的直管从另一件上抽出。两件的形状按半径和方位给出首末位置，
    /// 见证线取自两件都在的位置。
    fn pulled([inner, outer, length]: [f64; 3], forward: bool, shapes: [Shape; 2]) -> Gauge {
        let bore = Bore {
            center: [7., -3.],
            ends: [0., length],
            inner,
            outer,
            forward,
            area: [[-93., 107.], [-103., 97.]],
        };
        let spans = |at: [f64; 2]| {
            let angle = (at[1] + 3.).atan2(at[0] - 7.);
            let [tube, other] = shapes.map(|shape| shape(bore.radius(at), angle));
            if forward {
                [tube, other]
            } else {
                [other, tube]
            }
        };
        let mut witnesses = Vec::new();
        for r in 0..60 {
            for at in ring(bore.center, inner - 0.44 + f64::from(r) * 0.11 + 0.01, 400) {
                if let [Some(a), Some(b)] = spans(at)
                    && blocks(a, b, SHALLOW_MM)[0]
                {
                    witnesses.push((at, [a, b]));
                }
            }
        }
        assert!(!witnesses.is_empty());
        let mut gauge = Gauge::default();
        let settled = gauge.settle(&witnesses, true, std::slice::from_ref(&bore), |points| {
            Ok(points.iter().map(|&at| spans(at)).collect())
        });
        assert!(settled.is_ok() && (gauge.failed || gauge.done == witnesses.len()));
        // 见证线分几批加入，结论与一次量完相同。
        let mut parts = Gauge::default();
        for end in (1..=4).map(|n| (witnesses.len() * n).div_ceil(4)) {
            if !parts.failed {
                let bores = std::slice::from_ref(&bore);
                let settled = parts.settle(&witnesses[..end], true, bores, |points| {
                    Ok(points.iter().map(|&at| spans(at)).collect())
                });
                assert!(settled.is_ok());
            }
        }
        assert_eq!(parts.failed, gauge.failed);
        assert!(gauge.failed || parts.expansion == gauge.expansion);
        gauge
    }

    /// 边长 6.4 的方截面，棱角倒圆到 `corner`。
    fn square(turn: f64, corner: f64) -> impl Fn(f64, f64) -> bool {
        move |r, angle| {
            let (y, x) = (angle + turn).sin_cos();
            r <= corner && (r * x).abs() <= 3.2 && (r * y).abs() <= 3.2
        }
    }

    #[test]
    fn a_tube_expands_over_the_corners_of_what_it_holds() {
        let size = [3.25, 3.5, 50.];
        let tube: Shape = &|r, _| (3.25..=3.5).contains(&r).then_some([0., 50.]);
        for forward in [false, true] {
            for turn in [0., 0.4, 1., 2.5] {
                let g = pulled(
                    size,
                    forward,
                    [tube, &|r, t| square(turn, 4.)(r, t).then_some([-7., 57.])],
                );
                assert!(!g.failed && (0.75..0.86).contains(&g.expansion));
                let high = pulled(
                    size,
                    forward,
                    [tube, &|r, t| square(turn, 4.4)(r, t).then_some([-7., 57.])],
                );
                assert!(high.failed);
            }
            // 管内件自身是空心的。
            let hollow = pulled(
                size,
                forward,
                [tube, &|r, t| {
                    (r >= 2.9 && square(0., 4.)(r, t)).then_some([-7., 57.])
                }],
            );
            assert!(!hollow.failed && hollow.expansion > 0.7);
            // 台肩在低端压进 0.02 mm，只能朝另一端抽出。
            let shoulder = pulled(
                size,
                forward,
                [tube, &|r, t| {
                    let shaft = square(0., 4.)(r, t).then_some([-7., 57.]);
                    shaft.or((r <= 10.).then_some([-7., 0.02]))
                }],
            );
            assert_eq!(shoulder.failed, !forward);
        }
    }

    #[test]
    fn a_witness_on_a_sharp_corner_is_still_within_the_expansion() {
        let bore = Bore {
            center: [0.; 2],
            ends: [0., 50.],
            inner: 3.25,
            outer: 3.8,
            forward: true,
            area: [[-4., 4.]; 2],
        };
        // 棱尖在半径 3.606，逐圈取线在有些转角上漏过它。
        let spans = |turn: f64, [u, v]: [f64; 2]| {
            let (r, (y, x)) = (u.hypot(v), (v.atan2(u) + turn).sin_cos());
            let tube = (3.25..=3.8).contains(&r).then_some([0., 50.]);
            let held = (r * x).abs().max((r * y).abs()) <= 2.55;
            [tube, held.then_some([-7., 57.])]
        };
        for turn in (0..30).map(|n| f64::from(n) * 0.013) {
            let (y, x) = (std::f64::consts::FRAC_PI_4 - turn).sin_cos();
            let witness = ([3.605 * x, 3.605 * y], [[0., 50.], [-7., 57.]]);
            let mut gauge = Gauge::default();
            let bores = std::slice::from_ref(&bore);
            let settled = gauge.settle(&[witness], true, bores, |points| {
                Ok(points.iter().map(|&at| spans(turn, at)).collect())
            });
            assert!(settled.is_ok() && !gauge.failed, "{turn}");
        }
    }

    #[test]
    fn a_later_witness_inside_the_bore_withdraws_the_expansion() {
        let bore = Bore {
            center: [0.; 2],
            ends: [0., 50.],
            inner: 3.25,
            outer: 3.5,
            forward: true,
            area: [[-4., 4.]; 2],
        };
        // 内壁的窄筋在管内各圈取线之间，边缘与管内件只相叠一点，单看按原上限可以越过。
        let spans = |[u, v]: [f64; 2]| {
            let (r, t) = (u.hypot(v), v.atan2(u));
            let (y, x) = (t - std::f64::consts::PI / BATCH as f64).sin_cos();
            let rib = (2.7..=3.5).contains(&r) && r * x > 0. && (r * y).abs() <= 0.3;
            let tube = rib || (3.25..=3.5).contains(&r);
            let held = square(0., 4.)(r, t);
            [tube.then_some([0., 50.]), held.then_some([-7., 57.])]
        };
        let line = |at: [f64; 2]| (at, [[0., 50.], [-7., 57.]]);
        let witnesses = [line([2.404, 2.404]), line([2.7462, 0.5463])];
        let settle = |gauge: &mut Gauge, count: usize| {
            let bores = std::slice::from_ref(&bore);
            let settled = gauge.settle(&witnesses[..count], true, bores, |points| {
                Ok(points.iter().map(|&at| spans(at)).collect())
            });
            assert!(settled.is_ok());
        };
        let mut gauge = Gauge::default();
        settle(&mut gauge, 1);
        assert!(!gauge.failed && gauge.expansion > 0.);
        settle(&mut gauge, 2);
        assert!(gauge.failed);
    }

    #[test]
    fn expansion_does_not_replace_the_ordinary_limits() {
        // 平垫圈压入实心板，按深度放行；两端都够得着时才须胀开。
        let washer: Shape = &|r, _| (3.25..=6.).contains(&r).then_some([0., 2.]);
        let g = pulled(
            [3.25, 6., 2.],
            false,
            [washer, &|r, _| (r <= 10.).then_some([1.2, 9.])],
        );
        assert!(!g.failed && g.expansion == 0. && (g.depth - 0.8).abs() < 1e-9);
        // 芯柱和外杯是同一件，外杯与管外壁过盈 0.1 mm。
        let tube: Shape = &|r, _| (3.25..=3.5).contains(&r).then_some([0., 50.]);
        let g = pulled(
            [3.25, 3.5, 50.],
            true,
            [tube, &|r, _| {
                (r <= 2. || (3.4..=9.).contains(&r)).then_some([-7., 57.])
            }],
        );
        assert!(!g.failed && g.expansion == 0. && g.width >= 0.1);
        // 直管的凸缘在胀开范围以外被挡住。
        let collar: Shape = &|r, _| match r {
            3.25..=3.5 => Some([0., 50.]),
            3.5..=8. => Some([0., 2.]),
            _ => None,
        };
        let g = pulled(
            [3.25, 3.5, 50.],
            true,
            [collar, &|r, t| {
                let hook = (6.0..=9.).contains(&r).then_some([5., 9.]);
                square(0., 4.)(r, t).then_some([-7., 57.]).or(hook)
            }],
        );
        assert!(g.failed);
        // 内壁有一条窄筋，被管内件挡住。筋在管内各圈取线之间。
        let rib: Shape = &|r, t| {
            let (y, x) = (t - std::f64::consts::PI / BATCH as f64).sin_cos();
            let rib = r >= 2.8 && r * x > 0. && (r * y).abs() <= 0.1;
            (rib || (3.25..=3.5).contains(&r))
                .then_some([0., 50.])
                .filter(|_| r <= 3.5)
        };
        let g = pulled(
            [3.25, 3.5, 50.],
            true,
            [rib, &|r, _| {
                (r <= 2.9 || (3.3..=3.9).contains(&r)).then_some([-7., 57.])
            }],
        );
        assert!(g.failed);
        // 厚壁内埋着一圈。
        let thick: Shape = &|r, _| (5.0..=10.).contains(&r).then_some([0., 50.]);
        let g = pulled(
            [5., 10., 50.],
            true,
            [thick, &|r, _| {
                (r <= 5.3 || (6.2..=8.3).contains(&r)).then_some([-7., 57.])
            }],
        );
        assert!(g.failed);
        // 两端细、中间粗的实心件不是直管。
        let plug: Shape = &|r, _| match r {
            0.0..3.25 => Some([-5., 55.]),
            3.25..=3.5 => Some([0., 50.]),
            _ => None,
        };
        let g = pulled(
            [3.25, 3.5, 50.],
            true,
            [plug, &|r, _| (r <= 3.8).then_some([-9., 59.])],
        );
        assert!(g.failed);
    }

    #[test]
    fn a_thin_blade_through_a_wide_tube_is_not_missed() {
        let tube: Shape = &|r, _| (10.0..=10.5).contains(&r).then_some([0., 50.]);
        for turn in 0..40 {
            let turn = f64::from(turn) * 0.017;
            let g = pulled(
                [10., 10.5, 50.],
                true,
                [tube, &|r, t| {
                    let (y, x) = (t + turn).sin_cos();
                    let blade = r * x > 0. && r <= 12. && (r * y).abs() <= 0.25;
                    (blade || r <= 8.).then_some([-7., 57.])
                }],
            );
            assert!(g.failed, "{turn}");
        }
    }
}
