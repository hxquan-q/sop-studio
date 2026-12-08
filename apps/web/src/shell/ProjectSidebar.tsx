import { Check, ChevronsUpDown, FileSpreadsheet, FolderKanban, Layers, Plus, Settings } from "lucide-react";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  Sidebar, SidebarContent, SidebarFooter, SidebarGroup, SidebarGroupContent, SidebarGroupLabel, SidebarHeader, SidebarMenu,
  SidebarMenuButton, SidebarMenuItem, SidebarRail, SidebarTrigger,
} from "@/components/ui/sidebar";
import { cn } from "@/lib/utils";
import type { Workspace } from "../chat/labels";
import { relativeTime } from "../chat/labels";
import { defaultModel, usableModels, type SettingsState } from "../chat/useChatSettings";
import { stateLabels, type StateKind } from "../lib/labels";
import type { Revision } from "../model/Revision";

const STATE_DOTS: Record<StateKind, string> = {
  draft: "border border-muted-foreground/50 bg-transparent",
  generating: "bg-primary animate-pulse",
  failed: "bg-destructive",
  conflict: "bg-conflict",
  needsConfirmation: "bg-warning",
  readyForReview: "bg-review",
  signed: "bg-success",
};

const ORIGINS: Record<Revision["origin"]["kind"], string> = {
  generated: "生成",
  regenerated: "重新生成",
  excelReturn: "Excel 回传",
};

