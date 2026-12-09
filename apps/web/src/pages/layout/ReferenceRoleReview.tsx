import { ArrowDown, ClipboardCheck, Download, History } from "lucide-react";
import { useCallback, useLayoutEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle, DialogTrigger } from "@/components/ui/dialog";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { WorkbenchStatus } from "@/components/workbench";
import {
  ApiError, editReferenceRole, getReferenceRoleHistory, getReferenceRoles, referenceSheetPreview,
  referenceWorkbookUrl, registerReferenceRole,
} from "@/lib/api";
import { engineerName, rememberEngineer } from "@/lib/chat";
import { useResource } from "@/lib/useResource";
import type { ReferenceRoleCatalog } from "@/model/ReferenceRoleCatalog";
import type { ReferenceRoleDecision } from "@/model/ReferenceRoleDecision";
import type { ReferenceRoleSheet } from "@/model/ReferenceRoleSheet";
import type { SheetKind } from "@/model/SheetKind";
import {
  dependentContinuations, editableRoles, eligibleParents, isKnownSheet, roleName, sameSheet, sheetName, sourceRole,
} from "./referenceRoleModel";
import { SheetView } from "./SheetView";

const SELECT = "h-9 min-w-0 w-full rounded-md border border-input bg-background px-2 text-sm focus-visible:outline-2 focus-visible:outline-ring";
const LABEL = "text-xs font-medium text-muted-foreground";
const IDENTITY = "min-w-0 font-mono text-xs text-muted-foreground wrap-anywhere";
type WriteIssue = "stale" | "forbidden" | "unknown";
const issueText: Record<WriteIssue, string> = {
  stale: "原件或用途登记已变更，旧决定未继续提交。请重新读取并核对最新记录。",
  forbidden: "当前工作台不能登记此用途。没有确认成功。",
  unknown: "无法确认这次登记是否已受理。请重新读取当前记录，不要重提旧决定。",
};

function Reading({ children }: { children: ReactNode }) {
  return <p role="status" className="flex items-center gap-2 text-sm text-muted-foreground">
    <Spinner aria-hidden="true" />{children}
  </p>;
}

function ReadError({ text, retry, focusRef }: {
  text: string; retry: () => void; focusRef?: React.Ref<HTMLButtonElement>;
}) {
  return <div className="grid justify-items-start gap-2">
    <p role="alert" className="text-sm text-destructive wrap-anywhere">{text}</p>
    <Button ref={focusRef} type="button" size="sm" variant="outline" onClick={retry}>重新读取</Button>
  </div>;
}

export function ReferenceRoleReview({ draftId, name, sha, defaultSheet, readOnly, disabled }: {
  draftId: string; name: string; sha: string; defaultSheet: string; readOnly: boolean; disabled: boolean;
}) {
  const [open, setOpen] = useState(false);
  const sending = useRef(false);
  return (
    <Dialog open={open} onOpenChange={(next) => { if (!sending.current) setOpen(next); }}>
      <DialogTrigger asChild>
        <Button type="button" variant="outline" size="sm" disabled={disabled}>
          <ClipboardCheck data-icon="inline-start" />参考原件复核
        </Button>
      </DialogTrigger>
      <DialogContent className="max-h-[calc(100dvh-2rem)] grid-rows-[auto_minmax(0,1fr)] gap-0 overflow-hidden p-0 sm:max-w-5xl">
        <DialogHeader className="gap-1 border-b bg-card px-4 pt-4 pr-12 pb-3">
          <DialogTitle className="text-lg/6">参考原件复核</DialogTitle>
          <DialogDescription>预览原件及本地人审用途，不修改原始工作簿，不生成现场 SOP，也不签审。</DialogDescription>
        </DialogHeader>
        {open && <Registry key={JSON.stringify([draftId, sha])}
          {...{ draftId, name, sha, defaultSheet, readOnly }} onSending={(value) => { sending.current = value; }} />}
      </DialogContent>
    </Dialog>
  );
}

