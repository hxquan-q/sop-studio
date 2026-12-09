import { ChevronDown, FileSpreadsheet, Layers, Settings } from "lucide-react";
import type { ReactNode } from "react";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import {
  Sidebar, SidebarContent, SidebarFooter, SidebarGroup, SidebarGroupContent, SidebarGroupLabel, SidebarHeader, SidebarMenu,
  SidebarMenuButton, SidebarMenuItem, SidebarRail, SidebarTrigger,
} from "@/components/ui/sidebar";
import { cn } from "@/lib/utils";
import type { Workspace } from "../chat/labels";
import { relativeTime } from "../chat/labels";
import { defaultModel, usableModels, type SettingsState } from "../chat/useChatSettings";
import { stateLabels, type StateKind } from "../lib/labels";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";
import { FolderOutputs, FolderSources } from "./FolderGroups";
import { ProjectPicker } from "./ProjectPicker";
import type { FolderView } from "./useFolder";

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

/** 左侧项目栏：项目切换、原件、工序页、修订和输出，底部是模型状态和设置。 */
export function ProjectSidebar({
  ws, project, projects, currentProjectId, onSelectProject, onOpenFolder, onEditProject, folder, onRelocate, currentOperation,
  onSelectOperation, revisions, currentRevision, onSelectRevision, settings, settingsActive, onSettings,
}: {
  ws?: Workspace;
  project?: Project;
  projects?: readonly Project[];
  currentProjectId?: string;
  onSelectProject?: (projectId: string) => void;
  onOpenFolder?: (opener?: HTMLElement) => void;
  onEditProject?: (opener?: HTMLElement) => void;
  folder?: FolderView;
  onRelocate: (opener?: HTMLElement) => void;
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
  const active = project ?? projects?.find((p) => p.id === activeId);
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
            <ProjectPicker projects={projects} active={active} activeId={activeId}
              onSelectProject={onSelectProject} onEditProject={onEditProject} onOpenFolder={onOpenFolder} />
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarHeader>
      <SidebarContent>
        {folder && <FolderSources folder={folder} onRelocate={onRelocate} />}
        {ws && ws.project.route.length > 0 && (
          <Section title="工序页" count={ws.project.route.length}>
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
          </Section>
        )}
        {revisions && revisions.length > 0 && (
          <Section title="修订" count={revisions.length}>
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
          </Section>
        )}
        {folder && <FolderOutputs state={folder.state} />}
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
