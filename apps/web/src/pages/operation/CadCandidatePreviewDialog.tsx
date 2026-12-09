import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { ScanLine } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogTitle, DialogTrigger } from "@/components/ui/dialog";
import { Spinner } from "@/components/ui/spinner";
import { WorkbenchStatus } from "@/components/workbench";
import { ApiError, projectFileUrl, request } from "../../lib/api";
import { getViewer } from "../../lib/viewer";
import type { CadCandidatePreview } from "../../model/CadCandidatePreview";
import type { CadSelectionQuestion } from "../../model/CadSelectionQuestion";
import type { ViewerStatus } from "../../model/ViewerStatus";

const CadBoundsScene = lazy(() => import("./ModelViewer").then(({ CadBoundsScene }) => ({ default: CadBoundsScene })));

type PreviewProps = { conversationId: string; questionId: string; selection: CadSelectionQuestion };
type PreviewState = { kind: "loading" }
  | { kind: "ready"; preview: CadCandidatePreview }
  | { kind: "error"; message: string; retry: boolean };

const stale: PreviewState = { kind: "error", message: "此选件问题或模型已变更", retry: false };

function validBounds(bounds: CadCandidatePreview["candidates"][number]["bounds"]) {
  if (!bounds || !Array.isArray(bounds.min) || !Array.isArray(bounds.max)
    || bounds.min.length !== 3 || bounds.max.length !== 3) return false;
  const lengths = ([0, 1, 2] as const).map((index) => bounds.max[index] - bounds.min[index]);
  return bounds.min.every(Number.isFinite) && bounds.max.every(Number.isFinite)
    && lengths.every((length) => Number.isFinite(length) && length >= 0)
    && Number.isFinite(Math.hypot(...lengths)) && lengths.some((length) => length > 0);
}

export function previewMatches(
  preview: CadCandidatePreview, current: ViewerStatus, questionId: string, selection: CadSelectionQuestion,
) {
  if (!preview || !current || preview.questionId !== questionId || preview.projectId !== selection.projectId
    || preview.pageId !== selection.pageId || preview.operationId !== selection.operationId
    || preview.materialSeq !== selection.materialSeq || preview.step !== selection.stepSha256
    || current.step !== preview.step || current.session !== "ready" || current.model !== preview.model
    || typeof preview.model !== "string" || !/^[0-9a-f]{64}$/.test(preview.step)) return false;
  // 本地 viewer 缓存按 SolidCraft 版本与 STEP 摘要不可变存放，不读任意项目路径。
  const [directory, version, file, ...rest] = preview.model.split("/");
  return directory === "viewer" && /^[A-Za-z0-9][A-Za-z0-9._+-]*$/.test(version ?? "")
    && file === `${preview.step}.glb` && rest.length === 0
    && Array.isArray(preview.candidates) && preview.candidates.length >= 2
    && preview.candidates.length === selection.occurrences.length
    && new Set(selection.occurrences).size === selection.occurrences.length
    && preview.candidates.every((candidate, index) =>
      Boolean(candidate && candidate.occurrence === selection.occurrences[index] && validBounds(candidate.bounds)));
}

function previewError(failure: unknown): PreviewState {
  if (failure instanceof ApiError) {
    switch (failure.code) {
      case "cadPreviewStale":
      case "cadPreviewNotFound": return stale;
      case "cadPreviewNeedsViewer": return { kind: "error", message: "当前工序的三维模型未打开", retry: true };
      case "cadPreviewBusy": return { kind: "error", message: "三维模型正忙", retry: true };
    }
    if (failure.status === 404 || failure.status === 409) return stale;
  }
  return { kind: "error", message: "无法读取候选实例位置", retry: true };
}

function Loading({ children }: { children: string }) {
  return <p role="status" className="flex items-center gap-2 text-sm text-muted-foreground"><Spinner aria-hidden="true" />{children}</p>;
}

