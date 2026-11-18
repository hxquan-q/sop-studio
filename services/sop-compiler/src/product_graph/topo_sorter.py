"""Kahn + DfA topological sorter and 3-channel render router (arXiv:2610.09781)."""
from __future__ import annotations

from collections import defaultdict
import re
from typing import Any

from .models import (
    ConstraintEdge,
    OperationSlice,
    PartNode,
    RenderChannel,
    compute_slice_sha256,
)


class CyclicPrecedenceError(ValueError):
    """Raised when precedence constraints contain a directed cycle."""

    def __init__(self, cycle_path: list[str]) -> None:
        self.cycle_path = cycle_path
        joined = " -> ".join(cycle_path)
        super().__init__(f"Cyclic precedence detected in ProductGraph: {joined}")


QA_KEYWORDS = ("老化", "烘烤", "振动", "外观", "终检", "毛刺", "气密", "清洁度", "吹干冰")
HYBRID_KEYWORDS = ("调试", "测试", "互调", "驻波", "包装", "返修", "维修", "微带", "网络分析仪", "ATE")


def classify_render_channel(
    op_code: str,
    sheet_name: str,
    active_parts: list[PartNode],
) -> RenderChannel:
    """Routes each operation deterministically into cad_3d, hybrid_port_diagram, or asset_photo_qa."""
    code_up = op_code.strip().upper().rstrip("★*")
    label = f"{op_code} {sheet_name}"

    has_3d_solid = any(
        p.material_tier != "virtual_consumable" and (p.occurrences or p.synthesized_anchors_mm)
        for p in active_parts
    )

    if code_up.startswith(("PA", "R")) or (
        code_up.startswith("T") and ("调" in label or "测" in label or "互调" in label or not has_3d_solid)
    ):
        return "hybrid_port_diagram"

    if code_up.startswith("T"):
        return "hybrid_port_diagram"

    if code_up.startswith("Q") and not has_3d_solid:
        return "asset_photo_qa"

    if not active_parts and any(kw in label for kw in QA_KEYWORDS) and not any(kw in label for kw in ("焊接", "锁", "装")):
        return "asset_photo_qa"

    if not active_parts and any(kw in label for kw in HYBRID_KEYWORDS):
        return "hybrid_port_diagram"

    return "cad_3d"


def _extract_cycle(nodes: list[str], adj: dict[str, list[str]], remaining: set[str]) -> list[str]:
    state: dict[str, int] = {n: 0 for n in remaining}  # 0=unvisited, 1=visiting, 2=done
    parent: dict[str, str | None] = {n: None for n in remaining}

    for start in sorted(remaining):
        if state[start] != 0:
            continue
        stack: list[tuple[str, int]] = [(start, 0)]
        state[start] = 1
        while stack:
            u, idx = stack[-1]
            nbrs = [v for v in adj.get(u, []) if v in remaining]
            if idx < len(nbrs):
                stack[-1] = (u, idx + 1)
                v = nbrs[idx]
                if state[v] == 1:
                    cycle = [v, u]
                    cur = parent.get(u)
                    while cur is not None and cur != v:
                        cycle.append(cur)
                        cur = parent.get(cur)
                    cycle.append(v)
                    cycle.reverse()
                    return cycle
                if state[v] == 0:
                    parent[v] = u
                    state[v] = 1
                    stack.append((v, 0))
            else:
                state[u] = 2
                stack.pop()
    return sorted(remaining)


def _dfa_cost(spec: dict[str, Any]) -> tuple[float, str]:
    """Collision-free disassembly / assembly priority score (lower executes earlier)."""
    if "explicit_rank" in spec and spec["explicit_rank"] is not None:
        return (float(spec["explicit_rank"]), str(spec["op_code"]))
    parts: list[PartNode] = spec.get("active_parts", [])
    # Larger structural housings come before smaller fasteners and consumables
    solid_occ_count = sum(len(p.occurrences) for p in parts)
    tier_weight = 0.0
    for p in parts:
        if p.material_tier == "exact":
            tier_weight -= 10.0
        elif p.material_tier == "pinyin_semantic":
            tier_weight += 2.0
        elif p.material_tier == "gb_fastener":
            tier_weight += 5.0
        else:
            tier_weight += 8.0
    return (tier_weight + solid_occ_count * 0.01, str(spec["op_code"]))


