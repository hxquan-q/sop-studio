import { Plus, Trash2 } from "lucide-react";
import { useId, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Field, FieldLabel, FieldLegend, FieldSet } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { errorText } from "../../lib/api";
import { panelPosition, viewPurposeLabels } from "../../lib/labels";
import type { IngestRecord } from "../../model/IngestRecord";
import type { Page } from "../../model/Page";
import type { Side } from "../../model/Side";
import type { ViewOrder } from "../../model/ViewOrder";
import type { ViewPurpose } from "../../model/ViewPurpose";
import { selectClass } from "./form";
import { EditorForm } from "./EditorForm";

export function focusGroups(page: Page, ingest: IngestRecord) {
  return page.materials.flatMap((material) => {
    const row = ingest.bom.find((line) => line.partNo === material.partNo &&
      material.sources.some((source) => source.kind === "bom" && source.reference === line.source.reference));
    const candidates = row && ingest.matches.lines.find((line) => line.row === row.row)?.candidates;
    return row && candidates?.length ? [{ row: row.row, material, candidates }] : [];
  });
}

/** 拾取到的实例对应的焦点选项：实例本身是候选就用它，否则用包含它的最深一级候选；都不是时为空。 */
export function pickedFocus(groups: ReturnType<typeof focusGroups>, occurrence: string) {
  let best: { option: string; depth: number } | undefined;
  for (const { row, candidates } of groups) {
    for (const { occurrenceId } of candidates) {
      if (occurrence !== occurrenceId && !occurrence.startsWith(`${occurrenceId}/`)) continue;
      const depth = occurrenceId.split("/").length;
      if (!best || depth > best.depth) best = { option: `${row}:${occurrenceId}`, depth };
    }
  }
  return best?.option;
}

/** 三维视图送来的焦点选项；`seq` 每次填入加一，同一选项也能再填。 */
export type FocusFill = { option: string; seq: number };

/**
 * `currentView` 在三维预览载入模型后给出，读当前视角的观察方向；用当前视角时只出正面图。
 */
