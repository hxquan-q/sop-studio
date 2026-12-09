import { ArrowRight, ChevronDown, FileWarning, RotateCcw } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import {
  AlertDialog, AlertDialogCancel, AlertDialogContent, AlertDialogDescription,
  AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Spinner } from "@/components/ui/spinner";
import { WorkbenchStatus } from "@/components/workbench";
import { ApiError, getReferenceReview } from "@/lib/api";
import type { FolderState } from "@/model/FolderState";
import type { ImportWorkbookEvidence } from "@/model/ImportWorkbookEvidence";
import type { OmitReference } from "@/model/OmitReference";
import type { ReferenceReview } from "@/model/ReferenceReview";
import type { WorkbookDeclaration } from "@/model/WorkbookDeclaration";

type Read = {
  snapshot: FolderState;
  attempt: number;
  result: { review: ReferenceReview | null } | { unavailable: string };
};

type Block = { snapshot: FolderState; message: string };
type Recovery = { reading: boolean; absentAt?: FolderState };
export type ReferencePanelMode = "idle" | "checking" | "review" | "unavailable";

function located({ value, sheet, cell }: WorkbookDeclaration) {
  return <>
    <span className="font-medium text-foreground wrap-anywhere">{value}</span>
    <code className="text-xs text-muted-foreground wrap-anywhere">{sheet}!{cell}</code>
  </>;
}

function Evidence({ title, file }: { title: string; file: ImportWorkbookEvidence }) {
  const { revision, processVariant } = file.declarations;
  return (
    <article className="min-w-0 rounded-md bg-muted/50 p-3">
      <h3 className="font-medium">{title}</h3>
      <p className="mt-1 font-mono text-xs text-muted-foreground wrap-anywhere">{file.path}</p>
      <dl className="mt-3 grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-2 text-sm">
        <dt className="text-muted-foreground">工艺变体</dt>
        <dd className="grid min-w-0 gap-0.5">{processVariant ? located(processVariant) : "未读取到唯一声明"}</dd>
        <dt className="text-muted-foreground">声明版本</dt>
        <dd className="grid min-w-0 gap-0.5">{revision ? located(revision) : "未读取到唯一声明"}</dd>
      </dl>
    </article>
  );
}

