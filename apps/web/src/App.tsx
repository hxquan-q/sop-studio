import { IconButton, Spinner } from "@raystack/apsara";
import { Bot, CircleCheck, Download, Image, Layers, MessageSquare, Network, PanelLeftClose, PanelLeftOpen, Settings, type LucideIcon } from "lucide-react";
import { Component, Suspense, lazy, useEffect, useState, type ReactNode } from "react";
import { NavLink, Route, Routes, useLocation } from "react-router-dom";
import { isGenerating } from "./components/opStatus";
import { translateError } from "./lib/messages";
import { useWorkbenchStore } from "./store/workbench";
import { ChatView } from "./views/ChatView";
import { IngestView } from "./views/IngestView";
import { ReviewView } from "./views/ReviewView";
import { SettingsView } from "./views/SettingsView";

const AgentChatView = lazy(() => import("./views/AgentChatView").then((m) => ({ default: m.AgentChatView })));
const AssetsView = lazy(() => import("./views/AssetsView").then((m) => ({ default: m.AssetsView })));
const GraphView = lazy(() => import("./views/GraphView").then((m) => ({ default: m.GraphView })));
const StudioView = lazy(() => import("./views/StudioView").then((m) => ({ default: m.StudioView })));

const GENERATION_POLL_MS = 3000;

class RouteErrorBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  render() {
    if (!this.state.failed) return this.props.children;
    return (
      <div className="status-panel status-danger route-error" role="alert">
        <span>页面资源加载失败</span>
        <button type="button" className="error-dismiss" onClick={() => window.location.reload()}>重新加载</button>
      </div>
    );
  }
}


function JobSummary() {
  const job = useWorkbenchStore((s) => s.job);
  const loading = useWorkbenchStore((s) => s.loading);
  const generating = job ? job.operations.filter(isGenerating).length : 0;
  return (
    <div className="job-summary">
      {job ? (
        <>
          <span className="job-summary-id">{job.job_id}</span>
          <span className="job-summary-sep" aria-hidden>·</span>
          <span>BOM {job.bom_version}</span>
          <span className="job-summary-sep" aria-hidden>·</span>
          <span>{job.operations.length} 道工步</span>
          <span className="job-summary-divider" aria-hidden />
          {generating > 0 ? (
            <span className="pill pill-accent">
              <Spinner size={1} />
              智能体生成中 · 剩 {generating} 道
            </span>
          ) : job.blockers.length === 0 ? (
            <span className="pill pill-success">放行门禁已清空</span>
          ) : (
            <span className="pill pill-warning">待处理 {job.blockers.length} 项</span>
          )}
        </>
      ) : (
        <span className="job-summary-empty">未打开作业</span>
      )}
      {loading ? <Spinner size={2} /> : null}
    </div>
  );
}

interface NavItem {
  to: string;
  section: string;
  label: string;
  Icon: LucideIcon;
}

export function AppShell() {
  const boot = useWorkbenchStore((s) => s.boot);
  const endpoint = useWorkbenchStore((s) => s.endpoint);
  const job = useWorkbenchStore((s) => s.job);
  const error = useWorkbenchStore((s) => s.error);
  const refreshJob = useWorkbenchStore((s) => s.refreshJob);
  const location = useLocation();
  const [navigationPreference, setNavigationPreference] = useState<boolean | null>(() => {
    try {
      const saved = localStorage.getItem("sop-nav-collapsed");
      return saved === null ? null : saved === "true";
    } catch {
      return null;
    }
  });
  const navigationCollapsed = location.pathname === "/agent" || (navigationPreference ?? false);
  const generating = job?.operations.some(isGenerating) ?? false;

  useEffect(() => {
    void boot();
  }, [boot]);

  useEffect(() => {
    if (navigationPreference === null) return;
    try {
      localStorage.setItem("sop-nav-collapsed", String(navigationPreference));
    } catch {
    }
  }, [navigationPreference]);

  useEffect(() => {
    if (!generating) return;
    const timer = setInterval(() => void refreshJob(), GENERATION_POLL_MS);
    return () => clearInterval(timer);
  }, [generating, refreshJob]);

  const firstOp = job?.operations[0]?.slice.op_code;
  const section = `/${location.pathname.split("/")[1] || "agent"}`;

  const items: NavItem[] = [
    { to: "/agent", section: "/agent", label: "Agent", Icon: Bot },
    { to: "/ingest", section: "/ingest", label: "导入", Icon: Download },
    { to: "/graph", section: "/graph", label: "产品图谱", Icon: Network },
    {
      to: firstOp ? `/studio/${encodeURIComponent(firstOp)}` : "/studio",
      section: "/studio",
      label: "工步工作台",
      Icon: Layers,
    },
    { to: "/chat", section: "/chat", label: "对话", Icon: MessageSquare },
    { to: "/review", section: "/review", label: "审核放行", Icon: CircleCheck },
    { to: "/assets", section: "/assets", label: "素材", Icon: Image },
    { to: "/settings", section: "/settings", label: "设置", Icon: Settings },
  ];

  return (
    <div className={`shell${navigationCollapsed ? " nav-collapsed" : ""}`}>
      <aside className="sidebar">
        <div className="brand">
          <img className="brand-mark" src="/favicon.svg" width={28} height={28} alt="" />
          <span className="brand-name">SOP Studio</span>
        </div>
        <nav className="nav" aria-label="主导航">
          {items.map(({ to, section: key, label, Icon }) => (
            <NavLink
              key={key}
              to={to}
              className="nav-item"
              aria-label={label}
              aria-current={section === key ? "page" : undefined}
              data-active={section === key || undefined}
            >
              <Icon size={20} strokeWidth={1.6} aria-hidden />
              <span>{label}</span>
            </NavLink>
          ))}
        </nav>
      </aside>
      <div className="main">
        <header className="topbar">
          <IconButton
            size={2}
            aria-label={navigationCollapsed ? "展开导航" : "折叠导航"}
            onClick={() => setNavigationPreference(!navigationCollapsed)}
          >
            {navigationCollapsed ? <PanelLeftOpen size={16} /> : <PanelLeftClose size={16} />}
          </IconButton>
          <JobSummary />
          <span className="runtime">
            <span className={`runtime-dot${endpoint ? " is-ready" : ""}`} aria-hidden />
            {endpoint ? endpoint.mode : "正在连接"}
          </span>
        </header>
        {error ? (
          <div className="status-panel status-danger error-banner" role="alert">
            <span>{translateError(error)}</span>
            <button
              type="button"
              className="error-dismiss"
              aria-label="关闭错误提示"
              onClick={() => useWorkbenchStore.setState({ error: null })}
            >
              ×
            </button>
          </div>
        ) : null}
        <main className="content">
          <RouteErrorBoundary>
          <Suspense fallback={<div className="route-loading"><Spinner size={3} /></div>}>
          <Routes>
            <Route path="/agent" element={<AgentChatView />} />
            <Route path="/ingest" element={<IngestView />} />
            <Route path="/graph" element={<GraphView />} />
            <Route path="/studio" element={<StudioView />} />
            <Route path="/studio/:opCode" element={<StudioView />} />
            <Route path="/chat" element={<ChatView />} />
            <Route path="/chat/:opCode" element={<ChatView />} />
            <Route path="/review" element={<ReviewView />} />
            <Route path="/assets" element={<AssetsView />} />
            <Route path="/settings" element={<SettingsView />} />
            <Route path="*" element={<AgentChatView />} />
          </Routes>
          </Suspense>
          </RouteErrorBoundary>
        </main>
      </div>
    </div>
  );
}
