import { FileSpreadsheet, FolderTree, Globe, ListChecks } from "lucide-react";
import type { ReactNode } from "react";
import { WorkbenchState } from "@/components/workbench";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import type { ChatProgress } from "../chat/Ledger";
import { Ledger } from "../chat/Ledger";
import type { Route } from "../lib/route";
import type { FolderState } from "../model/FolderState";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";
import { WorkspaceBrowser } from "./WorkspaceBrowser";
import { WorkspaceFiles } from "./WorkspaceFiles";

export type WorkspaceTab = "files" | "browser" | "canvas" | "progress";

const trigger = "h-11 flex-none gap-1.5 rounded-none px-0.5 text-[13px] data-active:text-foreground after:inset-x-0 after:bottom-0 after:h-[1.5px] after:bg-foreground";

export function WorkspacePanel({ tab, onTabChange, project, folder, folderStatusUnknown, revisions, progress, onNavigate, canvas, files }: {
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
}) {
  const tasks = progress?.tasks ?? [];
  const counted = tasks.filter((task) => task.state.kind !== "cancelled");
  const done = counted.filter((task) => task.state.kind === "done").length;
  return (
    <aside id="workspace-panel" aria-label="右侧面板" className="flex h-full min-h-0 min-w-0 flex-col bg-background">
      <Tabs value={tab} onValueChange={onTabChange} activationMode="manual"
        className="flex h-full min-h-0 flex-col gap-0 bg-background">
        <header className="flex h-11 min-w-0 shrink-0 items-center border-b border-border bg-background px-2 sm:px-3">
          <TabsList variant="line" aria-label="右侧面板内容" className="h-11 min-w-0 max-w-full justify-start gap-4 overflow-x-auto overflow-y-hidden px-0 [scrollbar-width:none]">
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
          {progress && tasks.length > 0 ? (
            <Ledger defaultOpen variant="panel" tasks={progress.tasks} cid={progress.cid} connected={progress.connected}
              run={progress.run} onNavigate={onNavigate} />
          ) : (
            <div className="p-4"><WorkbenchState kind="empty" title="没有任务" /></div>
          )}
        </TabsContent>
      </Tabs>
    </aside>
  );
}
