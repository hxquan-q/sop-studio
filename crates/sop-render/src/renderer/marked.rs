//! 在整机里标出几组零件：选看得见最多的方向，按像素数每件看不看得见，合成定位图和局部放大。

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f64::consts::{FRAC_PI_2, PI};
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::json;

use super::{Changes, LABEL_GROUP_COLORS, Part, Renderer, half_extent, parse_path};
use crate::RenderError;
use crate::camera::{Bounds, Orbit, Vec3, add, scale};
use crate::overlay::{self, Area, Marker, Shots, Stamp, Survey};
use crate::sheet::{Image, decode};

/// 试方向时的截图尺寸。
const TRIAL_SIZE: [u32; 2] = [640, 480];
/// 试方向时一行最多拍这么多件，均匀抽取：截图的耗时随件数涨。看不看得见仍在成图上逐件判定。
const TRIAL_PARTS: usize = 64;
/// 定位图最大的宽和高；按整机投影的宽高比缩掉一边的空白，但不小于最小边。
const LOCATION_SIZE: [f64; 2] = [1440.0, 1200.0];
const LOCATION_MIN_SIDE: f64 = 560.0;
/// 四周各留约 4%。
const FILL: f64 = 0.92;
const DETAIL_SIZE: [u32; 2] = [1200, 900];
/// 局部图视野是该件投影尺寸的倍数，且不小于这么多毫米。
const DETAIL_SPAN: f64 = 1.7;
const DETAIL_MIN_MM: f64 = 26.0;
/// 放大不到定位图的这个倍数，局部图看不出更多东西。
const DETAIL_ZOOM: f64 = 1.5;
/// 局部图另试的偏航转角和俯仰角：竖装的薄片、长杆从整机的机位看只剩一条边或一个端面。
const DETAIL_TURNS: [f64; 8] = [0.0, 45.0, -45.0, 90.0, -90.0, 135.0, -135.0, 180.0];
const DETAIL_PITCHES: [f64; 2] = [55.0, 35.0];
/// 只实拍形状最舒展的这么多个方向。
const DETAIL_TRIALS: usize = 6;
/// 整机的机位已经看得到最大投影的这么多，就不另选。
const DETAIL_BROAD: f64 = 0.6;
/// 别的方向要多看见这么多倍才换。
const DETAIL_BETTER: f64 = 1.2;
/// 画上承接件后，目标还看得见原来的这么多才画。
const SUPPORT_KEEPS: f64 = 0.9;
/// 参照件是整台大装配时一张截图要两三秒，客户端只等 30 秒：过了这个时间就用已经试过的方向，
/// 也不再找承接件。
const EXTRAS_BY: Duration = Duration::from_secs(12);
/// 按上一次截图的用时估计，这个时间前画不完的局部图不再出。
const DETAILS_BY: Duration = Duration::from_secs(20);
/// 间距不超过它（毫米）算贴着。
const TOUCH_MM: f64 = 0.05;
/// 找承接件时每个方向打这么多行、这么多列射线。
const PROBE_GRID: usize = 5;
/// 限时时全部局部图找承接件合用的时间，用完就不再找。
const SUPPORT_BUDGET: Duration = Duration::from_secs(3);
const SUPPORT_UNKNOWN: &str = "承接件可能未显示：没查出这一件贴着图外的哪个零件";
const SUPPORT_SKIPPED: &str = "承接件可能未显示：时间不够，没有查这一件贴着哪个零件";
const SUPPORT_COVERS: &str = "承接件未显示：画上会挡住这一件";
/// 从敞开一侧斜看的两个俯仰角：先看得出立体，深腔里的件要更陡。
const PITCHES: [f64; 2] = [60.0, 78.0];
const SIDE_PITCH: f64 = 20.0;
/// 这么多件看得见、目标的可见面积又占到这么多，就不再试别的方向。
const ENOUGH_PARTS: f64 = 0.95;
const ENOUGH_AREA: f64 = 0.15;
/// 可见面积只在件数相同时起作用；后面的方向要明显更好才换，各行的方向才一致。
const AREA_WEIGHT: f64 = 0.3;
const CLEARLY_BETTER: f64 = 0.02;
/// 件数不多于它时逐件画圈，否则只圈一处代表件。
pub const RINGED_PARTS: usize = 8;
/// 相机移到这么远（毫米），拍到的只有背景。
const FAR_AWAY: f64 = 1e5;

/// 一行 BOM 的全部实例，用 `LABEL_GROUP_COLORS` 里同一位置的颜色。
#[derive(Debug, Clone)]
pub struct MarkedRow {
    /// 画在图上的行号。
    pub number: u32,
    pub occurrences: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct MarkRequest {
    pub rows: Vec<MarkedRow>,
    /// 作白模衬底的实例。
    pub backdrop: Vec<String>,
    pub max_details: usize,
    /// 调用方会超时：到时间就少试方向、少出局部图。
    pub time_limited: bool,
}

/// 一次出图已用的时间；不限时的调用永远不算过点。
#[derive(Clone, Copy)]
struct Clock {
    started: Instant,
    limited: bool,
}

impl Clock {
    /// 再用 `next` 会不会超过 `limit`。
    fn past(self, limit: Duration, next: Duration) -> bool {
        self.limited && self.started.elapsed() + next > limit
    }

    fn out_of_extras(self) -> bool {
        self.past(EXTRAS_BY, Duration::ZERO)
    }
}

/// 画面里的一件。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarkedPart {
    /// `rows` 和其中 `occurrences` 的序号。
    pub row: usize,
    pub index: usize,
    pub visible: bool,
}

