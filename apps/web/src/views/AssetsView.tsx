import { useNavigate } from "react-router-dom";
import { useWorkbenchStore } from "../store/workbench";

const CHANNEL_LABEL: Record<string, string> = {
  cad_3d: "3D 渲染",
  hybrid_port_diagram: "混合接口图",
  asset_photo_qa: "实物照片质检",
};

export function AssetsView() {
  const job = useWorkbenchStore((s) => s.job);
  const navigate = useNavigate();

  if (!job) {
    return (
      <section>
        <h2>素材</h2>
        <p className="app-hint">尚未载入作业，请先在「导入」页创建或载入。</p>
      </section>
    );
  }

  return (
    <section>
      <h2>素材 · 按渲染通道分组</h2>
      <ul className="asset-list">
        {job.operations.map((op) => (
          <li key={op.slice.op_code}>
            <button type="button" onClick={() => navigate(`/studio/${encodeURIComponent(op.slice.op_code)}`)}>
              {op.slice.op_code} {op.slice.sheet_name}
            </button>
            <span className="app-hint">
              {CHANNEL_LABEL[op.slice.channel] ?? op.slice.channel} · {op.candidate.callouts.length} 个标注 ·{" "}
              {op.candidate.active_bboxes_px.length} 个活动件包围盒
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}
