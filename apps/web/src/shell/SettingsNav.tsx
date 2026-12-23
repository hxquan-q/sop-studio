import { ClipboardCheck, FileSpreadsheet, FolderOpen, LayoutTemplate, Settings } from "lucide-react";
import type { ReactNode } from "react";
import { Badge } from "@/components/ui/badge";
import { defaultModel, type SettingsState } from "../chat/useChatSettings";
import { importWasCancelled, waitingSourceStatus } from "../lib/folder";
import { originLabel } from "../lib/labels";
import { routeHref, type Route } from "../lib/route";
import type { FolderState } from "../model/FolderState";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";
import { FolderOutputs } from "./FolderOutputs";

function SourceFlag({ folder, statusUnknown }: { folder?: FolderState; statusUnknown?: boolean }) {
  if (statusUnknown) return <Badge variant="outline" className="bg-warning-soft text-warning">状态未核验</Badge>;
  if (!folder) return null;
  if (folder.missing) return <Badge variant="outline" className="bg-warning-soft text-warning">待定位</Badge>;
  if (folder.truncated) return <Badge variant="outline" className="bg-warning-soft text-warning">扫描未列全</Badge>;
  switch (folder.import.kind) {
    case "waiting": {
      const status = waitingSourceStatus(folder.import);
      const label = status === "review" ? "待核对" : status === "missing" ? `缺 ${folder.import.missing.length} 项` : "尚未导入";
      return <Badge variant="outline" className={status !== "pending" ? "bg-warning-soft text-warning" : "text-muted-foreground"}>{label}</Badge>;
    }
    case "running":
      return <Badge variant="outline" className="bg-primary-soft text-primary">导入中</Badge>;
    case "failed":
      return importWasCancelled(folder.import)
        ? <Badge variant="outline" className="bg-muted text-muted-foreground">已取消</Badge>
        : <Badge variant="outline" className="bg-destructive-soft text-destructive">导入失败</Badge>;
    case "imported":
      return folder.import.changed.length ? <Badge variant="outline" className="bg-warning-soft text-warning">有改动</Badge> : null;
  }
}

function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="flex min-w-0 shrink-0 items-center gap-1 @min-[44rem]/frame:flex-col @min-[44rem]/frame:items-stretch">
      <h3 className="hidden px-2 pt-2 pb-1 text-[11px] font-medium tracking-wide text-muted-foreground/80 @min-[44rem]/frame:block">{title}</h3>
      {children}
    </section>
  );
}

function Row({ to, current, label, children, containsCurrent }: {
  to: Route; current: boolean; label?: string; children: ReactNode; containsCurrent?: boolean;
}) {
  return (
    <a href={routeHref(to)} aria-current={current ? "page" : containsCurrent ? "location" : undefined} aria-label={label}
      className="flex h-8 min-w-0 shrink-0 items-center gap-2 rounded-md px-2 text-[13px] font-normal whitespace-nowrap text-sidebar-foreground/75 outline-none hover:bg-sidebar-accent focus-visible:ring-2 focus-visible:ring-ring/40 aria-[current=page]:bg-sidebar-accent aria-[current=page]:font-medium aria-[current=page]:text-sidebar-foreground @max-[44rem]/frame:aria-[current=location]:bg-sidebar-accent @max-[44rem]/frame:aria-[current=location]:text-sidebar-foreground [&>svg]:size-3.5 [&>svg]:shrink-0 [&>svg]:text-muted-foreground">
      {children}
    </a>
  );
}

/** 设置区的分区导航。「项目」只作用于当前项目；「全局」对所有项目生效，没有项目时也可用。 */
export function SettingsNav({ route, project, folder, folderStatusUnknown, revisions = [], settings }: {
  route: Route;
  project?: Project;
  folder?: FolderState;
  folderStatusUnknown?: boolean;
  revisions?: readonly Revision[];
  settings: SettingsState;
}) {
  const sorted = [...revisions].sort((a, b) => b.number - a.number);
  const ready = settings.status === "ready" ? defaultModel(settings.settings) : undefined;
  const model = settings.status === "off" ? "Agent 未启用"
    : settings.status === "error" ? "无法读取模型设置"
    : settings.status === "loading" ? "读取模型设置"
    : ready?.model.split("/").pop() || "未配置模型";
  const compactGlobalOnly = !project && route.page === "settings";
  return (
    <nav aria-label="设置分区"
      className={compactGlobalOnly
        ? "flex min-w-0 shrink-0 items-center gap-1.5 border-b border-border/60 bg-sidebar/50 px-2.5 py-1 @min-[44rem]/frame:w-44 @min-[44rem]/frame:flex-col @min-[44rem]/frame:items-stretch @min-[44rem]/frame:gap-2 @min-[44rem]/frame:border-r @min-[44rem]/frame:border-b-0 @min-[44rem]/frame:px-2 @min-[44rem]/frame:py-2.5"
        : "flex min-w-0 shrink-0 items-center gap-2 overflow-x-auto border-b border-border bg-sidebar px-2 py-1.5 @min-[44rem]/frame:w-48 @min-[44rem]/frame:flex-col @min-[44rem]/frame:items-stretch @min-[44rem]/frame:gap-3 @min-[44rem]/frame:overflow-x-hidden @min-[44rem]/frame:overflow-y-auto @min-[44rem]/frame:border-r @min-[44rem]/frame:border-b-0 @min-[44rem]/frame:px-2 @min-[44rem]/frame:py-3"}>
      {project && <Group title="项目">
        <Row to={{ page: "project" }} current={route.page === "project"}>
          <FolderOpen /><span className="min-w-0 flex-1 truncate">资料</span>
          <SourceFlag folder={folder} statusUnknown={folderStatusUnknown} />
        </Row>
        <Row to={{ page: "review" }} current={route.page === "review" && route.revision === undefined}
          containsCurrent={route.page === "review" && route.revision !== undefined}>
          <ClipboardCheck /><span className="min-w-0 truncate">生成与复审</span>
        </Row>
        {sorted.length > 0 && <ul aria-label="修订" className="hidden min-w-0 flex-col gap-px pl-4 @min-[44rem]/frame:flex">
          {sorted.map((revision, index) => <li key={revision.number}>
            <Row to={{ page: "review", revision: revision.number }} current={route.page === "review" && route.revision === revision.number}>
              <FileSpreadsheet />
              <code className="font-mono text-xs">R{revision.number}</code>
              <span className="min-w-0 truncate text-muted-foreground">{originLabel(revision.origin)}</span>
              {index === 0 && <span className="ml-auto shrink-0 text-xs text-muted-foreground">最新</span>}
            </Row>
          </li>)}
        </ul>}
        {folder && <div className="hidden @min-[44rem]/frame:block"><FolderOutputs state={folder} /></div>}
      </Group>}
      <Group title="全局">
        {route.page === "layout" && <Row to={route} current>
          <LayoutTemplate /><span className="min-w-0 truncate">版式</span>
        </Row>}
        <Row to={{ page: "settings" }} current={route.page === "settings"} label="模型与设置">
          <Settings /><span className="shrink-0">模型与设置</span>
          <span className="hidden min-w-0 flex-1 truncate text-right text-xs text-muted-foreground @min-[44rem]/frame:inline" title={model}>{model}</span>
        </Row>
      </Group>
    </nav>
  );
}
