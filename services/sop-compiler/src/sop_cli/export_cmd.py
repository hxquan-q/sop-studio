"""Render a released job into the single-station SOP template, one sheet (or more pages) per operation."""
from __future__ import annotations

from datetime import date
import math
from pathlib import Path
import re
from typing import Any

from ooxml_compiler.callout_solver import PlacedCallout, compute_callout_adj
from ooxml_compiler.ooxml_injector import CalloutGroup, render_template_with_xltpl_and_inject

STEP_ROWS = 22
MAT_ROWS = 10
TOOL_ROWS = 12
CHECK_ROWS = 3
NOTE_ROWS = 4
STEP_WIDTH = 88
CHECK_WIDTH = 44
NOTE_WIDTH = 56
ANCHOR_COL_ROW = (15, 9)
ANCHOR_SPAN = (14, 26)
RING_RADIUS_PX = 12
SHEET_NAME_FORBIDDEN = re.compile(r"[\[\]:*?/\\]")
STEP_NUMBER = re.compile(r"^(\d+)\s*[、.．)）]\s*")
CHECKED = "■ 有"
UNCHECKED = "□ 无"


def _display_width(ch: str) -> int:
    return 1 if ord(ch) < 0x2E80 else 2


def _wrap(text: str, width: int) -> list[str]:
    lines: list[str] = []
    current, used = "", 0
    for ch in text:
        w = _display_width(ch)
        if used + w > width and current:
            lines.append(current)
            current, used = "", 0
        current += ch
        used += w
    if current:
        lines.append(current)
    return lines


def _wrap_items(items: list[str], width: int) -> list[str]:
    return [line for item in items if item.strip() for line in _wrap(item.strip(), width)]


def _step_rows(instructions_text: str) -> list[dict[str, str]]:
    rows: list[dict[str, str]] = []
    for raw in instructions_text.splitlines():
        line = raw.strip()
        if not line:
            continue
        match = STEP_NUMBER.match(line)
        number = match.group(1) if match else ""
        body = line[match.end():] if match else line
        for k, chunk in enumerate(_wrap(body, STEP_WIDTH)):
            rows.append({"no": number if k == 0 else "", "text": chunk})
    return rows


def _fmt_qty(qty: float) -> int | float:
    return int(qty) if float(qty).is_integer() else qty


def _material_rows(active_parts: list[dict[str, Any]]) -> list[dict[str, Any]]:
    return [
        {
            "seq": i + 1,
            "code": part["part_code"],
            "name": part["bom_name"],
            "qty": _fmt_qty(
                part["station_qty"] if part.get("station_qty") is not None else part["bom_qty"]
            ),
        }
        for i, part in enumerate(active_parts)
    ]


def _sheet_name(base: str, page: int, used: set[str]) -> str:
    clean = SHEET_NAME_FORBIDDEN.sub("_", base).strip("'") or "SOP"
    suffix = f"-{page}" if page > 1 else ""
    name = clean[: 31 - len(suffix)] + suffix
    n = 2
    while name in used:
        tag = f"~{n}{suffix}"
        name = clean[: 31 - len(tag)] + tag
        n += 1
    used.add(name)
    return name


def _placed_callouts(callouts: list[dict[str, Any]]) -> list[PlacedCallout]:
    placed: list[PlacedCallout] = []
    for c in callouts:
        if not c.get("visible", True):
            continue
        tip = (float(c["anchor_px"][0]), float(c["anchor_px"][1]))
        box = tuple(float(v) for v in c["box_rect_px"])
        adj1, adj2 = compute_callout_adj(tip, box)
        placed.append(
            PlacedCallout(
                anchor_id=str(c["id"]),
                label=str(c["label"]),
                rail="left",
                tip_px=tip,
                ring_bbox_px=(tip[0] - RING_RADIUS_PX, tip[1] - RING_RADIUS_PX, tip[0] + RING_RADIUS_PX, tip[1] + RING_RADIUS_PX),
                box_rect_px=box,
                adj1=adj1,
                adj2=adj2,
                member_anchors_px=tuple(
                    (float(point[0]), float(point[1]))
                    for point in c.get("member_anchors_px", [])
                ),
            )
        )
    return placed