/** 检查只用于指引。服务端在启动导入时最终核对记录和原件，不用客户端推断兼容性。 */
export function SourceReferenceReview({ projectId, snapshot, locked, approve, reScan, renderPanel }: {
  projectId: string;
  snapshot?: FolderState;
  locked: boolean;
  approve: (approval: OmitReference) => Promise<void>;
  reScan: () => void;
  renderPanel: (mode: ReferencePanelMode, panel: ReactNode) => ReactNode;
}) {
  const [attempt, setAttempt] = useState(0);
  const [read, setRead] = useState<Read>();
  const [block, setBlock] = useState<Block>();
  const [selected, setSelected] = useState<ReferenceReview>();
  const [pending, setPending] = useState(false);
  const [recovery, setRecovery] = useState<Recovery>();
  const sending = useRef(false);
  const retryButton = useRef<HTMLButtonElement>(null);
  const reviewTrigger = useRef<HTMLButtonElement>(null);
  const recoveryStatus = useRef<HTMLParagraphElement>(null);
  const recoverFocus = useRef(false);
  const expired = useRef<string | undefined>(undefined);
  const latestScope = useRef(snapshot);
  latestScope.current = snapshot;

  useEffect(() => {
    if (!snapshot) return;
    const abort = new AbortController();
    void getReferenceReview(projectId, abort.signal).then(
      (result) => {
        if (abort.signal.aborted) return;
        const matches = result?.comparison === "different" && result.decision === "notUsed"
          && [result.bom.path, result.reference.path].every((path) => snapshot.files.some((file) => file.path === path));
        setRead({ snapshot, attempt, result: result && !matches
          ? { unavailable: "核对记录与当前原件不一致。请核对项目原件，再重新读取核对事项。" }
          : { review: result } });
      },
      (error: unknown) => {
        if (abort.signal.aborted) return;
        const forbidden = error instanceof ApiError && error.status === 403;
        setRead({ snapshot, attempt, result: { unavailable: forbidden
          ? "当前无法查看这项工程的来源核对，请使用本机工程师工作台。"
          : "暂时读不到来源核对结果，请重新查询。", } });
      },
    );
    return () => abort.abort();
  }, [projectId, snapshot, attempt]);

  const observed = snapshot && read?.snapshot === snapshot && read.attempt === attempt ? read.result : undefined;
  const candidate = observed && "review" in observed ? observed.review : null;
  const stale = !!candidate && expired.current === candidate.reviewId;
  const blocked = snapshot && block?.snapshot === snapshot ? block.message : undefined;
  const unavailable = observed && "unavailable" in observed ? observed.unavailable : undefined;
  const problem = blocked || unavailable || (stale ? "这项核对已失效，请重新扫描原件，等待新的核对事项。" : undefined);
  const rereading = !!recovery?.reading;
  const checking = !!snapshot && !problem && (!observed || (rereading && locked));
  const noReview = !!snapshot && !checking && !problem && (
    recovery?.absentAt === snapshot || (!!recovery?.reading && !!observed && "review" in observed && !observed.review)
  );
  const review = !problem && !checking ? candidate : null;
  const open = !!review && selected === review;
  const active = !!snapshot && !locked && !pending;

  useLayoutEffect(() => {
    if (!recovery?.reading || checking) return;
    setRecovery({ reading: false, absentAt: noReview ? snapshot : undefined });
    if (!recoverFocus.current) return;
    recoverFocus.current = false;
    if (document.activeElement !== document.body && document.activeElement !== retryButton.current) return;
    (reviewTrigger.current ?? retryButton.current ?? recoveryStatus.current)?.focus();
  }, [checking, noReview, recovery, snapshot]);

  function reload() {
    if (!active || checking) return;
    recoverFocus.current = document.activeElement === retryButton.current;
    const nextAttempt = attempt + 1;
    setRecovery({ reading: true });
    setSelected(undefined);
    setBlock(undefined);
    if (expired.current) reScan();
    setAttempt(nextAttempt);
  }

  async function submit() {
    if (!active || !snapshot || !selected || selected !== review || sending.current) return;
    sending.current = true;
    setPending(true);
    try {
      await approve({
        jobId: selected.jobId, reviewId: selected.reviewId,
        bomSha256: selected.bom.sha256, referenceSha256: selected.reference.sha256,
      });
      setSelected(undefined);
      // 停在服务端返回的导入状态，接受请求不等于导入完成。
    } catch (error) {
      if (latestScope.current !== snapshot) return;
      const code = error instanceof ApiError ? error.status : undefined;
      if (code === 409 || code === 404) expired.current = selected.reviewId;
      setSelected(undefined);
      setBlock({ snapshot, message: code === 409 || code === 404
        ? "原件或核对记录已变更。这次未确认，请重新读取最新记录。"
        : code === 403 ? "这次未确认：当前不能执行排除参考操作。"
          : "无法确认请求是否已受理。请重新读取当前记录，不要重复提交旧核对。" });
    } finally {
      sending.current = false;
      setPending(false);
    }
  }

  const panel = (
    <>
      {(problem || checking || noReview) && (
        <div className="grid gap-2 border-t px-4 py-3">
          {checking ? <div role="status" className="grid gap-1 text-sm text-muted-foreground">
            <p className="flex items-center gap-2">
              <Spinner aria-hidden="true" />{rereading ? "正在读取最新的核对事项…" : "正在读取来源核对状态…"}
            </p>
            {!rereading && <p>读完后再显示适用的导入操作或人工核对事项。</p>}
          </div> : problem ? <p role="alert" className="text-sm text-destructive wrap-anywhere">{problem}</p>
            : <p ref={recoveryStatus} tabIndex={-1} role="status"
              className="text-sm text-muted-foreground">当前没有待核对的参考工作簿。</p>}
          {(problem || (checking && rereading)) && <Button ref={retryButton} type="button" size="sm" variant="outline"
            className="justify-self-start aria-disabled:opacity-50" aria-disabled={!active || checking || undefined}
            onClick={reload}><RotateCcw data-icon="inline-start" />重新读取核对事项</Button>}
        </div>
      )}
      {review && (
        <AlertDialog open={open} onOpenChange={(next) => {
          if (sending.current) return;
          setSelected(next && active ? review : undefined);
        }}>
          <section aria-label="工艺变体核对" className="grid min-w-0 gap-3 border-t bg-warning-soft/15 px-4 py-3.5">
            <div className="flex flex-wrap items-start justify-between gap-x-4 gap-y-2">
              <div className="grid min-w-0 flex-1 basis-56 gap-1">
                <div className="flex flex-wrap items-center gap-2">
                  <FileWarning aria-hidden="true" className="size-4 shrink-0 text-warning" />
                  <h3 className="text-sm font-semibold">来源工艺变体不一致</h3>
                  <WorkbenchStatus tone="warning">导入已暂停</WorkbenchStatus>
                </div>
                <p className="text-sm text-muted-foreground">这里比较的是原件的明确声明，不代表已确认工艺或兼容性。</p>
              </div>
              <AlertDialogTrigger asChild>
                <Button ref={reviewTrigger} type="button" size="sm" disabled={!active}>
                  核对并选择下一步 <ArrowRight data-icon="inline-end" />
                </Button>
              </AlertDialogTrigger>
            </div>
            <div className="grid min-w-0 gap-2 @min-[40rem]/canvas:grid-cols-2">
              <Evidence title="生产 BOM" file={review.bom} />
              <Evidence title="参考 SOP" file={review.reference} />
            </div>
            <Collapsible className="group/digest min-w-0">
              <CollapsibleTrigger asChild>
                <Button type="button" variant="ghost" size="sm" className="justify-start px-2 text-muted-foreground">
                  <ChevronDown data-icon="inline-start" className="group-data-[state=open]/digest:rotate-180" />查看原件 SHA-256
                </Button>
              </CollapsibleTrigger>
              <CollapsibleContent>
                <dl className="grid gap-1.5 rounded-md bg-muted/50 p-2.5 text-xs">
                  <dt className="font-medium">生产 BOM SHA-256</dt>
                  <dd className="font-mono wrap-anywhere">{review.bom.sha256}</dd>
                  <dt className="font-medium">参考 SOP SHA-256</dt>
                  <dd className="font-mono wrap-anywhere">{review.reference.sha256}</dd>
                </dl>
              </CollapsibleContent>
            </Collapsible>
          </section>
          <AlertDialogContent className="max-h-[calc(100dvh-2rem)] max-w-[calc(100%-2rem)] grid-rows-[minmax(0,1fr)_auto] gap-0 overflow-hidden p-0"
            onCloseAutoFocus={(event) => {
              if (retryButton.current && document.activeElement === document.body) {
                event.preventDefault();
                retryButton.current.focus();
              }
            }}>
            <AlertDialogHeader className="min-h-0 place-items-start overflow-y-auto px-4 pt-4 pb-3 text-left">
              <AlertDialogTitle>排除参考 SOP 后继续导入？</AlertDialogTitle>
              <AlertDialogDescription className="wrap-anywhere">
                只排除当前这份不匹配的参考文件，使用内置版式继续导入。不会采纳参考工艺，不会删除原件，也不会改变签审要求。
              </AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter className="m-0 flex-row flex-wrap justify-end px-4 py-3">
              <AlertDialogCancel disabled={pending}>取消</AlertDialogCancel>
              <Button type="button" aria-disabled={!active || undefined} onClick={() => void submit()}>
                {pending && <Spinner aria-hidden="true" />}{pending ? "正在提交…" : "排除参考并继续"}
              </Button>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      )}
    </>
  );
  return renderPanel(review ? "review" : checking ? "checking" : problem ? "unavailable" : "idle", panel);
}
