//! 定位图的像素合成：比较同一相机的几张截图，算出每件的可见像素，再给目标上色、透出被挡的部分、
//! 画圈和行号。只看像素，不连 SolidCraft。

use crate::RenderError;
use crate::sheet::{DIGITS, Image, draw_glyph, encode};

/// 三个通道都差不过它，算同一种颜色。同一相机、同一光照下两次截图逐像素相同，只需容下舍入。
const SAME_COLOR: u8 = 4;
/// 成片的可见像素少于它的件算看不见。
const MIN_SEEN: usize = 4;
/// 露出来的不到这个比例，也算看不见：从螺钉孔里透出一点，认不出是哪件。
const MIN_SHARE: f64 = 0.1;
/// 被挡住的目标透出来的不透明度。
const GHOST: f32 = 0.55;
/// 白模提亮：先按灰度的幂次抬高暗部，再把离白的距离按幂次压缩。面接近白，轮廓线仍明显更深。
const LIFT: f32 = 0.42;
const WHITEN: f32 = 1.25;
/// 承接件的识别色：和背景、和各行的颜色都分得清。
pub(crate) const HOST_TAG: &str = "#A3E635";
const HOST_PEAK: f32 = 230.0;
/// 正对光的承接件按这个灰度提亮。
const HOST_GRAY: f32 = 190.0;
/// 从敞开一侧看时识别色只有七成亮，乘回来。
const TINT_GAIN: f32 = 1.3;
/// 占画面超过它的目标当底面看：别的圈、引线和行号可以画在它上面。
const FLOOR_SHARE: f64 = 0.1;
const RING_STROKE: f64 = 4.0;
/// 圈外白边的宽度，深色轮廓线上也分得清圈。
const RING_RIM: f64 = 2.0;
const RING_CORNER: f64 = 28.0;
/// 双圈的间距。
const RING_GAP: f64 = 9.0;
/// 标签离圈边超过它就画引线。
const LEADER_FROM: f64 = 24.0;
const LABEL_SCALE: usize = 4;
const LABEL_PAD: usize = 6;
const WHITE: [u8; 3] = [255; 3];

/// 左上含、右下不含的像素范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Area {
    pub left: usize,
    pub top: usize,
    pub right: usize,
    pub bottom: usize,
}

impl Area {
    pub fn overlaps(&self, other: &Self) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }

    fn center(&self) -> [f64; 2] {
        [
            (self.left + self.right) as f64 / 2.0,
            (self.top + self.bottom) as f64 / 2.0,
        ]
    }
}

/// 一件目标：投影范围、它单独出现在第几张截图里、颜色。同一张里各件的范围互不重叠。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stamp {
    pub area: Area,
    pub solo: usize,
    pub color: [u8; 3],
    /// 投影伸到画面外。
    pub cut: bool,
}

/// 同一相机的一组截图。
pub(crate) struct Shots {
    /// 承接件和全部目标。
    pub scene: Image,
    /// 只有目标。
    pub targets: Image,
    /// 目标分批单独拍。只有一批时就是 `targets`，不另拍。
    pub solos: Vec<Image>,
}

/// 一件目标的像素数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Coverage {
    /// 不被任何东西挡住时该有的像素。
    pub full: usize,
    pub seen: usize,
    /// 和右、下相邻像素一起可见的像素。前后两件的轮廓线相交处颜色也相同，但连不成片。
    pub solid: usize,
    /// 实际像素的范围；没有像素时是投影范围。
    pub area: Area,
    /// 被画面裁掉了一部分，画外的那部分看不看得见不知道。
    pub cut: bool,
}

impl Coverage {
    pub fn visible(&self) -> bool {
        self.solid >= MIN_SEEN && self.share() >= MIN_SHARE
    }

    /// 图里真有这一件：看得见，或确实被挡住，而不是被画面裁掉、只在边上露出一线。
    pub fn counts(&self) -> bool {
        self.visible() || (!self.cut && self.full >= 4 * MIN_SEEN && self.seen * 2 < self.full)
    }

    pub fn share(&self) -> f64 {
        self.seen as f64 / self.full.max(1) as f64
    }
}

/// 每个像素属于哪件目标、是否看得见。
pub(crate) struct Survey {
    owner: Vec<Option<u16>>,
    seen: Vec<bool>,
    pub parts: Vec<Coverage>,
}

