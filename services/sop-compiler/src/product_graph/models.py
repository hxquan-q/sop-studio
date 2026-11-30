"""Typed ProductGraph intermediate representation (arXiv:2610.11896)."""
from __future__ import annotations

import hashlib
import json
from typing import Literal
from pydantic import BaseModel, Field, model_validator

ConstraintKind = Literal[
    "mate", "align", "insert", "thread_mate", "containment", "ordering_only"
]
RenderChannel = Literal["cad_3d", "hybrid_port_diagram", "asset_photo_qa"]
MaterialTier = Literal["exact", "gb_fastener", "pinyin_semantic", "virtual_consumable"]


class PartNode(BaseModel):
    part_code: str
    bom_name: str
    step_product_name: str | None
    material_tier: MaterialTier
    bom_qty: float
    unit: str
    station_qty: float | None = None
    occurrences: list[str] = Field(default_factory=list)
    synthesized_anchors_mm: list[list[float]] = Field(default_factory=list)


class ConstraintEdge(BaseModel):
    source_id: str
    target_id: str
    kind: ConstraintKind
    axis_mm: list[float] | None = None
    torque_spec: str | None = None
    driver_bit: str | None = None


class QtyDiscrepancy(BaseModel):
    part_code: str
    bom_qty: float
    allocated_qty: float
    op_codes: list[str] = Field(default_factory=list)


class OperationSlice(BaseModel):
    op_code: str
    sheet_name: str
    is_critical_star: bool
    channel: RenderChannel
    jig_codes: list[str] = Field(default_factory=list)
    active_parts: list[PartNode] = Field(default_factory=list)
    historical_occurrences: list[str] = Field(default_factory=list)
    authorized_constraints: list[ConstraintEdge] = Field(default_factory=list)
    allowed_warnings: list[str] = Field(default_factory=list)
    ambiguity_flag: bool = False
    quality_flags: list[str] = Field(default_factory=list)
    slice_sha256: str = ""

    @model_validator(mode="after")
    def _enforce_no_ordering_only_and_hash(self) -> OperationSlice:
        for edge in self.authorized_constraints:
            if edge.kind == "ordering_only":
                raise ValueError(
                    f"OperationSlice '{self.op_code}' must strip ordering_only edges before emission"
                )
        if not self.slice_sha256:
            self.slice_sha256 = compute_slice_sha256(self)
        return self


def compute_slice_sha256(slice_obj: OperationSlice) -> str:
    payload = {
        "op_code": slice_obj.op_code,
        "sheet_name": slice_obj.sheet_name,
        "is_critical_star": slice_obj.is_critical_star,
        "channel": slice_obj.channel,
        "jig_codes": sorted(slice_obj.jig_codes),
        "active_parts": [p.model_dump(mode="json") for p in slice_obj.active_parts],
        "historical_occurrences": sorted(slice_obj.historical_occurrences),
        "authorized_constraints": [
            c.model_dump(mode="json") for c in slice_obj.authorized_constraints
        ],
        "allowed_warnings": sorted(slice_obj.allowed_warnings),
        # ECN incremental recompute keeps a cached slice only by hash: the two flags
        # change what the sheet carries, so they must take part in the fingerprint.
        "ambiguity_flag": slice_obj.ambiguity_flag,
        "quality_flags": sorted(slice_obj.quality_flags),
    }
    canonical = json.dumps(payload, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(canonical.encode("utf-8")).hexdigest()


class ProductGraph(BaseModel):
    product_code: str
    bom_version: str
    ecn_code: str | None = None
    parts: list[PartNode] = Field(default_factory=list)
    constraints: list[ConstraintEdge] = Field(default_factory=list)
    operations: list[OperationSlice] = Field(default_factory=list)
    qty_discrepancies: list[QtyDiscrepancy] = Field(default_factory=list)
    conservation_delta: float = 0.0
