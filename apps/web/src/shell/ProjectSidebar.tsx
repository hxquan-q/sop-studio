import { Check, ChevronDown, ChevronsUpDown, FileSpreadsheet, FolderKanban, FolderOpen, Layers, PencilLine, Settings } from "lucide-react";
import type { ReactNode } from "react";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  Sidebar, SidebarContent, SidebarFooter, SidebarGroup, SidebarGroupContent, SidebarGroupLabel, SidebarHeader, SidebarMenu,
  SidebarMenuButton, SidebarMenuItem, SidebarRail, SidebarTrigger, useSidebar,
} from "@/components/ui/sidebar";
import { cn } from "@/lib/utils";
import type { Workspace } from "../chat/labels";
import { relativeTime } from "../chat/labels";
import { defaultModel, usableModels, type SettingsState } from "../chat/useChatSettings";
import { stateLabels, type StateKind } from "../lib/labels";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";
import type { FolderState } from "../model/FolderState";
import { FolderOutputs } from "./FolderOutputs";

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

/** 可折叠的一组，标题右边是条数。 */
function Section({ title, count, children }: { title: string; count?: number; children: ReactNode }) {
  return (
    <Collapsible defaultOpen className="group/section">
      <SidebarGroup>
        <SidebarGroupLabel asChild>
          <CollapsibleTrigger className="w-full">
            {title}
            {count !== undefined && <span className="ml-1.5 tabular-nums">{count}</span>}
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

/** 左侧项目栏：资料、工序、修订和输出。 */
export function ProjectSidebar({
  ws, project, projects, currentProjectId, onSelectProject, onOpenFolder, onEditProject, folder, onSources, sourcesActive, currentOperation,
  onSelectOperation, revisions, currentRevision, onSelectRevision, settings, settingsActive, onSettings,
}: {
  ws?: Workspace;
  project?: Project;
  projects?: readonly Project[];
  currentProjectId?: string;
  onSelectProject?: (projectId: string) => void;
  onOpenFolder?: () => void;
  onEditProject?: () => void;
  folder?: FolderState;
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
}) {
  const { isMobile, setOpenMobile } = useSidebar();
  const go = (action: () => void) => {
    if (isMobile) setOpenMobile(false);
    action();
  };
  const activeId = currentProjectId ?? ws?.projectId;
  const active = project ?? projects?.find((p) => p.id === activeId);
  const ready = settings.status === "ready" ? settings.settings : undefined;
  const usable = usableModels(ready).length > 0;
  const modelLabel = settings.status === "off" ? "对话未启用"
    : settings.status === "error" ? "读不到对话设置"
    : settings.status === "loading" ? "读取中"
    : usable ? defaultModel(ready)?.model.split("/").pop() ?? "" : "未配置模型";
  const subtitle = active?.folder ?? [active?.model, active?.revision].filter(Boolean).join(" · ");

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
                  <SidebarMenuButton size="lg" aria-label="切换项目" title={active?.folder}
                    className="border bg-background shadow-xs data-[state=open]:bg-sidebar-accent">
                    <span className="flex size-8 shrink-0 items-center justify-center rounded-md bg-primary-soft text-primary">
                      <FolderKanban className="size-4" />
                    </span>
                    <span className="grid min-w-0 flex-1 leading-tight">
                      <span className="truncate font-medium">{active?.name ?? "选择项目"}</span>
                      {subtitle && <span className="truncate font-mono text-xs text-muted-foreground">{subtitle}</span>}
                    </span>
                    <ChevronsUpDown className="ml-auto text-muted-foreground" />
                  </SidebarMenuButton>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="start" className="w-(--radix-dropdown-menu-trigger-width) min-w-60">
                  <DropdownMenuLabel>项目</DropdownMenuLabel>
                  <DropdownMenuGroup>
                    {projects.map((p) => (
                      <DropdownMenuItem key={p.id} onSelect={() => go(() => onSelectProject?.(p.id))}>
                        <FolderKanban />
                        <span className="min-w-0 flex-1 truncate">{p.name}</span>
                        {p.id === activeId && <Check />}
                      </DropdownMenuItem>
                    ))}
                  </DropdownMenuGroup>
                  <DropdownMenuSeparator />
                  <DropdownMenuGroup>
                    {onEditProject && <DropdownMenuItem onSelect={() => go(onEditProject)}><PencilLine />项目信息</DropdownMenuItem>}
                    {onOpenFolder && <DropdownMenuItem onSelect={() => go(onOpenFolder)}><FolderOpen />打开文件夹</DropdownMenuItem>}
                  </DropdownMenuGroup>
                </DropdownMenuContent>
              </DropdownMenu>
            ) : (
              <SidebarMenuButton size="lg" className="border border-dashed" onClick={() => go(() => onOpenFolder?.())}>
                <span className="flex size-8 shrink-0 items-center justify-center rounded-md bg-muted">
                  <FolderOpen className="size-4" />
                </span>
                <span className="font-medium">打开文件夹</span>
              </SidebarMenuButton>
            )}
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarHeader>
      <SidebarContent>
        {active && <SidebarGroup className="pb-0">
          <SidebarMenu>
            <SidebarMenuItem>
              <SidebarMenuButton isActive={sourcesActive} aria-current={sourcesActive ? "page" : undefined} onClick={() => go(onSources)}>
                <FolderOpen className="text-muted-foreground" />
                <span>项目资料</span>
              </SidebarMenuButton>
            </SidebarMenuItem>
          </SidebarMenu>
        </SidebarGroup>}
        {ws && ws.project.route.length > 0 && (
          <Section title="工序页" count={ws.project.route.length}>
            <SidebarMenu>
              {ws.project.route.map((op) => (
                <SidebarMenuItem key={op.id}>
                  <SidebarMenuButton isActive={currentOperation === op.id} aria-current={currentOperation === op.id ? "true" : undefined}
                    onClick={() => go(() => onSelectOperation(op.id))}>
                    <span role="img" aria-label={stateLabels[op.state.kind]}
                      className={cn("size-2 shrink-0 rounded-full", STATE_DOTS[op.state.kind])} />
                    <code className="font-mono text-xs text-muted-foreground">{op.code}</code>
                    <span className="truncate">{op.name}</span>
                  </SidebarMenuButton>
                </SidebarMenuItem>
              ))}
            </SidebarMenu>
          </Section>
        )}
        {revisions && revisions.length > 0 && (
          <Section title="修订" count={revisions.length}>
            <SidebarMenu>
              {[...revisions].reverse().map((revision) => (
                <SidebarMenuItem key={revision.number}>
                  <SidebarMenuButton isActive={currentRevision === revision.number} aria-current={currentRevision === revision.number ? "page" : undefined}
                    onClick={() => go(() => onSelectRevision(revision.number))}>
                    <FileSpreadsheet className="text-muted-foreground" />
                    <span className="font-mono text-xs">{`R${revision.number}`}</span>
                    <span className="truncate text-muted-foreground">{ORIGINS[revision.origin.kind]}</span>
                    <span className="ml-auto shrink-0 text-xs text-muted-foreground">{relativeTime(revision.createdAt)}</span>
                  </SidebarMenuButton>
                </SidebarMenuItem>
              ))}
            </SidebarMenu>
          </Section>
        )}
        {folder && <FolderOutputs state={folder} />}
      </SidebarContent>
      <SidebarFooter>
        <SidebarMenu>
          <SidebarMenuItem>
            <SidebarMenuButton isActive={settingsActive} onClick={() => go(onSettings)} aria-label="模型与设置">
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