fn rgb(image: &Image, index: usize) -> [u8; 3] {
    let at = index * 4;
    [image.pixels[at], image.pixels[at + 1], image.pixels[at + 2]]
}

fn difference(a: [u8; 3], b: [u8; 3]) -> u8 {
    (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap_or(0)
}

/// 数每件的可见像素。`empty` 是同尺寸的空背景。
pub(crate) fn survey(shots: &Shots, empty: &Image, stamps: &[Stamp]) -> Survey {
    let Shots {
        scene,
        targets,
        solos,
    } = shots;
    let width = scene.width as usize;
    let count = width * scene.height as usize;
    let mut owner: Vec<Option<u16>> = vec![None; count];
    let mut closest = vec![u8::MAX; count];
    let mut parts = Vec::with_capacity(stamps.len());
    for (index, stamp) in stamps.iter().enumerate() {
        let solo = solos.get(stamp.solo).unwrap_or(targets);
        let mut part = Coverage {
            full: 0,
            seen: 0,
            solid: 0,
            area: stamp.area,
            cut: stamp.cut,
        };
        let mut bounds: Option<Area> = None;
        for y in stamp.area.top..stamp.area.bottom {
            for x in stamp.area.left..stamp.area.right {
                let at = y * width + x;
                let pixel = rgb(solo, at);
                if difference(pixel, rgb(empty, at)) <= SAME_COLOR {
                    continue;
                }
                part.full += 1;
                let grown = bounds.get_or_insert(Area {
                    left: x,
                    top: y,
                    right: x + 1,
                    bottom: y + 1,
                });
                grown.left = grown.left.min(x);
                grown.right = grown.right.max(x + 1);
                grown.bottom = y + 1;
                // 目标互相遮挡时，和合拍最接近的那件在最前。
                let off = difference(pixel, rgb(targets, at));
                if off < closest[at] {
                    closest[at] = off;
                    owner[at] = Some(index as u16);
                }
            }
        }
        part.area = bounds.unwrap_or(stamp.area);
        parts.push(part);
    }
    let seen: Vec<bool> = owner
        .iter()
        .enumerate()
        .map(|(at, owner)| {
            let Some(owner) = owner else {
                return false;
            };
            let seen = difference(rgb(scene, at), rgb(targets, at)) <= SAME_COLOR;
            parts[usize::from(*owner)].seen += usize::from(seen);
            seen
        })
        .collect();
    for at in 0..count.saturating_sub(width + 1) {
        let block = [at, at + 1, at + width, at + width + 1];
        if at % width + 1 < width
            && block.iter().all(|&i| seen[i] && owner[i] == owner[at])
            && let Some(owner) = owner[at]
        {
            parts[usize::from(owner)].solid += 1;
        }
    }
    Survey { owner, seen, parts }
}

/// 和空背景不同的像素有多少。
pub(crate) fn drawn_pixels(image: &Image, empty: &Image) -> usize {
    (0..image.pixels.len() / 4)
        .filter(|&at| difference(rgb(image, at), rgb(empty, at)) > SAME_COLOR)
        .count()
}

/// 画面里的轮廓线多少。敞开的一侧看得见内腔，线比封闭的一侧多得多。
pub(crate) fn outline_pixels(image: &Image) -> usize {
    let width = image.width as usize;
    image
        .pixels
        .chunks_exact(width * 4)
        .map(|row| {
            row.windows(5)
                .step_by(4)
                .filter(|pair| pair[0].abs_diff(pair[4]) > 24)
                .count()
        })
        .sum()
}

/// 转 180°。
pub(crate) fn turn(image: &mut Image) {
    image.pixels.as_chunks_mut::<4>().0.reverse();
}

fn mix(under: [u8; 3], over: [u8; 3], opacity: f32) -> [u8; 3] {
    std::array::from_fn(|i| {
        (f32::from(under[i]) * (1.0 - opacity) + f32::from(over[i]) * opacity).round() as u8
    })
}

/// 白模：只取识别色的明暗，提亮成灰白。
fn whiten(pixel: [u8; 3], lifted: &[f32; 256]) -> [u8; 3] {
    let light = f32::from(pixel.into_iter().max().unwrap_or(0)) / HOST_PEAK * HOST_GRAY;
    [lifted[light.min(255.0) as usize] as u8; 3]
}

/// 目标：颜色取这一行的，明暗取截图的。
fn tint(pixel: [u8; 3], color: [u8; 3]) -> [u8; 3] {
    let peak = |c: [u8; 3]| f32::from(c.into_iter().max().unwrap_or(0));
    let light = peak(pixel) / peak(color).max(1.0) * TINT_GAIN;
    if light <= 1.0 {
        color.map(|v| (f32::from(v) * (0.3 + 0.7 * light)) as u8)
    } else {
        mix(color, WHITE, ((light - 1.0) * 0.7).min(0.5))
    }
}

/// 白底、白模提亮、目标上色；被挡住的目标半透明地透出来。
pub(crate) fn compose(shots: &Shots, empty: &Image, stamps: &[Stamp], survey: &Survey) -> Image {
    let lifted: [f32; 256] =
        std::array::from_fn(|v| (1.0 - (1.0 - (v as f32 / 255.0).powf(LIFT)).powf(WHITEN)) * 255.0);
    let mut pixels = Vec::with_capacity(shots.scene.pixels.len());
    for (at, (owner, seen)) in survey.owner.iter().zip(&survey.seen).enumerate() {
        let scene = rgb(&shots.scene, at);
        let mut color = if difference(scene, rgb(empty, at)) <= SAME_COLOR {
            WHITE
        } else {
            whiten(scene, &lifted)
        };
        if let Some(owner) = owner {
            let target = tint(rgb(&shots.targets, at), stamps[usize::from(*owner)].color);
            color = if *seen {
                target
            } else {
                mix(color, target, GHOST)
            };
        }
        pixels.extend_from_slice(&[color[0], color[1], color[2], 255]);
    }
    Image {
        width: shots.scene.width,
        height: shots.scene.height,
        pixels,
    }
}

/// 圈住一件，旁边标行号。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Marker {
    /// 在 `Survey::parts` 里的序号。
    pub part: usize,
    pub area: Area,
    pub number: u32,
    pub color: [u8; 3],
    /// 有局部图的那一件画双圈。
    pub double: bool,
}

