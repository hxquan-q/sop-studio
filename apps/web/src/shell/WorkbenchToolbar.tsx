import { Check, ChevronsUpDown, FileSpreadsheet, FolderKanban, FolderOpen, Layers, MessageSquare, PencilLine, Settings } from "lucide-react";
import { useCallback, useRef, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Separator } from "@/components/ui/separator";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import type { Route } from "../lib/route";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";
import { ProjectRail } from "./ProjectRail";
import { ProjectSearch } from "./ProjectSearch";
import type { CompactPane } from "./workbenchLayout";

const PANE_CHOICES = [
  { id: "agent", name: "Agent", label: "只看 Agent", icon: MessageSquare },
  { id: "canvas", name: "画布", label: "只看画布", icon: FileSpreadsheet },
] as const;

export type ProjectSwitcherMounted = (projectId: string, button: HTMLButtonElement) => void;

function ProjectSwitcher({ project, projects = [], onSelect, onMount, onOpenFolder, onEditProject }: {
  project: Project;
  projects?: readonly Project[];
  onSelect: (id: string) => void;
  onMount?: ProjectSwitcherMounted;
  onOpenFolder?: () => void;
  onEditProject?: (invoker: HTMLButtonElement) => void;
}) {
  const trigger = useCallback((button: HTMLButtonElement | null) => {
    if (button) onMount?.(project.id, button);
  }, [onMount, project.id]);
  const version = [project.model, project.revision].filter(Boolean).join(" · ");
  const infoTrigger = useRef<HTMLButtonElement>(null);
  const handingOffFocus = useRef(false);
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild ref={infoTrigger}>
        <Button ref={trigger} size="sm" variant="ghost" aria-label="切换项目" className="min-w-0 max-w-full shrink gap-2 px-1.5 lg:h-9 lg:justify-start lg:border-border lg:bg-background">
          <FolderKanban data-icon="inline-start" className="text-muted-foreground" />
          <span className="min-w-0 truncate">{project.name}</span>
          {version && <span className="ml-auto hidden max-w-[35%] truncate font-mono text-xs text-muted-foreground lg:inline">{version}</span>}
          <ChevronsUpDown data-icon="inline-end" className="text-muted-foreground" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" collisionPadding={8}
        className="flex min-w-[min(15rem,calc(100vw-1rem))] max-w-[min(27rem,calc(100vw-1rem))] flex-col overscroll-contain [@media(max-height:11rem)]:block"
        onCloseAutoFocus={(event) => {
          if (!handingOffFocus.current) return;
          handingOffFocus.current = false;
          // 焦点交给目标工程或弹窗，关闭旧菜单时不拉回旧按钮。
          event.preventDefault();
        }}>
        <DropdownMenuLabel className="shrink-0">项目</DropdownMenuLabel>
        {projects.length > 0 && <DropdownMenuGroup aria-label="项目列表"
          className="min-h-7 min-w-0 overflow-y-auto overscroll-contain [@media(max-height:11rem)]:overflow-visible">
          {projects.map((item) => <DropdownMenuItem key={item.id} onSelect={() => {
            if (item.id !== project.id) handingOffFocus.current = true;
            onSelect(item.id);
          }}>
            <FolderKanban />
            <span className="min-w-0 flex-1 truncate">{item.name}</span>
            {item.id === project.id && <Check aria-label="当前项目" />}
          </DropdownMenuItem>)}
        </DropdownMenuGroup>}
        {(onEditProject || onOpenFolder) && <>
          <DropdownMenuSeparator className="shrink-0" />
          <DropdownMenuGroup aria-label="项目操作" className="shrink-0">
            {onEditProject && <DropdownMenuItem onSelect={() => {
              if (!infoTrigger.current) return;
              handingOffFocus.current = true;
              onEditProject(infoTrigger.current);
            }}><PencilLine />项目信息</DropdownMenuItem>}
            {onOpenFolder && <DropdownMenuItem onSelect={onOpenFolder}><FolderOpen />打开文件夹</DropdownMenuItem>}
          </DropdownMenuGroup>
        </>}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

export function WorkbenchToolbar({ project, projects, revisions, pane, compact, setPane, settingsActive, onSettings, onOperation, onRevision,
  onSelectProject, onProjectSwitcherMount, onOpenFolder, onEditProject, badge, visible, operationId, onRoute, onWorkbook }: {
  visible?: Route;
  operationId?: string;
  onRoute: (route: Route) => void;
  onWorkbook: () => void;
  project?: Project;
  projects?: readonly Project[];
  revisions?: readonly Revision[];
  pane: CompactPane;
  compact: boolean;
  setPane: (pane: CompactPane) => void;
  settingsActive: boolean;
  onSettings: () => void;
  onOperation: (id: string) => void;
  onRevision: (number: number) => void;
  onSelectProject: (id: string) => void;
  onProjectSwitcherMount?: ProjectSwitcherMounted;
  onOpenFolder?: () => void;
  onEditProject?: (invoker: HTMLButtonElement) => void;
  badge?: ReactNode;
}) {
  const search = <ProjectSearch project={project} revisions={revisions} onOperation={onOperation} onRevision={onRevision} />;
  const switcher = project && <ProjectSwitcher project={project} projects={projects} onSelect={onSelectProject} onMount={onProjectSwitcherMount}
    onOpenFolder={onOpenFolder} onEditProject={onEditProject} />;
  if (!compact) return <ProjectRail project={project} revisions={revisions} badge={badge} switcher={switcher} search={search}
    visible={visible} operationId={operationId} onRoute={onRoute} onWorkbook={onWorkbook} onAgent={() => setPane("agent")}
    onSettings={onSettings} onOpenFolder={onOpenFolder} />;

  return (
    <header className="flex h-12 min-w-0 shrink-0 items-center gap-1.5 border-b bg-background px-2 sm:gap-3 sm:px-3">
      <div className="flex min-w-0 flex-1 items-center gap-2">
        <div className="flex min-w-0 shrink-0 items-center gap-1.5">
          <Layers aria-hidden="true" className="size-4 shrink-0 text-primary" />
          <span className={project || onOpenFolder ? "hidden whitespace-nowrap text-sm font-semibold sm:inline" : "truncate text-sm font-semibold"}>SOP Studio</span>
        </div>
        {!project && onOpenFolder && <Button size="sm" variant="outline" onClick={onOpenFolder} aria-label="打开项目文件夹">
          <FolderOpen data-icon="inline-start" />打开文件夹
        </Button>}
        {project && <>
          <Separator orientation="vertical" className="h-4!" />
          {switcher}
        </>}
        {badge}
      </div>
      <div className="flex shrink-0 items-center gap-1.5 sm:gap-2">
        {search}
        <Tooltip>
          <TooltipTrigger asChild>
            <Button variant="ghost" size="icon-sm" aria-label="模型与设置" aria-pressed={settingsActive} onClick={onSettings}
              className="aria-pressed:bg-primary-soft aria-pressed:text-primary"><Settings /></Button>
          </TooltipTrigger>
          <TooltipContent>模型与设置</TooltipContent>
        </Tooltip>
        <ToggleGroup type="single" variant="outline" size="sm" spacing={0}
          value={pane} onValueChange={(value) => { if (value) setPane(value as CompactPane); }} aria-label="工作区布局">
          {PANE_CHOICES.map(({ id, name, label, icon: Icon }) => (
            <ToggleGroupItem key={id} value={id} aria-label={label} aria-controls={id === "agent" ? "agent-pane" : "workbench-canvas"}
              className="data-[state=on]:bg-primary-soft data-[state=on]:text-primary">
              <Icon aria-hidden="true" />
              <span className="max-[380px]:sr-only">{name}</span>
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
      </div>
    </header>
  );
}
