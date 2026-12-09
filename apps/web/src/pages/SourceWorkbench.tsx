import { FolderOpen, RotateCcw, Upload } from "lucide-react";
import { useCallback, useRef, useState, type DragEvent, type ReactNode } from "react";
import { WorkbenchSection, WorkbenchState, WorkbenchStatus } from "@/components/workbench";
import { Button } from "@/components/ui/button";
import { Separator } from "@/components/ui/separator";
import { Skeleton } from "@/components/ui/skeleton";
import { Spinner } from "@/components/ui/spinner";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
import type { FolderState } from "../model/FolderState";
import type { Project } from "../model/Project";
import type { ReferenceImportDecision } from "../model/ReferenceImportDecision";
import type { FolderView } from "../shell/useFolder";
import { SourceInventory } from "./SourceInventory";
import { SourceReferenceReview, type ReferencePanelMode } from "./SourceReferenceReview";
import { SourceUploadQueue } from "./SourceUploadQueue";

function FolderStatus({ state }: { state: FolderState }) {
  if (state.missing) return <WorkbenchStatus tone="warning">文件夹不在原位置</WorkbenchStatus>;
  const status = state.import;
  if (status.kind === "running") return <WorkbenchStatus tone="info">正在导入</WorkbenchStatus>;
  if (status.kind === "failed") return <WorkbenchStatus tone="danger">导入失败</WorkbenchStatus>;
  if (status.kind === "imported") return status.changed.length
    ? <WorkbenchStatus tone="warning">原件有改动</WorkbenchStatus>
    : <WorkbenchStatus tone="success">已导入</WorkbenchStatus>;
  return <WorkbenchStatus tone={state.truncated ? "warning" : "neutral"}>等待导入</WorkbenchStatus>;
}

function FolderFeedback({ folder, locked, managedFailure }: {
  folder: FolderView; locked: boolean; managedFailure?: boolean;
}) {
  const state = folder.state;
  const status = state?.import;
  const available = state && !state.missing;
  const failed = status?.kind === "failed" && !managedFailure && !folder.error && !state?.truncated;
  if (!folder.error && !folder.actionError && !folder.scanning && !failed &&
    !(available && (state.truncated || status?.kind === "running" ||
        (folder.busy && !folder.intake.pending) || (status?.kind === "imported" && status.changed.length > 0)))) return null;
  return (
    <>
      <Separator />
      <div className="flex flex-col gap-2 px-4 py-2.5 text-sm">
        {folder.error && <div className="flex flex-wrap items-center justify-between gap-2">
          <p role="alert" className="min-w-0 wrap-anywhere text-destructive">读取项目文件失败：{folder.error}</p>
          <Button variant="outline" size="sm" onClick={folder.reload} disabled={folder.scanning}>重新读取</Button>
        </div>}
        {folder.actionError && <p role="alert" className="min-w-0 wrap-anywhere text-destructive">{folder.actionError}</p>}
        {folder.scanning && <p role="status" className="flex items-center gap-2 text-muted-foreground"><Spinner aria-hidden="true" />正在扫描项目文件</p>}
        {available && state.truncated && <p role="status" className="text-warning">项目文件未列全，暂停导入</p>}
        {available && folder.busy && !folder.intake.pending && (
          <p role="status" className="flex items-center gap-2 text-muted-foreground"><Spinner aria-hidden="true" />正在处理文件</p>
        )}
        {available && status?.kind === "running" && (
          <p role="status" className="flex items-center gap-2 text-primary"><Spinner aria-hidden="true" />{status.stage}</p>
        )}
        {available && failed && <div className="flex flex-wrap items-center justify-between gap-2">
          <p role="alert" className="min-w-0 wrap-anywhere text-destructive">{status.reason}</p>
          <Button size="sm" variant="outline" disabled={locked} onClick={folder.importNow}>
            <RotateCcw data-icon="inline-start" />重新导入
          </Button>
        </div>}
        {available && status?.kind === "imported" && status.changed.length > 0 && (
          <div role="status" className="flex flex-wrap items-baseline gap-2 text-warning">
            <span>归档后改动或缺失</span>
            <code className="min-w-0 text-xs wrap-anywhere">{status.changed.join("、")}</code>
          </div>
        )}
      </div>
    </>
  );
}

