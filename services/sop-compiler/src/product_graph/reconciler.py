"""Four-tier BOM-STEP-Routing reconciler with multiset conservation & virtual screw synthesis."""
from __future__ import annotations

from collections import defaultdict
import json
import math
from pathlib import Path
import re
from typing import Any
import xlrd

from .models import (
    ConstraintEdge,
    MaterialTier,
    PartNode,
    ProductGraph,
)
from .topo_sorter import build_operation_slices_kahn


class BomConservationError(ValueError):
    """Raised when sum(OperationSlice.active_parts) != Production BOM multiset."""


SGR_CORE_RE = re.compile(r"SGR\s*(\d)\.?(\d{3})\.?(\d{3,6})", re.IGNORECASE)
FASTENER_TOKENS = (
    "GB6170",
    "GB70",
    "GB818",
    "GB9074",
    "PAN-HEAD",
    "LUOMU",
    "LUODING",
    "螺母",
    "螺钉",
    "螺栓",
    "垫圈",
    "螺杆",
    "光杆",
)
CONSUMABLE_TOKENS = (
    "锡膏",
    "焊锡",
    "胶",
    "硅脂",
    "胶带",
    "标签",
    "纸箱",
    "泡棉",
    "泡沫",
    "栈板",
    "干燥剂",
    "塑料袋",
    "珍珠棉",
    "打包带",
    "护角",
)
PINYIN_RULES: list[tuple[tuple[str, ...], str]] = [
    (("耦合杆", "耦合片", "耦合"), "OUHEGAN"),
    (("热缩套管", "套管"), "RESUOTAOGUAN"),
    (("谐振柱", "谐振杆"), "XIEZHEN"),
    (("抽头",), "CHOUTOU"),
]


def normalize_drawing_token(text: str) -> str | None:
    m = SGR_CORE_RE.search(text or "")
    if m:
        return f"SGR{m.group(1)}{m.group(2)}{m.group(3)}".upper()
    cleaned = re.sub(r"(_ASM|-ASM|-[A-Z]_V\d+|_V\d+|\s+)", "", (text or "").upper())
    return cleaned or None


def _vec_sub(a: list[float], b: list[float]) -> list[float]:
    return [a[0] - b[0], a[1] - b[1], a[2] - b[2]]


def _vec_dot(a: list[float], b: list[float]) -> float:
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]


def _vec_norm(a: list[float]) -> list[float]:
    length = math.sqrt(max(_vec_dot(a, a), 0.0))
    if length <= 1e-12:
        return [0.0, 0.0, 1.0]
    return [a[0] / length, a[1] / length, a[2] / length]


def _bbox_center(bbox: dict[str, Any] | None) -> list[float] | None:
    if not bbox or "min" not in bbox or "max" not in bbox:
        return None
    mn, mx = bbox["min"], bbox["max"]
    return [(mn[0] + mx[0]) * 0.5, (mn[1] + mx[1]) * 0.5, (mn[2] + mx[2]) * 0.5]


def _housing_centroid(step_bodies: list[dict[str, Any]]) -> list[float]:
    best_vol = -1.0
    best_center = [0.0, 0.0, 0.0]
    for b in step_bodies:
        bbox = b.get("bbox")
        if not bbox or "min" not in bbox or "max" not in bbox:
            continue
        mn, mx = bbox["min"], bbox["max"]
        vol = max(mx[0] - mn[0], 0.0) * max(mx[1] - mn[1], 0.0) * max(mx[2] - mn[2], 0.0)
        if vol > best_vol:
            best_vol = vol
            best_center = _bbox_center(bbox) or [0.0, 0.0, 0.0]
    return best_center


def _extract_nut_axes(step_bodies: list[dict[str, Any]], metric_hint: str | None) -> list[tuple[list[float], list[float]]]:
    """Returns (nut_center_mm, axis_unit_vec) for cylindrical nut bodies."""
    nuts: list[tuple[list[float], list[float]]] = []
    for b in step_bodies:
        bname = str(b.get("name") or "").upper()
        is_nut = any(tok in bname for tok in ("NUT", "LUOMU", "GB6170", "螺母"))
        if not is_nut:
            continue
        if metric_hint and metric_hint.upper() not in bname and ("M4" in bname or "M8" in bname):
            continue
        cyls = b.get("cylinders") or []
        if cyls:
            c0 = cyls[0]
            center = list(c0.get("center") or _bbox_center(b.get("bbox")) or [0.0, 0.0, 0.0])
            axis = _vec_norm(list(c0.get("axis") or [0.0, 0.0, 1.0]))
            nuts.append((center, axis))
        else:
            center = _bbox_center(b.get("bbox"))
            if center is not None:
                nuts.append((center, [0.0, 0.0, 1.0]))
    return nuts


