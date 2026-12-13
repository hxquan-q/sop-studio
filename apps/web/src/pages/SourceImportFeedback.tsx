import { useLayoutEffect, useRef, useState, type MouseEvent } from "react";
import { ChevronDown, CircleAlert, FileWarning, Inbox, RotateCcw, ScanSearch, Square } from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Separator } from "@/components/ui/separator";
import { Spinner } from "@/components/ui/spinner";
import { WorkbenchStatus } from "@/components/workbench";
import { ApiError, errorText } from "@/lib/api";
import { cancelImport } from "@/lib/chat";
import { importWasCancelled, isOutput, roleLabels, waitingSourceStatus } from "@/lib/folder";
import type { FolderView } from "../shell/useFolder";
import { ImportObservation } from "./ImportObservation";


export function FolderStatus({ folder }: { folder: Pick<FolderView, "state" | "error"> }) {
  const { state, error } = folder;
  if (error && state?.import.kind !== "running") return <WorkbenchStatus tone="warning">状态未核验</WorkbenchStatus>;
  if (!state) return;
  if (state.missing) return <WorkbenchStatus tone="warning">文件夹不在原位置</WorkbenchStatus>;
  if (state.truncated) return <WorkbenchStatus tone="warning">扫描未列全</WorkbenchStatus>;
  const status = state.import;
  if (status.kind === "running") return error ? <WorkbenchStatus tone="warning">导入状态待核验</WorkbenchStatus>
    : <WorkbenchStatus tone="info">正在导入</WorkbenchStatus>;
  if (importWasCancelled(status)) return <WorkbenchStatus>导入已取消</WorkbenchStatus>;
  if (status.kind === "failed") return <WorkbenchStatus tone="danger">导入失败</WorkbenchStatus>;
  if (status.kind === "imported") return status.changed.length
    ? <WorkbenchStatus tone="warning">原件有改动</WorkbenchStatus>
    : <WorkbenchStatus tone="success">已导入</WorkbenchStatus>;
  switch (waitingSourceStatus(status)) {
    case "review": return <WorkbenchStatus tone="warning">先核对原件</WorkbenchStatus>;
    case "missing": return <WorkbenchStatus tone="warning">缺少原件 · {status.missing.length} 项</WorkbenchStatus>;
    case "pending": return <WorkbenchStatus>原件已识别 · 尚未导入</WorkbenchStatus>;
  }
}

export type ReviewSourceFiles = (attentionOnly: boolean) => void;
export type RequestSourceAction = (
  event: MouseEvent<HTMLButtonElement>, action: () => void,
) => void;

function StopImport({ jobId, disabled, reload, requestAction }: {
  jobId: string;
  disabled: boolean;
  reload: () => void;
  requestAction: RequestSourceAction;
}) {
  const alive = useRef(false);
  useLayoutEffect(() => {
    alive.current = true;
    return () => { alive.current = false; };
  }, []);
  const sent = useRef(false);
  const [phase, setPhase] = useState<"idle" | "pending" | "sent">("idle");
  const [error, setError] = useState("");

  async function stop() {
    if (sent.current || disabled) return;
    sent.current = true;
    setError("");
    setPhase("pending");
    try {
      await cancelImport(jobId);
      if (!alive.current) return;
      setPhase("sent");
      reload();
    } catch (cause) {
      if (!alive.current) return;
      sent.current = false;
      setPhase("idle");
      setError(errorText(cause));
      if (cause instanceof ApiError && cause.status === 409) reload();
    }
  }

  return (
    <div className="flex flex-wrap items-center gap-2">
      <Button type="button" variant="outline" size="sm" aria-disabled={disabled || phase !== "idle"}
        className="aria-disabled:opacity-50"
        onClick={(event) => {
          if (!disabled && !sent.current) requestAction(event, () => void stop());
        }}>
        {phase !== "idle"
          ? <Spinner aria-hidden="true" data-icon="inline-start" />
          : <Square aria-hidden="true" data-icon="inline-start" />}
        {phase === "pending" ? "正在停止…" : phase === "sent" ? "正在核对停止结果…" : "停止导入"}
      </Button>
      {error && <p role="alert" className="min-w-0 wrap-anywhere text-sm text-destructive">{error}</p>}
    </div>
  );
}