export function RenderForm({ page, ingest, slots, start, close, fill, currentView }: {
  page: Page;
  ingest: IngestRecord;
  slots: string[];
  start: (order: ViewOrder) => Promise<void>;
  close: () => void;
  fill?: FocusFill;
  currentView?: () => [number, number, number];
}) {
  const fieldId = useId();
  const groups = focusGroups(page, ingest);
  const [purpose, setPurpose] = useState<ViewPurpose>(groups.length ? "localAssembly" : "overview");
  const [chosenSide, setSide] = useState<Side>("front");
  const [chosenFigurePage, setFigurePage] = useState(1);
  const [selectedView, setSelectedView] = useState<typeof currentView>();
  const viewing = selectedView !== undefined;
  const side: Side = viewing ? "front" : chosenSide;
  const [rows, setRows] = useState<number[]>([0]);
  const [nextId, setNextId] = useState(1);
  const [chosen, setChosen] = useState<Record<number, string>>({});
  const [filled, setFilled] = useState(fill?.seq);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState("");
  if (fill && fill.seq !== filled) {
    setFilled(fill.seq);
    if (purpose === "overview") setPurpose("localAssembly");
    if (!rows.some((row) => chosen[row] === fill.option)) {
      const empty = rows.find((row) => !chosen[row]);
      if (empty !== undefined) {
        setChosen({ ...chosen, [empty]: fill.option });
      } else {
        setRows([...rows, nextId]);
        setChosen({ ...chosen, [nextId]: fill.option });
        setNextId(nextId + 1);
      }
    }
  }
  const positions = page.panels.flatMap(({ id }) => panelPosition(page.id, id) ?? []);
  const figurePages = [...new Set([1, ...positions.map((position) => position.figurePage ?? 1)])].sort((a, b) => a - b);
  const nextFigurePage = figurePages.at(-1)! + 1;
  const figurePage = chosenFigurePage === nextFigurePage || figurePages.includes(chosenFigurePage) ? chosenFigurePage : 1;
  const slotOptions = side === "both" ? slots.slice(0, -1) : slots;
  const occupied = (slot: number) => positions.some((position) =>
    (position.figurePage ?? 1) === figurePage && position.slot === slot + 1);
  const freeSlot = slotOptions.findIndex((_, slot) => !occupied(slot) && (side !== "both" || !occupied(slot + 1)));
  const slotLabel = (slot: number) => {
    return `图位 ${slot + 1} · ${slots[slot]}${occupied(slot) ? "（替换）" : ""}`;
  };

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (submitting) return;
    if (viewing && selectedView !== currentView) {
      setError("三维预览已变更，请重新选择或取消「用当前视角」");
      return;
    }
    const form = new FormData(event.currentTarget);
    const field = (name: string) => String(form.get(name) ?? "").trim();
    const focus = purpose === "overview" ? [] : rows.map((row) => {
      // No parsing of CAD instance identifiers: they are opaque and may include separators.
      const value = field(`focus-${row}`);
      for (const group of groups) {
        const candidate = group.candidates.find((item) => `${group.row}:${item.occurrenceId}` === value);
        if (candidate) return { occurrence: candidate.occurrenceId, label: field(`label-${row}`) || group.material.name };
      }
      return { occurrence: "", label: "" };
    });
    if (focus.some((item) => !item.occurrence)) {
      setError("请选择装配实例");
      return;
    }
    if (new Set(focus.map((item) => item.occurrence)).size !== focus.length) {
      setError("同一装配实例只需选择一次");
      return;
    }
    setSubmitting(true);
    setError("");
    try {
      await start({
        purpose, side, slot: Number(field("slot")), intent: field("intent"), focus,
        ...(figurePage > 1 ? { figurePage } : {}),
        viewDirection: selectedView?.(),
      });
      close();
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setSubmitting(false);
    }
  }

  return <EditorForm title="生成工序图" sheetName={page.sheetName} submit={submit} submitLabel={submitting ? "正在提交…" : "开始出图"}
    cancelLabel="返回工序" busy={submitting} close={close} error={error}>
    <FieldSet className="gap-3" disabled={submitting}>
      <div className="grid grid-cols-2 gap-3">
        <Field>
          <FieldLabel htmlFor={`${fieldId}-purpose`}>图示用途</FieldLabel>
          <select id={`${fieldId}-purpose`} className={selectClass} value={purpose}
            onChange={(event) => setPurpose(event.target.value as ViewPurpose)}>
            {Object.entries(viewPurposeLabels).map(([value, label]) => <option key={value} value={value}
              disabled={value !== "overview" && !groups.length}>{label}</option>)}
          </select>
        </Field>
        <Field>
          <FieldLabel htmlFor={`${fieldId}-side`}>观察方向</FieldLabel>
          <select id={`${fieldId}-side`} className={selectClass} name="side" value={side} disabled={viewing} onChange={(event) => setSide(event.target.value as Side)}>
            <option value="front">正面</option>
            <option value="back">背面</option>
            <option value="both" disabled={slots.length < 2}>正反两面</option>
          </select>
        </Field>
      </div>
      {(currentView || viewing) && <Field orientation="horizontal">
        <Checkbox id={`${fieldId}-current-view`} checked={viewing}
          onCheckedChange={(checked) => setSelectedView(() => checked === true ? currentView : undefined)} />
        <FieldLabel htmlFor={`${fieldId}-current-view`}>用当前视角</FieldLabel>
      </Field>}
      <div className="grid grid-cols-[minmax(0,2fr)_minmax(0,3fr)] gap-3">
        <Field>
          <FieldLabel htmlFor={`${fieldId}-figure-page`}>图纸页</FieldLabel>
          <select id={`${fieldId}-figure-page`} className={selectClass} value={figurePage}
            onChange={(event) => setFigurePage(Number(event.target.value))}>
            {figurePages.map((number) => <option key={number} value={number}>第 {number} 张</option>)}
            <option value={nextFigurePage}>新增第 {nextFigurePage} 张</option>
          </select>
        </Field>
        <Field>
          <FieldLabel htmlFor={`${fieldId}-slot`}>工作表图位</FieldLabel>
          <select id={`${fieldId}-slot`} className={selectClass} key={`${side}:${figurePage}`} name="slot" defaultValue={Math.max(0, freeSlot)}>
            {slotOptions.map((slot, index) => <option key={slot} value={index}>
              {slotLabel(index)}{side === "both" ? ` / ${slotLabel(index + 1)}` : ""}
            </option>)}
          </select>
        </Field>
      </div>
      {slots.length > 0 && (
        <div aria-hidden="true" className="flex flex-wrap items-center gap-1.5 text-[11px]">
          {slots.map((slot, index) => {
            const used = occupied(index);
            return (
              <span key={slot} className={used
                ? "inline-flex items-center gap-1 rounded-full border border-primary/35 bg-primary-soft px-2 py-0.5 font-mono text-primary"
                : "inline-flex items-center gap-1 rounded-full border border-dashed border-border bg-muted/30 px-2 py-0.5 font-mono text-muted-foreground"}>
                <span>{index + 1} · {slot}</span>
                <span>{used ? "已有" : "空闲"}</span>
              </span>
            );
          })}
        </div>
      )}
      <Field>
        <FieldLabel htmlFor={`${fieldId}-intent`}>图示说明</FieldLabel>
        <Input id={`${fieldId}-intent`} name="intent" required defaultValue={page.header.operationName} />
      </Field>
    </FieldSet>
    {!groups.length && <div className="text-sm text-muted-foreground">未找到本工序用料的装配实例，仅可生成整机图</div>}
    {purpose !== "overview" && <FieldSet className="gap-3" disabled={submitting}>
      <FieldLegend variant="label">焦点零件</FieldLegend>
      {rows.map((row, index) => <div className="flex flex-col gap-2 rounded-md border p-2.5" key={row}>
        <header className="flex items-center justify-between gap-2">
          <h3 className="text-sm font-medium">零件 {index + 1}</h3>
          {rows.length > 1 && <Tooltip>
            <TooltipTrigger asChild>
              <Button type="button" variant="ghost" size="icon-sm" aria-label={`移除零件 ${index + 1}`}
                onClick={() => setRows(rows.filter((value) => value !== row))}><Trash2 /></Button>
            </TooltipTrigger>
            <TooltipContent>移除零件 {index + 1}</TooltipContent>
          </Tooltip>}
        </header>
        <Field>
          <FieldLabel htmlFor={`${fieldId}-focus-${row}`}>装配实例</FieldLabel>
          <select id={`${fieldId}-focus-${row}`} className={selectClass} name={`focus-${row}`} required
            value={chosen[row] ?? ""} onChange={(event) => setChosen({ ...chosen, [row]: event.target.value })}>
            <option value="">选择实例</option>
            {groups.map(({ row: bomRow, material, candidates }) => <optgroup key={bomRow} label={`${material.name} · ${material.partNo}`}>
              {candidates.map((candidate) => <option key={candidate.occurrenceId} value={`${bomRow}:${candidate.occurrenceId}`}>
                {candidate.path.slice(1).join(" / ") || candidate.path[0]} · {candidate.occurrenceId}
                {candidate.basis.kind === "name" ? "（仅名称匹配）"
                  : candidate.basis.kind === "similar" ? "（写法相近）"
                  : candidate.basis.kind === "drawing" && candidate.basis.needsConfirmation ? "（核对版次）" : ""}
              </option>)}
            </optgroup>)}
          </select>
        </Field>
        <Field>
          <FieldLabel htmlFor={`${fieldId}-label-${row}`}>标注文字</FieldLabel>
          <Input id={`${fieldId}-label-${row}`} name={`label-${row}`} placeholder="默认使用物料名称" />
        </Field>
      </div>)}
      <div className="flex flex-wrap items-center gap-2">
        <Button type="button" variant="outline" onClick={() => { setRows([...rows, nextId]); setNextId(nextId + 1); }}>
          <Plus data-icon="inline-start" />添加焦点零件
        </Button>
      </div>
    </FieldSet>}
  </EditorForm>;
}