/// 圆角框；很小的件圈成圆。
struct Ring {
    center: [f64; 2],
    half: [f64; 2],
}

impl Ring {
    /// 比范围宽一点；很小的件也留出看得见的圈。
    fn around(area: &Area) -> Self {
        let half = |from: usize, to: usize| ((to - from) as f64 / 2.0 + 8.0).max(18.0);
        Self {
            center: area.center(),
            half: [half(area.left, area.right), half(area.top, area.bottom)],
        }
    }

    fn grown(&self, by: f64) -> Self {
        Self {
            center: self.center,
            half: self.half.map(|v| v + by),
        }
    }

    /// 到框线的距离。
    fn distance(&self, x: f64, y: f64) -> f64 {
        let [w, h] = self.half;
        let corner = w.min(h).min(RING_CORNER);
        let [u, v] = [
            (x - self.center[0]).abs() - w + corner,
            (y - self.center[1]).abs() - h + corner,
        ];
        (u.max(0.0).hypot(v.max(0.0)) + u.max(v).min(0.0) - corner).abs()
    }

    fn bounds(&self, [width, height]: [usize; 2]) -> Area {
        let clip = |v: f64, end: usize| v.clamp(0.0, end as f64) as usize;
        let [cx, cy] = self.center;
        let [w, h] = self.half.map(|v| v + RING_STROKE + RING_RIM);
        Area {
            left: clip(cx - w, width),
            top: clip(cy - h, height),
            right: clip((cx + w).ceil(), width),
            bottom: clip((cy + h).ceil(), height),
        }
    }
}

fn blend(image: &mut Image, x: usize, y: usize, color: [u8; 3], opacity: f64) {
    let at = y * image.width as usize + x;
    let mixed = mix(rgb(image, at), color, opacity.clamp(0.0, 1.0) as f32);
    image.pixels[at * 4..at * 4 + 3].copy_from_slice(&mixed);
}