function Registry({ draftId, name, sha, defaultSheet, readOnly, onSending }: {
  draftId: string; name: string; sha: string; defaultSheet: string; readOnly: boolean; onSending: (value: boolean) => void;
}) {
  const load = useCallback((signal: AbortSignal) => getReferenceRoles(draftId, signal), [draftId]);
  const { result, retry } = useResource(load);
  const [picked, setPicked] = useState<number>();
  const [status, setStatus] = useState("");
  const [issue, setIssue] = useState<WriteIssue>();
  const [writing, setWriting] = useState(false);
  const outcome = useRef<HTMLParagraphElement>(null);
  const issueRetry = useRef<HTMLButtonElement>(null);
  const focusOutcome = useRef(false);
  const catalog = result.status === "ready" && result.data.workbookSha256 === sha ? result.data : undefined;
  const active = catalog?.sheets.find((entry) => entry.identity.sheetIndex === picked)
    ?? (picked === undefined ? catalog?.sheets.find((entry) => entry.identity.sheetName === defaultSheet)
      ?? catalog?.sheets.find((entry) => !entry.hidden) ?? catalog?.sheets[0] : undefined);

  useLayoutEffect(() => {
    if (issue) issueRetry.current?.focus();
    else if (status && focusOutcome.current && outcome.current) {
      focusOutcome.current = false;
      outcome.current.focus();
    }
  }, [issue, status]);

  function reRead() {
    setIssue(undefined);
    setStatus("");
    retry();
  }

  return (
    <div className="min-h-0 overflow-y-auto overscroll-contain bg-canvas">
      <div className="grid min-w-0 gap-3 border-b bg-card px-4 py-3">
        <div className="flex min-w-0 flex-wrap items-center justify-between gap-2">
          <p className="min-w-0 font-medium wrap-anywhere">{name}</p>
          <Button asChild type="button" variant="outline" size="sm">
            <a href={referenceWorkbookUrl(draftId)} download><Download data-icon="inline-start" />下载只读原件</a>
          </Button>
        </div>
        <details className="text-xs text-muted-foreground">
          <summary className="w-fit cursor-pointer">原件 SHA-256</summary>
          <code className={IDENTITY}>{sha}</code>
        </details>
        {catalog && catalog.sheets.length > 0 && (
          <Field>
            <FieldLabel htmlFor="reference-sheet">原始页签</FieldLabel>
            <select id="reference-sheet" className={SELECT} value={active?.identity.sheetIndex ?? ""} disabled={writing || !!issue}
              onChange={(event) => { setPicked(Number(event.currentTarget.value)); setStatus(""); }}>
              {!active && <option value="">选择要核对的页签</option>}
              {catalog.sheets.map(({ identity, hidden }) => <option key={identity.sheetIndex} value={identity.sheetIndex}>
                {sheetName(identity)}{hidden ? " · 隐藏" : ""}
              </option>)}
            </select>
          </Field>
        )}
        {status && <p ref={outcome} role="status" tabIndex={-1} className="text-sm text-success wrap-anywhere">{status}</p>}
      </div>
      <div className="p-4">
        {result.status === "loading" && <Reading>正在读取参考页签和用途…</Reading>}
        {result.status === "error" && <ReadError text="无法读取参考原件及人审登记，请重新读取。" retry={reRead} />}
        {result.status === "ready" && !catalog && (
          <ReadError text="参考原件的 SHA 已变化。本窗口不会接受旧原件的确认，请重新打开相应母版草稿。" retry={reRead} />
        )}
        {catalog && !active && <p role="status" className="text-sm text-muted-foreground">暂无选中的参考工作表。</p>}
        {issue && <ReadError text={issueText[issue]} retry={reRead} focusRef={issueRetry} />}
        {!issue && catalog && active && (
          <SheetReview key={JSON.stringify(active.identity)} {...{ catalog, active, draftId, readOnly }}
            onSending={(value) => { setWriting(value); onSending(value); }}
            onIssue={(kind) => { setStatus(""); setIssue(kind); }}
            onSaved={(decision) => {
              focusOutcome.current = true;
              setStatus(decision.sheetKind ? "已记录本机人审用途，未写回原件。" : "已撤销本机人审用途，历史记录保留。");
              retry();
            }} />
        )}
      </div>
    </div>
  );
}

