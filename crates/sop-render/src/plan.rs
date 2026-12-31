//! 在面板左右两侧排布标注框，让引线指向零件、互不交叉。

use sop_model::{Callout, FieldRef, Finding, Point, Rect, Severity};

const EMU_PER_MM: i32 = 36_000;
pub(crate) const BOX_HEIGHT: i32 = 7 * EMU_PER_MM;
/// 折行后每多一行加的高度：9 磅字行高约 3.8 mm。
const LINE_HEIGHT: i32 = 4 * EMU_PER_MM + EMU_PER_MM / 2;
const MIN_BOX_WIDTH: i32 = 18 * EMU_PER_MM;
/// 框内文字左右留白之和。
const TEXT_PADDING: i32 = 2 * EMU_PER_MM;
const MARGIN: i32 = EMU_PER_MM;

/// 一个待标注的焦点。
#[derive(Debug, Clone)]
pub(crate) struct Mark {
    pub id: String,
    pub text: String,
    /// 指针在图片上的像素位置。
    pub tip: [f64; 2],
    /// 指针是否落在拾取确认过的三维锚点上。
    pub anchored: bool,
}

pub(crate) struct Layout {
    pub callouts: Vec<Callout>,
    pub findings: Vec<Finding>,
    /// 有一列标注框放不下、互相重叠。
    pub crowded: bool,
}

/// 把图片像素上的指针换算到工作表，并在面板两侧排好标注框。
pub(crate) fn layout(panel: Rect, image: [u32; 2], view_id: &str, marks: &[Mark]) -> Layout {
    let middle = panel.x + panel.cx / 2;
    let mut callouts: Vec<Callout> = marks
        .iter()
        .map(|mark| {
            let (cx, cy) = box_size(&mark.text, panel.cx);
            Callout {
                rect: Rect { x: 0, y: 0, cx, cy },
                tip: to_sheet(mark.tip, image, panel),
                anchor_id: mark.anchored.then(|| mark.id.clone()),
                panel_id: view_id.to_owned(),
                text: mark.text.clone(),
                id: mark.id.clone(),
            }
        })
        .collect();

    let mut findings = Vec::new();
    let mut any_crowded = false;
    let (mut left, mut right): (Vec<usize>, Vec<usize>) =
        (0..callouts.len()).partition(|&i| callouts[i].tip.x < middle);
    for (column, on_left) in [(&mut left, true), (&mut right, false)] {
        if column.is_empty() {
            continue;
        }
        column.sort_by_key(|&i| callouts[i].tip.y);
        let crowded = stack(&mut callouts, column, panel, on_left);
        any_crowded |= crowded;
        let crossing = untangle(&mut callouts, column);
        let side = if on_left { "left" } else { "right" };
        if crowded {
            findings.push(panel_finding(
                view_id,
                &format!("crowded-{side}"),
                "标注过多，标注框互相重叠，请手动调整",
            ));
        }
        if crossing {
            findings.push(panel_finding(
                view_id,
                &format!("crossing-{side}"),
                "标注引线交叉，请手动调整",
            ));
        }
    }
    let covered = callouts
        .iter()
        .any(|lead| callouts.iter().any(|c| contains(c.rect, lead.tip)));
    if covered {
        findings.push(panel_finding(
            view_id,
            "covered-tip",
            "标注框盖住了引线所指的位置，请手动调整",
        ));
    }
    Layout {
        callouts,
        findings,
        crowded: any_crowded,
    }
}

/// 标注框宽高：宽度按字宽估算，一般不超过面板宽度的五分之一，但要放得下最长的一段料号或型号，
/// 免得拦腰折断（最宽到面板的五分之二）；一行放不下就折成多行、加高框。分格后的面板窄，标签常要折行。
fn box_size(text: &str, panel_width: i32) -> (i32, i32) {
    let widest_line = text.split('\n').map(text_width).max().unwrap_or(0);
    let longest_word = text
        .split(|c: char| c.is_whitespace() || is_wide(c))
        .map(text_width)
        .max()
        .unwrap_or(0);
    let width = (widest_line + TEXT_PADDING)
        .max(MIN_BOX_WIDTH)
        .min(panel_width / 5)
        .max(longest_word + TEXT_PADDING)
        .min(panel_width * 2 / 5);
    let room = (width - TEXT_PADDING).max(EMU_PER_MM);
    let lines: i32 = text.split('\n').map(|line| line_count(line, room)).sum();
    (width, BOX_HEIGHT + (lines - 1) * LINE_HEIGHT)
}