/// 沿 `distance` 给出的线描边，白边在外；不盖 `spared` 的目标。
fn stroke(
    image: &mut Image,
    survey: &Survey,
    area: Area,
    color: [u8; 3],
    spared: impl Fn(usize) -> bool,
    distance: impl Fn(f64, f64) -> f64,
) {
    let width = image.width as usize;
    for y in area.top..area.bottom {
        for x in area.left..area.right {
            if survey.owner[y * width + x].is_some_and(|owner| spared(usize::from(owner))) {
                continue;
            }
            let off = distance(x as f64 + 0.5, y as f64 + 0.5) - RING_STROKE / 2.0;
            if off < RING_RIM + 0.5 {
                blend(image, x, y, WHITE, RING_RIM + 0.5 - off);
                blend(image, x, y, color, 0.5 - off);
            }
        }
    }
}

fn label_size(number: u32) -> [usize; 2] {
    let digits = number.to_string().len();
    [
        (digits * 6 - 1) * LABEL_SCALE + 2 * LABEL_PAD,
        7 * LABEL_SCALE + 2 * LABEL_PAD,
    ]
}

/// 目标像素的二维前缀和，查一个范围里有没有要避开的目标。
struct Occupied {
    width: usize,
    sums: Vec<u32>,
}

impl Occupied {
    fn new(survey: &Survey, width: usize, small: &[bool]) -> Self {
        let mut sums = vec![0; width + 1];
        for row in survey.owner.chunks_exact(width) {
            let above = sums.len() - (width + 1);
            let mut line = 0;
            sums.push(0);
            for (x, owner) in row.iter().enumerate() {
                line += u32::from(owner.is_some_and(|owner| small[usize::from(owner)]));
                sums.push(sums[above + x + 1] + line);
            }
        }
        Self { width, sums }
    }

    fn any(&self, area: &Area) -> bool {
        let at = |x: usize, y: usize| self.sums[y * (self.width + 1) + x];
        at(area.right, area.bottom) + at(area.left, area.top)
            > at(area.left, area.bottom) + at(area.right, area.top)
    }
}

/// 从圈边向外找第一处放得下的位置：不出画、不压目标、不碰别的标签，先试也不碰别的圈的。
fn place_label(
    [width, height]: [usize; 2],
    [w, h]: [usize; 2],
    ring: &Ring,
    occupied: &Occupied,
    labels: &[Area],
    rings: &[Area],
) -> Option<Area> {
    let reach = width.max(height);
    [rings, &[]].into_iter().find_map(|rings| {
        (0..reach).step_by(8).find_map(|away| {
            (0..16).find_map(|turn| {
                // 从右上方开始。
                let (sin, cos) = (f64::from(turn) * std::f64::consts::FRAC_PI_8
                    - std::f64::consts::FRAC_PI_4)
                    .sin_cos();
                let push = |axis: f64, half: usize| axis + away as f64 + 6.0 + half as f64;
                let left = ring.center[0] + cos * push(ring.half[0], w / 2) - w as f64 / 2.0;
                let top = ring.center[1] + sin * push(ring.half[1], h / 2) - h as f64 / 2.0;
                if left < 0.0 || top < 0.0 {
                    return None;
                }
                let area = Area {
                    left: left as usize,
                    top: top as usize,
                    right: left as usize + w,
                    bottom: top as usize + h,
                };
                let free = area.right <= width
                    && area.bottom <= height
                    && !occupied.any(&area)
                    && !labels.iter().chain(rings).any(|other| area.overlaps(other));
                free.then_some(area)
            })
        })
    })
}

/// 标签被挤到远处时，从圈边引一条线过去。
fn connect(
    image: &mut Image,
    survey: &Survey,
    ring: &Ring,
    label: &Area,
    color: [u8; 3],
    small: &[bool],
) {
    let [cx, cy] = ring.center;
    let near = |v: f64, from: usize, to: usize| v.clamp(from as f64, to as f64);
    let end = [
        near(cx, label.left, label.right),
        near(cy, label.top, label.bottom),
    ];
    let along = [end[0] - cx, end[1] - cy];
    let out = (along[0] / ring.half[0])
        .abs()
        .max((along[1] / ring.half[1]).abs());
    let start = [cx + along[0] / out, cy + along[1] / out];
    let line = [end[0] - start[0], end[1] - start[1]];
    let length = line[0].hypot(line[1]);
    if length <= LEADER_FROM {
        return;
    }
    let margin = RING_STROKE + RING_RIM;
    let span = |p: f64, q: f64, end: usize| {
        let edge = |v: f64| v.clamp(0.0, end as f64) as usize;
        (edge(p.min(q) - margin), edge(p.max(q) + margin))
    };
    let (left, right) = span(start[0], end[0], image.width as usize);
    let (top, bottom) = span(start[1], end[1], image.height as usize);
    let area = Area {
        left,
        top,
        right,
        bottom,
    };
    let spared = |owner: usize| small[owner];
    stroke(image, survey, area, color, spared, |x, y| {
        let [u, v] = [x - start[0], y - start[1]];
        let t = ((u * line[0] + v * line[1]) / (length * length)).clamp(0.0, 1.0);
        (u - t * line[0]).hypot(v - t * line[1])
    });
}