export function SourceWorkbench({ folder, project, archived, referenceDecision, onRelocate, disabled }: {
  folder?: FolderView; project?: Pick<Project, "id" | "folder">; archived: boolean; referenceDecision?: ReferenceImportDecision; onRelocate: () => void; disabled: boolean;
}) {
  const picker = useRef<HTMLInputElement>(null);
  const addButton = useRef<HTMLButtonElement>(null);
  const focusPicker = useCallback(() => addButton.current?.focus(), []);
  const [dragging, setDragging] = useState(false);
  const state = folder?.state;
  const available = Boolean(state && !state.missing);
  const reviewScope = state && project?.folder && state.projectId === project.id && state.folder === project.folder
    ? project.id : undefined;
  const locked = disabled || !available || Boolean(folder?.busy || folder?.scanning) || state?.import.kind === "running";

  function dragOver(event: DragEvent<HTMLElement>) {
    if (!event.dataTransfer.types.includes("Files")) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = locked ? "none" : "copy";
    setDragging(!locked);
  }
  function dragLeave(event: DragEvent<HTMLElement>) {
    if (!(event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget))) setDragging(false);
  }
  function drop(event: DragEvent<HTMLElement>) {
    if (!event.dataTransfer.files.length) return;
    event.preventDefault();
    setDragging(false);
    if (!locked) folder?.intake.add([...event.dataTransfer.files]);
  }

  function section(mode: ReferencePanelMode = "idle", reference?: ReactNode) {
    return (
      <WorkbenchSection title="受控原件" className="overflow-hidden" bodyClassName="-mx-4 -mb-4"
        meta={mode === "review" ? <WorkbenchStatus tone="warning">待核对原件</WorkbenchStatus>
          : mode === "checking" ? <WorkbenchStatus tone="info">核对状态读取中</WorkbenchStatus>
            : mode === "unavailable" ? <WorkbenchStatus tone="warning">核对状态未确认</WorkbenchStatus>
              : folder?.error ? <WorkbenchStatus tone="warning">状态未核验</WorkbenchStatus>
            : state ? <FolderStatus state={state} /> : !folder && archived ? <WorkbenchStatus tone="success">已归档</WorkbenchStatus> : undefined}
        actions={available && folder ? (
          <>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button size="icon-sm" variant="ghost" aria-label="重新扫描项目文件"
                  onClick={folder.reload} disabled={locked}><RotateCcw /></Button>
              </TooltipTrigger>
              <TooltipContent>重新扫描项目文件</TooltipContent>
            </Tooltip>
            <Button ref={addButton} size="sm" variant="outline" className="aria-disabled:opacity-50" aria-disabled={locked}
              onClick={() => { if (!locked) picker.current?.click(); }}>
              <Upload data-icon="inline-start" />添加原件
            </Button>
            <input ref={picker} type="file" multiple hidden aria-label="添加受控原件" onChange={(event) => {
              const files = [...(event.currentTarget.files ?? [])];
              event.currentTarget.value = "";
              if (!locked && files.length) folder.intake.add(files);
            }} />
          </>
        ) : !folder || state?.missing ? (
          <Button size="sm" variant="outline" disabled={disabled} onClick={onRelocate}>
            <FolderOpen data-icon="inline-start" />{state?.missing ? "重新定位" : "绑定文件夹"}
          </Button>
        ) : undefined}>
        {folder && !state && !folder.error && (
          <div role="status" className="flex flex-col gap-2 px-4 pb-4 text-xs text-muted-foreground">
            <span>读取项目文件</span>
            <div aria-hidden="true" className="grid gap-2 @min-[46rem]/canvas:grid-cols-3">
              {[0, 1, 2].map((item) => <Skeleton key={item} className="h-9 motion-reduce:animate-none" />)}
            </div>
          </div>
        )}
        {!folder && <WorkbenchState kind="empty" title="未绑定项目文件夹" />}
        {reference}
        {available && state && folder ? (
          <SourceInventory state={state} folder={folder} locked={locked} referenceDecision={referenceDecision} beforeFiles={
            <>
              <FolderFeedback folder={folder} locked={locked} managedFailure={mode !== "idle"} />
              <SourceUploadQueue intake={folder.intake} locked={locked} focusPicker={focusPicker} />
            </>
          } />
        ) : folder ? <FolderFeedback folder={folder} locked={locked} /> : null}
      </WorkbenchSection>
    );
  }

  return (
    <div onDragOver={dragOver} onDragLeave={dragLeave} onDrop={drop}
      className={cn(dragging && !locked && "rounded-lg outline-2 outline-primary")}>
      {project?.folder && folder ? (
        <SourceReferenceReview key={JSON.stringify([project.id, project.folder])}
          projectId={project.id}
          snapshot={reviewScope && available && state?.import.kind === "failed" && !state.truncated && !folder.error ? state : undefined}
          locked={locked} approve={folder.omitReference} reScan={folder.reload} renderPanel={section} />
      ) : section()}
    </div>
  );
}
