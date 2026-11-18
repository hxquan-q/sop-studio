import { useEffect } from "react";
import { NavLink, Route, Routes } from "react-router-dom";
import { useWorkbenchStore } from "./store/workbench";
import { AssetsView } from "./views/AssetsView";
import { GraphView } from "./views/GraphView";
import { IngestView } from "./views/IngestView";
import { ReviewView } from "./views/ReviewView";
import { StudioView } from "./views/StudioView";

const BASE_NAV = [
  { to: "/ingest", label: "导入" },
  { to: "/graph", label: "产品图谱" },
  { to: "/review", label: "审核放行" },
  { to: "/assets", label: "素材" },
];

export function AppShell() {
  const boot = useWorkbenchStore((s) => s.boot);
  const endpoint = useWorkbenchStore((s) => s.endpoint);
  const job = useWorkbenchStore((s) => s.job);
  const error = useWorkbenchStore((s) => s.error);

  useEffect(() => {
    void boot();
  }, [boot]);

  const firstOp = job?.operations[0]?.slice.op_code;

  return (
    <div className="app-shell">
      <aside className="app-nav">
        <h1>SOP Studio</h1>
        <nav>
          {BASE_NAV.slice(0, 2).map((item) => (
            <NavLink key={item.to} to={item.to}>
              {item.label}
            </NavLink>
          ))}
          <NavLink to={firstOp ? `/studio/${encodeURIComponent(firstOp)}` : "/studio"}>工步工作台</NavLink>
          {BASE_NAV.slice(2).map((item) => (
            <NavLink key={item.to} to={item.to}>
              {item.label}
            </NavLink>
          ))}
        </nav>
        <p className="app-hint">
          {endpoint ? `通道 ${endpoint.mode}` : "正在连接运行时…"}
          {job ? ` · 作业 ${job.job_id}` : ""}
        </p>
        {error ? <p className="app-error">{error}</p> : null}
      </aside>
      <main className="app-main">
        <Routes>
          <Route path="/ingest" element={<IngestView />} />
          <Route path="/graph" element={<GraphView />} />
          <Route path="/studio" element={<StudioView />} />
          <Route path="/studio/:opCode" element={<StudioView />} />
          <Route path="/review" element={<ReviewView />} />
          <Route path="/assets" element={<AssetsView />} />
          <Route path="*" element={<IngestView />} />
        </Routes>
      </main>
    </div>
  );
}