#[derive(Debug, Clone)]
pub struct MarkedFigure {
    pub png: Vec<u8>,
    pub size: [u32; 2],
    pub view_direction: [f64; 3],
    pub target: [f64; 3],
    pub distance: f64,
    /// 从下方看的图转了 180°，敞开的一侧朝上。
    pub turned: bool,
    pub parts: Vec<MarkedPart>,
    /// 目标的可见像素占画面的比例。
    pub focus_share: f64,
    /// 除 `backdrop` 外还画了的承接件。
    pub supports: Vec<String>,
    /// 周围有更大的零件却没画出承接件时的说明。
    pub support_note: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct Marked {
    pub location: MarkedFigure,
    /// 局部放大和它对应 `rows` 的序号。
    pub details: Vec<(usize, MarkedFigure)>,
}

/// 一件自己的场景实体，和它周围可能承接它的零件。
#[derive(Debug, Clone, Default)]
pub struct Surroundings {
    pub bodies: Vec<String>,
    /// 实例路径和它的场景实体。
    pub around: Vec<(String, Vec<String>)>,
    /// 还有更大的零件没列进 `around`。
    pub partial: bool,
}

/// 由调用方给出 `rows[row].occurrences[index]` 的周围。
pub type Around<'a> = dyn Fn(usize, usize) -> Result<Surroundings, RenderError> + 'a;

struct Target {
    row: usize,
    index: usize,
    bounds: Bounds,
    path: Vec<u64>,
}

struct Scene {
    targets: Vec<Target>,
    backdrop: Vec<Vec<u64>>,
    colors: Vec<[u8; 3]>,
    /// 只有背景的截图，按尺寸和是否转向各留一张。背景是竖直渐变，转过的不能和没转的混用。
    empties: HashMap<([u32; 2], bool), Rc<Image>>,
}

/// 相机加上成图时的转向；坐标都按转好的图算。
#[derive(Clone, Copy)]
struct Eye {
    orbit: Orbit,
    size: [u32; 2],
}

impl Eye {
    fn turned(&self) -> bool {
        self.orbit.pitch < 0.0
    }

    /// 包围盒投影到成图上的范围和是否伸到画外，全在画外为空。
    fn area(&self, bounds: Bounds) -> Option<(Area, bool)> {
        self.projected_area(bounds, self.turned())
    }

    fn projected_area(&self, bounds: Bounds, turned: bool) -> Option<(Area, bool)> {
        let [width, height] = self.size.map(f64::from);
        let [mut x, mut y] = self
            .orbit
            .project(bounds.center(), self.size[0], self.size[1]);
        if turned {
            [x, y] = [width - x, height - y];
        }
        let (half_x, half_y) = half_extent(bounds, self.orbit.right(), self.orbit.up());
        let density = self.orbit.pixels_per_unit(self.size[1]);
        let span = |center: f64, half: f64, end: f64| {
            let from = (center - half * density - 1.0).floor().max(0.0);
            let to = (center + half * density + 1.0).ceil().min(end);
            (from < to).then_some((from as usize, to as usize))
        };
        let cut = |center: f64, half: f64, end: f64| {
            center - half * density < 0.0 || center + half * density > end
        };
        let (left, right) = span(x, half_x, width)?;
        let (top, bottom) = span(y, half_y, height)?;
        let area = Area {
            left,
            top,
            right,
            bottom,
        };
        Some((area, cut(x, half_x, width) || cut(y, half_y, height)))
    }
}

/// 局部截图沿用原相机方向，不做定位图的上下翻转。
pub(super) fn local_area(orbit: Orbit, size: [u32; 2], bounds: Bounds) -> Option<Area> {
    Eye { orbit, size }
        .projected_area(bounds, false)
        .map(|(area, _)| area)
}

struct Look {
    shots: Shots,
    empty: Rc<Image>,
    stamps: Vec<Stamp>,
    /// 各 stamp 对应的目标序号。
    drawn: Vec<usize>,
    survey: Survey,
}

impl Look {
    fn coverage(&self, target: usize) -> Option<&overlay::Coverage> {
        let at = self.drawn.iter().position(|&i| i == target)?;
        Some(&self.survey.parts[at])
    }
}

/// 投影互不重叠的件归一批，一张截图就能分清每个像素是哪件的。试方向时同一行的件不分开，
/// 几百件的行才拍得快。
fn batches(areas: &[(usize, Area)], trial: bool) -> Vec<usize> {
    let mut groups: Vec<Vec<(usize, Area)>> = Vec::new();
    areas
        .iter()
        .map(|&(row, area)| {
            let clash =
                |other: &(usize, Area)| !(trial && other.0 == row) && other.1.overlaps(&area);
            let slot = groups
                .iter()
                .position(|group| !group.iter().any(clash))
                .unwrap_or_else(|| {
                    groups.push(Vec::new());
                    groups.len() - 1
                });
            groups[slot].push((row, area));
            slot
        })
        .collect()
}

fn location_size(whole: Bounds, yaw: f64, pitch: f64) -> [u32; 2] {
    let orbit = Orbit::framing(whole, yaw, pitch, 1.0, 1.0);
    let (half_x, half_y) = half_extent(whole, orbit.right(), orbit.up());
    let [width, height] = LOCATION_SIZE;
    let scale = (width / half_x).min(height / half_y);
    [half_x, half_y].map(|half| (half * scale).max(LOCATION_MIN_SIDE).round() as u32)
}

/// 画面水平边与整机长边平行时的偏航角。
fn level_yaw(whole: Bounds) -> f64 {
    let long = |i: usize| whole.max[i] - whole.min[i];
    if long(1) > long(0) { FRAC_PI_2 } else { 0.0 }
}

/// 上下两侧各两个陡视角。
fn opening_views(yaw: f64) -> [(f64, f64); 4] {
    let [slant, steep] = PITCHES.map(f64::to_radians);
    [(yaw, -slant), (yaw, -steep), (yaw, slant), (yaw, steep)]
}

/// 其余侧面，`side` 是敞开一侧的俯仰符号。
fn side_views(yaw: f64, side: f64) -> Vec<(f64, f64)> {
    let slant = PITCHES[0].to_radians() * side;
    let low = SIDE_PITCH.to_radians() * side;
    let mut views = Vec::new();
    for turn in [PI, FRAC_PI_2, -FRAC_PI_2] {
        views.extend([(yaw + turn, slant), (yaw + turn, -slant)]);
    }
    views.extend([FRAC_PI_2, -FRAC_PI_2, 0.0, PI].map(|turn| (yaw + turn, low)));
    views
}

/// 每行均匀抽出的目标序号。
fn sample(targets: &[Target], rows: &[MarkedRow]) -> Vec<usize> {
    let step = |row: usize| rows[row].occurrences.len().div_ceil(TRIAL_PARTS);
    (0..targets.len())
        .filter(|&i| targets[i].index.is_multiple_of(step(targets[i].row)))
        .collect()
}

/// 从包围盒六面外向里打的射线，每面一格一条。
fn probes(bounds: Bounds) -> Vec<(Vec3, Vec3)> {
    let cells = || (0..PROBE_GRID).map(|i| (i as f64 + 0.5) / PROBE_GRID as f64);
    let mut rays = Vec::new();
    for axis in 0..3 {
        let [u, v] = [(axis + 1) % 3, (axis + 2) % 3];
        for (a, b) in cells().flat_map(|a| cells().map(move |b| (a, b))) {
            for (sign, face) in [
                (1.0, bounds.min[axis] - 1.0),
                (-1.0, bounds.max[axis] + 1.0),
            ] {
                let mut origin = [0.0; 3];
                origin[axis] = face;
                for (i, at) in [(u, a), (v, b)] {
                    origin[i] = bounds.min[i] + (bounds.max[i] - bounds.min[i]) * at;
                }
                let mut direction = [0.0; 3];
                direction[axis] = sign;
                rays.push((origin, direction));
            }
        }
    }
    rays
}

fn names(bodies: &[String]) -> Vec<&str> {
    bodies.iter().map(String::as_str).collect()
}

pub(super) fn parse_color(hex: &str) -> [u8; 3] {
    let value = u32::from_str_radix(&hex[1..], 16).unwrap_or_default();
    [16, 8, 0].map(|shift| (value >> shift) as u8)
}

impl Renderer {
    /// 出一张整机定位图，再给前几行各出一张局部放大。显示状态在返回前恢复。
    pub fn mark_rows(
        &mut self,
        request: &MarkRequest,
        around: &Around<'_>,
    ) -> Result<Marked, RenderError> {
        if self.session.is_broken() {
            return Err(RenderError::Broken);
        }
        let mut changes = Changes::default();
        let staged = self.stage_marks(request, around, &mut changes);
        self.settle(staged, &changes)
    }

