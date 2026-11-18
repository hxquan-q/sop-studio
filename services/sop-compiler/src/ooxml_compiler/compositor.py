"""Dual-pass 300 DPI shaded PNG + ezdxf visible-contour compositor."""
from __future__ import annotations

import math
from pathlib import Path
from typing import Any
import ezdxf
from PIL import Image, ImageDraw

CONTOUR_RGBA = (30, 41, 59, 240)  # #1E293B sub-pixel crisp dark slate


def composite_shaded_and_dxf(
    shaded_png_path: str | Path,
    view_dxf_path: str | Path,
    out_png_path: str | Path,
    dpi: int = 300,
    view_half_height_mm: float | None = None,
) -> dict[str, Any]:
    """Composites ezdxf VISIBLE/SKETCH contours onto a 300 DPI shaded render with 2x supersampling."""
    base = Image.open(shaded_png_path).convert("RGBA")
    width, height = base.size

    doc = ezdxf.readfile(str(view_dxf_path))
    msp = doc.modelspace()

    # Collect visible segments and arcs, skipping HIDDEN layer
    segments_mm: list[tuple[tuple[float, float], tuple[float, float]]] = []
    circles_mm: list[tuple[float, float, float]] = []
    hidden_skipped = 0

    for entity in msp:
        layer = str(entity.dxf.get("layer", "VISIBLE")).upper()
        if "HIDDEN" in layer:
            hidden_skipped += 1
            continue
        etype = entity.dxftype()
        if etype == "LINE":
            s = entity.dxf.start
            e = entity.dxf.end
            segments_mm.append(((float(s.x), float(s.y)), (float(e.x), float(e.y))))
        elif etype == "LWPOLYLINE":
            pts = [(float(p[0]), float(p[1])) for p in entity.get_points("xy")]
            for i in range(len(pts) - 1):
                segments_mm.append((pts[i], pts[i + 1]))
            if entity.closed and len(pts) > 2:
                segments_mm.append((pts[-1], pts[0]))
        elif etype == "CIRCLE":
            c = entity.dxf.center
            circles_mm.append((float(c.x), float(c.y), float(entity.dxf.radius)))
        elif etype == "ARC":
            c = entity.dxf.center
            r = float(entity.dxf.radius)
            a0 = math.radians(float(entity.dxf.start_angle))
            a1 = math.radians(float(entity.dxf.end_angle))
            if a1 < a0:
                a1 += math.tau
            steps = max(12, int((a1 - a0) * 16))
            prev = (float(c.x) + r * math.cos(a0), float(c.y) + r * math.sin(a0))
            for k in range(1, steps + 1):
                ang = a0 + (a1 - a0) * (k / steps)
                cur = (float(c.x) + r * math.cos(ang), float(c.y) + r * math.sin(ang))
                segments_mm.append((prev, cur))
                prev = cur

    # Compute world-to-pixel transform centered at (0, 0) (camera target)
    if view_half_height_mm is None or view_half_height_mm <= 0:
        max_extent = 1.0
        for (x1, y1), (x2, y2) in segments_mm:
            max_extent = max(max_extent, abs(x1), abs(y1), abs(x2), abs(y2))
        for cx, cy, r in circles_mm:
            max_extent = max(max_extent, abs(cx) + r, abs(cy) + r)
        half_h = max_extent * 1.35
    else:
        half_h = view_half_height_mm

    aspect = width / max(height, 1)
    half_w = half_h * aspect

    # 2x supersampled overlay for sub-pixel anti-aliasing (0.65 pt @ 300 DPI)
    ss = 2
    sw, sh = width * ss, height * ss
    overlay = Image.new("RGBA", (sw, sh), (0, 0, 0, 0))
    draw = ImageDraw.Draw(overlay)
    stroke_px = max(2, round((0.65 / 72.0) * dpi * ss))

    def to_ss_px(mx: float, my: float) -> tuple[float, float]:
        u = ((mx / half_w) + 1.0) * 0.5 * sw
        v = (1.0 - (my / half_h)) * 0.5 * sh
        return (u, v)

    for (x1, y1), (x2, y2) in segments_mm:
        draw.line([to_ss_px(x1, y1), to_ss_px(x2, y2)], fill=CONTOUR_RGBA, width=stroke_px)

    for cx, cy, r in circles_mm:
        left, top = to_ss_px(cx - r, cy + r)
        right, bottom = to_ss_px(cx + r, cy - r)
        draw.ellipse([left, top, right, bottom], outline=CONTOUR_RGBA, width=stroke_px)

    smooth_overlay = overlay.resize((width, height), resample=Image.Resampling.LANCZOS)
    merged = Image.alpha_composite(base, smooth_overlay)

    out_path = Path(out_png_path)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    merged.save(out_path, format="PNG", dpi=(dpi, dpi))

    return {
        "width": width,
        "height": height,
        "dpi": dpi,
        "visible_primitives": len(segments_mm) + len(circles_mm),
        "hidden_primitives_skipped": hidden_skipped,
    }