def build_operation_slices_kahn(
    op_specs: list[dict[str, Any]],
    constraints: list[ConstraintEdge],
) -> list[OperationSlice]:
    """Runs Kahn + DfA topological sort, flags ambiguous parallel nodes, and strips ordering_only edges."""
    by_code: dict[str, dict[str, Any]] = {}
    for spec in op_specs:
        code = str(spec["op_code"])
        if code in by_code:
            # Silent last-wins would drop the earlier spec's parts and sheets; the
            # conservation assertion downstream would then blame the wrong cause.
            raise ValueError(
                f"Duplicate op_code '{code}': give multi-page operations distinct op_codes"
            )
        by_code[code] = spec

    op_codes = list(by_code.keys())
    adj: dict[str, list[str]] = defaultdict(list)
    indegree: dict[str, int] = {code: 0 for code in op_codes}
    seen_pairs: set[tuple[str, str]] = set()

    for edge in constraints:
        if edge.source_id in by_code and edge.target_id in by_code and edge.source_id != edge.target_id:
            pair = (edge.source_id, edge.target_id)
            if pair not in seen_pairs:
                seen_pairs.add(pair)
                adj[edge.source_id].append(edge.target_id)
                indegree[edge.target_id] += 1

    ordered_codes: list[str] = []
    ambiguous_codes: set[str] = set()
    remaining = set(op_codes)

    while remaining:
        zero_nodes = [n for n in remaining if indegree[n] == 0]
        if not zero_nodes:
            cycle = _extract_cycle(op_codes, adj, remaining)
            raise CyclicPrecedenceError(cycle)

        # Check whether simultaneous zero-indegree candidates lack explicit routing rank disambiguation
        if len(zero_nodes) > 1:
            ranks = [by_code[n].get("explicit_rank") for n in zero_nodes]
            if any(r is None for r in ranks) or len(set(ranks)) < len(zero_nodes):
                ambiguous_codes.update(zero_nodes)

        zero_nodes.sort(key=lambda n: _dfa_cost(by_code[n]))
        chosen = zero_nodes[0]
        remaining.remove(chosen)
        ordered_codes.append(chosen)
        for nxt in adj.get(chosen, []):
            if nxt in remaining:
                indegree[nxt] -= 1

    # Accumulate historical occurrences along topological order
    seen_historical: list[str] = []
    seen_hist_set: set[str] = set()
    slices: list[OperationSlice] = []

    for code in ordered_codes:
        spec = by_code[code]
        sheet_name = str(spec.get("sheet_name") or code)
        active_parts: list[PartNode] = list(spec.get("active_parts") or [])
        is_star = bool(
            spec.get("is_critical_star")
            or ("★" in code)
            or ("★" in sheet_name)
        )
        channel: RenderChannel = spec.get("channel") or classify_render_channel(
            code, sheet_name, active_parts
        )

        # Strip ordering_only edges! Include physical constraints incident to this op or its active parts
        active_part_codes = {p.part_code for p in active_parts}
        auth_edges = [
            c
            for c in constraints
            if c.kind != "ordering_only"
            and (
                c.target_id == code
                or c.source_id == code
                or c.target_id in active_part_codes
                or c.source_id in active_part_codes
            )
        ]

        is_ambig = bool(spec.get("ambiguity_flag", False) or (code in ambiguous_codes))
        q_flags = list(spec.get("quality_flags") or [])
        if is_ambig and "SIMULTANEOUS_ZERO_INDEGREE" not in q_flags:
            q_flags.append("SIMULTANEOUS_ZERO_INDEGREE")

        slice_obj = OperationSlice(
            op_code=code,
            sheet_name=sheet_name,
            is_critical_star=is_star,
            channel=channel,
            jig_codes=list(spec.get("jig_codes") or []),
            active_parts=active_parts,
            historical_occurrences=list(seen_historical),
            authorized_constraints=auth_edges,
            allowed_warnings=list(spec.get("allowed_warnings") or []),
            ambiguity_flag=is_ambig,
            quality_flags=q_flags,
        )
        slice_obj.slice_sha256 = compute_slice_sha256(slice_obj)
        slices.append(slice_obj)

        for p in active_parts:
            for occ in p.occurrences:
                if occ not in seen_hist_set and not occ.startswith("virtual://"):
                    seen_hist_set.add(occ)
                    seen_historical.append(occ)

    return slices