    fn stage_marks(
        &mut self,
        request: &MarkRequest,
        around: &Around<'_>,
        changes: &mut Changes,
    ) -> Result<Marked, RenderError> {
        let clock = Clock {
            started: Instant::now(),
            limited: request.time_limited,
        };
        let mut tops = BTreeMap::new();
        let mut whole: Option<Bounds> = None;
        let mut tags = BTreeMap::new();
        let mut targets = Vec::new();
        for (row, marked) in request.rows.iter().enumerate() {
            for (index, occurrence) in marked.occurrences.iter().enumerate() {
                let part = self.member(&mut tops, occurrence)?;
                targets.push(Target {
                    row,
                    index,
                    bounds: part.bounds,
                    path: part.path.clone(),
                });
                whole = Some(whole.map_or(part.bounds, |all| all.union(part.bounds)));
                for body in &part.definitions {
                    tags.entry(body.id).or_insert(LABEL_GROUP_COLORS[row].1);
                }
            }
        }
        let mut backdrop = Vec::new();
        for occurrence in &request.backdrop {
            let part = self.member(&mut tops, occurrence)?;
            whole = Some(whole.map_or(part.bounds, |all| all.union(part.bounds)));
            for body in &part.definitions {
                tags.entry(body.id).or_insert(overlay::HOST_TAG);
            }
            backdrop.push(part.path);
        }
        let whole = whole.ok_or_else(|| RenderError::Invalid("没有要标出的实例".to_owned()))?;
        self.tag(&tags, changes)?;
        changes.identified = true;
        self.identify(true)?;
        let mut scene = Scene {
            targets,
            backdrop,
            colors: LABEL_GROUP_COLORS
                .iter()
                .map(|(_, color, _)| parse_color(color))
                .collect(),
            empties: HashMap::new(),
        };

        let all: Vec<usize> = (0..scene.targets.len()).collect();
        let tried = sample(&scene.targets, &request.rows);
        let (yaw, pitch) = self.choose_view(&mut scene, &tried, whole, clock, changes)?;
        let size = location_size(whole, yaw, pitch);
        let aspect = f64::from(size[0]) / f64::from(size[1]);
        let eye = Eye {
            orbit: Orbit::framing(whole, yaw, pitch, aspect, FILL),
            size,
        };
        let begun = Instant::now();
        let look = self.look(&mut scene, eye, &all, changes)?;
        // 最近一次成图截图的用时。
        let mut last = begun.elapsed();

        // 每行看得最全的一件，局部图放大它，件数多时也只圈它。
        let best: Vec<Option<usize>> = (0..request.rows.len())
            .map(|row| {
                (0..look.drawn.len())
                    .filter(|&i| scene.targets[look.drawn[i]].row == row)
                    .max_by(|&a, &b| {
                        let rank = |i: usize| {
                            let part = &look.survey.parts[i];
                            ((part.share() * 10.0).round() as u32, part.seen)
                        };
                        // 并列取靠前的。
                        rank(a).cmp(&rank(b)).then(b.cmp(&a))
                    })
            })
            .collect();
        let detailed: Vec<(usize, usize)> = best
            .iter()
            .enumerate()
            .filter_map(|(row, best)| {
                let target = look.drawn[(*best)?];
                worth_detail(scene.targets[target].bounds, eye).then_some((row, target))
            })
            .take(request.max_details)
            .collect();

        // 机位比承接件要紧，先给各行选好；定位图里看不见的先选。
        let hidden_first = |&(_, target): &(usize, usize)| {
            look.coverage(target)
                .is_some_and(overlay::Coverage::visible)
        };
        let mut order = detailed.clone();
        order.sort_by_key(hidden_first);
        let mut eyes = BTreeMap::new();
        for (row, target) in order {
            let eye = self.choose_detail(&mut scene, target, eye, clock, changes)?;
            eyes.insert(row, eye);
        }

        let mut details = Vec::new();
        let mut budget = if clock.limited {
            SUPPORT_BUDGET
        } else {
            Duration::MAX
        };
        for (row, target) in detailed {
            if clock.past(DETAILS_BY, last) {
                break;
            }
            let eye = eyes[&row];
            let begun = Instant::now();
            let mut look = self.look(&mut scene, eye, &all, changes)?;
            last = begun.elapsed();
            let near = around(row, scene.targets[target].index)?;
            if clock.out_of_extras() {
                budget = Duration::ZERO;
            }
            let unknown = if budget.is_zero() {
                SUPPORT_SKIPPED
            } else {
                SUPPORT_UNKNOWN
            };
            let mut drawn = self.supports(&scene.targets[target], &near, &mut budget, changes)?;
            let mut note =
                (drawn.is_empty() && (near.partial || !near.around.is_empty())).then_some(unknown);
            if !drawn.is_empty() {
                let own = scene.backdrop.len();
                let mut hosts = BTreeMap::new();
                for occurrence in &drawn {
                    let part = self.member(&mut tops, occurrence)?;
                    hosts.extend(part.definitions.iter().map(|b| (b.id, overlay::HOST_TAG)));
                    scene.backdrop.push(part.path);
                }
                hosts.retain(|id, _| !tags.contains_key(id));
                self.tag(&hosts, changes)?;
                let held = self.look(&mut scene, eye, &all, changes)?;
                scene.backdrop.truncate(own);
                let seen = |look: &Look| look.coverage(target).map_or(0, |part| part.seen) as f64;
                if seen(&held) >= seen(&look) * SUPPORT_KEEPS {
                    look = held;
                } else {
                    drawn.clear();
                    note = Some(SUPPORT_COVERS);
                }
            }
            let mut image = overlay::compose(&look.shots, &look.empty, &look.stamps, &look.survey);
            overlay::mark_corner(&mut image, request.rows[row].number, scene.colors[row]);
            let mut detail = figure(&scene, eye, &look, &image)?;
            detail.supports = drawn;
            detail.support_note = note;
            // 只有包围盒碰到画面、或被画面裁掉又看不见的件，不算在图里。
            let mut kept = look.survey.parts.iter().map(overlay::Coverage::counts);
            detail.parts.retain(|_| kept.next().unwrap_or(false));
            details.push((row, detail));
        }

        let mut image = overlay::compose(&look.shots, &look.empty, &look.stamps, &look.survey);
        let markers: Vec<Marker> = (0..look.drawn.len())
            .filter_map(|i| {
                let row = scene.targets[look.drawn[i]].row;
                let marked = &request.rows[row];
                let chosen = best[row] == Some(i);
                (chosen || marked.occurrences.len() <= RINGED_PARTS).then(|| Marker {
                    part: i,
                    area: look.survey.parts[i].area,
                    number: marked.number,
                    color: scene.colors[row],
                    double: chosen && details.iter().any(|(own, _)| *own == row),
                })
            })
            .collect();
        overlay::mark(&mut image, &look.survey, &markers);
        let location = figure(&scene, eye, &look, &image)?;
        Ok(Marked { location, details })
    }

