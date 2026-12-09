import { ArrowLeft, Check, ChevronsUpDown, Columns2, FolderKanban, FolderOpen, Layers, MessageSquare, PanelTop, PencilLine } from "lucide-react";
import { useCallback, useRef, type RefObject } from "react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Separator } from "@/components/ui/separator";
import { SidebarTrigger, useSidebar } from "@/components/ui/sidebar";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";
import { ProjectSearch } from "./ProjectSearch";
import type { PaneMode } from "./workbenchLayout";

const PANE_CHOICES = [
  { id: "canvas", name: "画布", label: "只看画布", icon: PanelTop },
  { id: "split", name: "并排", label: "并排显示", icon: Columns2 },
  { id: "agent", name: "Agent", label: "只看 Agent", icon: MessageSquare },
] as const;

export type ProjectSwitcherMounted = (projectId: string, button: HTMLButtonElement) => void;

function ProjectSwitcher({ project, projects = [], onSelect, onMount, onOpenFolder, onEditProject }: {
  project: Project;
  projects?: readonly Project[];
  onSelect: (id: string) => void;
  onMount?: ProjectSwitcherMounted;
  onOpenFolder: () => void;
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
        <Button ref={trigger} size="sm" variant="ghost" aria-label="切换项目" className="min-w-0 max-w-full shrink gap-2 px-1.5">
          <FolderKanban data-icon="inline-start" className="text-muted-foreground" />
          <span className="min-w-0 truncate">{project.name}</span>
          {version && <span className="hidden max-w-48 truncate font-mono text-xs text-muted-foreground lg:inline">{version}</span>}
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
        <DropdownMenuSeparator className="shrink-0" />
        <DropdownMenuGroup aria-label="项目操作" className="shrink-0">
          {onEditProject && <DropdownMenuItem onSelect={() => {
            if (!infoTrigger.current) return;
            handingOffFocus.current = true;
            onEditProject(infoTrigger.current);
          }}><PencilLine />项目信息</DropdownMenuItem>}
          <DropdownMenuItem onSelect={onOpenFolder}><FolderOpen />打开文件夹</DropdownMenuItem>
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

export function WorkbenchToolbar({ project, projects, revisions, mode, compact, pinned, setMode, onBack, onOperation, onRevision,
  onSelectProject, onProjectSwitcherMount, onOpenFolder, onEditProject, navButton }: {
  project?: Project;
  projects?: readonly Project[];
  revisions?: readonly Revision[];
  mode: PaneMode;
  compact: boolean;
  pinned: boolean;
  setMode: (mode: PaneMode) => void;
  onBack: () => void;
  onOperation: (id: string) => void;
  onRevision: (number: number) => void;
  onSelectProject: (id: string) => void;
  onProjectSwitcherMount?: ProjectSwitcherMounted;
  onOpenFolder: () => void;
  onEditProject?: (invoker: HTMLButtonElement) => void;
  navButton: RefObject<HTMLButtonElement | null>;
}) {
  const { open, isMobile, openMobile } = useSidebar();

  return (
    <header className="flex h-12 min-w-0 shrink-0 items-center gap-1.5 border-b bg-background px-2 sm:gap-3 sm:px-3">
      <Tooltip>
        <TooltipTrigger asChild>
          <SidebarTrigger ref={navButton} aria-label="切换项目导航" aria-controls="project-navigation"
            aria-expanded={isMobile ? openMobile : open} className="shrink-0" />
        </TooltipTrigger>
        <TooltipContent>项目导航</TooltipContent>
      </Tooltip>
      <div className="flex min-w-0 flex-1 items-center gap-2">
        <div className="flex min-w-0 shrink-0 items-center gap-1.5">
          <Layers aria-hidden="true" className="size-4 shrink-0 text-primary" />
          <span className={project ? "hidden whitespace-nowrap text-sm font-semibold sm:inline" : "truncate text-sm font-semibold"}>SOP Studio</span>
        </div>
        {project && <>
          <Separator orientation="vertical" className="h-4!" />
          <ProjectSwitcher project={project} projects={projects} onSelect={onSelectProject} onMount={onProjectSwitcherMount}
            onOpenFolder={onOpenFolder} onEditProject={onEditProject} />
        </>}
      </div>
      <div className="flex shrink-0 items-center gap-1.5 sm:gap-2">
        {!pinned && <ProjectSearch project={project} revisions={revisions} onOperation={onOperation} onRevision={onRevision} />}
        {pinned ? (
          <Button size="sm" variant="outline" onClick={onBack}><ArrowLeft data-icon="inline-start" />返回工作区</Button>
        ) : (
          <ToggleGroup type="single" variant="outline" size="sm" spacing={0}
            value={mode} onValueChange={(value) => { if (value) setMode(value as PaneMode); }} aria-label="工作区布局">
            {PANE_CHOICES.filter(({ id }) => !compact || id !== "split").map(({ id, name, label, icon: Icon }) => (
              <Tooltip key={id}>
                <TooltipTrigger asChild>
                  <ToggleGroupItem value={id} aria-label={label} aria-controls={id === "split" ? "agent-pane workbench-canvas"
                    : id === "agent" ? "agent-pane" : "workbench-canvas"} className="data-[state=on]:bg-primary-soft data-[state=on]:text-primary">
                    <Icon aria-hidden="true" />
                    <span className="max-[380px]:sr-only">{name}</span>
                  </ToggleGroupItem>
                </TooltipTrigger>
                <TooltipContent>{label}</TooltipContent>
              </Tooltip>
            ))}
          </ToggleGroup>
        )}
      </div>
    </header>
  );
}
