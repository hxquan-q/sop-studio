//! 在面板左右两侧排布标注框，让引线指向零件、互不交叉。

use sop_model::{Callout, FieldRef, Finding, Point, Rect, Severity};

const EMU_PER_MM: i32 = 36_000;
const BOX_HEIGHT: i32 = 7 * EMU_PER_MM;
const MIN_BOX_WIDTH: i32 = 18 * EMU_PER_MM;
const WIDTH_PER_CHAR: i32 = 3 * EMU_PER_MM + EMU_PER_MM / 2;
const MARGIN: i32 = EMU_PER_MM;

/// 一个待标注的焦点。
#[derive(Debug, Clone)]
pub(crate) struct Mark {
    /// 从 1 开始的序号，决定标注编号。
    pub k: usize,
    pub text: String,
    /// 指针在图片上的像素位置。
    pub tip: [f64; 2],
    /// 指针是否落在拾取确认过的三维锚点上。
    pub anchored: bool,
}

pub(crate) struct Layout {
    pub callouts: Vec<Callout>,
    pub findings: Vec<Finding>,
}

/// 把图片像素上的指针换算到工作表，并在面板两侧排好标注框。
pub(crate) fn layout(
    panel: Rect,
    image: [u32; 2],
    view_id: &str,
    prefix: &str,
    marks: &[Mark],
) -> Layout {
    let middle = panel.x + panel.cx / 2;
    let mut callouts: Vec<Callout> = marks
        .iter()
        .map(|mark| {
            let id = format!("{prefix}{}", mark.k);
            Callout {
                rect: Rect {
                    x: 0,
                    y: 0,
                    cx: box_width(&mark.text, panel.cx),
                    cy: BOX_HEIGHT,
                },
                tip: to_sheet(mark.tip, image, panel),
                anchor_id: mark.anchored.then(|| id.clone()),
                panel_id: view_id.to_owned(),
                text: mark.text.clone(),
                id,
            }
        })
        .collect();

    let mut findings = Vec::new();
    let (mut left, mut right): (Vec<usize>, Vec<usize>) =
        (0..callouts.len()).partition(|&i| callouts[i].tip.x < middle);
    for (column, on_left) in [(&mut left, true), (&mut right, false)] {
        if column.is_empty() {
            continue;
        }
        column.sort_by_key(|&i| callouts[i].tip.y);
        let crowded = stack(&mut callouts, column, panel, on_left);
        let crossing = untangle(&mut callouts, column);
        let side = if on_left { "left" } else { "right" };
        if crowded {
            findings.push(panel_finding(
                view_id,
                &format!("crowded-{side}"),
                "标注过多，标注框互相重叠，请减少焦点件或手动调整",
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
    Layout { callouts, findings }
}

/// 标注框宽度：按字数估算，不超过面板宽度的五分之一。
fn box_width(text: &str, panel_width: i32) -> i32 {
    let chars = i32::try_from(text.chars().count()).unwrap_or(i32::MAX);
    chars
        .saturating_mul(WIDTH_PER_CHAR)
        .max(MIN_BOX_WIDTH)
        .min(panel_width / 5)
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
    for (row, &i) in (0..).zip(column) {
        let rect = &mut callouts[i].rect;
        rect.x = if on_left {
            panel.x + MARGIN
        } else {
            panel.x + panel.cx - MARGIN - rect.cx
        };
        let top = panel.y + MARGIN + row * slot + (slot - rect.cy) / 2;
        rect.y = top.clamp(panel.y, panel.y + panel.cy - rect.cy);
    }
    slot < BOX_HEIGHT
}

/// 同一列里引线交叉就交换两个标注框的上下位置，返回调整后是否仍有交叉。
fn untangle(callouts: &mut [Callout], column: &[usize]) -> bool {
    let limit = column.len() * column.len();
    for _ in 0..limit {
        let Some((a, b)) = first_crossing(callouts, column) else {
            return false;
        };
        let (ya, yb) = (callouts[a].rect.y, callouts[b].rect.y);
        callouts[a].rect.y = yb;
        callouts[b].rect.y = ya;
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

/// 与审计判定引线交叉的规则一致：从标注框中心到指针尖端。
fn center(b: Rect) -> (f64, f64) {
    (
        f64::from(b.x) + f64::from(b.cx) / 2.0,
        f64::from(b.y) + f64::from(b.cy) / 2.0,
    )
}

fn crosses(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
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
                k: i + 1,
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
        let result = layout(PANEL, IMAGE, "Panel_A05_0", "Callout_A05_0_", &marks(&tips));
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
    fn too_many_marks_are_reported() {
        let tips: Vec<[f64; 2]> = (0..40).map(|i| [100.0, f64::from(i) * 25.0]).collect();
        let result = layout(PANEL, IMAGE, "Panel_A05_0", "Callout_A05_0_", &marks(&tips));
        assert!(
            result
                .findings
                .iter()
                .any(|f| f.id.ends_with("crowded-left"))
        );
    }
}