    /// 给组件定义设识别色：整件一个颜色，STEP 自带的面颜色也盖得住，和背景、和别的件都分得清。
    fn tag(
        &mut self,
        colors: &BTreeMap<u64, &str>,
        changes: &mut Changes,
    ) -> Result<(), RenderError> {
        for (component, color) in colors {
            changes.tagged.push(*component);
            self.session.command(
                "component.set_color",
                json!({ "component": component, "color": color }),
                super::STEP_TIMEOUT,
            )?;
        }
        Ok(())
    }

    /// 顶层实例一次查全，下面的件从中取；几百件逐个查要好几秒。
    fn member(
        &mut self,
        tops: &mut BTreeMap<u64, Part>,
        occurrence: &str,
    ) -> Result<Part, RenderError> {
        let path = parse_path(occurrence)?;
        let top = match tops.entry(path[0]) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(slot) => slot.insert(self.part(&path[..1])?),
        };
        let definitions: Vec<_> = top
            .definitions
            .iter()
            .filter(|body| body.path.starts_with(&path))
            .cloned()
            .collect();
        let bounds = definitions
            .iter()
            .filter_map(|body| body.bounds)
            .reduce(Bounds::union)
            .ok_or_else(|| RenderError::Protocol(format!("实例 {occurrence} 没有实体包围盒")))?;
        Ok(Part {
            path,
            name: String::new(),
            bounds,
            definitions,
        })
    }

