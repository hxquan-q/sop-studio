//! 在整机里标出几组零件：选看得见最多的方向，按像素数每件看不看得见，合成定位图和局部放大。

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::f64::consts::{FRAC_PI_2, PI};

use super::{
    Changes, LABEL_GROUP_COLORS, Part, Renderer, half_extent, parse_path, plan_appearance,
};
use crate::camera::{Bounds, Orbit};
use crate::overlay::{self, Area, Marker, Shots, Stamp, Survey};
use crate::sheet::{Image, decode};
use crate::{FocusTarget, RenderError, RenderStyle, ViewPurpose};

/// 试方向时的截图尺寸。
const TRIAL_SIZE: [u32; 2] = [640, 480];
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
const RINGED_PARTS: usize = 8;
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
}

#[derive(Debug, Clone)]
pub struct Marked {
    pub location: MarkedFigure,
    /// 局部放大和它对应 `rows` 的序号。
    pub details: Vec<(usize, MarkedFigure)>,
}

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

    /// 包围盒投影到成图上的范围，画外为空。
    fn area(&self, bounds: Bounds) -> Option<Area> {
        let [width, height] = self.size.map(f64::from);
        let [mut x, mut y] = self
            .orbit
            .project(bounds.center(), self.size[0], self.size[1]);
        if self.turned() {
            [x, y] = [width - x, height - y];
        }
        let (half_x, half_y) = half_extent(bounds, self.orbit.right(), self.orbit.up());
        let density = self.orbit.pixels_per_unit(self.size[1]);
        let span = |center: f64, half: f64, end: f64| {
            let from = (center - half * density - 1.0).floor().max(0.0);
            let to = (center + half * density + 1.0).ceil().min(end);
            (from < to).then_some((from as usize, to as usize))
        };
        let (left, right) = span(x, half_x, width)?;
        let (top, bottom) = span(y, half_y, height)?;
        Some(Area {
            left,
            top,
            right,
            bottom,
        })
    }
}

struct Look {
    shots: Shots,
    empty: Image,
    stamps: Vec<Stamp>,
    /// 各 stamp 对应的目标序号。
    drawn: Vec<usize>,
    survey: Survey,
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

fn parse_color(hex: &str) -> [u8; 3] {
    let value = u32::from_str_radix(&hex[1..], 16).unwrap_or_default();
    [16, 8, 0].map(|shift| (value >> shift) as u8)
}

impl Renderer {
    /// 出一张整机定位图，再给前几行各出一张局部放大。显示状态在返回前恢复。
    pub fn mark_rows(&mut self, request: &MarkRequest) -> Result<Marked, RenderError> {
        if self.session.is_broken() {
            return Err(RenderError::Broken);
        }
        let mut changes = Changes::default();
        let staged = self.stage_marks(request, &mut changes);
        self.settle(staged, &changes)
    }

    fn stage_marks(
        &mut self,
        request: &MarkRequest,
        changes: &mut Changes,
    ) -> Result<Marked, RenderError> {
        let mut tops = BTreeMap::new();
        let mut parts = Vec::new();
        let mut labels = Vec::new();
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
                labels.push(FocusTarget {
                    occurrence: occurrence.clone(),
                    label: Some(format!("{}{}", LABEL_GROUP_COLORS[row].0, marked.number)),
                });
                parts.push(part);
            }
        }
        let backdrop = request
            .backdrop
            .iter()
            .map(|occurrence| self.member(&mut tops, occurrence))
            .collect::<Result<Vec<_>, _>>()?;
        let whole = parts
            .iter()
            .chain(&backdrop)
            .map(|part| part.bounds)
            .reduce(Bounds::union)
            .ok_or_else(|| RenderError::Invalid("没有要标出的实例".to_owned()))?;
        let appearance = plan_appearance(
            Some(RenderStyle::AccentModel),
            ViewPurpose::LocalAssembly,
            &parts,
            &labels,
            &backdrop,
            &[],
        );
        self.dye(appearance, changes)?;
        let scene = Scene {
            targets,
            backdrop: backdrop.into_iter().map(|part| part.path).collect(),
            colors: LABEL_GROUP_COLORS
                .iter()
                .map(|(_, color, _)| parse_color(color))
                .collect(),
        };

        let (yaw, pitch) = self.choose_view(&scene, whole, changes)?;
        let size = location_size(whole, yaw, pitch);
        let aspect = f64::from(size[0]) / f64::from(size[1]);
        let eye = Eye {
            orbit: Orbit::framing(whole, yaw, pitch, aspect, FILL),
            size,
        };
        let look = self.look(&scene, eye, None, changes)?;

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
        let detail_eyes: Vec<(usize, Eye)> = best
            .iter()
            .enumerate()
            .filter_map(|(row, best)| {
                let bounds = scene.targets[look.drawn[(*best)?]].bounds;
                Some((row, detail_eye(bounds, eye)?))
            })
            .take(request.max_details)
            .collect();

        let mut image = overlay::compose(&look.shots, &look.empty, &look.stamps, &look.survey);
        let markers: Vec<Marker> = (0..look.drawn.len())
            .filter_map(|i| {
                let row = scene.targets[look.drawn[i]].row;
                let marked = &request.rows[row];
                let chosen = best[row] == Some(i);
                (chosen || marked.occurrences.len() <= RINGED_PARTS).then(|| Marker {
                    area: look.survey.parts[i].area,
                    number: marked.number,
                    color: scene.colors[row],
                    double: chosen && detail_eyes.iter().any(|(detailed, _)| *detailed == row),
                })
            })
            .collect();
        overlay::mark(&mut image, &look.survey, &markers);
        let location = figure(&scene, eye, &look, &image)?;