function SheetReview({ catalog, active, draftId, readOnly, onSending, onIssue, onSaved }: {
  catalog: ReferenceRoleCatalog; active: ReferenceRoleSheet; draftId: string; readOnly: boolean;
  onSending: (value: boolean) => void; onIssue: (kind: WriteIssue) => void; onSaved: (decision: ReferenceRoleDecision) => void;
}) {
  const { identity } = active;
  const roleHeading = useRef<HTMLHeadingElement>(null);
  const load = useCallback((signal: AbortSignal) => referenceSheetPreview(draftId, identity.sheetName, signal), [draftId, identity.sheetName]);
  const { result: preview, retry } = useResource(load);
  const known = isKnownSheet(catalog, identity);
  const decision = sameSheet(active.decision?.identity, identity) ? active.decision : undefined;
  const previewed = known && preview.status === "ready" && preview.data.sheet === identity.sheetName;
  const parents = eligibleParents(catalog, identity);
  const dependents = dependentContinuations(catalog, identity);

  return (
    <div className="grid min-w-0 gap-4 min-[880px]:grid-cols-[minmax(0,1fr)_minmax(0,22rem)]">
      <section aria-label="只读工作表预览" className="min-w-0 overflow-hidden rounded-lg border bg-card">
        <div className="flex min-w-0 flex-wrap items-center justify-between gap-2 border-b px-3 py-2">
          <h3 className="min-w-0 text-sm font-semibold wrap-anywhere">{sheetName(identity)}</h3>
          <WorkbenchStatus tone="neutral">只读预览</WorkbenchStatus>
          <Button type="button" size="sm" variant="ghost" className="ml-auto px-2 min-[880px]:hidden"
            onClick={() => roleHeading.current?.focus()}>
            查看用途 <ArrowDown aria-hidden="true" data-icon="inline-end" />
          </Button>
        </div>
        {previewed && preview.status === "ready" ? (
          <div className="flex h-[clamp(8rem,26dvh,13rem)] min-w-0 min-[880px]:h-[clamp(12rem,38dvh,28rem)]">
            <SheetView key={identity.sheetIndex} preview={preview.data} marks={[]} mode="range" />
          </div>
        ) : (
          <div className="p-3">
            {!known ? <p role="alert" className="text-sm text-destructive">无法唯一确定此页签，不提供登记。</p>
              : preview.status === "loading" ? <Reading>正在读取选中的原始页签…</Reading>
                : <ReadError text="未读到所选页签的预览。核对成功前不能登记用途。" retry={retry} />}
          </div>
        )}
      </section>
      <section aria-label="参考页用途" className="grid min-w-0 content-start gap-3 rounded-lg border bg-card p-3">
        <h3 ref={roleHeading} tabIndex={-1} className="rounded-sm text-sm font-semibold focus-visible:outline-2 focus-visible:outline-ring">
          工作表用途
        </h3>
        <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1.5 text-sm">
          <dt className={LABEL}>原件声明</dt><dd className="min-w-0 wrap-anywhere">{sourceRole(active.sourceClassification)}</dd>
          <dt className={LABEL}>人审登记</dt><dd className="min-w-0 wrap-anywhere">
            {!decision ? "未登记" : decision.sheetKind ? roleName(decision.sheetKind) : "已撤销"}
          </dd>
          {decision && <><dt className={LABEL}>审计记录</dt>
            <dd className="min-w-0 wrap-anywhere">#{decision.decisionId} · {decision.by} · <time dateTime={decision.at}>{decision.at}</time></dd></>}
          {decision?.sheetKind === "continuation" && <><dt className={LABEL}>工序主页</dt>
            <dd className="min-w-0 wrap-anywhere">{decision.parentSheet ? sheetName(decision.parentSheet) : "尚未关联"}</dd></>}
        </dl>
        {active.hidden ? <p className="text-xs text-muted-foreground">原件中的隐藏页只读，不能作为续页主页。</p>
          : readOnly ? <p className="text-xs text-muted-foreground">本版式已写入公司库，这里只查看历史。</p>
            : <RoleEditor {...{ draftId, active, previewed, decision, parents, dependents, onSending, onIssue, onSaved }} />}
        <RoleHistory key={decision?.decisionId ?? "none"} draftId={draftId} entry={active} />
      </section>
    </div>
  );
}

function RoleEditor({ draftId, active, previewed, decision, parents, dependents, onSending, onIssue, onSaved }: {
  draftId: string; active: ReferenceRoleSheet; previewed: boolean; decision?: ReferenceRoleDecision;
  parents: ReferenceRoleSheet[]; dependents: ReferenceRoleSheet[];
  onSending: (value: boolean) => void; onIssue: (kind: WriteIssue) => void; onSaved: (decision: ReferenceRoleDecision) => void;
}) {
  const choices = editableRoles(active, parents.length, dependents.length);
  const [form, setForm] = useState<"set" | "revoke">();
  const [kind, setKind] = useState<SheetKind | "">("");
  const [parent, setParent] = useState("");
  const [by, setBy] = useState(engineerName);
  const [busy, setBusy] = useState(false);
  const submitting = useRef(false);
  const openTrigger = useRef<HTMLButtonElement>(null);
  const revokeTrigger = useRef<HTMLButtonElement>(null);
  const kindInput = useRef<HTMLSelectElement>(null);
  const auditor = useRef<HTMLInputElement>(null);
  const canceled = useRef<"set" | "revoke" | undefined>(undefined);
  useLayoutEffect(() => {
    if (form === "set") kindInput.current?.focus();
    else if (form === "revoke") auditor.current?.focus();
    else if (canceled.current) {
      (canceled.current === "set" ? openTrigger.current : revokeTrigger.current)?.focus();
      canceled.current = undefined;
    }
  }, [form]);
  const parentSheet = kind === "continuation" && decision
    ? parents.find((entry) => String(entry.identity.sheetIndex) === parent)?.identity : undefined;
  const editable = previewed && !busy;
  const valid = !!form && previewed && !!by.trim() && (form === "revoke" ? !!decision?.sheetKind && !dependents.length
    : kind !== "" && choices.includes(kind) && (!(kind === "continuation" && decision) || !!parentSheet) &&
      (!decision || decision.sheetKind !== kind || !sameSheet(decision.parentSheet, parentSheet)));

  function begin(action: "set" | "revoke") {
    setForm(action);
    setKind("");
    setParent("");
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!valid || submitting.current) return;
    const { identity } = active;
    const byName = by.trim();
    submitting.current = true;
    setBusy(true);
    onSending(true);
    try {
      const result = form === "revoke" && decision
        ? await editReferenceRole(draftId, { identity, expectedDecisionId: decision.decisionId, change: { kind: "revoke" }, by: byName })
        : kind ? decision ? await editReferenceRole(draftId, {
          identity, expectedDecisionId: decision.decisionId, change: { kind: "set", sheetKind: kind, parentSheet }, by: byName,
        }) : await registerReferenceRole(draftId, { identity, sheetKind: kind, by: byName }) : undefined;
      if (!result) return;
      if (!sameSheet(result.identity, identity)) { onIssue("stale"); return; }
      rememberEngineer(byName);
      onSaved(result);
    } catch (error) {
      const status = error instanceof ApiError ? error.status : undefined;
      onIssue(status === 409 ? "stale" : status === 403 ? "forbidden" : "unknown");
    } finally {
      submitting.current = false;
      setBusy(false);
      onSending(false);
    }
  }

  return (
    <>
      {!parents.length && <p className="text-xs text-muted-foreground">还没有同一原件中已人工确认的可见工序主页，暂不能登记或关联续页。</p>}
      {dependents.length > 0 && <p className="text-xs text-muted-foreground">有 {dependents.length} 张续页关联此页，请先更正或撤销续页再撤销主页。</p>}
      {!form ? <div className="flex flex-wrap gap-2">
        <Button ref={openTrigger} type="button" size="sm" disabled={!editable || choices.length === 0} onClick={() => begin("set")}>
          {!decision ? "登记用途" : decision.sheetKind ? "更正用途" : "重新登记用途"}
        </Button>
        {decision?.sheetKind && <Button ref={revokeTrigger} type="button" variant="outline" size="sm" disabled={!editable || !!dependents.length}
          onClick={() => begin("revoke")}>撤销用途</Button>}
      </div> : (
        <form aria-label="确认本地人审用途" className="grid min-w-0 gap-3 rounded-md border bg-muted/30 p-3" onSubmit={(event) => void submit(event)}>
          {form === "set" ? <>
            <Field>
              <FieldLabel htmlFor="reference-kind">人工确认的用途</FieldLabel>
              <select ref={kindInput} id="reference-kind" className={SELECT} value={kind} disabled={busy}
                onChange={(event) => { setKind(event.currentTarget.value as SheetKind | ""); setParent(""); }}>
                <option value="">选择已核对的用途</option>
                {choices.map((choice) => <option key={choice} value={choice}>{roleName(choice)}</option>)}
              </select>
            </Field>
            {kind === "continuation" && (decision ? <Field>
              <FieldLabel htmlFor="reference-parent">确认关联的工序主页</FieldLabel>
              <select id="reference-parent" className={SELECT} value={parent} disabled={busy} onChange={(event) => setParent(event.currentTarget.value)}>
                <option value="">选择同一原件的已确认主页</option>
                {parents.map((entry) => <option key={entry.identity.sheetIndex} value={entry.identity.sheetIndex}>{sheetName(entry.identity)}</option>)}
              </select>
            </Field> : <p className="text-xs text-muted-foreground">首次只登记续页用途；如需关联主页，登记后另行明确确认。</p>)}
          </> : <p className="text-sm">撤销当前人审用途，不删除原件、原始声明或历史决定。</p>}
          <Field>
            <FieldLabel htmlFor="reference-by">登记人</FieldLabel>
            <Input ref={auditor} id="reference-by" value={by} readOnly={busy} onChange={(event) => setBy(event.currentTarget.value)} />
          </Field>
          <div className="flex flex-wrap justify-end gap-2">
            <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => {
              canceled.current = form;
              setForm(undefined);
            }}>取消编辑</Button>
            <Button type="submit" size="sm" disabled={!valid} aria-disabled={busy || undefined}>
              {busy && <Spinner aria-hidden="true" />}{form === "revoke" ? "确认撤销" : decision ? "确认更新" : "确认登记"}
            </Button>
          </div>
        </form>
      )}
    </>
  );
}