    /// 画承接件要用的零件。查不出时为空，不影响主图。
    fn supports(
        &mut self,
        target: &Target,
        near: &Surroundings,
        budget: &mut Duration,
        changes: &mut Changes,
    ) -> Result<Vec<String>, RenderError> {
        if near.around.is_empty() || budget.is_zero() {
            return Ok(Vec::new());
        }
        let started = Instant::now();
        let found = self.touching(target, near, changes);
        *budget = budget.saturating_sub(started.elapsed());
        match found {
            // 引擎拒绝这次查询时会话还能用。
            Err(_) if !self.session.is_broken() => Ok(Vec::new()),
            found => found,
        }
    }

    /// 贴着这一件的零件：先找它的外表面，再从表面向外打短射线。实体间的精确比较遇到大件要几十秒，
    /// 超时会断掉会话；射线最多一两秒。
    fn touching(
        &mut self,
        target: &Target,
        near: &Surroundings,
        changes: &mut Changes,
    ) -> Result<Vec<String>, RenderError> {
        let mut paths = vec![target.path.clone()];
        for (occurrence, _) in &near.around {
            paths.push(parse_path(occurrence)?);
        }
        // 射线只碰得到正在显示的实体。
        self.isolate(&paths.iter().collect::<Vec<_>>(), changes)?;
        let inward = probes(target.bounds);
        let (hits, _) = self.body_rays(&inward, &names(&near.bodies))?;
        let outward: Vec<(Vec3, Vec3)> = inward
            .iter()
            .zip(&hits)
            .filter_map(|((_, direction), hits)| {
                let inside = add(hits.first()?.point, scale(*direction, TOUCH_MM));
                Some((inside, scale(*direction, -1.0)))
            })
            .collect();
        if outward.is_empty() {
            return Ok(Vec::new());
        }
        let bodies: Vec<&str> = near.around.iter().flat_map(|(_, own)| names(own)).collect();
        let (hits, _) = self.body_rays(&outward, &bodies)?;
        let touched: BTreeSet<&str> = hits
            .iter()
            .flatten()
            .filter(|hit| hit.depth <= 2.0 * TOUCH_MM)
            .filter_map(|hit| {
                let path = hit.occurrence.as_deref()?;
                near.around
                    .iter()
                    .map(|(root, _)| root.as_str())
                    .find(|root| {
                        path.strip_prefix(root)
                            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                    })
            })
            .collect();
        Ok(touched.into_iter().map(str::to_owned).collect())
    }

    /// 按可见件数选方向：先看上下两侧，看不全再看其余侧面。
    fn choose_view(
        &mut self,
        scene: &mut Scene,
        tried: &[usize],
        whole: Bounds,
        clock: Clock,
        changes: &mut Changes,
    ) -> Result<(f64, f64), RenderError> {
        let yaw = level_yaw(whole);
        let aspect = f64::from(TRIAL_SIZE[0]) / f64::from(TRIAL_SIZE[1]);
        let mut score = |renderer: &mut Self, (yaw, pitch): (f64, f64)| {
            let eye = Eye {
                orbit: Orbit::framing(whole, yaw, pitch, aspect, FILL),
                size: TRIAL_SIZE,
            };
            let look = renderer.look(scene, eye, tried, changes)?;
            let parts = &look.survey.parts;
            let count = |f: fn(&overlay::Coverage) -> usize| parts.iter().map(f).sum::<usize>();
            let shown =
                count(|part| usize::from(part.visible())) as f64 / tried.len().max(1) as f64;
            let area = count(|part| part.seen) as f64 / count(|part| part.full).max(1) as f64;
            let lines = overlay::outline_pixels(&look.shots.scene);
            Ok::<_, RenderError>((shown, area, lines))
        };
        let views = opening_views(yaw);
        let enough = |(_, (shown, area, _)): &Seen| *shown >= ENOUGH_PARTS && *area >= ENOUGH_AREA;
        let mut sides = [
            vec![(views[0], score(self, views[0])?)],
            vec![(views[2], score(self, views[2])?)],
        ];
        let full = [enough(&sides[0][0]), enough(&sides[1][0])];
        for (side, steep) in [(0, views[1]), (1, views[3])] {
            // 另一侧已经看全、这一侧看不全，不再往这一侧试。
            if full[side] || !full[1 - side] {
                sides[side].push((steep, score(self, steep)?));
            }
        }
        let below = sides[0][0].1.2 >= sides[1][0].1.2;
        if !below {
            sides.reverse();
        }
        let mut best = pick_view(None, &sides.concat());
        if !best.as_ref().is_some_and(enough) {
            let mut seen = Vec::new();
            for view in side_views(yaw, if below { -1.0 } else { 1.0 }) {
                if clock.out_of_extras() {
                    break;
                }
                seen.push((view, score(self, view)?));
            }
            best = pick_view(best, &seen);
        }
        Ok(best.map_or(views[0], |(view, _)| view))
    }

