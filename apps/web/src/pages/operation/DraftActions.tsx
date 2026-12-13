import { CircleCheck, Undo2 } from "lucide-react";
import { useCallback, useId, useRef, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { AlertDialog, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle } from "@/components/ui/alert-dialog";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger } from "@/components/ui/dialog";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { errorText, projectFileUrl } from "../../lib/api";
import { confirmDrafts, engineerName, rememberEngineer, revertDrafts, revisionDrafts } from "../../lib/chat";
import { useResource } from "../../lib/useResource";
import type { Page } from "../../model/Page";
import type { PageWrite } from "../../model/PageWrite";
import type { Revision } from "../../model/Revision";
import { draftCells } from "./drafts";
import { ChangeList } from "./Inspector";
import { alertClass } from "./form";

type Action = "confirm" | "revert";

const actionLabels: Record<Action, string> = { confirm: "确认草稿", revert: "撤回本页" };

/** 姓名可以记住，确认和撤回仍需工程师逐页决定。撤回要确认具体工作表。 */
export function DraftActions({ projectId, pageId, operationCode, sheetName, count, compare, setCompare, done }: {
  projectId: string;
  pageId: string;
  operationCode: string;
  sheetName: string;
  count: number;
  compare: boolean;
  setCompare: (compare: boolean) => void;
  /** 确认或撤回之后重读草稿和项目。 */
  done: () => void;
}) {
  const id = useId();
  const opener = useRef<HTMLButtonElement>(null);
  const [asking, setAsking] = useState<Action>();
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  function start(action: Action, button: HTMLButtonElement) {
    opener.current = button;
    setName(engineerName());
    setError("");
    setAsking(action);
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const by = name.trim();
    if (!asking || !by || busy) return;
    setBusy(true);
    setError("");
    try {
      await (asking === "confirm" ? confirmDrafts : revertDrafts)(projectId, pageId, by);
      rememberEngineer(by);
      setAsking(undefined);
      done();
      return true;
    } catch (failure) {
      setError(errorText(failure));
      return false;
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <div className="flex min-w-0 flex-wrap items-center gap-1.5">
        <ToggleGroup type="single" size="sm" spacing={0} variant="outline" aria-label="草稿显示"
          value={compare ? "diff" : "after"} onValueChange={(value) => { if (value) setCompare(value === "diff"); }}>
          <ToggleGroupItem value="after">改后</ToggleGroupItem>
          <ToggleGroupItem value="diff">对比</ToggleGroupItem>
        </ToggleGroup>
        <Button type="button" variant="outline" size="sm" disabled={busy} onClick={(event) => start("revert", event.currentTarget)}>
          <Undo2 data-icon="inline-start" />撤回本页
        </Button>
        <Button type="button" size="sm" disabled={busy} onClick={(event) => start("confirm", event.currentTarget)}>
          <CircleCheck data-icon="inline-start" />确认草稿
        </Button>
      </div>
      {asking && <AlertDialog open onOpenChange={(open) => { if (!open && !busy) setAsking(undefined); }}>
        <AlertDialogContent onCloseAutoFocus={(event) => {
          if (opener.current?.isConnected) { event.preventDefault(); opener.current.focus({ preventScroll: true }); }
        }}>
          <AlertDialogHeader>
            <AlertDialogTitle>{asking === "revert" ? "撤回本页草稿？" : actionLabels[asking]}</AlertDialogTitle>
            {asking === "revert" ? (
              <AlertDialogDescription asChild>
                <dl className="grid w-full grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1 text-left">
                  <dt>工序</dt><dd className="font-mono text-foreground">{operationCode}</dd>
                  <dt>工作表</dt><dd className="wrap-anywhere text-foreground">{sheetName}</dd>
                  <dt>撤回</dt><dd>本页待确认草稿</dd>
                  <dt>保留</dt><dd>其他工作表、已确认内容</dd>
                </dl>
              </AlertDialogDescription>
            ) : <AlertDialogDescription>{sheetName} · {count} 项草稿</AlertDialogDescription>}
          </AlertDialogHeader>
          <form onSubmit={submit} className="flex flex-col gap-4">
            <Field>
              <FieldLabel htmlFor={id}>{asking === "confirm" ? "确认人姓名" : "撤回人姓名"}</FieldLabel>
              <Input id={id} value={name} onChange={(event) => setName(event.target.value)} autoComplete="name" disabled={busy} required />
            </Field>
            {error && <p className={alertClass} role="alert">{error}</p>}
            <AlertDialogFooter>
              <AlertDialogCancel disabled={busy}>取消</AlertDialogCancel>
              <Button type="submit" variant={asking === "revert" ? "destructive" : "default"} disabled={!name.trim() || busy}>
                {asking === "revert" ? (busy ? "正在撤回…" : "撤回本页草稿") : actionLabels[asking]}
              </Button>
            </AlertDialogFooter>
          </form>
        </AlertDialogContent>
      </AlertDialog>}
    </>
  );
}

type BatchProps = {
  projectId: string;
  projectName: string;
  revision: Revision;
  pages: Page[];
  disabled: boolean;
  onConfirm: (by: string) => Promise<void>;
};

/** 只在工程师打开时读取整本差异。姓名、核对结果与提交只属于这一版。 */
export function BatchConfirmDrafts(props: BatchProps) {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  return (
    <Dialog open={open} onOpenChange={(next) => { if (!busy) setOpen(next); }}>
      <DialogTrigger asChild>
        <Button type="button" size="sm" disabled={props.disabled || busy}>
          <CircleCheck data-icon="inline-start" />核对 R{props.revision.number} 草稿
        </Button>
      </DialogTrigger>
      {open && <DialogContent showCloseButton={false} className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>核对 R{props.revision.number} 草稿 · {props.pages.length} 页</DialogTitle>
          <DialogDescription className="text-xs wrap-anywhere">{props.projectName} · 仅生成新修订，不签署或发布</DialogDescription>
          <code className="text-xs break-all text-muted-foreground">SHA-256 · {props.revision.file.sha256}</code>
        </DialogHeader>
        <BatchForm {...props} busy={busy} setBusy={setBusy} close={() => setOpen(false)} />
      </DialogContent>}
    </Dialog>
  );
}

function BatchForm({ projectId, revision, pages, disabled, onConfirm, busy, setBusy, close }: BatchProps & {
  busy: boolean; setBusy: (busy: boolean) => void; close: () => void;
}) {
  const id = useId();
  const submitting = useRef(false);
  const [name, setName] = useState(() => engineerName());
  const [error, setError] = useState("");
  const load = useCallback(async (signal: AbortSignal) => {
    const writes = await revisionDrafts(projectId, revision, signal);
    const grouped = new Map<string, PageWrite[]>();
    for (const write of writes) {
      if (write.projectId !== projectId || write.state.kind !== "draft") throw new Error("草稿状态已变化，请重新核对");
      const group = grouped.get(write.pageId) ?? [];
      group.push(write);
      grouped.set(write.pageId, group);
    }
    return grouped;
  }, [projectId, revision]);
  const { result } = useResource(load);
  const complete = result.status === "ready" && pages.length > 0 && result.data.size === pages.length
    && pages.every((page) => result.data.has(page.id));
  const assetUrl = (path: string) => projectFileUrl(projectId, path);

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const by = name.trim();
    if (!by || disabled || !complete || submitting.current || busy) return;
    submitting.current = true;
    setBusy(true);
    setError("");
    try {
      await onConfirm(by);
      try { rememberEngineer(by); } catch { /* 本地记名失败不影响已完成的确认。 */ }
      close();
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      submitting.current = false;
      setBusy(false);
    }
  }

  return (
    <form onSubmit={submit} className="flex min-h-0 flex-col gap-3">
      {result.status === "loading" ? <p role="status">正在核对草稿…</p>
        : result.status === "error" ? <p className={alertClass} role="alert">{result.error}</p>
        : !complete ? <p className={alertClass} role="alert">草稿页已变化，请重新核对</p>
        : <div role="region" aria-label="整本草稿差异" tabIndex={0}
            className="min-h-24 divide-y overflow-y-auto rounded-md border px-3 wrap-anywhere">
            {pages.map((page) => <section key={page.id} className="py-2.5">
              <h3 className="mb-2 text-sm font-semibold">{page.header.operationCode} · {page.sheetName}</h3>
              <ChangeList cells={draftCells(result.data.get(page.id) ?? [])} assetUrl={assetUrl} />
            </section>)}
          </div>}
      {error && <p className={alertClass} role="alert">{error}</p>}
      <Field>
        <FieldLabel htmlFor={id}>确认人姓名</FieldLabel>
        <Input id={id} value={name} onChange={(event) => setName(event.target.value)} autoComplete="name" required disabled={busy} />
      </Field>
      <DialogFooter>
        <Button type="button" variant="outline" disabled={busy} onClick={close}>取消</Button>
        <Button type="submit" disabled={!name.trim() || !complete || disabled || busy}>{busy ? "正在生成…" : "确认并生成 SOP"}</Button>
      </DialogFooter>
    </form>
  );
}
