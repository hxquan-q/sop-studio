import { Button, Spinner, Tabs } from "@raystack/apsara";
import { FileSpreadsheet } from "lucide-react";
import { useCallback, useMemo, useState } from "react";
import { checkLayoutDraft, commitLayoutDraft, errorText, getLayoutDraft, getLibrary } from "../../lib/api";
import { announceWrites, engineerName, rememberEngineer } from "../../lib/chat";
import { useResource } from "../../lib/useResource";
import type { Layout } from "../../model/Layout";
import type { LayoutCheck } from "../../model/LayoutCheck";
import type { LayoutDraft } from "../../model/LayoutDraft";
import type { SheetMap } from "../../model/SheetMap";
import { isCandidate, newCheckbox, tableRanges, withField, withTable, type Pending, type Regions } from "./draft";
import { tableOrder, type TableKey } from "./labels";
import { LayoutForm } from "./LayoutForm";
import { cellRange, indexSheet, mergeAt, parseCell, parseRange, rangeName, tableColumns } from "./sheet";
import { SheetView, type Mark, type PickMode, type ShapeTone } from "./SheetView";
import { TemplateSwap } from "./TemplateSwap";
import { useLayoutDraft } from "./useLayoutDraft";
import "./layout.css";

const SAVE_LABELS = { idle: "", saving: "正在保存", saved: "已保存" } as const;
const NO_REGIONS: Regions = { materials: [], tools: [], history: [] };

function placeAt(list: readonly string[][], at: number, columns: string[]): string[][] {
  return Array.from({ length: Math.max(list.length, at + 1) }, (_, index) => index === at ? columns : list[index] ?? []);
}

export function LayoutPage({ draftId }: { draftId: string }) {
  const loader = useCallback(async (signal: AbortSignal) => {
    const [draft, library] = await Promise.all([getLayoutDraft(draftId, signal), getLibrary(signal)]);
    return { draft, layouts: library?.layouts ?? [] };
  }, [draftId]);
  const { result, retry } = useResource(loader);
  if (result.status === "loading") return <div className="sop-loading"><Spinner size={3} aria-label="读取中" /></div>;
  if (result.status === "error") {
    return (
      <div className="flow-empty">
        <p className="flow-error" role="alert">{result.error}</p>
        <Button type="button" variant="outline" onClick={retry}>重试</Button>
      </div>
    );
  }
  return <Workbench initial={result.data.draft} layouts={result.data.layouts} />;
}

