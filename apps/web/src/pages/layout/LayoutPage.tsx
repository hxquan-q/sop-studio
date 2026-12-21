import { FileSpreadsheet, X } from "lucide-react";
import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Field, FieldLabel, FieldLegend, FieldSet } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Spinner } from "@/components/ui/spinner";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { checkLayoutDraft, commitLayoutDraft, errorText, getLayoutDraft, getLibrary } from "../../lib/api";
import { announceWrites, engineerName, rememberEngineer } from "../../lib/chat";
import { useResource } from "../../lib/useResource";
import type { Layout } from "../../model/Layout";
import type { LayoutCheck } from "../../model/LayoutCheck";
import type { LayoutDraft } from "../../model/LayoutDraft";
import type { SheetMap } from "../../model/SheetMap";
import { isCandidate, newCheckbox, tableRanges, withField, withTable, type Pending, type Regions } from "./draft";
import { fieldLabels, tableLabels, tableOrder, type TableKey } from "./labels";
import { LayoutForm } from "./LayoutForm";
import { cellRange, indexSheet, mergeAt, parseCell, parseRange, rangeName, tableColumns } from "./sheet";
import { SheetView, type Mark, type PickMode, type ShapeTone } from "./SheetView";
import { ReferenceRoleReview } from "./ReferenceRoleReview";
import { TemplateSwap } from "./TemplateSwap";
import { useLayoutDraft } from "./useLayoutDraft";

const SAVE_LABELS = { idle: "", saving: "正在保存", saved: "已保存" } as const;
const NO_REGIONS: Regions = { materials: [], tools: [], history: [] };
const ERROR = "text-destructive wrap-anywhere";
const DONE = "text-success wrap-anywhere";
const ISSUE = "flex w-full gap-2 rounded-sm border border-transparent bg-destructive-soft px-2 py-1.5 text-left text-sm text-foreground";

function Failed({ error, retry }: { error: string; retry: () => void }) {
  return (
    <div className="grid h-full content-start justify-items-center gap-5 overflow-auto px-5 py-[clamp(24px,6vh,68px)]">
      <p className={ERROR} role="alert">{error}</p>
      <Button type="button" variant="outline" onClick={retry}>重试</Button>
    </div>
  );
}

function Loading({ label = "读取中" }: { label?: string }) {
  return <div className="grid h-full place-items-center"><Spinner className="size-6" aria-label={label} /></div>;
}

function placeAt(list: readonly string[][], at: number, columns: string[]): string[][] {
  return Array.from({ length: Math.max(list.length, at + 1) }, (_, index) => index === at ? columns : list[index] ?? []);
}

export function LayoutPage({ draftId }: { draftId: string }) {
  const loader = useCallback(async (signal: AbortSignal) => {
    const [draft, library] = await Promise.all([getLayoutDraft(draftId, signal), getLibrary(signal)]);
    return { draft, layouts: library?.layouts ?? [] };
  }, [draftId]);
  const { result, retry } = useResource(loader);
  if (result.status === "loading") return <Loading />;
  if (result.status === "error") return <Failed error={result.error} retry={retry} />;
  return <Workbench initial={result.data.draft} layouts={result.data.layouts} />;
}

