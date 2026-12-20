import { FileSpreadsheet, FolderTree, Globe, ListChecks } from "lucide-react";
import type { ReactNode } from "react";
import { WorkbenchState, WorkbenchStatus } from "@/components/workbench";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import type { ChatProgress } from "../chat/Ledger";
import { Ledger } from "../chat/Ledger";
import type { ConversationOverview } from "../lib/chat";
import type { Route } from "../lib/route";
import type { FolderState } from "../model/FolderState";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";
import { WorkspaceBrowser } from "./WorkspaceBrowser";
import { WorkspaceFiles } from "./WorkspaceFiles";

export type WorkspaceTab = "files" | "browser" | "canvas" | "progress";

const trigger = "h-9 flex-none gap-1.5 rounded-none px-0.5 text-[13px] data-active:text-foreground after:inset-x-0 after:bottom-0 after:h-[1.5px] after:bg-foreground";

export function WorkspacePanel({ tab, onTabChange, project, folder, folderStatusUnknown, revisions, progress, onNavigate, canvas, files,
  overviews = [], currentConversationId, onOpenConversation }: {
  tab: string;
  onTabChange: (tab: string) => void;
  project?: Project;
  folder?: FolderState;
  folderStatusUnknown?: boolean;
  revisions?: readonly Revision[];
  progress?: ChatProgress;
  onNavigate: (route: Route) => void;
  canvas: ReactNode;
  files: ReactNode;
  overviews?: readonly ConversationOverview[];
  currentConversationId?: string;
  onOpenConversation?: (overview: ConversationOverview) => void;
}) {
  const tasks = progress?.tasks ?? [];
  const counted = tasks.filter((task) => task.state.kind !== "cancelled");
  const done = counted.filter((task) => task.state.kind === "done").length;
  const activeOverviews = overviews.filter((item) =>
    item.running || item.runningSubAgents > 0 || item.pendingQuestions > 0 || item.tasksActive > 0
      || item.tasksBlocked > 0 || item.tasksAwaitingAnswer > 0 || item.activeTasks.length > 0);
  return (
    <aside id="workspace-panel" aria-label="右侧面板" className="flex h-full min-h-0 min-w-0 flex-col bg-background">
      <Tabs value={tab} onValueChange={onTabChange} activationMode="manual"
        className="flex h-full min-h-0 flex-col gap-0 bg-background">
        <header className="flex h-9 min-w-0 shrink-0 select-none items-center border-b border-border bg-sidebar/75 px-2 sm:px-3">
          <TabsList variant="line" aria-label="右侧面板内容" className="h-9 min-w-0 max-w-full justify-start gap-4 overflow-x-auto overflow-y-hidden px-0 [scrollbar-width:none]">
            <TabsTrigger value="files" className={trigger}>
              <FolderTree aria-hidden="true" className="size-3.5" />文件
            </TabsTrigger>
            <TabsTrigger value="browser" className={trigger}>
              <Globe aria-hidden="true" className="size-3.5" />浏览器
            </TabsTrigger>
            <TabsTrigger value="canvas" className={trigger}>
              <FileSpreadsheet aria-hidden="true" className="size-3.5" />画布
            </TabsTrigger>
            <TabsTrigger value="progress" className={trigger}>
              <ListChecks aria-hidden="true" className="size-3.5" />进度
              {tasks.length > 0 && (
                <span aria-hidden="true" className="text-[11px] font-normal text-muted-foreground tabular-nums">{`${done}/${counted.length}`}</span>
              )}
            </TabsTrigger>
          </TabsList>
        </header>
        <TabsContent value="files" className="min-h-0 flex-1 overflow-y-auto">
          <WorkspaceFiles project={project} folder={folder} folderStatusUnknown={folderStatusUnknown}
            revisions={revisions} onNavigate={onNavigate} preview={files} />
        </TabsContent>
        <TabsContent value="browser" forceMount hidden={tab !== "browser"} className="min-h-0 flex-1 overflow-hidden">
          <WorkspaceBrowser />
        </TabsContent>
        <TabsContent value="canvas" forceMount hidden={tab !== "canvas"} className="min-h-0 flex-1 overflow-hidden">
          {canvas}
        </TabsContent>
        <TabsContent value="progress" className="min-h-0 flex-1 overflow-y-auto">
          {progress && tasks.length > 0 && (
            <Ledger defaultOpen variant="panel" tasks={progress.tasks} cid={progress.cid} connected={progress.connected}
              run={progress.run} onNavigate={onNavigate} />
          )}
          {activeOverviews.length > 0 && (
            <section aria-label="全局任务" className="border-t border-border/60 p-2 first:border-t-0">
              <div className="flex items-center gap-2 px-2 py-1">
                <h3 className="min-w-0 flex-1 text-[11px] font-medium tracking-wide text-muted-foreground">任务中心</h3>
                <span className="text-[11px] text-muted-foreground tabular-nums">{activeOverviews.length}</span>
              </div>
              <ul className="flex flex-col gap-1.5">
                {activeOverviews.map((item) => {
                  const conversation = item.conversation;
                  const current = conversation.id === currentConversationId;
                  return (
                    <li key={conversation.id} className="rounded-md border border-border/60 bg-card px-2.5 py-2">
                      <button type="button" aria-current={current ? "true" : undefined}
                        className="flex min-w-0 w-full items-center gap-2 rounded-sm text-left text-xs outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/40"
                        onClick={() => onOpenConversation?.(item)}>
                        <span className="min-w-0 flex-1 truncate font-medium">{conversation.title}</span>
                        {item.tasksTotal > 0 && (
                          <span className="shrink-0 text-[11px] text-muted-foreground tabular-nums">{`${item.tasksDone}/${item.tasksTotal}`}</span>
                        )}
                      </button>
                      <div className="mt-1 flex flex-wrap items-center gap-1.5">
                        {item.running && <WorkbenchStatus tone="info">执行中</WorkbenchStatus>}
                        {item.runningSubAgents > 0 && <WorkbenchStatus tone="info">{`子 Agent ${item.runningSubAgents}`}</WorkbenchStatus>}
                        {item.pendingQuestions > 0 && <WorkbenchStatus tone="warning">{`待回答 ${item.pendingQuestions}`}</WorkbenchStatus>}
                        {item.tasksBlocked > 0 && <WorkbenchStatus tone="warning">{`受阻 ${item.tasksBlocked}`}</WorkbenchStatus>}
                        {item.tasksAwaitingAnswer > 0 && item.pendingQuestions === 0 && <WorkbenchStatus tone="warning">{`待答复 ${item.tasksAwaitingAnswer}`}</WorkbenchStatus>}
                      </div>
                      {item.activeTasks.length > 0 && (
                        <ul className="mt-1 flex flex-col gap-0.5 pl-1">
                          {item.activeTasks.map((task) => (
                            <li key={task.id} className="truncate text-[11px] text-muted-foreground">{task.title}</li>
                          ))}
                        </ul>
                      )}
                    </li>
                  );
                })}
              </ul>
            </section>
          )}
          {!(progress && tasks.length > 0) && activeOverviews.length === 0 && (
            <div className="p-4"><WorkbenchState kind="empty" title="没有任务" /></div>
          )}
        </TabsContent>
      </Tabs>
    </aside>
  );
}
