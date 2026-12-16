import { ClipboardCheck, FileSpreadsheet, FolderOpen, MessageSquare, Paperclip, Settings } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import {
  SidebarContent, SidebarFooter, SidebarGroup, SidebarGroupLabel, SidebarHeader, SidebarMenu, SidebarMenuItem, SidebarSeparator,
} from "@/components/ui/sidebar";
import { originLabel, stateLabels } from "../lib/labels";
import type { Route } from "../lib/route";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";
import { BrandMark } from "./BrandMark";

const row = "h-8 w-full min-w-0 justify-start gap-2 rounded-md px-2 text-[13px] font-normal text-sidebar-foreground/70 hover:bg-sidebar-accent hover:text-sidebar-foreground aria-pressed:bg-sidebar-accent aria-pressed:font-medium aria-pressed:text-sidebar-foreground";

export function ProjectRail({
  project, revisions = [], badge, switcher, search, visible, operationId, onAgent, onWorkbook, onRoute, onSettings, onOpenFolder,
}: {
  project?: Project;
  revisions?: readonly Revision[];
  badge?: ReactNode;
  switcher?: ReactNode;
  search: ReactNode;
  visible?: Route;
  operationId?: string;
  onAgent: () => void;
  onWorkbook: () => void;
  onRoute: (route: Route) => void;
  onSettings: () => void;
  onOpenFolder?: () => void;
}) {
  const history = [...revisions].sort((a, b) => b.number - a.number);
  return (
    <aside aria-label="项目工作区" className="flex h-full min-h-0 w-[236px] shrink-0 flex-col overflow-hidden border-r border-sidebar-border/80 bg-sidebar text-sidebar-foreground xl:w-[248px]">
      <SidebarHeader className="shrink-0 gap-1 px-3 pt-3 pb-1">
        <div className="flex h-9 min-w-0 items-center gap-2 px-1">
          <BrandMark className="size-6 rounded-md [&_svg]:size-3.5" />
          <span className="min-w-0 flex-1 truncate whitespace-nowrap text-[13px] font-semibold tracking-[-0.01em]">SOP Studio</span>
          {badge}
          {search}
        </div>
        {switcher}
        <nav aria-label="项目导航" className="mt-1 grid gap-px">
          <Button variant="ghost" className={row} aria-pressed={!visible} aria-controls="agent-pane" onClick={onAgent}>
            <MessageSquare />Agent 对话
          </Button>
          <Button variant="ghost" className={row} aria-pressed={visible?.page === "operation"} onClick={onWorkbook}>
            <FileSpreadsheet />工作簿
          </Button>
          {project && <>
            <Button variant="ghost" className={row} aria-pressed={visible?.page === "project"} onClick={() => onRoute({ page: "project" })}>
              <Paperclip />项目资料
            </Button>
            <Button variant="ghost" className={row} aria-pressed={visible?.page === "review"} onClick={() => onRoute({ page: "review" })}>
              <ClipboardCheck />生成与复审
            </Button>
          </>}
        </nav>
      </SidebarHeader>
      <SidebarSeparator className="mx-4 w-auto bg-sidebar-border/70" />
      <SidebarContent className="min-h-12 overscroll-contain px-1">
        {!!project?.route?.length && <SidebarGroup className="gap-0.5 p-1.5 px-2 pt-3">
          <SidebarGroupLabel className="h-7 px-2 text-[11px] font-medium tracking-wide text-muted-foreground/80">工艺路线<span className="ml-auto font-normal tabular-nums">{project.route.length}</span></SidebarGroupLabel>
          <SidebarMenu aria-label="工艺路线" className="gap-px">
            {project.route.map((op) => <SidebarMenuItem key={op.id}>
              <Button variant="ghost" className={row} aria-pressed={visible?.page === "operation" && operationId === op.id}
                onClick={() => onRoute({ page: "operation", operationId: op.id })}>
                <code className="w-7 shrink-0 font-mono text-[11px] font-medium text-muted-foreground">{op.code}</code>
                <span className="min-w-0 flex-1 truncate text-left">{op.name}</span>
                <span className="shrink-0 text-[11px] font-normal text-muted-foreground/75">{stateLabels[op.state.kind]}</span>
              </Button>
            </SidebarMenuItem>)}
          </SidebarMenu>
        </SidebarGroup>}
        {history.length > 0 && <SidebarGroup className="gap-0.5 p-1.5 px-2 pt-2">
          <SidebarGroupLabel className="h-7 px-2 text-[11px] font-medium tracking-wide text-muted-foreground/80">工作簿修订<span className="ml-auto font-normal tabular-nums">{history.length}</span></SidebarGroupLabel>
          <SidebarMenu aria-label="工作簿修订" className="gap-px">
            {history.map((item, index) => <SidebarMenuItem key={item.number}>
              <Button variant="ghost" className={row}
                aria-pressed={visible?.page === "review" && (visible.revision ?? history[0]?.number) === item.number}
                onClick={() => onRoute({ page: "review", revision: item.number })}>
                <code className="w-7 shrink-0 font-mono text-[11px] font-medium text-muted-foreground">R{item.number}</code>
                <span className="min-w-0 flex-1 truncate text-left">{originLabel(item.origin)}</span>
                {index === 0 && <span className="shrink-0 text-[11px] font-normal text-muted-foreground/75">最新</span>}
              </Button>
            </SidebarMenuItem>)}
          </SidebarMenu>
        </SidebarGroup>}
      </SidebarContent>
      <SidebarFooter className="shrink-0 gap-px border-t border-sidebar-border/70 px-3 py-2">
        {onOpenFolder && <Button variant="ghost" className={row} aria-label="打开项目文件夹" onClick={onOpenFolder}>
          <FolderOpen />打开文件夹
        </Button>}
        <Button variant="ghost" className={row} aria-pressed={visible?.page === "settings"} onClick={onSettings}>
          <Settings />模型与设置
        </Button>
      </SidebarFooter>
    </aside>
  );
}
