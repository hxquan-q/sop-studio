"""Turn confirmed routing steps + BOM rows into OperationSlices via the conservation reconciler."""
from __future__ import annotations

from collections import defaultdict
import json
from pathlib import Path
from typing import Any

from ecn_diff.diff_engine import BodyFingerprint
from product_graph.models import ProductGraph
from product_graph.reconciler import reconcile_bom_step_routing


def _allocations(bom_rows: list[dict[str, Any]], routing_steps: list[dict[str, Any]]) -> list[dict[str, float]]:
    """Per step {code: qty}: routing quantities when they sum to the BOM, otherwise an even split."""
    bom_qty: dict[str, float] = defaultdict(float)
    for row in bom_rows:
        bom_qty[str(row["part_code"]).strip()] += float(row["qty"])

    refs: dict[str, list[tuple[int, float | None]]] = defaultdict(list)
    for idx, step in enumerate(routing_steps):
        for mat in step.get("materials") or []:
            code = str(mat["code"]).strip()
            if code in bom_qty:
                qty = mat.get("qty")
                refs[code].append((idx, None if qty is None else float(qty)))

    allocs: list[dict[str, float]] = [{} for _ in routing_steps]
    for code, entries in refs.items():
        total = bom_qty[code]
        stated = [q for _, q in entries]
        if all(q is not None for q in stated) and abs(sum(stated) - total) <= 1e-5:
            for idx, q in entries:
                allocs[idx][code] = allocs[idx].get(code, 0.0) + q
            continue
        per = round(total / len(entries), 6)
        for k, (idx, _) in enumerate(entries):
            share = round(total - per * (len(entries) - 1), 6) if k == len(entries) - 1 else per
            allocs[idx][code] = round(allocs[idx].get(code, 0.0) + share, 6)
    return allocs


def compile_graph(request: dict[str, Any]) -> ProductGraph:
    bom_rows = request["bom_rows"]
    routing_steps = request["routing_steps"]
    eval_path = request.get("step_eval_path")
    step_bodies = json.loads(Path(eval_path).read_text(encoding="utf-8")).get("bodies", []) if eval_path else []

    allocs = _allocations(bom_rows, routing_steps)
    specs: list[dict[str, Any]] = []
    for idx, step in enumerate(routing_steps):
        op_code = str(step["op_code"])
        specs.append(
            {
                "op_code": op_code,
                "sheet_name": f"{op_code} {step.get('op_name') or ''}".strip(),
                "is_critical_star": bool(step.get("is_key")),
                "part_allocations": allocs[idx],
                "depends_on": [str(routing_steps[idx - 1]["op_code"])] if idx > 0 else [],
            }
        )

    return reconcile_bom_step_routing(
        product_code=request["product_code"],
        bom_version=request["bom_version"],
        bom_items=bom_rows,
        step_bodies=step_bodies,
        routing_steps=specs,
        ecn_code=request.get("ecn_code"),
    )


def body_fingerprints_from_eval(eval_path: str | None) -> dict[str, dict[str, Any]]:
    """Extract the exact geometry comparison inputs the ECN diff engine needs."""
    if not eval_path:
        return {}
    bodies = json.loads(Path(eval_path).read_text(encoding="utf-8")).get("bodies", [])
    fingerprints: dict[str, dict[str, Any]] = {}
    for body in bodies:
        name = str(body.get("name") or "").strip()
        bbox = body.get("bbox") or {}
        bbox_min = bbox.get("min")
        bbox_max = bbox.get("max")
        if not name or not isinstance(bbox_min, list) or not isinstance(bbox_max, list):
            continue
        if len(bbox_min) != 3 or len(bbox_max) != 3:
            continue
        fp = BodyFingerprint(
            body_name=name,
            volume_mm3=body.get("volume_mm3"),
            area_mm2=float(body.get("area_mm2") or 0.0),
            bbox_min=[float(v) for v in bbox_min],
            bbox_max=[float(v) for v in bbox_max],
        )
        fingerprints[name] = fp.model_dump(mode="json")
    return fingerprints


def compile_payload(request: dict[str, Any]) -> dict[str, Any]:
    graph = compile_graph(request)
    return {
        "operations": [op.model_dump(mode="json") for op in graph.operations],
        "graph": graph.model_dump(mode="json"),
        "body_fingerprints": body_fingerprints_from_eval(request.get("step_eval_path")),
    }


def compile_request(request: dict[str, Any]) -> list[dict[str, Any]]:
    return compile_payload(request)["operations"]