function RoleHistory({ draftId, entry }: { draftId: string; entry: ReferenceRoleSheet }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="border-t pt-2">
      <Button type="button" size="sm" variant="ghost" aria-expanded={open}
        onClick={() => setOpen((value) => !value)}><History data-icon="inline-start" />人审决定历史</Button>
      {open && <HistoryResults draftId={draftId} entry={entry} />}
    </div>
  );
}

function HistoryResults({ draftId, entry }: { draftId: string; entry: ReferenceRoleSheet }) {
  const { identity } = entry;
  const read = useCallback((signal: AbortSignal) => getReferenceRoleHistory(draftId, identity.sheetIndex, signal),
    [draftId, identity.sheetIndex]);
  const { result, retry } = useResource(read);
  if (result.status === "loading") return <Reading>正在查询此页签的人审决定…</Reading>;
  if (result.status === "error") return <ReadError text="暂时无法读取此页签的人审决定。" retry={retry} />;
  const rows = result.data.filter((decision) => sameSheet(identity, decision.identity)).toReversed();
  if (!rows.length) return <p className="mt-2 text-sm text-muted-foreground">此页签没有人审历史。</p>;
  return (
    <ol aria-label="此页签的人审记录" className="mt-2 grid gap-2">
      {rows.map((row) => <li key={row.decisionId} className="min-w-0 rounded-md bg-muted/50 p-2 text-xs wrap-anywhere">
        <strong>#{row.decisionId} · {row.sheetKind ? roleName(row.sheetKind) : "撤销"}</strong>
        <p className="mt-1 text-muted-foreground">{row.by} · <time dateTime={row.at}>{row.at}</time></p>
        {row.parentSheet && <p className="mt-1 text-muted-foreground">关联主页：{sheetName(row.parentSheet)}</p>}
      </li>)}
    </ol>
  );
}
