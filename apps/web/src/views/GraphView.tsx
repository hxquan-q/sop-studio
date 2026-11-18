import { Background, Controls, ReactFlow } from "@xyflow/react";
import "@xyflow/react/dist/style.css";
import { useMemo } from "react";
import { useWorkbenchStore } from "../store/workbench";
import { buildProductFlow } from "../lib/graph";

export function GraphView() {
  const job = useWorkbenchStore((s) => s.job);
  const flow = useMemo(
    () => buildProductFlow(job?.operations.map((o) => o.slice) ?? []),
    [job],
  );

  if (!job) {
    return (
      <section>
        <h2>产品图谱</h2>
        <p className="app-hint">尚未载入作业，请先在「导入」页创建或载入。</p>
      </section>
    );
  }

  return (
    <section className="graph-view">
      <h2>产品图谱 · {job.product_code}</h2>
      <p className="app-hint">
        {flow.nodes.length} 个零件节点 / {flow.edges.length} 条装配约束边
      </p>
      <div className="graph-canvas">
        <ReactFlow nodes={flow.nodes} edges={flow.edges} fitView nodesDraggable={false}>
          <Background />
          <Controls showInteractive={false} />
        </ReactFlow>
      </div>
    </section>
  );
}