        let mut details = Vec::new();
        let mut empty = None;
        for (row, eye) in detail_eyes {
            let look = self.look(&scene, eye, empty.take(), changes)?;
            let mut image = overlay::compose(&look.shots, &look.empty, &look.stamps, &look.survey);
            overlay::mark_corner(&mut image, request.rows[row].number, scene.colors[row]);
            details.push((row, figure(&scene, eye, &look, &image)?));
            empty = Some(look.empty);
        }
        Ok(Marked { location, details })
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

    /// 按可见件数选方向：先看上下两侧，看不全再看其余侧面。
    fn choose_view(
        &mut self,
        scene: &Scene,
        whole: Bounds,
        changes: &mut Changes,
    ) -> Result<(f64, f64), RenderError> {
        let yaw = level_yaw(whole);
        let aspect = f64::from(TRIAL_SIZE[0]) / f64::from(TRIAL_SIZE[1]);
        let mut empty = None;
        let mut score = |renderer: &mut Self, (yaw, pitch): (f64, f64)| {
            let eye = Eye {
                orbit: Orbit::framing(whole, yaw, pitch, aspect, FILL),
                size: TRIAL_SIZE,
            };
            let look = renderer.look(scene, eye, empty.take(), changes)?;
            let parts = &look.survey.parts;
            let count = |f: fn(&overlay::Coverage) -> usize| parts.iter().map(f).sum::<usize>();
            let shown = count(|part| usize::from(part.visible())) as f64
                / scene.targets.len().max(1) as f64;
            let area = count(|part| part.seen) as f64 / count(|part| part.full).max(1) as f64;
            let lines = overlay::outline_pixels(&look.shots.scene);
            empty = Some(look.empty);
            Ok::<_, RenderError>((shown, area, lines))
        };
        let views = opening_views(yaw);
        let mut seen = Vec::new();
        for view in views {
            seen.push((view, score(self, view)?));
        }
        let below = seen[0].1.2 >= seen[2].1.2;
        if !below {
            seen.rotate_left(2);
        }
        let mut best = pick_view(None, &seen);
        let enough = |(_, (shown, area, _)): &Seen| *shown >= ENOUGH_PARTS && *area >= ENOUGH_AREA;
        if !best.as_ref().is_some_and(enough) {
            let mut seen = Vec::new();
            for view in side_views(yaw, if below { -1.0 } else { 1.0 }) {
                seen.push((view, score(self, view)?));
            }
            best = pick_view(best, &seen);
        }
        Ok(best.map_or(views[0], |(view, _)| view))
    }

    /// 拍一组同机位的截图并数像素。`empty` 是上一张同尺寸图留下的空背景。
    fn look(
        &mut self,
        scene: &Scene,
        eye: Eye,
        empty: Option<Image>,
        changes: &mut Changes,
    ) -> Result<Look, RenderError> {
        let (drawn, areas): (Vec<usize>, Vec<(usize, Area)>) = scene
            .targets
            .iter()
            .enumerate()
            .filter_map(|(i, target)| Some((i, (target.row, eye.area(target.bounds)?))))
            .unzip();
        let slots = batches(&areas, eye.size == TRIAL_SIZE);
        let paths: Vec<&Vec<u64>> = drawn.iter().map(|&i| &scene.targets[i].path).collect();
        let everything: Vec<&Vec<u64>> =
            scene.backdrop.iter().chain(paths.iter().copied()).collect();
        self.isolate(&everything, changes)?;
        let whole = self.snap(eye)?;
        self.isolate(&paths, changes)?;
        let targets = self.snap(eye)?;
        let empty = match empty {
            Some(empty) => empty,
            None => {
                let mut away = eye;
                away.orbit.target =
                    crate::camera::add(eye.orbit.target, eye.orbit.right().map(|v| v * FAR_AWAY));
                self.snap(away)?
            }
        };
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
        let shots = Shots {
            scene: whole,
            targets,
            solos,
        };
        let stamps: Vec<Stamp> = areas
            .into_iter()
            .zip(slots)
            .map(|((row, area), solo)| Stamp {
                area,
                solo,
                color: scene.colors[row],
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
        self.visibility(serde_json::json!({ "visible": true, "isolate": true, "paths": paths }))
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

/// 同方向放大一件；放大不了多少时不出。
fn detail_eye(bounds: Bounds, location: Eye) -> Option<Eye> {
    let Eye { orbit, size } = location;
    let (half_x, half_y) = half_extent(bounds, orbit.right(), orbit.up());
    let aspect = f64::from(DETAIL_SIZE[0]) / f64::from(DETAIL_SIZE[1]);
    let height = (2.0 * DETAIL_SPAN * half_y.max(half_x / aspect)).max(DETAIL_MIN_MM);
    let eye = Eye {
        orbit: Orbit {
            target: bounds.center(),
            distance: height / crate::camera::VIEW_HEIGHT_PER_DISTANCE,
            ..orbit
        },
        size: DETAIL_SIZE,
    };
    let zoom = eye.orbit.pixels_per_unit(DETAIL_SIZE[1]) / orbit.pixels_per_unit(size[1]);
    (zoom >= DETAIL_ZOOM).then_some(eye)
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
            .ok_or_else(|| RenderError::Invalid("应在画面里".to_owned()))
        };
        let (below, above) = (area(below)?, area(above)?);
        assert!(above.right < 300 && below.left > 300, "{above:?} {below:?}");
        assert!(above.top > 200 && below.top > 200, "{above:?} {below:?}");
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