    /// 局部图的机位：整机的机位看得出形状就沿用，否则换到看见最多的方向，被挡住的部分算一半。
    fn choose_detail(
        &mut self,
        scene: &mut Scene,
        target: usize,
        location: Eye,
        clock: Clock,
        changes: &mut Changes,
    ) -> Result<Eye, RenderError> {
        let bounds = scene.targets[target].bounds;
        let current = location.orbit;
        let views = detail_views(bounds, current);
        if views.is_empty() || clock.out_of_extras() {
            return Ok(detail_eye(bounds, current, DETAIL_SIZE));
        }
        let mut trials = Vec::new();
        for orbit in std::iter::once(current).chain(views) {
            let eye = detail_eye(bounds, orbit, TRIAL_SIZE);
            let scale = eye.orbit.pixels_per_unit(TRIAL_SIZE[1]).powi(2);
            let full = self.silhouette(scene, target, eye, changes)? as f64 / scale;
            trials.push((eye, scale, full));
        }
        trials[1..].sort_by(|a, b| b.2.total_cmp(&a.2));
        let all: Vec<usize> = (0..scene.targets.len()).collect();
        let mut best: Option<(Orbit, f64)> = None;
        for (eye, scale, full) in trials {
            // 一点没被挡住也好不了多少的方向，不用拍整个场景。
            if best.is_some_and(|(_, most)| full <= most * DETAIL_BETTER)
                || (best.is_some() && clock.out_of_extras())
            {
                break;
            }
            let look = self.look(scene, eye, &all, changes)?;
            let seen = look.coverage(target).map_or(0, |part| part.seen) as f64 / scale;
            let shown = f64::midpoint(seen, full);
            if best.is_none_or(|(_, most)| shown > most * DETAIL_BETTER) {
                best = Some((eye.orbit, shown));
            }
        }
        let orbit = best.map_or(current, |(orbit, _)| orbit);
        Ok(detail_eye(bounds, orbit, DETAIL_SIZE))
    }

    /// 单独一件占多少像素。
    fn silhouette(
        &mut self,
        scene: &mut Scene,
        target: usize,
        eye: Eye,
        changes: &mut Changes,
    ) -> Result<usize, RenderError> {
        self.isolate(&[&scene.targets[target].path], changes)?;
        let alone = self.snap(eye)?;
        let empty = self.empty(scene, eye, changes)?;
        Ok(overlay::drawn_pixels(&alone, &empty))
    }

    fn empty(
        &mut self,
        scene: &mut Scene,
        eye: Eye,
        changes: &mut Changes,
    ) -> Result<Rc<Image>, RenderError> {
        if let Some(known) = scene.empties.get(&(eye.size, eye.turned())) {
            return Ok(Rc::clone(known));
        }
        // 画外的件也耗时，只留一件。
        self.isolate(&[&scene.targets[0].path], changes)?;
        let mut away = eye;
        away.orbit.target = add(eye.orbit.target, scale(eye.orbit.right(), FAR_AWAY));
        let empty = Rc::new(self.snap(away)?);
        scene
            .empties
            .insert((eye.size, eye.turned()), Rc::clone(&empty));
        Ok(empty)
    }

    /// 拍一组同机位的截图，数 `among` 里各件的像素。
    fn look(
        &mut self,
        scene: &mut Scene,
        eye: Eye,
        among: &[usize],
        changes: &mut Changes,
    ) -> Result<Look, RenderError> {
        let mut drawn = Vec::new();
        let mut areas = Vec::new();
        let mut cuts = Vec::new();
        for &i in among {
            let target = &scene.targets[i];
            if let Some((area, cut)) = eye.area(target.bounds) {
                drawn.push(i);
                areas.push((target.row, area));
                cuts.push(cut);
            }
        }
        let slots = batches(&areas, eye.size == TRIAL_SIZE);
        let paths: Vec<&Vec<u64>> = drawn.iter().map(|&i| &scene.targets[i].path).collect();
        let everything: Vec<&Vec<u64>> =
            scene.backdrop.iter().chain(paths.iter().copied()).collect();
        self.isolate(&everything, changes)?;
        let whole = self.snap(eye)?;
        self.isolate(&paths, changes)?;
        let targets = self.snap(eye)?;
        let mut solos = Vec::new();
        let count = slots.iter().max().map_or(0, |last| last + 1);
        if count > 1 {
            for slot in 0..count {
                let batch: Vec<&Vec<u64>> = paths
                    .iter()
                    .zip(&slots)
                    .filter(|(_, own)| **own == slot)
                    .map(|(path, _)| *path)
                    .collect();
                self.isolate(&batch, changes)?;
                solos.push(self.snap(eye)?);
            }
        }
        let empty = self.empty(scene, eye, changes)?;
        let shots = Shots {
            scene: whole,
            targets,
            solos,
        };
        let stamps: Vec<Stamp> = areas
            .into_iter()
            .zip(slots)
            .zip(cuts)
            .map(|(((row, area), solo), cut)| Stamp {
                area,
                solo,
                color: scene.colors[row],
                cut,
            })
            .collect();
        let survey = overlay::survey(&shots, &empty, &stamps);
        Ok(Look {
            shots,
            empty,
            stamps,
            drawn,
            survey,
        })
    }

    fn isolate(&mut self, paths: &[&Vec<u64>], changes: &mut Changes) -> Result<(), RenderError> {
        changes.isolated = true;
        self.visibility(json!({ "visible": true, "isolate": true, "paths": paths }))
    }

    fn snap(&mut self, eye: Eye) -> Result<Image, RenderError> {
        let mut image = decode(&self.screenshot(eye.orbit, eye.size)?)?;
        if eye.turned() {
            overlay::turn(&mut image);
        }
        Ok(image)
    }
}

/// 一个方向和它的可见件数占比、可见面积占比、轮廓线像素数。
type Seen = ((f64, f64), (f64, f64, usize));

fn pick_view(best: Option<Seen>, seen: &[Seen]) -> Option<Seen> {
    let score = |(_, (shown, area, _)): &Seen| shown + AREA_WEIGHT * area;
    seen.iter().fold(best, |best, next| match best {
        Some(best) if score(next) <= score(&best) + CLEARLY_BETTER => Some(best),
        _ => Some(*next),
    })
}