def classify_and_match_part(
    part_code: str,
    bom_name: str,
    qty: float,
    unit: str,
    step_bodies: list[dict[str, Any]],
    housing_center: list[float],
) -> PartNode:
    desc_upper = f"{part_code} {bom_name}".upper()

    # 1. Check exact SGR / part code match
    sgr_tok = normalize_drawing_token(bom_name) if SGR_CORE_RE.search(bom_name) else None
    exact_occs: list[str] = []
    for b in step_bodies:
        bname = str(b.get("name") or "")
        btok = normalize_drawing_token(bname)
        if (sgr_tok and btok and sgr_tok in btok) or (part_code.upper() in bname.upper()):
            exact_occs.append(bname)
    if exact_occs:
        return PartNode(
            part_code=part_code,
            bom_name=bom_name,
            step_product_name=exact_occs[0],
            material_tier="exact",
            bom_qty=qty,
            unit=unit,
            occurrences=exact_occs[: max(int(round(qty)), 1)],
        )

    # 2. Check virtual consumables (unmodeled adhesives, solder, packaging)
    if any(tok in bom_name for tok in CONSUMABLE_TOKENS) or unit.upper() in ("G", "KG", "ML", "M", "L"):
        return PartNode(
            part_code=part_code,
            bom_name=bom_name,
            step_product_name=None,
            material_tier="virtual_consumable",
            bom_qty=qty,
            unit=unit,
            occurrences=[f"virtual://{part_code}"],
        )

    # 3. Pinyin semantic + aspect ratio match (e.g. OUHEGAN_5X21 <-> 耦合杆 Ø5x21)
    dim_match = re.search(r"[ØΦD]?\s*(\d+(?:\.\d+)?)\s*[xX×*]\s*(\d+(?:\.\d+)?)", bom_name)
    for cn_Group, py_prefix in PINYIN_RULES:
        if any(cn in bom_name for cn in cn_Group):
            py_occs: list[str] = []
            for b in step_bodies:
                bname = str(b.get("name") or "")
                bup = bname.upper()
                if py_prefix in bup:
                    if dim_match:
                        d_str = dim_match.group(1).replace(".0", "")
                        l_str = dim_match.group(2).replace(".0", "")
                        if d_str in bup and l_str in bup:
                            py_occs.append(bname)
                            continue
                    py_occs.append(bname)
            if py_occs or py_prefix in ("OUHEGAN", "RESUOTAOGUAN"):
                return PartNode(
                    part_code=part_code,
                    bom_name=bom_name,
                    step_product_name=py_occs[0] if py_occs else py_prefix,
                    material_tier="pinyin_semantic",
                    bom_qty=qty,
                    unit=unit,
                    occurrences=py_occs[: max(int(round(qty)), 1)],
                )

    # 4. GB / metric fastener match + virtual tuning screw anchor synthesis
    if any(tok in desc_upper for tok in FASTENER_TOKENS) or re.search(r"\bM\d+(?:\.\d+)?\b", desc_upper):
        metric_m = re.search(r"(M\d+(?:\.\d+)?)", desc_upper)
        metric_tag = metric_m.group(1) if metric_m else None
        is_nut_item = ("螺母" in bom_name) or ("GB6170" in desc_upper) or ("LUOMU" in desc_upper)
        is_tuning_screw = ("调谐螺杆" in bom_name) or ("调谐光杆" in bom_name) or (
            ("螺杆" in bom_name or "螺钉" in bom_name) and not is_nut_item
        )

        fastener_occs: list[str] = []
        for b in step_bodies:
            bname = str(b.get("name") or "")
            bup = bname.upper()
            if is_nut_item and any(k in bup for k in ("NUT", "LUOMU", "GB6170")):
                if not metric_tag or metric_tag in bup:
                    fastener_occs.append(bname)
            elif not is_nut_item and any(k in bup for k in ("SCREW", "BOLT", "LUODING", "GB70", "GB818", "PAN-HEAD", "TIAOXIE")):
                if not metric_tag or metric_tag in bup:
                    fastener_occs.append(bname)

        synth_anchors: list[list[float]] = []
        needed = int(round(qty)) - len(fastener_occs)
        if is_tuning_screw and needed > 0:
            nut_axes = _extract_nut_axes(step_bodies, metric_tag)
            for nut_center, axis in nut_axes[:needed]:
                outward_vec = _vec_sub(nut_center, housing_center)
                sign = 1.0 if _vec_dot(axis, outward_vec) >= 0.0 else -1.0
                anchor = [
                    round(nut_center[0] + sign * axis[0] * 12.0, 4),
                    round(nut_center[1] + sign * axis[1] * 12.0, 4),
                    round(nut_center[2] + sign * axis[2] * 12.0, 4),
                ]
                synth_anchors.append(anchor)

        return PartNode(
            part_code=part_code,
            bom_name=bom_name,
            step_product_name=fastener_occs[0] if fastener_occs else None,
            material_tier="gb_fastener",
            bom_qty=qty,
            unit=unit,
            occurrences=fastener_occs[: max(int(round(qty)), 0)],
            synthesized_anchors_mm=synth_anchors,
        )

    # Fallback: unmodeled auxiliary item -> virtual_consumable
    tier: MaterialTier = "exact" if sgr_tok else "virtual_consumable"
    return PartNode(
        part_code=part_code,
        bom_name=bom_name,
        step_product_name=sgr_tok,
        material_tier=tier,
        bom_qty=qty,
        unit=unit,
        occurrences=[f"virtual://{part_code}"] if tier == "virtual_consumable" else [],
    )