/** 左侧项目栏：项目切换、工序页、修订，底部是模型状态和设置。 */
export function ProjectSidebar({
  ws, projects, currentProjectId, onSelectProject, onNewProject, currentOperation, onSelectOperation, revisions, currentRevision,
  onSelectRevision, settings, settingsActive, onSettings,
}: {
  ws?: Workspace;
  projects?: readonly { id: string; name: string; model?: string }[];
  currentProjectId?: string;
  onSelectProject?: (projectId: string) => void;
  onNewProject?: () => void;
  currentOperation?: string;
  onSelectOperation: (operationId: string) => void;
  revisions?: readonly Revision[];
  currentRevision?: number;
  onSelectRevision: (revision: number) => void;
  settings: SettingsState;
  settingsActive: boolean;
  onSettings: () => void;
}) {
  const activeId = currentProjectId ?? ws?.projectId;
  const active = projects?.find((p) => p.id === activeId);
  const ready = settings.status === "ready" ? settings.settings : undefined;
  const usable = usableModels(ready).length > 0;
  const modelLabel = settings.status === "off" ? "对话未启用"
    : settings.status === "error" ? "读不到对话设置"
    : settings.status === "loading" ? "读取中"
    : usable ? defaultModel(ready)?.model.split("/").pop() ?? "" : "未配置模型";

  return (
    <Sidebar role="complementary" aria-label="导航">
      <SidebarHeader className="gap-3">
        <div className="flex h-8 items-center gap-2 px-2">
          <Layers className="size-4 text-primary" />
          <span className="flex-1 font-semibold">SOP Studio</span>
          <SidebarTrigger aria-label="收起侧栏" className="-mr-1 text-muted-foreground" />
        </div>
        <SidebarMenu>
          <SidebarMenuItem>
            {projects && projects.length > 0 ? (
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <SidebarMenuButton size="lg" aria-label="切换项目"
                    className="border bg-background shadow-xs data-[state=open]:bg-sidebar-accent">
                    <span className="flex size-8 shrink-0 items-center justify-center rounded-md bg-primary-soft text-primary">
                      <FolderKanban className="size-4" />
                    </span>
                    <span className="grid min-w-0 flex-1 leading-tight">
                      <span className="truncate font-medium">{ws?.project.name ?? active?.name ?? "选择项目"}</span>
                      {ws && (
                        <span className="truncate font-mono text-xs text-muted-foreground">
                          {[ws.project.model, ws.project.revision].filter(Boolean).join(" · ")}
                        </span>
                      )}
                    </span>
                    <ChevronsUpDown className="ml-auto text-muted-foreground" />
                  </SidebarMenuButton>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="start" className="w-(--radix-dropdown-menu-trigger-width) min-w-56">
                  <DropdownMenuLabel>项目</DropdownMenuLabel>
                  {projects.map((project) => (
                    <DropdownMenuItem key={project.id} onSelect={() => onSelectProject?.(project.id)}>
                      <FolderKanban />
                      <span className="min-w-0 flex-1 truncate">{project.name}</span>
                      {project.id === activeId && <Check />}
                    </DropdownMenuItem>
                  ))}
                  {onNewProject && (
                    <>
                      <DropdownMenuSeparator />
                      <DropdownMenuItem onSelect={onNewProject}><Plus />新建项目</DropdownMenuItem>
                    </>
                  )}
                </DropdownMenuContent>
              </DropdownMenu>
            ) : (
              <SidebarMenuButton size="lg" className="border border-dashed" onClick={onNewProject}>
                <span className="flex size-8 shrink-0 items-center justify-center rounded-md bg-muted">
                  <Plus className="size-4" />
                </span>
                <span className="font-medium">新建项目</span>
              </SidebarMenuButton>
            )}
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarHeader>
      <SidebarContent>
        {ws && ws.project.route.length > 0 && (
          <SidebarGroup>
            <SidebarGroupLabel>
              工序页<span className="ml-1.5 tabular-nums">{ws.project.route.length}</span>
            </SidebarGroupLabel>
            <SidebarGroupContent>
              <SidebarMenu>
                {ws.project.route.map((op) => (
                  <SidebarMenuItem key={op.id}>
                    <SidebarMenuButton isActive={currentOperation === op.id} aria-current={currentOperation === op.id ? "true" : undefined}
                      onClick={() => onSelectOperation(op.id)}>
                      <span role="img" aria-label={stateLabels[op.state.kind]}
                        className={cn("size-2 shrink-0 rounded-full", STATE_DOTS[op.state.kind])} />
                      <code className="font-mono text-xs text-muted-foreground">{op.code}</code>
                      <span className="truncate">{op.name}</span>
                    </SidebarMenuButton>
                  </SidebarMenuItem>
                ))}
              </SidebarMenu>
            </SidebarGroupContent>
          </SidebarGroup>
        )}
        {revisions && revisions.length > 0 && (
          <SidebarGroup>
            <SidebarGroupLabel>修订</SidebarGroupLabel>
            <SidebarGroupContent>
              <SidebarMenu>
                {[...revisions].reverse().map((revision) => (
                  <SidebarMenuItem key={revision.number}>
                    <SidebarMenuButton isActive={currentRevision === revision.number}
                      onClick={() => onSelectRevision(revision.number)}>
                      <FileSpreadsheet className="text-muted-foreground" />
                      <span className="font-mono text-xs">{`R${revision.number}`}</span>
                      <span className="truncate text-muted-foreground">{ORIGINS[revision.origin.kind]}</span>
                      <span className="ml-auto shrink-0 text-xs text-muted-foreground">{relativeTime(revision.createdAt)}</span>
                    </SidebarMenuButton>
                  </SidebarMenuItem>
                ))}
              </SidebarMenu>
            </SidebarGroupContent>
          </SidebarGroup>
        )}
      </SidebarContent>
      <SidebarFooter>
        <SidebarMenu>
          <SidebarMenuItem>
            <SidebarMenuButton isActive={settingsActive} onClick={onSettings} aria-label="模型与设置">
              <span aria-hidden="true" className={cn("size-2 shrink-0 rounded-full", usable ? "bg-success" : "bg-muted-foreground/40")} />
              <span className="truncate">{modelLabel}</span>
              <Settings className="ml-auto text-muted-foreground" />
            </SidebarMenuButton>
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarFooter>
      <SidebarRail aria-label="切换侧栏" title="切换侧栏" />
    </Sidebar>
  );
}