/// 包围盒沿视线的投影面积。
fn facing_area(bounds: Bounds, orbit: Orbit) -> f64 {
    let size: [f64; 3] = std::array::from_fn(|i| bounds.max[i] - bounds.min[i]);
    let forward = orbit.forward();
    (0..3)
        .map(|i| forward[i].abs() * size[(i + 1) % 3] * size[(i + 2) % 3])
        .sum()
}

/// 比 `current` 更能看出这件形状的方向，和它在上下同一侧；它已经够好时为空。
fn detail_views(bounds: Bounds, current: Orbit) -> Vec<Orbit> {
    let mut views: Vec<Orbit> = DETAIL_TURNS
        .iter()
        .flat_map(|turn| {
            DETAIL_PITCHES.map(|pitch| Orbit {
                yaw: current.yaw + turn.to_radians(),
                pitch: pitch.to_radians().copysign(current.pitch),
                ..current
            })
        })
        .collect();
    let area = |orbit: &Orbit| facing_area(bounds, *orbit);
    views.sort_by(|a, b| area(b).total_cmp(&area(a)));
    if views
        .first()
        .is_none_or(|widest| area(&current) >= area(widest) * DETAIL_BROAD)
    {
        return Vec::new();
    }
    views.truncate(DETAIL_TRIALS);
    views
}

/// 放大不了多少时不出局部图。
fn worth_detail(bounds: Bounds, location: Eye) -> bool {
    let detail = detail_eye(bounds, location.orbit, DETAIL_SIZE);
    detail.orbit.pixels_per_unit(DETAIL_SIZE[1])
        >= DETAIL_ZOOM * location.orbit.pixels_per_unit(location.size[1])
}

/// 从 `orbit` 的方向放大一件。
fn detail_eye(bounds: Bounds, orbit: Orbit, size: [u32; 2]) -> Eye {
    let (half_x, half_y) = half_extent(bounds, orbit.right(), orbit.up());
    let aspect = f64::from(DETAIL_SIZE[0]) / f64::from(DETAIL_SIZE[1]);
    let height = (2.0 * DETAIL_SPAN * half_y.max(half_x / aspect)).max(DETAIL_MIN_MM);
    Eye {
        orbit: Orbit {
            target: bounds.center(),
            distance: height / crate::camera::VIEW_HEIGHT_PER_DISTANCE,
            ..orbit
        },
        size,
    }
}