function Workbench({ initial, layouts }: { initial: LayoutDraft; layouts: readonly Layout[] }) {
  const { draft, work, save, preview, retryPreview, committed, switching, edit, changeSheet, flush, lock } = useLayoutDraft(initial);
  const uid = useId();
  const readOnly = Boolean(committed);
  const [mode, setMode] = useState<"new" | "replace">(
    () => !initial.committed && layouts.length > 0 && initial.matches.length > 0 ? "replace" : "new",
  );
  const [pending, setPending] = useState<Pending>();
  const [selection, setSelection] = useState<string>();
  const [regions, setRegions] = useState<Regions>(NO_REGIONS);
  const [check, setCheck] = useState<{ result: LayoutCheck; version: number }>();
  const [issueAt, setIssueAt] = useState<string>();
  const [reveal, setReveal] = useState<{ range: string }>();
  const [showTemplate, setShowTemplate] = useState(false);
  const [busy, setBusy] = useState<"check" | "commit">();
  const [error, setError] = useState("");
  const [by, setBy] = useState(engineerName);
  const [retryingSave, setRetryingSave] = useState(false);
  const saveRetryPending = useRef(false);
  const saveRetry = useRef<HTMLButtonElement>(null);
  const sheetSelector = useRef<HTMLButtonElement>(null);

  async function retrySave() {
    if (saveRetryPending.current || save.status !== "error" || busy || readOnly) return;
    saveRetryPending.current = true;
    setRetryingSave(true);
    try {
      if (await flush() && document.activeElement === saveRetry.current) {
        sheetSelector.current?.focus({ preventScroll: true });
      }
    } finally {
      saveRetryPending.current = false;
      setRetryingSave(false);
    }
  }

  const sheet = preview.status === "ready" ? preview.data : undefined;
  const index = useMemo(() => sheet && indexSheet(sheet), [sheet]);
  const candidates = useMemo(() => sheet?.shapes.filter(isCandidate) ?? [], [sheet]);
  const merges = index?.merges ?? [];
  const { map } = work.layout;
  const template = check?.result.template;
  const shownTemplate = showTemplate ? template : undefined;
  const viewingTemplate = shownTemplate !== undefined;

  const editMap = (change: (map: SheetMap) => SheetMap) =>
    edit((current) => ({ layout: { ...current.layout, map: change(current.layout.map) } }));

  function pick(next?: Pending) {
    setPending(next);
    if (next) setShowTemplate(false);
  }

  function pickCell(cell: string) {
    if (pending?.kind !== "field") return;
    const { field } = pending;
    editMap((current) => ({ ...current, fields: withField(current.fields, field, cell) }));
    setPending(undefined);
  }

  function pickRange(ref: string) {
    setSelection(ref);
    const range = parseRange(ref);
    if (!range) return;
    if (pending?.kind === "slot") {
      editMap((current) => ({ ...current, panelSlots: [...current.panelSlots, ref] }));
      setPending(undefined);
    } else if (pending?.kind === "table") {
      const { table: key, addGroup } = pending;
      const columns = tableColumns(range, merges);
      const group = addGroup ? map[key].groups.length : 0;
      editMap((current) => withTable(current, key, addGroup
        ? { ...current[key], groups: [...current[key].groups, []] }
        : { ...current[key], firstRow: range.r1, rows: range.r2 - range.r1 + 1, groups: [[]] }));
      setRegions((current) => ({ ...current, [key]: addGroup ? placeAt(current[key], group, columns) : [columns] }));
      setPending(undefined);
    }
  }

  function pickShape(id: number) {
    const shape = candidates.find((item) => item.id === id);
    if (pending?.kind !== "checkbox" || !shape) return;
    edit((current) => ({ checkboxes: [...current.checkboxes, newCheckbox(shape, candidates)] }));
    setPending(undefined);
  }

  function removeGroup(key: TableKey, group: number) {
    editMap((current) => withTable(current, key, {
      ...current[key],
      groups: current[key].groups.filter((_, index) => index !== group),
    }));
    setRegions((current) => ({ ...current, [key]: current[key].filter((_, index) => index !== group) }));
  }

  function clearTable(key: TableKey) {
    editMap((current) => withTable(current, key, { ...current[key], firstRow: 0, rows: 0, groups: [] }));
    setRegions((current) => ({ ...current, [key]: [] }));
  }

  function selectSheet(next: string) {
    setPending(undefined);
    setSelection(undefined);
    setRegions(NO_REGIONS);
    setCheck(undefined);
    setIssueAt(undefined);
    setShowTemplate(false);
    changeSheet(next);
  }

  async function runCheck() {
    const version = work.version;
    setBusy("check");
    setError("");
    try {
      if (!(await flush())) return;
      setCheck({ result: await checkLayoutDraft(draft.id), version });
      setIssueAt(undefined);
      setShowTemplate(false);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(undefined);
    }
  }

  async function commit() {
    const name = by.trim();
    setBusy("commit");
    setError("");
    try {
      await commitLayoutDraft(draft.id, name);
      rememberEngineer(name);
      lock(work.layout.id.trim());
      setPending(undefined);
      announceWrites([]);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(undefined);
    }
  }

  const marks: Mark[] = [];
  const shapeTones = new Map<number, ShapeTone>();
  const assigned = new Set(work.checkboxes.map((box) => box.shapeId));
  const selectable = new Set(candidates.filter((shape) => !assigned.has(shape.id)).map((shape) => shape.id));
  if (mode === "new" && !viewingTemplate) {
    for (const { cell } of map.fields) {
      const at = parseCell(cell);
      if (at) marks.push({ range: rangeName(mergeAt(merges, at) ?? cellRange(at)), tone: "field" });
    }
    for (const key of tableOrder) {
      for (const range of tableRanges(map[key], regions[key], merges)) marks.push({ range, tone: "table" });
    }
    for (const slot of map.panelSlots) marks.push({ range: slot, tone: "slot" });
    for (const id of check?.result.removed ?? []) shapeTones.set(id, "removed");
    for (const id of assigned) shapeTones.set(id, "checkbox");
    if (pending?.kind === "checkbox") for (const id of selectable) shapeTones.set(id, "candidate");
  }
  if (issueAt) marks.push({ range: issueAt, tone: "issue" });
  if (selection) marks.push({ range: selection, tone: "selection" });

  const pickMode: PickMode = pending?.kind === "field" ? "cell" : pending?.kind === "checkbox" ? "shape" : "range";
  const pendingLabel = pending?.kind === "field" ? `点格指认 · ${fieldLabels[pending.field]}`
    : pending?.kind === "table" ? `框选区域 · ${tableLabels[pending.table]}${pending.addGroup ? "（新组）" : ""}`
    : pending?.kind === "slot" ? "框选区域 · 放图区域"
    : pending?.kind === "checkbox" ? "点选形状 · 勾选框"
    : undefined;

  useEffect(() => {
    if (!pending) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      event.preventDefault();
      setPending(undefined);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [pending]);

  // 只有检查之后没再改动，检查结果才算数。
  const fresh = check && check.version === work.version ? check.result : undefined;
  const canCommit = !readOnly && busy === undefined && !switching && fresh?.issues.length === 0 && by.trim() !== "";
  const saveLabel = save.status === "error" ? `保存出错：${save.error}` : SAVE_LABELS[save.status];

  const toolbar = template && (
    <Tabs value={viewingTemplate ? "template" : "source"} onValueChange={(value) => {
      const next = value === "template";
      setShowTemplate(next);
      if (next) setPending(undefined);
    }}>
      <TabsList>
        <TabsTrigger value="source">原件</TabsTrigger>
        <TabsTrigger value="template">空白母版</TabsTrigger>
      </TabsList>
    </Tabs>
  );

  const pickStatus = pendingLabel && !viewingTemplate ? (
    <div role="status" className="inline-flex items-center gap-1.5 rounded-full border border-primary/35 bg-primary-soft px-2.5 py-0.5 text-xs font-medium text-primary">
      <span>{pendingLabel}</span>
      <button type="button" aria-label="取消指认" className="inline-flex size-4 items-center justify-center rounded-full hover:bg-primary/15"
        onClick={() => setPending(undefined)}>
        <X className="size-3" aria-hidden="true" />
      </button>
    </div>
  ) : undefined;

  return (
    <div className="flex h-full min-h-0 flex-1 flex-col">
      <header className="flex flex-wrap items-center gap-x-3 gap-y-2 border-b bg-card px-4 py-2.5">
        <span className="inline-flex min-w-0 items-center gap-1.5 font-semibold">
          <FileSpreadsheet className="size-4" aria-hidden="true" /><span className="max-w-70 truncate">{draft.fileName}</span>
        </span>
        <Select value={work.sheet} disabled={readOnly || busy !== undefined} onValueChange={selectSheet}>
          <SelectTrigger ref={sheetSelector} size="sm" className="max-w-55 min-w-30" aria-label="工作表"><SelectValue /></SelectTrigger>
          <SelectContent>
            {draft.sheets.map((name) => <SelectItem key={name} value={name}>{name}</SelectItem>)}
          </SelectContent>
        </Select>
        <ReferenceRoleReview draftId={draft.id} name={draft.fileName} sha={draft.source.sha256} defaultSheet={work.sheet}
          readOnly={readOnly} disabled={busy !== undefined || switching} />
        {!readOnly && layouts.length > 0 && (
          <Tabs value={mode} onValueChange={(value) => {
            setMode(value === "replace" ? "replace" : "new");
            setPending(undefined);
          }}>
            <TabsList>
              <TabsTrigger value="new">新建版式</TabsTrigger>
              <TabsTrigger value="replace">换母版</TabsTrigger>
            </TabsList>
          </Tabs>
        )}
        <div className="ml-auto flex min-w-0 flex-wrap items-center justify-end gap-2">
          <span className="min-w-0 text-xs text-muted-foreground wrap-anywhere data-[state=error]:text-destructive"
            role={save.status === "error" ? "alert" : "status"} data-state={save.status}>{saveLabel}</span>
          {!readOnly && (save.status === "error" || retryingSave) && (
            <Button ref={saveRetry} type="button" variant="outline" size="sm" aria-disabled={retryingSave || !!busy}
              onClick={() => void retrySave()}>重试保存</Button>
          )}
        </div>
      </header>
      <div className="grid min-h-0 flex-1 grid-cols-[minmax(0,1fr)_minmax(320px,400px)] @max-[880px]/canvas:grid-cols-1 @max-[880px]/canvas:grid-rows-[minmax(360px,60%)_auto] @max-[880px]/canvas:overflow-auto">
        <div className="flex min-h-0 min-w-0 flex-col bg-canvas">
          {switching ? (
            save.status === "error" ? (
              <p className="grid h-full place-items-center p-4 text-sm text-muted-foreground">工作表尚未切换</p>
            ) : <Loading label="正在切换工作表" />
          ) : preview.status === "loading" ? (
            <Loading />
          ) : preview.status === "error" ? (
            <Failed error={preview.error} retry={retryPreview} />
          ) : (
            <SheetView preview={shownTemplate ?? preview.data} mode={viewingTemplate ? "range" : pickMode}
              marks={marks} shapeTones={shapeTones} selectable={selectable} reveal={reveal} toolbar={toolbar} status={pickStatus}
              onCell={pickCell} onRange={pickRange} onShape={pickShape} />
          )}
        </div>
        <aside className="grid min-h-0 content-start gap-4 overflow-auto border-l bg-card p-4 @max-[880px]/canvas:overflow-visible @max-[880px]/canvas:border-t @max-[880px]/canvas:border-l-0"
          aria-label={mode === "replace" ? "换母版" : "版式"}>
          {committed && <p className={DONE} role="status">已写入公司库 <code className="font-mono">{committed}</code></p>}
          {mode === "replace" && !readOnly ? (
            <TemplateSwap key={draft.sheet} draftId={draft.id} layouts={layouts} matches={draft.matches} disabled={switching} />
          ) : (
            <>
              <LayoutForm layout={work.layout} checkboxes={work.checkboxes} shapes={sheet?.shapes ?? []}
                texts={index?.texts ?? new Map<string, string>()} regions={regions} pending={pending} selection={selection}
                disabled={readOnly || switching} pick={pick}
                onReveal={(range) => { setReveal({ range }); setShowTemplate(false); }}
                editLayout={(change) => edit((state) => ({ layout: change(state.layout) }))}
                editCheckboxes={(change) => edit((state) => ({ checkboxes: change(state.checkboxes) }))}
                removeGroup={removeGroup} clearTable={clearTable} />
              {!readOnly && (
                <FieldSet className="min-w-0 gap-2.5" disabled={switching}>
                  <FieldLegend variant="label" className="font-semibold">检查与写入</FieldLegend>
                  <div className="flex flex-wrap items-center gap-2">
                    <Button type="button" variant="outline" disabled={busy !== undefined} onClick={() => void runCheck()}>
                      {busy === "check" && <Spinner />}检查
                    </Button>
                  </div>
                  {check && check.result.issues.length > 0 && (
                    <ul className="grid gap-1" aria-label="检查结果">
                      {check.result.issues.map((issue, at) => {
                        const where = issue.at;
                        return (
                          <li key={at}>
                            {where ? (
                              <button type="button" className={`${ISSUE} cursor-pointer aria-[current=true]:border-destructive`}
                                aria-current={issueAt === where ? "true" : undefined} onClick={() => {
                                  setIssueAt(where);
                                  setReveal({ range: where });
                                  setShowTemplate(false);
                                }}>
                                <code className="font-mono text-xs">{where}</code><span>{issue.message}</span>
                              </button>
                            ) : <span className={ISSUE}>{issue.message}</span>}
                          </li>
                        );
                      })}
                    </ul>
                  )}
                  {fresh?.issues.length === 0 && <p className={DONE} role="status">检查通过</p>}
                  <div className="flex items-end gap-2">
                    <Field className="flex-1 gap-1.5">
                      <FieldLabel htmlFor={`${uid}-by`}>署名</FieldLabel>
                      <Input id={`${uid}-by`} value={by} onChange={(event) => setBy(event.currentTarget.value)} />
                    </Field>
                    <Button type="button" disabled={!canCommit} onClick={() => void commit()}>
                      {busy === "commit" && <Spinner />}写入公司库
                    </Button>
                  </div>
                </FieldSet>
              )}
            </>
          )}
          {error && <p className={ERROR} role="alert">{error}</p>}
        </aside>
      </div>
    </div>
  );
}
