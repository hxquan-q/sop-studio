import { importWasCancelled } from "@/lib/folder";
import { ChevronDown, FileSpreadsheet, FolderOpen, Settings } from "lucide-react";
import type { ReactNode, RefObject } from "react";
import { Badge } from "@/components/ui/badge";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import {
  Sidebar, SidebarContent, SidebarFooter, SidebarGroup, SidebarGroupContent, SidebarGroupLabel, SidebarHeader,
  SidebarMenu, SidebarMenuButton, SidebarMenuItem, useSidebar,
} from "@/components/ui/sidebar";
import { cn } from "@/lib/utils";
import { defaultModel, type SettingsState } from "../chat/useChatSettings";
import { waitingSourceStatus } from "../lib/folder";
import { originLabel, stateLabels, type StateKind } from "../lib/labels";
import type { FolderState } from "../model/FolderState";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";
import { FolderOutputs } from "./FolderOutputs";

const ACTIVE_ROW = "data-active:bg-primary-soft data-active:text-primary";
const STATE_DOTS: Record<StateKind, string> = {
  draft: "border border-muted-foreground/50 bg-transparent",
  generating: "animate-pulse bg-primary",
  failed: "bg-destructive",
  conflict: "bg-conflict",
  needsConfirmation: "bg-warning",
  readyForReview: "bg-review",
  signed: "bg-success",
};

function NavigationGroup({ title, count, children }: { title: string; count: number; children: ReactNode }) {
  return (
    <Collapsible defaultOpen className="group/section">
      <SidebarGroup className="gap-0.5 px-2 py-1.5">
        <SidebarGroupLabel asChild>
          <CollapsibleTrigger className="h-7 w-full gap-1.5 hover:bg-sidebar-accent/60">
            {title}<span className="tabular-nums">{count}</span>
            <ChevronDown className="ml-auto transition-transform group-data-[state=closed]/section:-rotate-90" />
          </CollapsibleTrigger>
        </SidebarGroupLabel>
        <CollapsibleContent>
          <SidebarGroupContent>{children}</SidebarGroupContent>
        </CollapsibleContent>
      </SidebarGroup>
    </Collapsible>
  );
}