fn figure(
    scene: &Scene,
    eye: Eye,
    look: &Look,
    image: &Image,
) -> Result<MarkedFigure, RenderError> {
    let seen: usize = look.survey.parts.iter().map(|part| part.seen).sum();
    Ok(MarkedFigure {
        png: overlay::finish(image)?,
        size: eye.size,
        view_direction: eye.orbit.forward(),
        target: eye.orbit.target,
        distance: eye.orbit.distance,
        turned: eye.turned(),
        parts: look
            .drawn
            .iter()
            .zip(&look.survey.parts)
            .map(|(&i, part)| MarkedPart {
                row: scene.targets[i].row,
                index: scene.targets[i].index,
                visible: part.visible(),
            })
            .collect(),
        focus_share: seen as f64 / (f64::from(eye.size[0]) * f64::from(eye.size[1])),
        supports: Vec::new(),
        support_note: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_keep_the_long_edge_level_and_ties_go_to_the_first() {
        let whole = Bounds {
            min: [0.0; 3],
            max: [100.0, 300.0, 20.0],
        };
        let yaw = level_yaw(whole);
        for (yaw, pitch) in opening_views(yaw) {
            let right = Orbit::framing(whole, yaw, pitch, 1.5, FILL).right();
            assert!((right[1].abs() - 1.0).abs() < 1e-9);
        }
        let seen = |pitch: f64, shown: f64, area: f64| ((yaw, pitch), (shown, area, 0));
        let first = pick_view(None, &[seen(1.0, 1.0, 0.5), seen(2.0, 1.0, 0.55)]);
        assert_eq!(first.map(|(view, _)| view.1), Some(1.0));
        let better = pick_view(first, &[seen(3.0, 1.0, 0.7)]);
        assert_eq!(better.map(|(view, _)| view.1), Some(3.0));
    }

    #[test]
    fn seen_from_below_the_picture_is_turned_and_projection_follows() -> Result<(), RenderError> {
        let whole = Bounds {
            min: [0.0; 3],
            max: [300.0, 200.0, 20.0],
        };
        let corner = Bounds {
            min: [0.0; 3],
            max: [10.0, 10.0, 10.0],
        };
        let [(yaw, below), _, (_, above), _] = opening_views(level_yaw(whole));
        let area = |pitch: f64| {
            Eye {
                orbit: Orbit::framing(whole, yaw, pitch, 1.5, FILL),
                size: [600, 400],
            }
            .area(corner)
            .map(|(area, _)| area)
            .ok_or_else(|| RenderError::Invalid("应在画面里".to_owned()))
        };
        let (below, above) = (area(below)?, area(above)?);
        assert!(above.right < 300 && below.left > 300, "{above:?} {below:?}");
        assert!(above.top > 200 && below.top > 200, "{above:?} {below:?}");
        Ok(())
    }

    #[test]
    fn an_upright_disc_gets_a_view_that_faces_it() {
        let whole = Bounds {
            min: [0.0; 3],
            max: [300.0, 200.0, 40.0],
        };
        let disc = Bounds {
            min: [100.0, 50.0, 0.0],
            max: [103.0, 70.0, 20.0],
        };
        let steep = Orbit::framing(whole, 0.0, -PITCHES[1].to_radians(), 1.5, FILL);
        let views = detail_views(disc, steep);
        assert_eq!(views.len(), DETAIL_TRIALS);
        assert!(views[0].pitch < 0.0 && views[0].forward()[0].abs() > 0.5);
        let label = Bounds {
            min: [100.0, 50.0, 0.0],
            max: [120.0, 70.0, 0.1],
        };
        assert!(detail_views(label, steep).is_empty());
    }

    #[test]
    fn large_rows_are_sampled_evenly_and_small_ones_kept() {
        let part = Bounds {
            min: [0.0; 3],
            max: [1.0; 3],
        };
        let sizes = [466, 3];
        let rows = sizes.map(|size| MarkedRow {
            number: 1,
            occurrences: vec![String::new(); size],
        });
        let targets: Vec<Target> = (0..2)
            .flat_map(|row| (0..sizes[row]).map(move |index| (row, index)))
            .map(|(row, index)| Target {
                row,
                index,
                bounds: part,
                path: Vec::new(),
            })
            .collect();
        let picked = sample(&targets, &rows);
        assert!(picked.len() <= TRIAL_PARTS + 3);
        assert_eq!(picked[..2], [0, 8]);
        assert_eq!(picked[picked.len() - 3..], [466, 467, 468]);
    }

    #[test]
    fn a_part_reaching_out_of_the_picture_is_cut() -> Result<(), RenderError> {
        let part = Bounds {
            min: [0.0; 3],
            max: [10.0, 10.0, 40.0],
        };
        let orbit = Orbit::framing(part, 0.0, -1.0, 4.0 / 3.0, FILL);
        let cut = |shift: f64| {
            let mut eye = Eye {
                orbit,
                size: DETAIL_SIZE,
            };
            eye.orbit.target = add(orbit.target, scale(orbit.up(), shift));
            eye.area(part)
                .map(|(_, cut)| cut)
                .ok_or_else(|| RenderError::Invalid("应在画面里".to_owned()))
        };
        assert!(!cut(0.0)?);
        assert!(cut(15.0)?);
        Ok(())
    }

    /// 背景是竖直渐变，正中画着显示出来的件；实例 1 是完全盖住实例 2 的外壳。
    struct Gradient {
        shown: Vec<u64>,
    }

    impl crate::session::Link for Gradient {
        fn tool(
            &mut self,
            name: &str,
            arguments: serde_json::Value,
            _: Duration,
        ) -> Result<serde_json::Value, RenderError> {
            if name != "screenshot" {
                let paths = arguments["params"]["paths"].as_array();
                self.shown = paths
                    .into_iter()
                    .flatten()
                    .filter_map(|path| path[0].as_u64())
                    .collect();
                return Ok(json!({}));
            }
            let side = |key: &str| arguments[key].as_u64().unwrap_or_default() as usize;
            let (width, height) = (side("width"), side("height"));
            let away = (0..3).any(|i| {
                arguments["camera"]["target"][i]
                    .as_f64()
                    .is_some_and(|v| v.abs() > FAR_AWAY / 10.0)
            });
            let mut pixels = Vec::with_capacity(width * height * 4);
            for y in 0..height {
                for x in 0..width {
                    let within =
                        |half: usize| x.abs_diff(width / 2) < half && y.abs_diff(height / 2) < half;
                    let shade = (240 - y * 60 / height) as u8;
                    let color = if away {
                        [shade; 3]
                    } else if self.shown.contains(&1) && within(200) {
                        [90, 120, 40]
                    } else if self.shown.contains(&2) && within(60) {
                        [200, 40, 40]
                    } else {
                        [shade; 3]
                    };
                    pixels.extend(color.into_iter().chain([255]));
                }
            }
            let png = crate::sheet::encode(width as u32, height as u32, &pixels)?;
            std::fs::write(arguments["path"].as_str().unwrap_or_default(), png)?;
            Ok(json!({}))
        }

        fn is_broken(&self) -> bool {
            false
        }

        fn mark_broken(&mut self) {}
    }

    #[test]
    fn a_covered_part_counts_nothing_from_above_or_below() -> Result<(), RenderError> {
        let dir = tempfile::tempdir()?;
        let mut renderer = Renderer {
            session: Box::new(Gradient { shown: Vec::new() }),
            version: "test".to_owned(),
            work_dir: dir.path().to_path_buf(),
            shots: 0,
        };
        let bounds = Bounds {
            min: [0.0; 3],
            max: [10.0; 3],
        };
        let mut scene = Scene {
            targets: vec![Target {
                row: 0,
                index: 0,
                bounds,
                path: vec![2],
            }],
            backdrop: vec![vec![1]],
            colors: vec![[250, 200, 20]],
            empties: HashMap::new(),
        };
        // 先从下方看，留下的空背景不能拿来比从上方看的图。
        for pitch in [-1.0, 1.0] {
            let eye = Eye {
                orbit: Orbit::framing(bounds, 0.0, pitch, 4.0 / 3.0, FILL),
                size: TRIAL_SIZE,
            };
            let look = renderer.look(&mut scene, eye, &[0], &mut Changes::default())?;
            let part = look.survey.parts[0];
            assert!(part.full > 10_000, "{part:?}");
            assert_eq!((part.seen, part.visible()), (0, false), "{pitch}: {part:?}");
        }
        Ok(())
    }

    #[test]
    fn overlapping_parts_are_shot_apart() {
        let area = |left: usize| Area {
            left,
            top: 0,
            right: left + 10,
            bottom: 10,
        };
        let parts = [(0, area(0)), (0, area(5)), (1, area(8)), (0, area(20))];
        assert_eq!(batches(&parts, false), [0, 1, 2, 0]);
        assert_eq!(batches(&parts, true), [0, 0, 1, 0]);
    }
}
