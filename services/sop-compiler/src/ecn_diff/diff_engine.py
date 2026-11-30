"""ECN incremental geometry & BOM diff engine (`sop-ecndiff` skill).
Thresholds: relative volume/area delta > 1e-4 or bbox coordinate shift > 0.05 mm.
"""
from __future__ import annotations

from pydantic import BaseModel, Field
from product_graph.models import ProductGraph

REL_VOLUME_TOL = 1e-4
BBOX_COORD_TOL_MM = 0.05


class BodyFingerprint(BaseModel):
    body_name: str
    volume_mm3: float | None = None
    area_mm2: float
    bbox_min: list[float]
    bbox_max: list[float]


class EcnDiffReport(BaseModel):
    ecn_code: str
    changed_part_codes: list[str] = Field(default_factory=list)
    changed_bodies: list[str] = Field(default_factory=list)
    stale_op_codes: list[str] = Field(default_factory=list)
    preserved_op_codes: list[str] = Field(default_factory=list)
    preserved_signoffs: dict[str, str] = Field(default_factory=dict)
    unaffected_cache_hit_rate: float = 1.0
    revision_summary_line: str


def _relative_delta(a: float | None, b: float | None) -> float:
    if a is None and b is None:
        return 0.0
    if a is None or b is None:
        return 1.0
    denom = max(abs(a), abs(b), 1e-9)
    return abs(a - b) / denom


def _bbox_shift_mm(fp_a: BodyFingerprint, fp_b: BodyFingerprint) -> float:
    diffs = [
        abs(fp_a.bbox_min[i] - fp_b.bbox_min[i]) for i in range(3)
    ] + [
        abs(fp_a.bbox_max[i] - fp_b.bbox_max[i]) for i in range(3)
    ]
    return max(diffs)


def compute_ecn_incremental_diff(
    baseline_graph: ProductGraph,
    revised_graph: ProductGraph,
    baseline_fingerprints: dict[str, BodyFingerprint],
    revised_fingerprints: dict[str, BodyFingerprint],
    signed_operations: dict[str, str] | None = None,
) -> EcnDiffReport:
    signed_map = dict(signed_operations or {})

    # 1. Detect geometrically changed 3D bodies
    changed_bodies: set[str] = set()
    all_body_names = set(baseline_fingerprints.keys()) | set(revised_fingerprints.keys())
    for bname in sorted(all_body_names):
        fa = baseline_fingerprints.get(bname)
        fb = revised_fingerprints.get(bname)
        if fa is None or fb is None:
            changed_bodies.add(bname)
            continue
        if (
            _relative_delta(fa.volume_mm3, fb.volume_mm3) > REL_VOLUME_TOL
            or _relative_delta(fa.area_mm2, fb.area_mm2) > REL_VOLUME_TOL
            or _bbox_shift_mm(fa, fb) > BBOX_COORD_TOL_MM
        ):
            changed_bodies.add(bname)

    # 2. Detect BOM added/removed/qty-changed or geometry-affected part_codes
    base_parts = {p.part_code: p for p in baseline_graph.parts}
    rev_parts = {p.part_code: p for p in revised_graph.parts}
    changed_parts: set[str] = set()

    for code in sorted(set(base_parts.keys()) | set(rev_parts.keys())):
        pa = base_parts.get(code)
        pb = rev_parts.get(code)
        if pa is None or pb is None:
            changed_parts.add(code)
            continue
        if abs(pa.bom_qty - pb.bom_qty) > 1e-6 or pa.bom_name != pb.bom_name:
            changed_parts.add(code)
            continue
        if any(occ in changed_bodies for occ in (set(pa.occurrences) | set(pb.occurrences))):
            changed_parts.add(code)

    # 3. Partition OperationSlices into stale vs preserved
    base_ops_by_code = {op.op_code: op for op in baseline_graph.operations}
    stale_ops: list[str] = []
    preserved_ops: list[str] = []
    preserved_signoffs: dict[str, str] = {}

    unaffected_total = 0
    unaffected_hits = 0

    for rev_op in revised_graph.operations:
        op_part_codes = {p.part_code for p in rev_op.active_parts}
        touches_changed_part = bool(op_part_codes & changed_parts)
        touches_changed_body = any(
            occ in changed_bodies for p in rev_op.active_parts for occ in p.occurrences
        )
        touches_changed_context = any(occ in changed_bodies for occ in rev_op.historical_occurrences)
        base_op = base_ops_by_code.get(rev_op.op_code)

        if base_op is None or touches_changed_part or touches_changed_body or touches_changed_context:
            stale_ops.append(rev_op.op_code)
        else:
            unaffected_total += 1
            if base_op.slice_sha256 == rev_op.slice_sha256:
                unaffected_hits += 1
                preserved_ops.append(rev_op.op_code)
                if rev_op.op_code in signed_map:
                    preserved_signoffs[rev_op.op_code] = signed_map[rev_op.op_code]
            else:
                stale_ops.append(rev_op.op_code)

    hit_rate = 1.0 if unaffected_total == 0 else (unaffected_hits / unaffected_total)
    ecn_tag = revised_graph.ecn_code or "ECN-UNSPECIFIED"
    summary = (
        f"[{ecn_tag}] 变更物料 {len(changed_parts)} 项 ({', '.join(sorted(changed_parts)) or '无'})；"
        f"重算工序 {len(stale_ops)} 页 ({', '.join(stale_ops) or '无'})；"
        f"保留已签审工序 {len(preserved_ops)} 页（缓存命中率 {hit_rate * 100:.1f}%）。"
    )

    return EcnDiffReport(
        ecn_code=ecn_tag,
        changed_part_codes=sorted(changed_parts),
        changed_bodies=sorted(changed_bodies),
        stale_op_codes=stale_ops,
        preserved_op_codes=preserved_ops,
        preserved_signoffs=preserved_signoffs,
        unaffected_cache_hit_rate=hit_rate,
        revision_summary_line=summary,
    )