fn draw_label(image: &mut Image, area: Area, number: u32, color: [u8; 3]) {
    for y in area.top..area.bottom {
        for x in area.left..area.right {
            let edge = (x - area.left)
                .min(y - area.top)
                .min(area.right - 1 - x)
                .min(area.bottom - 1 - y);
            blend(image, x, y, if edge < 2 { WHITE } else { color }, 1.0);
        }
    }
    // 浅底配深字。
    let [r, g, b] = color.map(u32::from);
    let ink = if 299 * r + 587 * g + 114 * b > 150_000 {
        [24, 24, 27, 255]
    } else {
        [255; 4]
    };
    for (index, digit) in number.to_string().bytes().enumerate() {
        draw_glyph(
            &mut image.pixels,
            image.width,
            area.left + LABEL_PAD + index * 6 * LABEL_SCALE,
            area.top + LABEL_PAD,
            LABEL_SCALE,
            DIGITS[usize::from(digit - b'0')],
            ink,
        );
    }
}

/// 在合成好的图上画圈和行号，返回各标签的位置。
pub(crate) fn mark(image: &mut Image, survey: &Survey, markers: &[Marker]) -> Vec<Area> {
    let size = [image.width as usize, image.height as usize];
    let floor = (size[0] * size[1]) as f64 * FLOOR_SHARE;
    let small: Vec<bool> = survey
        .parts
        .iter()
        .map(|part| (part.full as f64) < floor)
        .collect();
    let rings: Vec<Ring> = markers.iter().map(|m| Ring::around(&m.area)).collect();
    let outer: Vec<Ring> = markers
        .iter()
        .zip(&rings)
        .map(|(marker, ring)| ring.grown(if marker.double { RING_GAP } else { 0.0 }))
        .collect();
    for ((marker, ring), outer) in markers.iter().zip(&rings).zip(&outer) {
        for ring in [Some(ring), marker.double.then_some(outer)]
            .into_iter()
            .flatten()
        {
            let spared = |owner: usize| owner == marker.part || small[owner];
            stroke(
                image,
                survey,
                ring.bounds(size),
                marker.color,
                spared,
                |x, y| ring.distance(x, y),
            );
        }
    }
    let occupied = Occupied::new(survey, size[0], &small);
    let taken: Vec<Area> = outer.iter().map(|ring| ring.bounds(size)).collect();
    let mut labels = Vec::new();
    for (marker, ring) in markers.iter().zip(&outer) {
        let label = label_size(marker.number);
        if let Some(area) = place_label(size, label, ring, &occupied, &labels, &taken) {
            connect(image, survey, ring, &area, marker.color, &small);
            labels.push(area);
        } else {
            // 圈外放不下：这一件几乎占满画面，标在它上面。
            labels.push(corner([14, 14 + labels.len() * (label[1] + 8)], label));
        }
    }
    for (marker, area) in markers.iter().zip(&labels) {
        draw_label(image, *area, marker.number, marker.color);
    }
    labels
}