function SourceFlag({ folder, statusUnknown }: { folder?: FolderState; statusUnknown?: boolean }) {
  if (statusUnknown) return <Badge variant="outline" className="bg-warning-soft text-warning">状态未核验</Badge>;
  if (!folder) return null;
  if (folder.missing) return <Badge variant="outline" className="bg-warning-soft text-warning">待定位</Badge>;
  if (folder.truncated) return <Badge variant="outline" className="bg-warning-soft text-warning">扫描未列全</Badge>;
  switch (folder.import.kind) {
    case "waiting": {
      const status = waitingSourceStatus(folder.import);
      const warning = folder.truncated || status !== "pending";
      const label = folder.truncated ? "扫描未列全" : status === "review" ? "待核对"
        : status === "missing" ? `缺 ${folder.import.missing.length} 项` : "尚未导入";
      return <Badge variant="outline" className={warning ? "bg-warning-soft text-warning" : "text-muted-foreground"}>{label}</Badge>;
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

export function ProjectSidebar({
  project, folder, folderStatusUnknown, onOpenFolder, onSources, sourcesActive, currentOperation, onSelectOperation,
  revisions = [], currentRevision, onSelectRevision, settings, settingsActive, onSettings, navButton,
}: {
  project?: Project;
  folder?: FolderState;
  folderStatusUnknown?: boolean;
  onOpenFolder: () => void;
  onSources: () => void;
  sourcesActive: boolean;
  currentOperation?: string;
  onSelectOperation: (operationId: string) => void;
  revisions?: readonly Revision[];
  currentRevision?: number;
  onSelectRevision: (revision: number) => void;
  settings: SettingsState;
  settingsActive: boolean;
  onSettings: () => void;
  navButton: RefObject<HTMLButtonElement | null>;
}) {
  const { isMobile, open, setOpenMobile } = useSidebar();
  const choose = (action: () => void) => {
    if (isMobile) setOpenMobile(false);
    action();
  };
  const ready = settings.status === "ready" ? defaultModel(settings.settings) : undefined;
  const model = settings.status === "off" ? "Agent 未启用"
    : settings.status === "error" ? "无法读取模型设置"
    : settings.status === "loading" ? "读取模型设置"
    : ready?.model.split("/").pop() || "未配置模型";
  const operations = project?.route ?? [];
  const sortedRevisions = [...revisions].sort((a, b) => b.number - a.number);
  return (
    <Sidebar mobileTriggerRef={navButton} className="top-12 bottom-auto h-[calc(100svh-3rem)]">
      <div id="project-navigation" role="complementary" aria-label="导航" inert={!isMobile && !open} aria-hidden={!isMobile && !open}
        className="flex h-full min-h-0 min-w-0 flex-col">
        <SidebarHeader className="min-h-10 shrink-0 justify-center border-b border-sidebar-border px-4 py-1.5">
          <h2 className="min-w-0 truncate text-xs font-semibold text-muted-foreground">{isMobile && project ? project.name : "项目导航"}</h2>
        </SidebarHeader>
        <SidebarContent>
          <SidebarGroup className="p-2">
            <SidebarMenu>
              <SidebarMenuItem>
                {project ? (
                  <SidebarMenuButton className={ACTIVE_ROW} isActive={sourcesActive} aria-current={sourcesActive ? "page" : undefined}
                    onClick={() => choose(onSources)}>
                    <FolderOpen className="text-muted-foreground" />
                    <span className="flex-1">项目资料</span>
                    <SourceFlag folder={folder} statusUnknown={folderStatusUnknown} />
                  </SidebarMenuButton>
                ) : (
                  <SidebarMenuButton onClick={() => choose(onOpenFolder)}>
                    <FolderOpen className="text-muted-foreground" /><span>打开文件夹</span>
                  </SidebarMenuButton>
                )}
              </SidebarMenuItem>
            </SidebarMenu>
          </SidebarGroup>
          {operations.length > 0 && (
            <NavigationGroup title="工序页" count={operations.length}>
              <SidebarMenu>
                {operations.map((operation) => {
                  const active = currentOperation === operation.id;
                  return (
                    <SidebarMenuItem key={operation.id}>
                      <SidebarMenuButton isActive={active} aria-current={active ? "page" : undefined} className={ACTIVE_ROW}
                        title={operation.name} onClick={() => choose(() => onSelectOperation(operation.id))}>
                        <span role="img" aria-label={stateLabels[operation.state.kind]}
                          className={cn("size-1.5 shrink-0 rounded-full", STATE_DOTS[operation.state.kind])} />
                        <code className="shrink-0 font-mono text-xs text-muted-foreground">{operation.code}</code>
                        <span className="min-w-0 truncate">{operation.name}</span>
                      </SidebarMenuButton>
                    </SidebarMenuItem>
                  );
                })}
              </SidebarMenu>
            </NavigationGroup>
          )}
          {sortedRevisions.length > 0 && (
            <NavigationGroup title="修订" count={sortedRevisions.length}>
              <SidebarMenu>
                {sortedRevisions.map((revision) => {
                  const active = currentRevision === revision.number;
                  return (
                    <SidebarMenuItem key={revision.number}>
                      <SidebarMenuButton isActive={active} aria-current={active ? "page" : undefined} className={ACTIVE_ROW}
                        onClick={() => choose(() => onSelectRevision(revision.number))}>
                        <FileSpreadsheet className="text-muted-foreground" />
                        <code className="font-mono text-xs">R{revision.number}</code>
                        <span className="min-w-0 truncate text-muted-foreground">{originLabel(revision.origin)}</span>
                        {revision.number === sortedRevisions[0]?.number && <span className="ml-auto shrink-0 text-xs text-muted-foreground">最新</span>}
                      </SidebarMenuButton>
                    </SidebarMenuItem>
                  );
                })}
              </SidebarMenu>
            </NavigationGroup>
          )}
          {folder && <FolderOutputs state={folder} />}
        </SidebarContent>
        <SidebarFooter className="shrink-0 border-t border-sidebar-border">
          <SidebarMenu>
            <SidebarMenuItem>
              <SidebarMenuButton isActive={settingsActive} aria-current={settingsActive ? "page" : undefined} className={ACTIVE_ROW}
                title={model} onClick={() => choose(onSettings)} aria-label="模型与设置">
                <Settings className="text-muted-foreground" />
                <span className="flex-1 truncate text-xs">{model}</span>
              </SidebarMenuButton>
            </SidebarMenuItem>
          </SidebarMenu>
        </SidebarFooter>
      </div>
    </Sidebar>
  );
}
