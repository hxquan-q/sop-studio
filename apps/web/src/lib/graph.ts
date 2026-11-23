/**
 * Flattens the orchestrator's `OperationSlice[]` into the node/edge model `/graph` draws.
 * Kept pure and free of React so the same projection can be asserted in tests.
 *
 * Each part sits in the lane of the operation where it first appears; only lanes that own at
 * least one part are drawn, packed left to right in operation order.
 */
import type { Edge, Node } from "@xyflow/react";
import type { OperationSlice } from "./api";

export interface PartFlowNode extends Record<string, unknown> {
  part_code: string;
  bom_name: string;
  bom_qty: number;
  unit: string;
  occurrence_count: number;
  op_codes: string[];
}

export interface PartLane extends Record<string, unknown> {
  op_code: string;
  sheet_name: string;
  is_critical_star: boolean;
  part_count: number;
  /** Distinct operations that use any of this lane's parts. */
  op_count: number;
}

export interface ProductFlowModel {
  nodes: Array<Node<PartFlowNode> | Node<PartLane>>;
  edges: Edge[];
  /** Every non-empty lane, regardless of the filter, so the filter list stays stable. */
  lanes: PartLane[];
  partCount: number;
}

export interface ProductFlowFilter {
  hiddenLanes?: ReadonlySet<string>;
  query?: string;
}

export const PART_NODE_WIDTH = 200;
const LANE_WIDTH = 232;
const LANE_GAP = 32;
const LANE_HEADER = 76;
const PART_NODE_PITCH = 112;
const LANE_PADDING = 16;

export function buildProductFlow(
  operations: OperationSlice[],
  filter: ProductFlowFilter = {},
): ProductFlowModel {
  const parts = new Map<string, PartFlowNode>();
  const firstLane = new Map<string, string>();
  const edges = new Map<string, Edge>();

  operations.forEach((slice) => {
    slice.active_parts.forEach((part) => {
      const existing = parts.get(part.part_code);
      if (existing) {
        existing.bom_qty = Math.max(existing.bom_qty, part.bom_qty);
        existing.occurrence_count = Math.max(existing.occurrence_count, part.occurrences.length);
        if (!existing.op_codes.includes(slice.op_code)) existing.op_codes.push(slice.op_code);
        return;
      }
      parts.set(part.part_code, {
        part_code: part.part_code,
        bom_name: part.bom_name,
        bom_qty: part.bom_qty,
        unit: part.unit,
        occurrence_count: part.occurrences.length,
        op_codes: [slice.op_code],
      });
      firstLane.set(part.part_code, slice.op_code);
    });

    slice.authorized_constraints.forEach((edge) => {
      const id = `${edge.source_id}->${edge.target_id}:${edge.kind}`;
      if (edges.has(id)) return;
      edges.set(id, {
        id,
        source: edge.source_id,
        target: edge.target_id,
        label: edge.torque_spec ? `${edge.kind} ${edge.torque_spec}` : edge.kind,
      });
    });
  });

  const lanes: PartLane[] = [];
  const laneParts = new Map<string, PartFlowNode[]>();
  operations.forEach((slice) => {
    const owned = Array.from(parts.values()).filter((p) => firstLane.get(p.part_code) === slice.op_code);
    if (owned.length === 0) return;
    laneParts.set(slice.op_code, owned);
    lanes.push({
      op_code: slice.op_code,
      sheet_name: slice.sheet_name,
      is_critical_star: slice.is_critical_star,
      part_count: owned.length,
      op_count: new Set(owned.flatMap((p) => p.op_codes)).size,
    });
  });

  const query = filter.query?.trim().toLowerCase() ?? "";
  const matches = (p: PartFlowNode) =>
    query === "" || p.part_code.toLowerCase().includes(query) || p.bom_name.toLowerCase().includes(query);

  const nodes: ProductFlowModel["nodes"] = [];
  const shown = new Set<string>();
  let column = 0;
  lanes.forEach((lane) => {
    if (filter.hiddenLanes?.has(lane.op_code)) return;
    const visible = (laneParts.get(lane.op_code) ?? []).filter(matches);
    if (visible.length === 0) return;
    const x = column * (LANE_WIDTH + LANE_GAP);
    column += 1;
    nodes.push({
      id: `lane:${lane.op_code}`,
      type: "lane",
      position: { x, y: 0 },
      data: lane,
      width: LANE_WIDTH,
      height: LANE_HEADER + visible.length * PART_NODE_PITCH + LANE_PADDING,
      selectable: false,
      draggable: false,
      zIndex: -1,
    });
    visible.forEach((part, row) => {
      shown.add(part.part_code);
      nodes.push({
        id: part.part_code,
        type: "part",
        position: { x: x + (LANE_WIDTH - PART_NODE_WIDTH) / 2, y: LANE_HEADER + row * PART_NODE_PITCH },
        data: part,
      });
    });
  });

  // Constraint edges may point at historical or filtered-out parts, which have no node here;
  // ReactFlow drops such edges with a console error, so drop them first.
  const keptEdges = Array.from(edges.values()).filter((e) => shown.has(e.source) && shown.has(e.target));
  return { nodes, edges: keptEdges, lanes, partCount: parts.size };
}