/// 按 WPS 的折行方式数一行字折成几行：汉字逐字可断，连续的字母、数字和半角符号整段挪到下一行，
/// 行尾的空格可以出界。
fn line_count(line: &str, room: i32) -> i32 {
    let mut lines = 1;
    let mut used = 0;
    let mut place = |width: i32, hangs: bool| {
        if used > 0 && used + width > room && !hangs {
            lines += 1;
            used = 0;
        }
        used += width;
        // 比一整行还长的一段，WPS 逐字断开。
        if !hangs && used > room {
            lines += (used - 1) / room;
            used = (used - 1) % room + 1;
        }
    };
    let mut word = 0;
    for c in line.chars() {
        if c.is_whitespace() || is_wide(c) {
            if word > 0 {
                place(word, false);
                word = 0;
            }
            place(char_width(c), c.is_whitespace());
        } else {
            word += char_width(c);
        }
    }
    if word > 0 {
        place(word, false);
    }
    lines
}

fn text_width(text: &str) -> i32 {
    text.chars().map(char_width).sum()
}

/// 汉字和全角符号。
fn is_wide(c: char) -> bool {
    c > '\u{2E7F}'
}

/// 9 磅字的大致字宽：汉字和全角符号约一个字高，大写拉丁字母次之，数字、小写和半角符号更窄。
fn char_width(c: char) -> i32 {
    let tenths_of_mm = match c {
        ' ' => 10,
        'A'..='Z' => 23,
        c if is_wide(c) => 33,
        _ => 18,
    };
    tenths_of_mm * EMU_PER_MM / 10
}

fn to_sheet(pixel: [f64; 2], image: [u32; 2], panel: Rect) -> Point {
    let along = |value: f64, size: u32, start: i32, length: i32| {
        let ratio = (value / f64::from(size.max(1))).clamp(0.0, 1.0);
        start + (ratio * f64::from(length)).round() as i32
    };
    Point {
        x: along(pixel[0], image[0], panel.x, panel.cx),
        y: along(pixel[1], image[1], panel.y, panel.cy),
    }
}

/// 把一列标注框沿面板边缘均分高度排开，返回是否放不下。
fn stack(callouts: &mut [Callout], column: &[usize], panel: Rect, on_left: bool) -> bool {
    let count = i32::try_from(column.len()).unwrap_or(i32::MAX);
    let slot = (panel.cy - 2 * MARGIN) / count;
    let tallest = column
        .iter()
        .map(|&i| callouts[i].rect.cy)
        .max()
        .unwrap_or(BOX_HEIGHT);
    for (row, &i) in (0..).zip(column) {
        let rect = &mut callouts[i].rect;
        rect.x = if on_left {
            panel.x + MARGIN
        } else {
            panel.x + panel.cx - MARGIN - rect.cx
        };
        let top = panel.y + MARGIN + row * slot + (slot - rect.cy) / 2;
        rect.y = top.min(panel.y + panel.cy - rect.cy).max(panel.y);
    }
    slot < tallest
}

/// 同一列里引线交叉就交换两个标注框的上下位置，返回调整后是否仍有交叉。
fn untangle(callouts: &mut [Callout], column: &[usize]) -> bool {
    let limit = column.len() * column.len();
    for _ in 0..limit {
        let Some((a, b)) = first_crossing(callouts, column) else {
            return false;
        };
        // 交换中心而非顶边：框高不一时，交换顶边会让高框伸进下一格。
        let middle = |c: &Callout| c.rect.y + c.rect.cy / 2;
        let (ma, mb) = (middle(&callouts[a]), middle(&callouts[b]));
        callouts[a].rect.y = mb - callouts[a].rect.cy / 2;
        callouts[b].rect.y = ma - callouts[b].rect.cy / 2;
    }
    first_crossing(callouts, column).is_some()
}

fn first_crossing(callouts: &[Callout], column: &[usize]) -> Option<(usize, usize)> {
    let lead = |c: &Callout| (center(c.rect), (f64::from(c.tip.x), f64::from(c.tip.y)));
    for (n, &a) in column.iter().enumerate() {
        for &b in &column[n + 1..] {
            let (pa, ta) = lead(&callouts[a]);
            let (pb, tb) = lead(&callouts[b]);
            if crosses(pa, ta, pb, tb) {
                return Some((a, b));
            }
        }
    }
    None
}

fn contains(r: Rect, p: Point) -> bool {
    (r.x..=r.x + r.cx).contains(&p.x) && (r.y..=r.y + r.cy).contains(&p.y)
}