fn corner([left, top]: [usize; 2], [w, h]: [usize; 2]) -> Area {
    Area {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

/// 局部图左上角的行号。
pub(crate) fn mark_corner(image: &mut Image, number: u32, color: [u8; 3]) {
    draw_label(image, corner([14, 14], label_size(number)), number, color);
}

pub(crate) fn finish(image: &Image) -> Result<Vec<u8>, RenderError> {
    encode(image.width, image.height, &image.pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BACK: [u8; 3] = [230, 240, 250];
    const HOST: [u8; 3] = [120, 120, 122];
    const PART: [u8; 3] = [150, 20, 20];
    const RED: [u8; 3] = [220, 38, 38];
    const BLUE: [u8; 3] = [37, 99, 235];

    fn area(left: usize, top: usize, right: usize, bottom: usize) -> Area {
        Area {
            left,
            top,
            right,
            bottom,
        }
    }

    fn canvas(width: usize, height: usize, boxes: &[(Area, [u8; 3])]) -> Image {
        let mut pixels = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let at = area(x, y, x + 1, y + 1);
                let top = boxes.iter().rev().find(|(area, _)| area.overlaps(&at));
                let [r, g, b] = top.map_or(BACK, |(_, color)| *color);
                pixels.extend([r, g, b, 255]);
            }
        }
        Image {
            width: width as u32,
            height: height as u32,
            pixels,
        }
    }

    fn at(image: &Image, x: usize, y: usize) -> [u8; 3] {
        rgb(image, y * image.width as usize + x)
    }

    #[test]
    fn hidden_pixels_shine_through_a_whitened_host_on_white() {
        let part = area(2, 2, 10, 10);
        let host = area(6, 0, 20, 20);
        let shots = Shots {
            scene: canvas(24, 20, &[(part, PART), (host, HOST)]),
            targets: canvas(24, 20, &[(part, PART)]),
            solos: Vec::new(),
        };
        let empty = canvas(24, 20, &[]);
        let stamps = [Stamp {
            area: area(1, 1, 11, 11),
            solo: 0,
            color: RED,
            cut: false,
        }];
        let survey = survey(&shots, &empty, &stamps);
        assert_eq!((survey.parts[0].full, survey.parts[0].seen), (64, 32));
        assert_eq!(survey.parts[0].area, part);
        assert!(survey.parts[0].visible());

        let image = compose(&shots, &empty, &stamps, &survey);
        assert_eq!(at(&image, 22, 5), WHITE);
        let [r, g, _] = at(&image, 3, 3);
        assert!(r > 200 && g < 50, "看得见的部分是这一行的颜色");
        let host = at(&image, 15, 15);
        assert!(host[0] > HOST[0] + 40 && host[0] < 250, "{host:?}");
        let ghost = at(&image, 8, 8);
        assert!(ghost[1] > g + 40 && ghost[1] < host[1], "{ghost:?}");
    }

    #[test]
    fn a_part_behind_everything_is_not_visible() {
        let line = area(4, 0, 5, 20);
        let [front, back] = [area(0, 0, 20, 20), area(2, 2, 12, 12)];
        // 两件的轮廓线相交处同色，也不算看得见。
        let ink = [20, 20, 20];
        let solo = |part, color| canvas(20, 20, &[(part, color), (line, ink)]);
        let shots = Shots {
            scene: canvas(20, 20, &[(front, HOST), (line, ink)]),
            targets: solo(back, PART),
            solos: Vec::new(),
        };
        let empty = canvas(20, 20, &[]);
        let stamp = |area, solo| Stamp {
            area,
            solo,
            color: RED,
            cut: false,
        };
        let hidden = survey(&shots, &empty, &[stamp(back, 0)]);
        assert_eq!(hidden.parts[0].seen, 10);
        assert!(!hidden.parts[0].visible());

        let screw = [40, 90, 160];
        let shots = Shots {
            scene: solo(front, PART),
            targets: solo(front, PART),
            solos: vec![solo(front, PART), solo(back, screw)],
        };
        let covered = survey(&shots, &empty, &[stamp(front, 0), stamp(back, 1)]);
        assert!(covered.parts[0].visible());
        assert!(!covered.parts[1].visible(), "被另一件目标挡住也是看不见");
    }

    #[test]
    fn labels_stay_apart_inside_the_picture_and_off_the_targets() {
        let (width, height) = (420, 300);
        let mut boxes = Vec::new();
        for (row, color) in [(0, RED), (1, BLUE)] {
            for column in 0..4 {
                let left = 4 + column * 100;
                let top = row * 270;
                boxes.push((area(left, top, left + 26, top + 26), color));
            }
        }
        let targets = canvas(width, height, &boxes);
        let empty = canvas(width, height, &[]);
        let stamps: Vec<Stamp> = boxes
            .iter()
            .map(|&(area, color)| Stamp {
                area,
                solo: 0,
                color,
                cut: false,
            })
            .collect();
        let shots = Shots {
            scene: canvas(width, height, &boxes),
            targets,
            solos: Vec::new(),
        };
        let survey = survey(&shots, &empty, &stamps);
        let mut image = compose(&shots, &empty, &stamps, &survey);
        let before = at(&image, 10, 10);
        let markers: Vec<Marker> = boxes
            .iter()
            .enumerate()
            .map(|(part, &(area, color))| Marker {
                part,
                area,
                number: 102,
                color,
                double: area.left < 10,
            })
            .collect();
        let labels = mark(&mut image, &survey, &markers);
        assert_eq!(labels.len(), markers.len());
        for (index, label) in labels.iter().enumerate() {
            assert!(label.right <= width && label.bottom <= height);
            assert!(boxes.iter().all(|(part, _)| !part.overlaps(label)));
            assert!(labels[..index].iter().all(|other| !other.overlaps(label)));
        }
        assert_eq!(at(&image, 10, 10), before, "圈不盖目标");
    }

    #[test]
    fn a_floor_sized_target_carries_the_rings_and_its_own_label() {
        let (width, height) = (400, 300);
        let floor = area(8, 6, 392, 294);
        let part = area(200, 150, 220, 170);
        let boxes = [(floor, BLUE), (part, RED)];
        let shots = Shots {
            scene: canvas(width, height, &boxes),
            targets: canvas(width, height, &boxes),
            solos: boxes
                .iter()
                .map(|own| canvas(width, height, &[*own]))
                .collect(),
        };
        let empty = canvas(width, height, &[]);
        let stamps = [(0, floor, BLUE), (1, part, RED)].map(|(solo, area, color)| Stamp {
            area,
            solo,
            color,
            cut: false,
        });
        let survey = survey(&shots, &empty, &stamps);
        let mut image = compose(&shots, &empty, &stamps, &survey);
        let markers = [(0, 102), (1, 7)].map(|(part, number)| Marker {
            part,
            area: stamps[part].area,
            number,
            color: stamps[part].color,
            double: false,
        });
        let labels = mark(&mut image, &survey, &markers);
        assert_eq!(labels.len(), 2);
        assert!(labels[0].overlaps(&floor), "占满画面的件把行号标在自己上面");
        let [r, _, b] = at(&image, 210, 142);
        assert!(r > 200 && b < 80, "小件的圈画在底面大件上: {r} {b}");
    }

    #[test]
    fn a_part_seen_only_through_a_hole_is_covered() {
        let part = area(0, 0, 40, 40);
        let hole = area(18, 18, 23, 23);
        let shots = Shots {
            scene: canvas(40, 40, &[(part, HOST), (hole, PART)]),
            targets: canvas(40, 40, &[(part, PART)]),
            solos: Vec::new(),
        };
        let stamps = [Stamp {
            area: part,
            solo: 0,
            color: RED,
            cut: false,
        }];
        let found = survey(&shots, &canvas(40, 40, &[]), &stamps).parts[0];
        assert_eq!((found.seen, found.solid), (25, 16));
        assert!(!found.visible() && found.counts());
    }

    #[test]
    fn a_sliver_at_the_edge_is_neither_visible_nor_covered() {
        let part = |full, seen, solid| Coverage {
            full,
            seen,
            solid,
            area: area(0, 0, 1, 1),
            cut: false,
        };
        let cut = |part| Coverage { cut: true, ..part };
        assert!(
            !cut(part(100, 0, 0)).counts(),
            "看得见的一头在画外，不能说被挡住"
        );
        assert!(cut(part(100, 100, 80)).counts());
        assert!(!part(0, 0, 0).counts());
        assert!(!part(100, 100, 0).counts());
        assert!(part(100, 0, 0).counts());
        assert!(part(100, 100, 80).counts());
    }

    #[test]
    fn half_turn_puts_the_last_pixel_first() {
        let mut image = canvas(4, 2, &[(area(3, 1, 4, 2), RED)]);
        turn(&mut image);
        assert_eq!(at(&image, 0, 0), RED);
        assert_eq!(at(&image, 3, 1), BACK);
    }
}