export function FolderFeedback({ folder, locked, allowStop, managedFailure, reviewFiles, requestAction }: {
  folder: FolderView;
  locked: boolean;
  allowStop?: boolean;
  managedFailure?: boolean;
  reviewFiles?: ReviewSourceFiles;
  requestAction: RequestSourceAction;
}) {
  const { state, error, actionError, scanning, busy, intake } = folder;
  const status = state?.import;
  const available = state && !state.missing;
  const running = status?.kind === "running";
  const cancelled = importWasCancelled(status);
  const longReadError = error.length > 180 || /[\r\n]/.test(error);
  const importing = busy && !intake.pending;
  const blocked = available && status?.kind === "waiting" &&
    (status.duplicated.length > 0 || status.ambiguous.length > 0);
  const checkedWaiting = available && status?.kind === "waiting" && !state.truncated && !blocked;
  const hasInputs = state?.files.some((file) => !isOutput(state, file));
  const emptyInputs = checkedWaiting && !hasInputs;
  const missingGeometry = checkedWaiting && hasInputs && status.missing.includes("step");
  const changed = available && status?.kind === "imported" ? status.changed : [];
  const showImportFailure = available && status?.kind === "failed" && !state.truncated && !importing && !managedFailure;
  const showScan = available && state.truncated && !running;
  if (!error && !actionError && !scanning && !running && !showImportFailure &&
      !showScan && !blocked && !changed.length && !importing && !emptyInputs && !missingGeometry) return null;
  return (
    <>
      <Separator />
      <div className="flex flex-col gap-2 px-4 py-3">
        {error ? (
          <div key="read-error" className="flex flex-col gap-2">
            <Alert variant="destructive">
              <CircleAlert aria-hidden="true" />
              <AlertTitle>{running ? "暂时读不到导入状态" : "读取项目文件失败"}</AlertTitle>
              <AlertDescription className="min-w-0 wrap-anywhere">
                {longReadError ? "可以先重新查询，再按需查看完整原因。" : error}
              </AlertDescription>
            </Alert>
            <div className="flex flex-wrap gap-2">
              <Button variant="outline" size="sm" aria-disabled={scanning} className="aria-disabled:opacity-50"
                onClick={(event) => { if (!scanning) requestAction(event, folder.reload); }}>
                {scanning ? <Spinner aria-hidden="true" data-icon="inline-start" /> : <RotateCcw data-icon="inline-start" />}
                {scanning ? "正在查询…" : running ? "继续查询" : "重新读取"}
              </Button>
              {available && <span className="self-center text-xs text-muted-foreground">下方为上次读取的文件</span>}
            </div>
            {longReadError && <Collapsible className="group/read-error min-w-0">
              <CollapsibleTrigger asChild>
                <Button type="button" variant="ghost" size="sm" className="max-w-full justify-start px-2">
                  <ChevronDown data-icon="inline-start" className="group-data-[state=open]/read-error:rotate-180" />
                  查看错误详情
                </Button>
              </CollapsibleTrigger>
              <CollapsibleContent>
                <p className="mt-1 min-w-0 rounded-md bg-muted px-3 py-2 text-xs whitespace-pre-wrap wrap-anywhere">{error}</p>
              </CollapsibleContent>
            </Collapsible>}
            {running && available && <ImportObservation status={status} stale />}
          </div>
        ) : scanning ? (
          <p role="status" className="flex items-center gap-2 text-sm text-muted-foreground"><Spinner aria-hidden="true" />正在扫描项目文件</p>
        ) : running ? (
          <ImportObservation status={status} stale={false} />
        ) : importing ? (
          <p role="status" className="flex items-start gap-2 text-sm text-primary">
            <Spinner aria-hidden="true" className="mt-0.5 shrink-0" />
            <span className="min-w-0 wrap-anywhere">正在处理文件…</span>
          </p>
        ) : showScan ? (
          <Alert role="status">
            <FileWarning aria-hidden="true" className="text-warning" />
            <AlertTitle>项目文件未列全，暂停导入</AlertTitle>
            <AlertDescription>核对目录权限、层级和文件数量</AlertDescription>
          </Alert>
        ) : showImportFailure ? (
          <div key="import-failure" className="flex min-w-0 flex-col gap-2 @min-[46rem]/canvas:flex-row @min-[46rem]/canvas:items-center">
            <Alert variant={cancelled ? "default" : "destructive"} role={cancelled ? "status" : "alert"} className="min-w-0 flex-1">
              {cancelled ? <Square aria-hidden="true" /> : <CircleAlert aria-hidden="true" />}
              <AlertTitle>原件未归档</AlertTitle>
              <AlertDescription className="min-w-0 wrap-anywhere">
                {cancelled ? "原件仍在当前目录，可重新导入。" : status.reason}
              </AlertDescription>
            </Alert>
            <div className="shrink-0">
              <Button size="sm" variant="outline" aria-disabled={locked} className="aria-disabled:opacity-50"
                onClick={(event) => { if (!locked) requestAction(event, folder.importNow); }}>
                <RotateCcw data-icon="inline-start" />重新导入
              </Button>
            </div>
          </div>
        ) : blocked ? (
          <div className="flex flex-col gap-2">
            <Alert role="status">
              <FileWarning aria-hidden="true" className="text-warning" />
              <AlertTitle>先核对原件用途</AlertTitle>
              <AlertDescription className="min-w-0 wrap-anywhere">
                {status.duplicated.length > 0 && <span>多份原件：{status.duplicated.map((role) => roleLabels[role]).join("、")}</span>}
                {status.ambiguous.length > 0 && <span>{status.ambiguous.length} 份文件用途不明确</span>}
              </AlertDescription>
            </Alert>
            {reviewFiles && <div><Button size="sm" variant="outline" onClick={() => reviewFiles(true)}>
              <ScanSearch data-icon="inline-start" />核对待处理文件
            </Button></div>}
          </div>
        ) : emptyInputs ? (
          <Alert role="status">
            <Inbox aria-hidden="true" />
            <AlertTitle>还没有导入原件</AlertTitle>
            <AlertDescription>添加 STEP 图纸或实例清单，再补齐生产 BOM 和工艺路线。</AlertDescription>
          </Alert>
        ) : missingGeometry ? (
          <div className="flex flex-col gap-2">
            <Alert role="status">
              <FileWarning aria-hidden="true" className="text-warning" />
              <AlertTitle>还没识别到装配图纸</AlertTitle>
              <AlertDescription>需要 STEP 图纸或 SolidCraft 实例清单。可以核对目录现有文件，或添加正确格式的原件。</AlertDescription>
            </Alert>
            {reviewFiles && <div><Button size="sm" variant="outline" onClick={() => reviewFiles(false)}>
              <ScanSearch data-icon="inline-start" />查看现有文件
            </Button></div>}
          </div>
        ) : changed.length > 0 ? (
          <Alert role="status">
            <FileWarning aria-hidden="true" className="text-warning" />
            <AlertTitle>归档后改动或缺失 · {changed.length} 份</AlertTitle>
            <AlertDescription><code className="min-w-0 text-xs wrap-anywhere">{changed.join("、")}</code></AlertDescription>
          </Alert>
        ) : null}
        {running && available && (
          <StopImport key={status.jobId} jobId={status.jobId}
            disabled={!allowStop || Boolean(error)} reload={folder.reload} requestAction={requestAction} />
        )}
        {actionError && <Alert variant="destructive">
          <CircleAlert aria-hidden="true" />
          <AlertTitle>文件操作未完成</AlertTitle>
          <AlertDescription className="min-w-0 wrap-anywhere">{actionError}</AlertDescription>
        </Alert>}
      </div>
    </>
  );
}