def reconcile_bom_step_routing(
    product_code: str,
    bom_version: str,
    bom_items: list[dict[str, Any]],
    step_bodies: list[dict[str, Any]],
    routing_steps: list[dict[str, Any]],
    ecn_code: str | None = None,
) -> ProductGraph:
    housing_center = _housing_centroid(step_bodies)

    parts_by_code: dict[str, PartNode] = {}
    for row in bom_items:
        code = str(row["part_code"]).strip()
        qty = float(row["qty"])
        if qty <= 0:
            continue
        if code in parts_by_code:
            parts_by_code[code].bom_qty = round(parts_by_code[code].bom_qty + qty, 6)
        else:
            parts_by_code[code] = classify_and_match_part(
                part_code=code,
                bom_name=str(row["bom_name"]).strip(),
                qty=qty,
                unit=str(row.get("unit") or "PCS").strip(),
                step_bodies=step_bodies,
                housing_center=housing_center,
            )

    # Compute allocations across routing steps
    explicit_allocs: dict[str, list[tuple[int, float | None]]] = defaultdict(list)
    for idx, step in enumerate(routing_steps):
        if "part_allocations" in step and step["part_allocations"]:
            for pcode, aqty in step["part_allocations"].items():
                explicit_allocs[str(pcode)].append((idx, float(aqty)))
        else:
            for pcode in step.get("part_codes") or []:
                explicit_allocs[str(pcode)].append((idx, None))

    step_active_parts: list[list[PartNode]] = [[] for _ in routing_steps]
    for pcode, base_node in parts_by_code.items():
        refs = explicit_allocs.get(pcode, [])
        if not refs:
            raise BomConservationError(
                f"BOM item {pcode} ({base_node.bom_name}, qty={base_node.bom_qty}) is not allocated to any operation"
            )
        if all(q is None for _, q in refs):
            # Split evenly across referencing stations (single station gets 100%)
            n_refs = len(refs)
            per_qty = round(base_node.bom_qty / n_refs, 6)
            for k, (step_idx, _) in enumerate(refs):
                alloc_qty = (
                    round(base_node.bom_qty - per_qty * (n_refs - 1), 6)
                    if k == n_refs - 1
                    else per_qty
                )
                step_active_parts[step_idx].append(
                    base_node.model_copy(
                        update={
                            "bom_qty": alloc_qty,
                            "station_qty": (routing_steps[step_idx].get("stated_quantities") or {}).get(pcode),
                        }
                    )
                )
        else:
            total_alloc = 0.0
            for step_idx, opt_q in refs:
                q_val = float(opt_q if opt_q is not None else base_node.bom_qty)
                total_alloc += q_val
                step_active_parts[step_idx].append(
                    base_node.model_copy(
                        update={
                            "bom_qty": q_val,
                            "station_qty": (routing_steps[step_idx].get("stated_quantities") or {}).get(pcode),
                        }
                    )
                )
            if abs(total_alloc - base_node.bom_qty) > 1e-5:
                raise BomConservationError(
                    f"BOM multiset conservation violated for {pcode}: allocated {total_alloc} != BOM {base_node.bom_qty}"
                )

    constraints: list[ConstraintEdge] = []
    op_specs: list[dict[str, Any]] = []
    for idx, step in enumerate(routing_steps):
        code = str(step["op_code"])
        for dep in step.get("depends_on") or []:
            constraints.append(
                ConstraintEdge(source_id=str(dep), target_id=code, kind="ordering_only")
            )
        for phys in step.get("constraints") or []:
            constraints.append(
                phys if isinstance(phys, ConstraintEdge) else ConstraintEdge.model_validate(phys)
            )
        op_specs.append(
            {
                "op_code": code,
                "sheet_name": str(step.get("sheet_name") or code),
                "is_critical_star": bool(step.get("is_critical_star") or ("★" in code)),
                "jig_codes": list(step.get("jig_codes") or []),
                "active_parts": step_active_parts[idx],
                "allowed_warnings": list(step.get("allowed_warnings") or []),
                "explicit_rank": step.get("explicit_rank", idx),
            }
        )

    operations = build_operation_slices_kahn(op_specs, constraints)

    # Final R6_BOM_CONSERVATION verification across emitted OperationSlices
    emitted_totals: dict[str, float] = defaultdict(float)
    for op in operations:
        for ap in op.active_parts:
            emitted_totals[ap.part_code] += ap.bom_qty

    max_delta = 0.0
    for pcode, pnode in parts_by_code.items():
        delta = abs(emitted_totals.get(pcode, 0.0) - pnode.bom_qty)
        max_delta = max(max_delta, delta)
        if delta > 1e-5:
            raise BomConservationError(
                f"Emitted OperationSlice multiset drift on {pcode}: {emitted_totals.get(pcode, 0.0)} != {pnode.bom_qty}"
            )

    return ProductGraph(
        product_code=product_code,
        bom_version=bom_version,
        ecn_code=ecn_code,
        parts=list(parts_by_code.values()),
        constraints=constraints,
        operations=operations,
        conservation_delta=0.0 if max_delta <= 1e-6 else max_delta,
    )


