"""Four-quadrant monotonic rail callout solver guaranteeing 0 leader-line crossings."""
from __future__ import annotations

from dataclasses import dataclass
import math
from typing import Literal

RailSide = Literal["left", "right", "top", "bottom"]


@dataclass(frozen=True)
class AnchorSpec:
    anchor_id: str
    label: str
    tip_px: tuple[float, float]
    ring_bbox_px: tuple[float, float, float, float]


@dataclass
class PlacedCallout:
    anchor_id: str
    label: str
    rail: RailSide
    tip_px: tuple[float, float]
    ring_bbox_px: tuple[float, float, float, float]
    box_rect_px: tuple[float, float, float, float]  # (x1, y1, x2, y2)
    adj1: int
    adj2: int
    member_anchors_px: tuple[tuple[float, float], ...] = ()


def compute_callout_adj(
    tip_px: tuple[float, float],
    box_rect_px: tuple[float, float, float, float],
) -> tuple[int, int]:
    """Exact OOXML wedgeRoundRectCallout tip formula:
    adj1 = round(((tip_x - box_center_x) / box_w) * 100000)
    adj2 = round(((tip_y - box_center_y) / box_h) * 100000)
    """
    x1, y1, x2, y2 = box_rect_px
    w = max(x2 - x1, 1e-6)
    h = max(y2 - y1, 1e-6)
    cx = (x1 + x2) * 0.5
    cy = (y1 + y2) * 0.5
    adj1 = round(((tip_px[0] - cx) / w) * 100000.0)
    adj2 = round(((tip_px[1] - cy) / h) * 100000.0)
    return (int(adj1), int(adj2))


def _box_attach_point(
    tip_px: tuple[float, float],
    box_rect_px: tuple[float, float, float, float],
) -> tuple[float, float]:
    x1, y1, x2, y2 = box_rect_px
    return (
        min(max(tip_px[0], x1), x2),
        min(max(tip_px[1], y1), y2),
    )


def _ccw(a: tuple[float, float], b: tuple[float, float], c: tuple[float, float]) -> float:
    return (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])


def _on_segment(a: tuple[float, float], b: tuple[float, float], p: tuple[float, float]) -> bool:
    return (
        min(a[0], b[0]) - 1e-6 <= p[0] <= max(a[0], b[0]) + 1e-6
        and min(a[1], b[1]) - 1e-6 <= p[1] <= max(a[1], b[1]) + 1e-6
    )


def segments_intersect(
    p1: tuple[float, float],
    p2: tuple[float, float],
    q1: tuple[float, float],
    q2: tuple[float, float],
) -> bool:
    if abs(p1[0] - q1[0]) <= 1e-6 and abs(p1[1] - q1[1]) <= 1e-6:
        return False
    d1 = _ccw(p1, p2, q1)
    d2 = _ccw(p1, p2, q2)
    d3 = _ccw(q1, q2, p1)
    d4 = _ccw(q1, q2, p2)
    if ((d1 > 1e-6 and d2 < -1e-6) or (d1 < -1e-6 and d2 > 1e-6)) and (
        (d3 > 1e-6 and d4 < -1e-6) or (d3 < -1e-6 and d4 > 1e-6)
    ):
        return True
    if abs(d1) <= 1e-6 and _on_segment(p1, p2, q1):
        return True
    if abs(d2) <= 1e-6 and _on_segment(p1, p2, q2):
        return True
    if abs(d3) <= 1e-6 and _on_segment(q1, q2, p1):
        return True
    if abs(d4) <= 1e-6 and _on_segment(q1, q2, p2):
        return True
    return False


def count_leader_crossings(callouts: list[PlacedCallout]) -> int:
    segs = [(c.tip_px, _box_attach_point(c.tip_px, c.box_rect_px)) for c in callouts]
    crossings = 0
    for i in range(len(segs)):
        for j in range(i + 1, len(segs)):
            if segments_intersect(segs[i][0], segs[i][1], segs[j][0], segs[j][1]):
                crossings += 1
    return crossings


def _project_1d_min_spacing(
    targets: list[float],
    lo: float,
    hi: float,
    min_pitch: float,
) -> list[float]:
    """Projects 1D slot centers onto [lo, hi] preserving strict monotonicity."""
    n = len(targets)
    if n == 0:
        return []
    if n == 1:
        return [min(max(targets[0], lo), hi)]

    avail = max(hi - lo, 1.0)
    pitch = min(min_pitch, avail / max(n - 1, 1))
    slots = [min(max(t, lo + i * pitch), hi - (n - 1 - i) * pitch) for i, t in enumerate(targets)]
    # Forward sweep
    for i in range(1, n):
        if slots[i] < slots[i - 1] + pitch:
            slots[i] = slots[i - 1] + pitch
    # Backward clamp
    if slots[-1] > hi:
        slots[-1] = hi
        for i in range(n - 2, -1, -1):
            if slots[i] > slots[i + 1] - pitch:
                slots[i] = slots[i + 1] - pitch
    return slots


def _assign_quadrant_rail(u: float, v: float, w: float, h: float) -> RailSide:
    """Partitions [0, W] x [0, H] into 4 disjoint convex diagonal triangles."""
    nx = u / max(w, 1.0)
    ny = v / max(h, 1.0)
    if nx < ny and nx < (1.0 - ny):
        return "left"
    if nx >= ny and nx >= (1.0 - ny):
        return "right"
    if ny <= nx and ny < (1.0 - nx):
        return "top"
    return "bottom"


