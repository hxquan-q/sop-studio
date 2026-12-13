import { ClipboardCheck, FileSpreadsheet, FolderOpen, Layers, MessageSquare, Paperclip, Settings } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import {
  SidebarContent, SidebarFooter, SidebarGroup, SidebarGroupLabel, SidebarHeader, SidebarMenu, SidebarMenuItem, SidebarSeparator,
} from "@/components/ui/sidebar";
import { originLabel, stateLabels } from "../lib/labels";
import type { Route } from "../lib/route";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";

const row = "w-full min-w-0 justify-start gap-2 rounded-md px-2 font-normal hover:bg-sidebar-accent aria-pressed:bg-primary-soft aria-pressed:font-medium aria-pressed:text-primary";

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
    <aside aria-label="项目工作区" className="flex h-full min-h-0 w-48 shrink-0 flex-col overflow-y-auto overscroll-contain border-r bg-sidebar text-sidebar-foreground xl:w-56">
      <SidebarHeader className="shrink-0 gap-2 pb-2">
        <div className="flex h-8 min-w-0 items-center gap-2 pl-2">
          <Layers className="size-4 text-primary" aria-hidden="true" />
          <span className="flex-1 text-sm font-semibold">SOP Studio</span>{badge}{search}
        </div>
        {switcher}
        <nav aria-label="项目导航" className="grid gap-0.5">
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
      <SidebarSeparator />
      <SidebarContent className="min-h-12 overscroll-contain">
        {!!project?.route?.length && <SidebarGroup>
          <SidebarGroupLabel>工艺路线<span className="ml-auto">{project.route.length}</span></SidebarGroupLabel>
          <SidebarMenu aria-label="工艺路线">
            {project.route.map((op) => <SidebarMenuItem key={op.id}>
              <Button variant="ghost" className={row} aria-pressed={visible?.page === "operation" && operationId === op.id}
                onClick={() => onRoute({ page: "operation", operationId: op.id })}>
                <code className="max-w-[30%] truncate font-mono text-xs text-muted-foreground">{op.code}</code>
                <span className="min-w-0 flex-1 truncate text-left">{op.name}</span>
                <span className="shrink-0 text-xs text-muted-foreground">{stateLabels[op.state.kind]}</span>
              </Button>
            </SidebarMenuItem>)}
          </SidebarMenu>
        </SidebarGroup>}
        {history.length > 0 && <SidebarGroup>
          <SidebarGroupLabel>工作簿修订<span className="ml-auto">{history.length}</span></SidebarGroupLabel>
          <SidebarMenu aria-label="工作簿修订">
            {history.map((item, index) => <SidebarMenuItem key={item.number}>
              <Button variant="ghost" className={row}
                aria-pressed={visible?.page === "review" && (visible.revision ?? history[0]?.number) === item.number}
                onClick={() => onRoute({ page: "review", revision: item.number })}>
                <code className="font-mono text-xs">R{item.number}</code>
                <span className="min-w-0 flex-1 truncate text-left">{originLabel(item.origin)}</span>
                {index === 0 && <span className="text-xs text-muted-foreground">最新</span>}
              </Button>
            </SidebarMenuItem>)}
          </SidebarMenu>
        </SidebarGroup>}
      </SidebarContent>
      <SidebarFooter className="shrink-0 gap-0.5 border-t">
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
