import { FolderOpen, RotateCcw, Upload } from "lucide-react";
import { useCallback, useLayoutEffect, useRef, useState, type DragEvent, type ReactNode } from "react";
import { WorkbenchSection, WorkbenchState, WorkbenchStatus } from "@/components/workbench";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
import type { IngestRecord } from "../model/IngestRecord";
import type { Project } from "../model/Project";
import type { ReferenceImportDecision } from "../model/ReferenceImportDecision";
import type { FolderView } from "../shell/useFolder";
import { BomReview } from "./BomReview";
import { FolderFeedback, FolderStatus, type RequestSourceAction } from "./SourceImportFeedback";
import { SourceInventory } from "./SourceInventory";
import { SourceReferenceReview, type ReferencePanelMode } from "./SourceReferenceReview";
import { SourceUploadQueue } from "./SourceUploadQueue";
import { ViewerBlocksPanel } from "./ViewerBlocksPanel";


export function SourceWorkbench({ folder, project, archived, ingest, referenceDecision, onRelocate, disabled }: {
  folder?: FolderView; project?: Pick<Project, "id" | "folder">; archived: boolean; ingest?: IngestRecord; referenceDecision?: ReferenceImportDecision; onRelocate: () => void; disabled: boolean;
}) {
  const statusRef = useRef<HTMLDivElement>(null);
  const requested = useRef<HTMLButtonElement>(null);
  const requestAction: RequestSourceAction = (event, action) => {
    if (document.activeElement === event.currentTarget) requested.current = event.currentTarget;
    action();
  };
  useLayoutEffect(() => {
    const button = requested.current;
    if (!button || button.isConnected) return;
    requested.current = null;
    if (document.activeElement === document.body) statusRef.current?.focus();
  });
  const picker = useRef<HTMLInputElement>(null);
  const addButton = useRef<HTMLButtonElement>(null);
  const focusPicker = useCallback(() => addButton.current?.focus(), []);
  const [dragging, setDragging] = useState(false);
  const state = folder?.state;
  const available = Boolean(state && !state.missing);
  const reviewScope = state && project?.folder && state.projectId === project.id && state.folder === project.folder
    ? project.id : undefined;
  const locked = disabled || !available || Boolean(folder?.busy || folder?.scanning || folder?.error) || state?.import.kind === "running";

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
        meta={<>
          {folder && (state || folder.error || mode !== "idle") ? (
            <div ref={statusRef} tabIndex={-1} className="rounded-sm focus-visible:outline-2 focus-visible:outline-ring">
              {mode === "review" ? <WorkbenchStatus tone="warning">待核对原件</WorkbenchStatus>
                : mode === "checking" ? <WorkbenchStatus tone="info">核对状态读取中</WorkbenchStatus>
                  : mode === "unavailable" ? <WorkbenchStatus tone="warning">核对状态未确认</WorkbenchStatus>
                    : <FolderStatus folder={folder} />}
            </div>
          ) : !folder && archived ? <WorkbenchStatus tone="success">已归档</WorkbenchStatus> : null}
          {available && <span className="wrap-anywhere">装配图纸、物料清单与工艺路线</span>}
        </>}
        actions={available && folder ? (
          <>
            <Button ref={addButton} size="sm" className="aria-disabled:opacity-50" aria-disabled={locked}
              onClick={() => { if (!locked) picker.current?.click(); }}>
              <Upload data-icon="inline-start" />添加原件
            </Button>
            {!folder.error && <Tooltip>
              <TooltipTrigger asChild>
                <Button size="icon-sm" variant="ghost" aria-label="重新扫描项目文件"
                  aria-disabled={locked || undefined} className="aria-disabled:opacity-50"
                  onClick={() => { if (!locked) folder.reload(); }}><RotateCcw aria-hidden="true" /></Button>
              </TooltipTrigger>
              <TooltipContent>重新扫描项目文件</TooltipContent>
            </Tooltip>}
            <input ref={picker} type="file" multiple hidden aria-label="添加受控原件" onChange={(event) => {
              const files = [...(event.currentTarget.files ?? [])];
              event.currentTarget.value = "";
              if (!locked && files.length) folder.intake.add(files);
            }} />
          </>
        ) : !folder || state?.missing ? (
          <Button size="sm" disabled={disabled} onClick={onRelocate}>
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
        {!folder && <WorkbenchState kind="empty" title="未绑定项目文件夹"
          description="绑定存放图纸、BOM 和工艺路线的目录后，即可核对项目原件。" />}
        {reference}
        {available && state && folder ? (
          <SourceInventory state={state} folder={folder} locked={locked} referenceDecision={referenceDecision}
            feedback={(reviewFiles) => <FolderFeedback folder={folder} locked={locked} allowStop={!disabled && !folder.busy}
              managedFailure={mode !== "idle"} reviewFiles={reviewFiles} requestAction={requestAction} />}
            queue={(reviewFiles) => <SourceUploadQueue intake={folder.intake} locked={locked} focusPicker={focusPicker}
              reviewFiles={() => { folder.reload(); reviewFiles(false); }} />} />
        ) : folder ? <FolderFeedback folder={folder} locked={locked} requestAction={requestAction} /> : null}
        {project && ingest && <>
          <BomReview key={project.id} projectId={project.id} ingest={ingest} disabled={disabled} />
          <ViewerBlocksPanel projectId={project.id} ingest={ingest} disabled={disabled} />
        </>}
      </WorkbenchSection>
    );
  }

  return (
    <div onDragOver={dragOver} onDragLeave={dragLeave} onDrop={drop}
      className={cn("relative rounded-lg transition-shadow", dragging && !locked && "ring-2 ring-primary ring-offset-2 ring-offset-background")}>
      {project?.folder && folder ? (
        <SourceReferenceReview key={JSON.stringify([project.id, project.folder])}
          projectId={project.id}
          snapshot={reviewScope && available && state?.import.kind === "failed" && !state.truncated && !folder.error ? state : undefined}
          locked={locked} approve={folder.omitReference} reScan={folder.reload} renderPanel={section} />
      ) : section()}
      {dragging && !locked && (
        <div aria-hidden="true" className="pointer-events-none absolute inset-0 z-20 flex items-center justify-center rounded-lg border-2 border-dashed border-primary bg-primary-soft/85 backdrop-blur-[1px]">
          <span className="inline-flex items-center gap-2 rounded-full bg-card px-4 py-2 text-sm font-medium text-primary shadow-sm ring-1 ring-primary/30">
            <Upload className="size-4" />松开以加入待上传批次
          </span>
        </div>
      )}
    </div>
  );
}