def solve_four_quadrant_callouts(
    canvas_size_px: tuple[int, int],
    anchors: list[AnchorSpec],
    active_part_bboxes_px: list[tuple[float, float, float, float]] | None = None,
    gutter_ratio: float = 0.14,
) -> list[PlacedCallout]:
    """Places callouts in the 14% outer safety corridor with strictly 0 leader-line crossings."""
    width, height = float(canvas_size_px[0]), float(canvas_size_px[1])
    gutter_w = max(120.0, width * gutter_ratio)
    gutter_h = max(72.0, height * gutter_ratio)

    box_w = min(max(110.0, gutter_w - 16.0), gutter_w - 8.0)
    box_h = 34.0
    gap = 12.0

    buckets: dict[RailSide, list[AnchorSpec]] = {
        "left": [],
        "right": [],
        "top": [],
        "bottom": [],
    }
    for a in anchors:
        rail = _assign_quadrant_rail(a.tip_px[0], a.tip_px[1], width, height)
        buckets[rail].append(a)

    placed: list[PlacedCallout] = []

    # Left & Right rails: sort monotonically by y ascending; reserve top/bottom corner bands for Top/Bottom rails
    y_lo = gutter_h + box_h * 0.5 + 4.0
    y_hi = height - gutter_h - box_h * 0.5 - 4.0
    for side in ("left", "right"):
        items = sorted(buckets[side], key=lambda item: (item.tip_px[1], item.tip_px[0]))
        if not items:
            continue
        ys = _project_1d_min_spacing([it.tip_px[1] for it in items], y_lo, y_hi, box_h + gap)
        x1 = 8.0 if side == "left" else (width - 8.0 - box_w)
        x2 = x1 + box_w
        for it, cy in zip(items, ys, strict=True):
            rect = (x1, cy - box_h * 0.5, x2, cy + box_h * 0.5)
            adj1, adj2 = compute_callout_adj(it.tip_px, rect)
            placed.append(
                PlacedCallout(
                    anchor_id=it.anchor_id,
                    label=it.label,
                    rail=side,
                    tip_px=it.tip_px,
                    ring_bbox_px=it.ring_bbox_px,
                    box_rect_px=rect,
                    adj1=adj1,
                    adj2=adj2,
                )
            )

    # Top & Bottom rails: sort monotonically by x ascending inside [gutter_w + box_w/2, width - gutter_w - box_w/2]
    x_lo = gutter_w + box_w * 0.5 + 6.0
    x_hi = width - gutter_w - box_w * 0.5 - 6.0
    for side in ("top", "bottom"):
        items = sorted(buckets[side], key=lambda item: (item.tip_px[0], item.tip_px[1]))
        if not items:
            continue
        avail_w = max(x_hi - x_lo, 40.0)
        eff_box_w = min(box_w, max(1.0, (avail_w - (len(items) - 1) * gap) / max(len(items), 1)))
        xs = _project_1d_min_spacing([it.tip_px[0] for it in items], x_lo, x_hi, eff_box_w + gap)
        y1 = 8.0 if side == "top" else (height - 8.0 - box_h)
        y2 = y1 + box_h
        for it, cx in zip(items, xs, strict=True):
            rect = (cx - eff_box_w * 0.5, y1, cx + eff_box_w * 0.5, y2)
            adj1, adj2 = compute_callout_adj(it.tip_px, rect)
            placed.append(
                PlacedCallout(
                    anchor_id=it.anchor_id,
                    label=it.label,
                    rail=side,
                    tip_px=it.tip_px,
                    ring_bbox_px=it.ring_bbox_px,
                    box_rect_px=rect,
                    adj1=adj1,
                    adj2=adj2,
                )
            )

    # Triangle-inequality 2-opt uncrossing safety pass (guarantees 0 crossings even on extreme aspect ratios)
    for _ in range(len(placed) * 2):
        swapped = False
        for i in range(len(placed)):
            for j in range(i + 1, len(placed)):
                ci, cj = placed[i], placed[j]
                pi = _box_attach_point(ci.tip_px, ci.box_rect_px)
                pj = _box_attach_point(cj.tip_px, cj.box_rect_px)
                if segments_intersect(ci.tip_px, pi, cj.tip_px, pj):
                    ci.box_rect_px, cj.box_rect_px = cj.box_rect_px, ci.box_rect_px
                    ci.rail, cj.rail = cj.rail, ci.rail
                    ci.adj1, ci.adj2 = compute_callout_adj(ci.tip_px, ci.box_rect_px)
                    cj.adj1, cj.adj2 = compute_callout_adj(cj.tip_px, cj.box_rect_px)
                    swapped = True
        if not swapped:
            break

    # Restore original anchor order for deterministic output
    order_map = {a.anchor_id: idx for idx, a in enumerate(anchors)}
    placed.sort(key=lambda c: order_map.get(c.anchor_id, 0))
    # The 0-crossing promise is this solver's contract; the 2-opt pass above is bounded
    # and has no monotone potential, so verify instead of trusting it — degenerate
    # inputs (e.g. two anchors projected onto the same point) can leave a crossing.
    remaining = count_leader_crossings(placed)
    if remaining > 0:
        raise ValueError(
            f"four-quadrant solver left {remaining} leader-line crossing(s); "
            f"{len(placed)} callouts do not fit the rails — split the step or enlarge the canvas"
        )
    return placed
