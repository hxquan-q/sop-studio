/**
 * Flattens the orchestrator's `OperationSlice[]` into the node/edge model `/graph` draws.
 * Kept pure and free of React so the same projection can be asserted in tests.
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

export interface ProductFlowModel {
  nodes: Node<PartFlowNode>[];
  edges: Edge[];
}

const NODE_X_GAP = 260;
const NODE_Y_GAP = 120;

export function buildProductFlow(operations: OperationSlice[]): ProductFlowModel {
  const parts = new Map<string, PartFlowNode>();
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

  const nodes: Node<PartFlowNode>[] = [];
  const columns = new Map<number, number>();
  parts.forEach((part) => {
    const column = part.op_codes.length > 0 ? operations.findIndex((o) => o.op_code === part.op_codes[0]) : 0;
    const row = columns.get(column) ?? 0;
    columns.set(column, row + 1);
    nodes.push({
      id: part.part_code,
      position: { x: Math.max(column, 0) * NODE_X_GAP, y: row * NODE_Y_GAP },
      data: part,
    });
  });

  // Constraint edges may point at historical parts, which never become nodes (only
  // active_parts do); ReactFlow drops such edges with a console error, so drop them here.
  const keptEdges = Array.from(edges.values()).filter(
    (e) => parts.has(e.source) && parts.has(e.target),
  );
  return { nodes, edges: keptEdges };
}