function Workbench({ initial, layouts }: { initial: LayoutDraft; layouts: readonly Layout[] }) {
  const { draft, work, save, preview, retryPreview, committed, switching, edit, changeSheet, flush, lock } = useLayoutDraft(initial);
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
  // 只有检查之后没再改动，检查结果才算数。
  const fresh = check && check.version === work.version ? check.result : undefined;
  const canCommit = !readOnly && busy === undefined && !switching && fresh?.issues.length === 0 && by.trim() !== "";
  const saveLabel = save.status === "error" ? `保存出错：${save.error}` : SAVE_LABELS[save.status];

  const toolbar = template && (
    <Tabs value={viewingTemplate ? "template" : "source"} variant="segmented" onValueChange={(value) => {
      const next = value === "template";
      setShowTemplate(next);
      if (next) setPending(undefined);
    }}>
      <Tabs.List>
        <Tabs.Tab value="source">原件</Tabs.Tab>
        <Tabs.Tab value="template">空白母版</Tabs.Tab>
      </Tabs.List>
    </Tabs>
  );

  return (
    <div className="layout-page">
      <header className="layout-head">
        <span className="layout-file"><FileSpreadsheet size={15} aria-hidden="true" /><span>{draft.fileName}</span></span>
        <select className="flow-control layout-sheet" aria-label="工作表" value={work.sheet}
          disabled={readOnly || busy !== undefined} onChange={(event) => selectSheet(event.currentTarget.value)}>
          {draft.sheets.map((name) => <option key={name} value={name}>{name}</option>)}
        </select>
        {!readOnly && layouts.length > 0 && (
          <Tabs value={mode} variant="segmented" onValueChange={(value) => {
            setMode(value === "replace" ? "replace" : "new");
            setPending(undefined);
          }}>
            <Tabs.List>
              <Tabs.Tab value="new">新建版式</Tabs.Tab>
              <Tabs.Tab value="replace">换母版</Tabs.Tab>
            </Tabs.List>
          </Tabs>
        )}
        <span className="layout-save" role="status" data-state={save.status}>{saveLabel}</span>
      </header>
      <div className="layout-body">
        <div className="layout-view">
          {preview.status === "loading" ? (
            <div className="sop-loading"><Spinner size={3} aria-label="读取中" /></div>
          ) : preview.status === "error" ? (
            <div className="flow-empty">
              <p className="flow-error" role="alert">{preview.error}</p>
              <Button type="button" variant="outline" onClick={retryPreview}>重试</Button>
            </div>
          ) : (
            <SheetView preview={shownTemplate ?? preview.data} mode={viewingTemplate ? "range" : pickMode}
              marks={marks} shapeTones={shapeTones} selectable={selectable} reveal={reveal} toolbar={toolbar}
              onCell={pickCell} onRange={pickRange} onShape={pickShape} />
          )}
        </div>
        <aside className="layout-side" aria-label={mode === "replace" ? "换母版" : "版式"}>
          {committed && <p className="layout-done" role="status">已写入公司库 <code>{committed}</code></p>}
          {mode === "replace" && !readOnly ? (
            <TemplateSwap key={draft.sheet} draftId={draft.id} layouts={layouts} matches={draft.matches} disabled={switching} />
          ) : (
            <>
              <LayoutForm layout={work.layout} checkboxes={work.checkboxes} shapes={sheet?.shapes ?? []}
                texts={index?.texts ?? new Map<string, string>()} regions={regions} pending={pending} selection={selection}
                disabled={readOnly || switching} pick={pick}
                editLayout={(change) => edit((state) => ({ layout: change(state.layout) }))}
                editCheckboxes={(change) => edit((state) => ({ checkboxes: change(state.checkboxes) }))}
                removeGroup={removeGroup} clearTable={clearTable} />
              {!readOnly && (
                <fieldset className="flow-fields" disabled={switching}>
                  <legend>检查与写入</legend>
                  <div className="flow-actions">
                    <Button type="button" variant="outline" disabled={busy !== undefined} onClick={() => void runCheck()}>
                      {busy === "check" && <Spinner size={1} />}检查
                    </Button>
                  </div>
                  {check && check.result.issues.length > 0 && (
                    <ul className="layout-issues" aria-label="检查结果">
                      {check.result.issues.map((issue, at) => {
                        const where = issue.at;
                        return (
                          <li key={at}>
                            {where ? (
                              <button type="button" aria-current={issueAt === where ? "true" : undefined} onClick={() => {
                                setIssueAt(where);
                                setReveal({ range: where });
                                setShowTemplate(false);
                              }}>
                                <code>{where}</code><span>{issue.message}</span>
                              </button>
                            ) : <span>{issue.message}</span>}
                          </li>
                        );
                      })}
                    </ul>
                  )}
                  {fresh?.issues.length === 0 && <p className="layout-done" role="status">检查通过</p>}
                  <div className="layout-inline">
                    <label>署名<input value={by} onChange={(event) => setBy(event.currentTarget.value)} /></label>
                    <Button type="button" disabled={!canCommit} onClick={() => void commit()}>
                      {busy === "commit" && <Spinner size={1} />}写入公司库
                    </Button>
                  </div>
                </fieldset>
              )}
            </>
          )}
          {error && <p className="flow-error" role="alert">{error}</p>}
        </aside>
      </div>
    </div>
  );
}