def _chunk(items: list[Any], size: int, page: int, blank: Any) -> list[Any]:
    """The template addresses fixed slots (mats[9] ...), so every page carries exactly `size` entries."""
    part = items[page * size : (page + 1) * size]
    return part + [blank] * (size - len(part))


def export_job(request: dict[str, Any], template: Path, out: Path) -> Path:
    product = request["product_code"]
    canvas = (int(request["canvas"][0]), int(request["canvas"][1]))
    backdrop = request.get("backdrop_png")
    change_date = request.get("change_date") or date.today().isoformat()
    payloads: list[dict[str, Any]] = []
    groups: list[CalloutGroup] = []
    used_names: set[str] = set()

    for op in request["operations"]:
        routing = op.get("routing") or {}
        signoff = op.get("signoff") or {}
        steps = _step_rows(op.get("instructions_text") or "")
        mats = _material_rows(op.get("active_parts") or [])
        tools = [
            {"seq": i + 1, "name": t["name"], "qty": "" if t.get("qty") is None else _fmt_qty(t["qty"])}
            for i, t in enumerate(routing.get("tools") or [])
        ]
        mutual = _wrap_items(routing.get("mutual_checks") or [], CHECK_WIDTH)
        self_checks = _wrap_items(routing.get("self_checks") or [], CHECK_WIDTH)
        notes = _wrap_items(routing.get("notes") or [], NOTE_WIDTH)
        pages = max(
            1,
            math.ceil(len(steps) / STEP_ROWS),
            math.ceil(len(mats) / MAT_ROWS),
            math.ceil(len(tools) / TOOL_ROWS),
            math.ceil(len(mutual) / CHECK_ROWS),
            math.ceil(len(self_checks) / CHECK_ROWS),
            math.ceil(len(notes) / NOTE_ROWS),
        )
        is_key = bool(op.get("is_critical_star"))
        for page in range(pages):
            sheet_name = _sheet_name(op["sheet_name"], page + 1, used_names)
            payloads.append(
                {
                    "tpl_idx": 0,
                    "sheet_name": sheet_name,
                    "product": product,
                    "op_name": op.get("op_name") or op["sheet_name"],
                    "op_code": op["op_code"],
                    "hsf_yes": CHECKED,
                    "hsf_no": UNCHECKED,
                    "esd_yes": CHECKED,
                    "esd_no": UNCHECKED,
                    "key_yes": CHECKED if is_key else "□ 有",
                    "key_no": "□ 无" if is_key else "■ 无",
                    "std": routing.get("std") or "",
                    "mats": _chunk(mats, MAT_ROWS, page, {"seq": "", "code": "", "name": "", "qty": ""}),
                    "tools": _chunk(tools, TOOL_ROWS, page, {"seq": "", "name": "", "qty": ""}),
                    "steps": _chunk(steps, STEP_ROWS, page, {"no": "", "text": ""}),
                    "mutual_checks": _chunk(mutual, CHECK_ROWS, page, ""),
                    "self_checks": _chunk(self_checks, CHECK_ROWS, page, ""),
                    "notes": _chunk(notes, NOTE_ROWS, page, ""),
                    "params": "\n".join(routing.get("params") or []) if page == 0 else "",
                    "doc_no": f"{product}-{op['op_code']}",
                    "author": signoff.get("process_engineer") or "",
                    "reviewer": "",
                    "checker": signoff.get("quality_engineer") or "",
                    "approver": "",
                    "version": request["bom_version"],
                    "change_note": "",
                    "change_date": change_date,
                }
            )
            image = op.get("view_png") or backdrop
            if page == 0 and image:
                groups.append(
                    CalloutGroup(
                        sheet_name=sheet_name,
                        composite_png_path=image,
                        canvas_size_px=canvas,
                        callouts=_placed_callouts(op.get("callouts") or []),
                        anchor_col_row=ANCHOR_COL_ROW,
                        anchor_span=ANCHOR_SPAN,
                    )
                )

    return render_template_with_xltpl_and_inject(template, out, payloads, groups)
