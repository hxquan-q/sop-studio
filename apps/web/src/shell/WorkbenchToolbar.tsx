import {
  Check, ChevronsUpDown, FolderKanban, FolderOpen, ListChecks, Monitor, Moon, PanelLeftClose, PanelLeftOpen, PanelRightClose, PanelRightOpen,
  PencilLine, Plus, Settings, Sun,
} from "lucide-react";
import { useCallback, useRef, type ReactNode, type Ref } from "react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Kbd } from "@/components/ui/kbd";
import { Separator } from "@/components/ui/separator";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import type { ChatProgress } from "../chat/Ledger";
import type { ConversationOverview } from "../lib/chat";
import { useThemePreference, type ThemeMode } from "../lib/preferences";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";
import { BrandMark } from "./BrandMark";
import { ProjectSearch } from "./ProjectSearch";

export type ProjectSwitcherMounted = (projectId: string, button: HTMLButtonElement) => void;

function ProjectSwitcher({ project, projects = [], onSelect, onMount, onOpenFolder, onEditProject, onNewProduct }: {
  project: Project;
  projects?: readonly Project[];
  onSelect: (id: string) => void;
  onMount?: ProjectSwitcherMounted;
  onOpenFolder?: () => void;
  onEditProject?: (invoker: HTMLButtonElement) => void;
  onNewProduct?: () => void;
}) {
  const trigger = useCallback((button: HTMLButtonElement | null) => {
    if (button) onMount?.(project.id, button);
  }, [onMount, project.id]);
  const version = [project.model, project.revision].filter(Boolean).join(" · ");
  const infoTrigger = useRef<HTMLButtonElement>(null);
  const launchingFocus = useRef(false);
  const nameCounts = new Map<string, number>();
  for (const item of projects) nameCounts.set(item.name, (nameCounts.get(item.name) ?? 0) + 1);
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild ref={infoTrigger}>
        <Button ref={trigger} size="sm" variant="ghost" aria-label="切换项目"
          className="h-auto min-h-8 min-w-0 max-w-full shrink gap-1.5 rounded-md px-1.5 py-1 text-left sm:max-w-[20rem]">
          <FolderKanban data-icon="inline-start" className="size-3.5 shrink-0 text-muted-foreground" />
          <span className="flex min-w-0 flex-1 flex-col items-start gap-0">
            <span className="w-full truncate text-[13px] font-medium leading-4">{project.name}</span>
            {version && <span className="hidden w-full truncate font-mono text-[10px] leading-3 text-muted-foreground sm:block">{version}</span>}
          </span>
          <ChevronsUpDown data-icon="inline-end" className="size-3.5 shrink-0 text-muted-foreground" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" collisionPadding={8}
        className="flex min-w-[min(15rem,calc(100vw-1rem))] max-w-[min(27rem,calc(100vw-1rem))] flex-col overscroll-contain [@media(max-height:11rem)]:block"
        onCloseAutoFocus={(event) => {
          if (!launchingFocus.current) return;
          launchingFocus.current = false;
          // 焦点交给目标工程或弹窗，关闭旧菜单时不拉回旧按钮。
          event.preventDefault();
        }}>
        <DropdownMenuLabel className="shrink-0">项目</DropdownMenuLabel>
        {projects.length > 0 && <DropdownMenuGroup aria-label="项目列表"
          className="min-h-7 min-w-0 overflow-y-auto overscroll-contain [@media(max-height:11rem)]:overflow-visible">
          {projects.map((item) => {
            const duplicated = (nameCounts.get(item.name) ?? 0) > 1;
            const hint = duplicated ? (item.folder || [item.model, item.revision].filter(Boolean).join(" · ") || item.id) : undefined;
            return (
              <DropdownMenuItem key={item.id} onSelect={() => {
                if (item.id !== project.id) launchingFocus.current = true;
                onSelect(item.id);
              }} className="items-start">
                <FolderKanban className="mt-0.5 shrink-0" />
                <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span className="truncate">{item.name}</span>
                  {hint && <span className="truncate font-mono text-[11px] text-muted-foreground" title={hint}>{hint}</span>}
                </span>
                {item.id === project.id && <Check aria-label="当前项目" className="mt-0.5 shrink-0" />}
              </DropdownMenuItem>
            );
          })}
        </DropdownMenuGroup>}
        {(onEditProject || onOpenFolder || onNewProduct) && <>
          <DropdownMenuSeparator className="shrink-0" />
          <DropdownMenuGroup aria-label="项目操作" className="shrink-0">
            {onNewProduct && <DropdownMenuItem onSelect={() => {
              launchingFocus.current = true;
              onNewProduct();
            }}><Plus />新产品</DropdownMenuItem>}
            {onEditProject && <DropdownMenuItem onSelect={() => {
              if (!infoTrigger.current) return;
              launchingFocus.current = true;
              onEditProject(infoTrigger.current);
            }}><PencilLine />项目信息</DropdownMenuItem>}
            {onOpenFolder && <DropdownMenuItem onSelect={onOpenFolder}><FolderOpen />打开文件夹</DropdownMenuItem>}
          </DropdownMenuGroup>
        </>}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

export function WorkbenchToolbar({
  project, projects, revisions, badge, panelOpen, onTogglePanel, toggleRef,
  progress, progressVisible, onOpenProgress, settingsActive, onSettings, onOperation, onRevision,
  onSelectProject, onProjectSwitcherMount, onOpenFolder, onEditProject, onNewProduct,
  sidebarOpen, onToggleSidebar, overviews, currentConversationId, onOpenConversation, onNewConversation,
  onOpenSettingsSection, onOpenShortcuts,
}: {
  project?: Project;
  projects?: readonly Project[];
  revisions?: readonly Revision[];
  badge?: ReactNode;
  panelOpen: boolean;
  onTogglePanel: () => void;
  toggleRef?: Ref<HTMLButtonElement>;
  progress?: ChatProgress;
  progressVisible: boolean;
  onOpenProgress: () => void;
  settingsActive: boolean;
  onSettings: () => void;
  onOperation: (id: string) => void;
  onRevision: (number: number) => void;
  onSelectProject: (id: string) => void;
  onProjectSwitcherMount?: ProjectSwitcherMounted;
  onOpenFolder?: () => void;
  onEditProject?: (invoker: HTMLButtonElement) => void;
  onNewProduct?: () => void;
  sidebarOpen?: boolean;
  onToggleSidebar?: () => void;
  overviews?: readonly ConversationOverview[];
  currentConversationId?: string;
  onOpenConversation?: (overview: ConversationOverview) => void;
  onNewConversation?: () => void;
  onOpenSettingsSection?: (sectionId: string) => void;
  onOpenShortcuts?: () => void;
}) {
  const tasks = progress?.tasks ?? [];
  const counted = tasks.filter((task) => task.state.kind !== "cancelled");
  const done = counted.filter((task) => task.state.kind === "done").length;
  const stuck = tasks.filter((task) => task.state.kind === "blocked").length;
  const asking = tasks.filter((task) => task.state.kind === "awaitingAnswer").length;
  const otherActive = (overviews ?? []).filter((item) =>
    item.conversation.id !== currentConversationId && (item.running || item.pendingQuestions > 0));
  const { theme, setTheme } = useThemePreference();
  const themeLabel = theme === "light" ? "浅色" : theme === "dark" ? "深色" : "跟随系统";
  const nextTheme: ThemeMode = theme === "light" ? "dark" : theme === "dark" ? "system" : "light";
  const ThemeIcon = theme === "light" ? Sun : theme === "dark" ? Moon : Monitor;
  return (
    <header className="flex h-11 min-w-0 shrink-0 items-center gap-1.5 border-b border-border bg-background px-2.5 sm:gap-2 sm:px-3">
      {onToggleSidebar && (
        <Tooltip>
          <TooltipTrigger asChild>
            <Button type="button" variant="ghost" size="icon-sm" aria-label={sidebarOpen ? "收起侧栏" : "展开侧栏"}
              aria-pressed={sidebarOpen} onClick={onToggleSidebar}>
              {sidebarOpen ? <PanelLeftClose /> : <PanelLeftOpen />}
            </Button>
          </TooltipTrigger>
          <TooltipContent>切换侧栏 <Kbd>Ctrl B</Kbd></TooltipContent>
        </Tooltip>
      )}
      <div className="flex min-w-0 flex-1 items-center gap-2 overflow-hidden">
        <BrandMark className="size-6 shrink-0 rounded-md [&_svg]:size-3.5" />
        <span className={project || onOpenFolder ? "hidden whitespace-nowrap text-[13px] font-semibold tracking-[-0.01em] sm:inline" : "truncate text-[13px] font-semibold tracking-[-0.01em]"}>SOP Studio</span>
        {!project && onOpenFolder && <Button size="sm" variant="outline" onClick={onOpenFolder} aria-label="打开项目文件夹">
          <FolderOpen data-icon="inline-start" />打开文件夹
        </Button>}
        {project && <>
          <Separator orientation="vertical" className="h-4!" />
          <ProjectSwitcher project={project} projects={projects} onSelect={onSelectProject} onMount={onProjectSwitcherMount}
            onOpenFolder={onOpenFolder} onEditProject={onEditProject} onNewProduct={onNewProduct} />
        </>}
        {badge && <span className="hidden shrink-0 sm:inline-flex">{badge}</span>}
      </div>
      <div className="flex shrink-0 items-center gap-0.5 sm:gap-1">
        {tasks.length > 0 && !progressVisible && (
          <Tooltip>
            <TooltipTrigger asChild>
              <Button type="button" variant="ghost" size="sm"
                aria-label={`查看进度：任务 ${done}/${counted.length}${stuck ? `，受阻 ${stuck}` : ""}${asking ? `，待答复 ${asking}` : ""}`}
                onClick={onOpenProgress} className="h-7 gap-1.5 px-2 text-xs text-muted-foreground hover:text-foreground">
                <ListChecks aria-hidden="true" className="size-3.5" />
                <span className="hidden sm:inline">{`任务 ${done}/${counted.length}`}</span>
                <span className="tabular-nums sm:hidden">{`${done}/${counted.length}`}</span>
                {stuck > 0 && <span className="text-destructive">{stuck}</span>}
                {asking > 0 && <span className="text-warning">{asking}</span>}
              </Button>
            </TooltipTrigger>
            <TooltipContent>查看进度</TooltipContent>
          </Tooltip>
        )}
        {tasks.length === 0 && !progressVisible && otherActive.length > 0 && (
          <Tooltip>
            <TooltipTrigger asChild>
              <Button type="button" variant="ghost" size="sm" aria-label={`其他对话有活动：${otherActive.length}`}
                onClick={onOpenProgress} className="h-7 gap-1.5 px-2 text-xs text-muted-foreground hover:text-foreground">
                <ListChecks aria-hidden="true" className="size-3.5" />
                <span className="tabular-nums">{otherActive.length}</span>
              </Button>
            </TooltipTrigger>
            <TooltipContent>其他对话有活动</TooltipContent>
          </Tooltip>
        )}
        <ProjectSearch project={project} projects={projects} revisions={revisions} overviews={overviews}
          currentConversationId={currentConversationId} onOperation={onOperation} onRevision={onRevision}
          onSelectProject={onSelectProject} onOpenConversation={onOpenConversation}
          onNewConversation={onNewConversation} onOpenFolder={onOpenFolder}
          onOpenSettingsSection={onOpenSettingsSection} onToggleSidebar={onToggleSidebar}
          onTogglePanel={onTogglePanel} onOpenShortcuts={onOpenShortcuts} />
        <Tooltip>
          <TooltipTrigger asChild>
            <Button type="button" variant="ghost" size="icon-sm" aria-label="切换主题" onClick={() => setTheme(nextTheme)}>
              <ThemeIcon />
            </Button>
          </TooltipTrigger>
          <TooltipContent>{themeLabel}</TooltipContent>
        </Tooltip>
        <Tooltip>
          <TooltipTrigger asChild>
            <Button variant="ghost" size="icon-sm" aria-label="模型与设置" aria-pressed={settingsActive} onClick={onSettings}
              className="aria-pressed:bg-primary-soft aria-pressed:text-primary"><Settings /></Button>
          </TooltipTrigger>
          <TooltipContent>模型与设置</TooltipContent>
        </Tooltip>
        <Tooltip>
          <TooltipTrigger asChild>
            <Button ref={toggleRef} type="button" variant="ghost" size="icon-sm"
              aria-label={panelOpen ? "收起右侧面板" : "展开右侧面板"} aria-expanded={panelOpen} aria-controls="workspace-panel"
              onClick={onTogglePanel}>
              {panelOpen ? <PanelRightClose /> : <PanelRightOpen />}
            </Button>
          </TooltipTrigger>
          <TooltipContent>{panelOpen ? "收起右侧面板" : "展开右侧面板"}</TooltipContent>
        </Tooltip>
      </div>
    </header>
  );
}