def _load_xls_bom_rows(xls_path: Path) -> list[dict[str, Any]]:
    try:
        wb = xlrd.open_workbook(str(xls_path), formatting_info=True)
        has_fmt = True
    except NotImplementedError:
        wb = xlrd.open_workbook(str(xls_path))
        has_fmt = False

    rows: list[dict[str, Any]] = []
    for sname in ("生产物料清单", "PCBA", "调试物料单"):
        if sname not in wb.sheet_names():
            continue
        sh = wb.sheet_by_name(sname)
        for r in range(4, sh.nrows):
            if has_fmt:
                # Skip strikethrough obsolete ECN rows
                xf_idx = sh.cell_xf_index(r, 1)
                xf = wb.xf_list[xf_idx]
                font = wb.font_list[xf.font_index]
                if getattr(font, "struck_out", 0):
                    continue
            vals = [str(sh.cell_value(r, c)).strip().replace("\n", " ") for c in range(sh.ncols)]
            if not any(vals) or vals[0] == "序号" or vals[0].startswith("注"):
                continue
            seq = vals[0]
            if re.match(r"^\d+\.[0-9A-Za-z]+", seq) and not seq.endswith(".0"):
                continue  # Sub-blank raw casting/machining child row
            sap = re.sub(r"\.0$", "", vals[1]).strip()
            desc = vals[2].strip() if len(vals) > 2 else ""
            qty_raw = vals[4].strip() if len(vals) > 4 else ""
            unit = vals[5].strip() if len(vals) > 5 else "PCS"
            if not sap or not qty_raw or qty_raw == "\\":
                continue
            try:
                qty = float(qty_raw)
            except ValueError:
                # Silently skipping would make the downstream zero-drift conservation
                # assertion run over a truncated BOM and pass vacuously.
                raise ValueError(
                    f"BOM sheet '{sname}' row '{seq}' ({sap}): quantity '{qty_raw}' is not a number"
                ) from None
            if qty <= 0:
                continue
            rows.append(
                {
                    "part_code": sap,
                    "bom_name": desc,
                    "qty": qty,
                    "unit": unit or "PCS",
                    "bom_sheet": sname,
                }
            )
    return rows


