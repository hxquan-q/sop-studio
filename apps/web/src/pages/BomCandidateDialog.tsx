import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { Box, ScanSearch } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogTitle, DialogTrigger } from "@/components/ui/dialog";
import { Spinner } from "@/components/ui/spinner";
import { WorkbenchStatus } from "@/components/workbench";
import { errorText, projectFileUrl } from "@/lib/api";
import { instanceBounds } from "@/lib/viewer";
import type { BomLineReview } from "@/model/BomLineReview";
import type { CadCandidateBounds } from "@/model/CadCandidateBounds";
import { useViewerStatus } from "./operation/useViewerStatus";

const CadBoundsScene = lazy(() => import("./operation/ModelViewer").then(({ CadBoundsScene }) => ({ default: CadBoundsScene })));

type Props = { projectId: string; stepSha256: string; row: BomLineReview };
type Located = { occurrence: string; bounds?: CadCandidateBounds; error?: string };

/** 在整机模型里看一行 BOM 的候选或已认定的实例，只看不裁定。 */
export function BomCandidateDialog(props: Props) {
  const [open, setOpen] = useState(false);
  return <Dialog open={open} onOpenChange={setOpen}>
    <DialogTrigger asChild>
      <Button type="button" variant="ghost" size="sm">
        <ScanSearch data-icon="inline-start" />{props.row.state === "needsReview" ? "看候选" : "看位置"}
      </Button>
    </DialogTrigger>
    {open && <Candidates {...props} />}
  </Dialog>;
}

function Candidates({ projectId, stepSha256, row }: Props) {
  const viewer = useViewerStatus(projectId);
  const { status } = viewer;
  const [target, setTarget] = useState<{ occurrence: string } | undefined>({ occurrence: row.candidates[0]?.occurrences[0] ?? "" });
  const [located, setLocated] = useState<Located>();
  const title = useRef<HTMLHeadingElement>(null);
  const changed = Boolean(status && status.step !== stepSha256);
  const model = changed ? undefined : status?.model ?? undefined;
  const ready = Boolean(model) && status?.session === "ready";

  useEffect(() => {
    if (!ready || !target) return;
    const controller = new AbortController();
    const { occurrence } = target;
    instanceBounds(projectId, { step: stepSha256, occurrence }, controller.signal).then(
      (bounds) => { if (!controller.signal.aborted) setLocated({ occurrence, bounds }); },
      (failure: unknown) => { if (!controller.signal.aborted) setLocated({ occurrence, error: errorText(failure) }); },
    );
    return () => controller.abort();
  }, [projectId, stepSha256, ready, target]);

  const shown = target && located?.occurrence === target.occurrence ? located : undefined;
  const job = status?.job?.state;
  const waiting = !status && !viewer.error ? "读取三维模型状态"
    : viewer.running && job?.kind === "running" ? job.stage
      : viewer.preparing ? "正在打开模型"
        : viewer.busy ? "SolidCraft 正忙" : undefined;
  const problem = changed ? "STEP 原件已变更，请重新导入后再核对"
    : viewer.error || (!viewer.running && !ready && job?.kind === "failed" ? job.reason : "") || shown?.error;

  return <DialogContent showCloseButton={false}
    onOpenAutoFocus={(event) => { event.preventDefault(); title.current?.focus(); }}
    className="grid h-[min(40rem,calc(100dvh-1.5rem))] min-w-0 grid-rows-[auto_minmax(0,1fr)_auto] gap-0 overflow-hidden p-0 sm:max-w-4xl">
    <header className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2 border-b px-4 py-3">
      <DialogTitle ref={title} tabIndex={-1} className="min-w-0 outline-none wrap-anywhere">第 {row.bomRow} 行 {row.name}</DialogTitle>
      {row.state === "needsReview" && <WorkbenchStatus tone="warning">候选，待复核</WorkbenchStatus>}
      <DialogDescription className="sr-only">查看实例在整机中的位置，不提交裁定。</DialogDescription>
    </header>
    <div className="grid min-h-0 min-w-0 grid-cols-[minmax(0,1fr)_minmax(12rem,16rem)]">
      <div className="relative grid min-h-0 min-w-0 bg-canvas">
        {model && <Suspense fallback={null}>
          <CadBoundsScene url={projectFileUrl(projectId, model)} bounds={shown?.bounds} occurrence={shown?.bounds && shown.occurrence} />
        </Suspense>}
        {!ready && <div className={model
          ? "absolute inset-x-3 bottom-3 flex flex-wrap items-center gap-2 rounded-lg border bg-card p-2"
          : "flex flex-col items-center justify-center gap-3 p-6 text-center"}>
          {waiting && <p role="status" className="flex items-center gap-2 text-sm text-muted-foreground"><Spinner aria-hidden="true" />{waiting}</p>}
          {!waiting && problem && <p role="alert" className="min-w-0 text-sm text-destructive wrap-anywhere">{problem}</p>}
          {!waiting && !changed && (status
            ? <Button type="button" size="sm" variant="outline" onClick={() => void viewer.prepare()}><Box data-icon="inline-start" />打开三维模型</Button>
            : <Button type="button" size="sm" variant="outline" onClick={viewer.reload}>重试</Button>)}
        </div>}
        {ready && problem && <p role="alert"
          className="absolute inset-x-3 bottom-3 rounded-lg border bg-card p-2 text-sm text-destructive wrap-anywhere">{problem}</p>}
      </div>
      <div role="region" aria-label="实例" tabIndex={0}
        className="min-h-0 overflow-y-auto overscroll-contain border-l focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none">
        {row.candidates.map((group, index) => <section key={index} className="grid gap-2 border-b p-3 last:border-b-0">
          <div className="grid gap-0.5 text-xs">
            <h3 className="font-mono font-medium wrap-anywhere">{group.component}</h3>
            <p className="text-muted-foreground wrap-anywhere">{group.count} 件 · {group.reason}</p>
          </div>
          <div className="flex flex-wrap gap-1">
            {group.occurrences.map((occurrence) => <Button key={occurrence} type="button" size="xs" variant="outline"
              aria-label={`实例 ${occurrence}`} aria-pressed={ready && occurrence === target?.occurrence} disabled={!ready}
              className="font-mono aria-pressed:border-primary aria-pressed:bg-primary-soft aria-pressed:text-primary"
              onClick={() => setTarget({ occurrence })}>{occurrence}</Button>)}
          </div>
        </section>)}
      </div>
    </div>
    <footer className="flex justify-end gap-2 border-t bg-muted/30 px-4 py-2">
      {ready && target && <Button type="button" size="sm" variant="outline"
        onClick={() => { title.current?.focus({ preventScroll: true }); setTarget(undefined); }}>看整机</Button>}
      <DialogClose asChild><Button type="button" size="sm" variant="outline">关闭</Button></DialogClose>
    </footer>
  </DialogContent>;
}