function CandidatePreview({ conversationId, questionId, selection }: PreviewProps) {
  const [load, setLoad] = useState<PreviewState>({ kind: "loading" });
  const [requestNumber, setRequestNumber] = useState(0);
  const [located, setLocated] = useState<string>();
  const body = useRef<HTMLDivElement>(null);
  const title = useRef<HTMLHeadingElement>(null);

  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    async function read() {
      try {
        const path = `/conversations/${encodeURIComponent(conversationId)}/questions/${encodeURIComponent(questionId)}/cad-preview`;
        const preview = await request<CadCandidatePreview>(path, { signal });
        // 请求完成后再取 viewer 状态，避免把预览读取自身占用的会话当成忙碌。
        if (signal.aborted) return;
        const current = await getViewer(selection.projectId, signal);
        if (signal.aborted) return;
        if (previewMatches(preview, current, questionId, selection)) setLoad({ kind: "ready", preview });
        else if (current?.step === selection.stepSha256 && current.session === "busy") {
          setLoad(previewError(new ApiError("", 409, "cadPreviewBusy")));
        } else if (current?.step === selection.stepSha256 && current.session === "closed") {
          setLoad(previewError(new ApiError("", 409, "cadPreviewNeedsViewer")));
        } else setLoad(stale);
      } catch (failure) {
        if (!signal.aborted) setLoad(previewError(failure));
      }
    }
    void read();
    return () => controller.abort();
  }, [conversationId, questionId, selection, requestNumber]);

  const preview = load.kind === "ready" ? load.preview : undefined;
  const active = preview?.candidates.find((candidate) => candidate.occurrence === located);

  return <DialogContent showCloseButton={false}
    onOpenAutoFocus={(event) => { event.preventDefault(); title.current?.focus(); }}
    className={`grid min-w-0 max-h-[calc(100dvh-1.5rem)] grid-rows-[auto_minmax(0,1fr)_auto] gap-0 overflow-hidden p-0 ${preview ? "h-[min(34rem,calc(100dvh-1.5rem))] sm:max-w-3xl" : "max-w-[min(24rem,calc(100%-2rem))] sm:max-w-sm"}`}>
    <header className="flex min-w-0 flex-wrap items-center justify-between gap-x-3 gap-y-2 border-b px-3 py-3 sm:px-4">
      <DialogTitle ref={title} tabIndex={-1} className="outline-none">候选实例位置</DialogTitle>
      <WorkbenchStatus tone="neutral">只读</WorkbenchStatus>
      <DialogDescription className="sr-only">核对实例的装配范围，不会提交选件答案。</DialogDescription>
    </header>
    <div ref={body} tabIndex={-1} className={preview
      ? "grid min-h-0 min-w-0 grid-rows-[minmax(0,1fr)_minmax(4rem,0.8fr)] overflow-hidden p-3 outline-none sm:grid-cols-[minmax(0,1fr)_minmax(12rem,0.52fr)] sm:grid-rows-[minmax(0,1fr)] sm:gap-4 sm:p-4"
      : "min-h-0 overflow-auto overscroll-contain px-3 py-4 outline-none sm:px-4"}>
      {preview ? <>
        <Suspense fallback={<div className="grid place-content-center border bg-canvas"><Loading>载入三维模型</Loading></div>}>
          <CadBoundsScene url={projectFileUrl(preview.projectId, preview.model)} bounds={active?.bounds} occurrence={active?.occurrence} />
        </Suspense>
        <section aria-label="候选实例" className="grid min-h-0 min-w-0 grid-rows-[auto_minmax(0,1fr)]">
          <div className="flex min-w-0 items-center gap-2 border-b px-1 py-2 text-xs">
            <h3 className="shrink-0 font-medium">装配范围</h3>
            {active && <code className="min-w-0 truncate text-primary" aria-label={`当前查看实例 ${active.occurrence}`}>{active.occurrence}</code>}
            <span className="ml-auto shrink-0 text-muted-foreground">{preview.candidates.length} 个实例</span>
          </div>
          <div aria-label="候选实例列表" role="region" tabIndex={0}
            className="min-h-0 overflow-y-auto overscroll-contain p-1 focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none">
            <ul className="grid min-w-0 gap-1">
              {preview.candidates.map(({ occurrence, bounds }) => (
                <li key={occurrence} className="min-w-0">
                  <Button type="button" variant="outline" size="sm" aria-pressed={occurrence === located}
                    className="h-auto min-h-11 w-full min-w-0 justify-start sm:min-h-9 px-2 py-1.5 whitespace-normal aria-pressed:bg-primary-soft aria-pressed:text-primary"
                    onClick={() => setLocated(occurrence)}>
                    <ScanLine aria-hidden="true" /><span className="min-w-0 text-left wrap-anywhere">实例 <code>{occurrence}</code> 的范围</span>
                  </Button>
                  {occurrence === located && <dl aria-label="实例装配范围（毫米）" className="px-2 py-1 text-xs text-muted-foreground">
                    {([0, 1, 2] as const).map((index) => <div key={index} className="flex gap-2">
                      <dt>{"XYZ"[index]}</dt><dd className="min-w-0 font-mono wrap-anywhere">{bounds.min[index].toFixed(2)} ～ {bounds.max[index].toFixed(2)} mm</dd>
                    </div>)}
                  </dl>}
                </li>
              ))}
            </ul>
          </div>
        </section>
      </> : load.kind === "loading" ? <Loading>读取候选实例位置</Loading>
        : load.kind === "error" && <p role="alert" className="text-sm text-destructive">{load.message}</p>}
    </div>
    <footer className="flex min-w-0 flex-wrap justify-end gap-2 border-t bg-muted/30 px-3 py-2 sm:px-4">
      {load.kind === "error" && load.retry && <Button variant="outline" type="button" size="sm"
        className="min-h-11 sm:min-h-8"
        onClick={() => {
          body.current?.focus({ preventScroll: true });
          setLoad({ kind: "loading" });
          setRequestNumber((number) => number + 1);
        }}>重试</Button>}
      {active && <Button variant="outline" type="button" size="sm" className="min-h-11 sm:min-h-8"
        onClick={() => { title.current?.focus({ preventScroll: true }); setLocated(undefined); }}>重置视图</Button>}
      <DialogClose asChild><Button type="button" size="sm" className="min-h-11 sm:min-h-8">返回提问</Button></DialogClose>
    </footer>
  </DialogContent>;
}

export function CadCandidatePreviewDialog(props: PreviewProps) {
  const { conversationId, questionId, selection } = props;
  // 项目、问答或定位依据变化时卸载整个对话框，与原入口绑定。
  const scope = JSON.stringify([conversationId, questionId, selection]);
  return <ScopedDialog key={scope} {...props} />;
}

function ScopedDialog(props: PreviewProps) {
  const [open, setOpen] = useState(false);
  const [scope] = useState(() => props);
  return <Dialog open={open} onOpenChange={setOpen}>
    <DialogTrigger asChild><Button type="button" variant="outline" size="sm">查看候选位置</Button></DialogTrigger>
    {open && <CandidatePreview {...scope} />}
  </Dialog>;
}