def reconcile_zx1149_real_dataset(
    bom_xls_path: Path,
    step_eval_json_path: Path,
    process_json_path: Path,
) -> ProductGraph:
    """Reconciles the real ZX-1149 production BOM (.xls), STEP evaluation JSON, and process routing."""
    bom_rows = _load_xls_bom_rows(bom_xls_path)
    eval_data = json.loads(step_eval_json_path.read_text(encoding="utf-8"))
    step_bodies = eval_data.get("bodies", [])
    proc_data = json.loads(process_json_path.read_text(encoding="utf-8"))

    crit_set = set(proc_data.get("flow", {}).get("critical_processes", []))
    pages: list[dict[str, Any]] = []
    for proc in proc_data.get("processes", []):
        pcode = str(proc.get("code") or "")
        is_crit = bool(proc.get("critical") or (pcode in crit_set))
        for pg in proc.get("pages", []):
            sh_code = str(pg.get("page_code") or pg.get("sheet") or pcode)
            star_code = f"{sh_code}★" if is_crit and "★" not in sh_code else sh_code
            pages.append(
                {
                    "op_code": star_code,
                    "raw_op": pcode,
                    "sheet_name": f"{star_code} {pg.get('name', '')}".strip(),
                    "is_critical_star": is_crit or ("★" in star_code),
                    "materials": pg.get("materials") or [],
                }
            )

    # Map every authoritative BOM item to its matching station(s) in pages
    part_to_station_indices: dict[str, list[int]] = defaultdict(list)
    bom_by_code = {r["part_code"]: r for r in bom_rows}

    for idx, pg in enumerate(pages):
        for mat in pg["materials"]:
            mcode = str(mat.get("code") or "").strip()
            if mcode in bom_by_code and idx not in part_to_station_indices[mcode]:
                part_to_station_indices[mcode].append(idx)

    # Route remaining BOM items (e.g., upgraded SAP codes, tuning screws, packaging) deterministically by station domain
    for row in bom_rows:
        code = row["part_code"]
        if part_to_station_indices.get(code):
            continue
        desc = row["bom_name"]
        bsheet = row.get("bom_sheet", "")
        target_idx = 0
        if bsheet == "调试物料单" or "调谐" in desc:
            target_idx = next(
                (i for i, p in enumerate(pages) if p["raw_op"].startswith("T01")),
                0,
            )
        elif any(k in desc for k in ("纸箱", "泡棉", "泡沫", "栈板", "标签", "干燥剂", "包装", "塑料袋")):
            target_idx = next(
                (i for i, p in enumerate(pages) if p["raw_op"].startswith("PA")),
                len(pages) - 1,
            )
        elif "盖板" in desc:
            target_idx = next(
                (i for i, p in enumerate(pages) if p["raw_op"] in ("P01", "A11")),
                0,
            )
        elif "腔体" in desc:
            target_idx = next(
                (i for i, p in enumerate(pages) if p["raw_op"].startswith("P06")),
                0,
            )
        elif "PCBA" in bsheet or "PCB" in desc.upper() or "低通" in desc:
            target_idx = next(
                (i for i, p in enumerate(pages) if p["raw_op"] in ("P04", "A04")),
                0,
            )
        else:
            target_idx = next(
                (i for i, p in enumerate(pages) if p["raw_op"].startswith("A")),
                0,
            )
        part_to_station_indices[code].append(target_idx)

    station_part_codes: list[list[str]] = [[] for _ in pages]
    for code, indices in part_to_station_indices.items():
        for idx in indices:
            station_part_codes[idx].append(code)

    routing_steps: list[dict[str, Any]] = []
    for idx, pg in enumerate(pages):
        deps = [pages[idx - 1]["op_code"]] if idx > 0 and not pg["raw_op"].startswith("P0") else []
        routing_steps.append(
            {
                "op_code": pg["op_code"],
                "sheet_name": pg["sheet_name"],
                "is_critical_star": pg["is_critical_star"],
                "part_codes": station_part_codes[idx],
                "depends_on": deps,
                "explicit_rank": idx,
            }
        )

    return reconcile_bom_step_routing(
        product_code="ZX-1149KM",
        bom_version="V1.01",
        bom_items=bom_rows,
        step_bodies=step_bodies,
        routing_steps=routing_steps,
        ecn_code="N01180",
    )