/// 与审计判定引线交叉的规则一致：从标注框中心到指针尖端。
fn center(b: Rect) -> (f64, f64) {
    (
        f64::from(b.x) + f64::from(b.cx) / 2.0,
        f64::from(b.y) + f64::from(b.cy) / 2.0,
    )
}

pub(crate) fn crosses(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    let cross = |o: (f64, f64), p: (f64, f64), q: (f64, f64)| {
        (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0)
    };
    let (d1, d2) = (cross(c, d, a), cross(c, d, b));
    let (d3, d4) = (cross(a, b, c), cross(a, b, d));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

pub(crate) fn panel_finding(view_id: &str, key: &str, message: &str) -> Finding {
    Finding {
        id: format!("render:{view_id}:{key}"),
        severity: Severity::Review,
        page_id: None,
        target: FieldRef::Panel {
            id: view_id.to_owned(),
        },
        message: message.to_owned(),
        expected: None,
        actual: None,
        sources: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANEL: Rect = Rect {
        x: 1_000_000,
        y: 2_000_000,
        cx: 7_200_000,
        cy: 5_400_000,
    };
    const IMAGE: [u32; 2] = [1512, 1134];

    fn marks(tips: &[[f64; 2]]) -> Vec<Mark> {
        tips.iter()
            .enumerate()
            .map(|(i, &tip)| Mark {
                id: format!("Callout_A05_0_{}", i + 1),
                text: format!("零件{}", i + 1),
                tip,
                anchored: true,
            })
            .collect()
    }

    fn inside(p: Point) -> bool {
        (PANEL.x..=PANEL.x + PANEL.cx).contains(&p.x)
            && (PANEL.y..=PANEL.y + PANEL.cy).contains(&p.y)
    }

    #[test]
    fn leads_do_not_cross_and_stay_in_panel() {
        // 下方的零件排在前面，按输入顺序摆放会交叉。
        let tips = [
            [500.0, 900.0],
            [600.0, 200.0],
            [400.0, 500.0],
            [1000.0, 800.0],
            [1100.0, 100.0],
        ];
        let result = layout(PANEL, IMAGE, "Panel_A05_0", &marks(&tips));
        assert!(result.findings.is_empty(), "{:?}", result.findings);
        assert_eq!(result.callouts.len(), 5);
        for (n, a) in result.callouts.iter().enumerate() {
            assert!(inside(a.tip));
            assert!(inside(Point {
                x: a.rect.x,
                y: a.rect.y
            }));
            assert!(inside(Point {
                x: a.rect.x + a.rect.cx,
                y: a.rect.y + a.rect.cy
            }));
            assert_eq!(a.id, format!("Callout_A05_0_{}", n + 1));
            assert_eq!(a.anchor_id.as_deref(), Some(a.id.as_str()));
            for b in &result.callouts[n + 1..] {
                let tip = |c: &Callout| (f64::from(c.tip.x), f64::from(c.tip.y));
                assert!(!crosses(center(a.rect), tip(a), center(b.rect), tip(b)));
            }
        }
    }

    #[test]
    fn long_labels_wrap_inside_narrow_cells() {
        let mm = |v: i32| v * EMU_PER_MM;
        let label = "镀银耦合杆 OUHEGAN";
        let (wide, one_line) = box_size(label, mm(216));
        assert_eq!(one_line, BOX_HEIGHT);
        assert!(wide <= mm(216) / 5);
        let (narrow, two_lines) = box_size(label, mm(107));
        assert_eq!(narrow, mm(107) / 5);
        assert_eq!(two_lines, BOX_HEIGHT + LINE_HEIGHT);
        assert_eq!(box_size("4310 连接器", mm(107)).1, BOX_HEIGHT);
        // 料号整段换到第二行，框加宽到放得下整段料号。
        let (part_number, wrapped) = box_size("低通 SGR8.610.3411", mm(107));
        assert!(part_number > mm(107) / 5);
        assert_eq!(wrapped, BOX_HEIGHT + LINE_HEIGHT);
        // 比上限还宽的一段逐字断开，仍要算成多行。
        let (capped, broken) = box_size("SGR8.610.3411/SGR8.610.3412", mm(107));
        assert_eq!(capped, mm(107) * 2 / 5);
        assert_eq!(broken, BOX_HEIGHT + LINE_HEIGHT);
    }

    #[test]
    fn too_many_marks_are_reported() {
        let tips: Vec<[f64; 2]> = (0..40).map(|i| [100.0, f64::from(i) * 25.0]).collect();
        let result = layout(PANEL, IMAGE, "Panel_A05_0", &marks(&tips));
        assert!(
            result
                .findings
                .iter()
                .any(|f| f.id.ends_with("crowded-left"))
        );
    }
}
