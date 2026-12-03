import { Button, IconButton } from "@raystack/apsara";
import { Plus, Trash2 } from "lucide-react";
import { useState, type FormEvent } from "react";
import { errorText } from "../../lib/api";
import { viewPurposeLabels } from "../../lib/labels";
import type { IngestRecord } from "../../model/IngestRecord";
import type { Page } from "../../model/Page";
import type { Side } from "../../model/Side";
import type { ViewOrder } from "../../model/ViewOrder";
import type { ViewPurpose } from "../../model/ViewPurpose";

function focusGroups(page: Page, ingest: IngestRecord) {
  return page.materials.flatMap((material) => {
    const row = ingest.bom.find((line) => line.partNo === material.partNo &&
      material.sources.some((source) => source.kind === "bom" && source.reference === line.source.reference));
    const candidates = row && ingest.matches.lines.find((line) => line.row === row.row)?.candidates;
    return row && candidates?.length ? [{ row: row.row, material, candidates }] : [];
  });
}

export function RenderForm({ page, ingest, slots, start, close }: {
  page: Page;
  ingest: IngestRecord;
  slots: string[];
  start: (order: ViewOrder) => Promise<void>;
  close: () => void;
}) {
  const groups = focusGroups(page, ingest);
  const [purpose, setPurpose] = useState<ViewPurpose>(groups.length ? "localAssembly" : "overview");
  const [side, setSide] = useState<Side>("front");
  const [rows, setRows] = useState<number[]>([0]);
  const [nextId, setNextId] = useState(1);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState("");
  const slotOptions = side === "both" ? slots.slice(0, -1) : slots;
  const occupied = (slot: number) => page.panels.some((panel) => panel.id === `Panel_${page.id}_${slot}`);
  const freeSlot = slotOptions.findIndex((_, slot) => !occupied(slot) && (side !== "both" || !occupied(slot + 1)));
  const slotLabel = (slot: number) => {
    return `图位 ${slot + 1} · ${slots[slot]}${occupied(slot) ? "（替换）" : ""}`;
  };

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (submitting) return;
    const form = new FormData(event.currentTarget);
    const field = (name: string) => String(form.get(name) ?? "").trim();
    const focus = purpose === "overview" ? [] : rows.map((row) => {
      const [bomRow, occurrence = ""] = field(`focus-${row}`).split(":");
      const material = groups.find((group) => group.row === Number(bomRow))?.material;
      return { occurrence, label: field(`label-${row}`) || material?.name };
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
      await start({ purpose, side, slot: Number(field("slot")), intent: field("intent"), focus });
      close();
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setSubmitting(false);
    }
  }

  return <form className="recipe-form" onSubmit={submit}>
    <h2>生成工序图</h2>
    <fieldset className="flow-fields" disabled={submitting}>
      <div className="flow-grid">
        <label>图示用途<select value={purpose} onChange={(event) => setPurpose(event.target.value as ViewPurpose)}>
          {Object.entries(viewPurposeLabels).map(([value, label]) => <option key={value} value={value}
            disabled={value !== "overview" && !groups.length}>{label}</option>)}
        </select></label>
        <label>观察方向<select name="side" value={side} onChange={(event) => setSide(event.target.value as Side)}>
          <option value="front">正面</option>
          <option value="back">背面</option>
          <option value="both" disabled={slots.length < 2}>正反两面</option>
        </select></label>
      </div>
      <label>工作表图位<select key={side} name="slot" defaultValue={Math.max(0, freeSlot)}>
        {slotOptions.map((slot, index) => <option key={slot} value={index}>
          {slotLabel(index)}{side === "both" ? ` / ${slotLabel(index + 1)}` : ""}
        </option>)}
      </select></label>
      <label>图示说明<input name="intent" required defaultValue={page.header.operationName} /></label>
    </fieldset>
    {!groups.length && <div className="flow-status">未找到本工序用料的装配实例，仅可生成整机图</div>}
    {purpose !== "overview" && <fieldset className="flow-fields" disabled={submitting}>
      <legend>焦点零件</legend>
      {rows.map((row, index) => <div className="recipe-row" key={row}>
        <header>
          <h3>零件 {index + 1}</h3>
          {rows.length > 1 && <IconButton type="button" size={2} aria-label={`移除零件 ${index + 1}`}
            onClick={() => setRows(rows.filter((value) => value !== row))}><Trash2 size={15} /></IconButton>}
        </header>
        <label>装配实例<select name={`focus-${row}`} required defaultValue="">
          <option value="">选择实例</option>
          {groups.map(({ row: bomRow, material, candidates }) => <optgroup key={bomRow} label={`${material.name} · ${material.partNo}`}>
            {candidates.map((candidate) => <option key={candidate.occurrenceId} value={`${bomRow}:${candidate.occurrenceId}`}>
              {candidate.path.slice(1).join(" / ") || candidate.path[0]} · {candidate.occurrenceId}
              {candidate.basis.kind === "name" ? "（仅名称匹配）"
                : candidate.basis.kind === "drawing" && candidate.basis.needsConfirmation ? "（核对版次）" : ""}
            </option>)}
          </optgroup>)}
        </select></label>
        <label>标注文字<input name={`label-${row}`} placeholder="默认使用物料名称" /></label>
      </div>)}
      <div className="recipe-add">
        <Button type="button" variant="outline" onClick={() => { setRows([...rows, nextId]); setNextId(nextId + 1); }}>
          <Plus size={14} />添加焦点零件
        </Button>
      </div>
    </fieldset>}
    {error && <p className="flow-error" role="alert">{error}</p>}
    <div className="flow-actions">
      <Button type="submit" disabled={submitting}>{submitting ? "正在提交…" : "开始出图"}</Button>
      <Button type="button" variant="outline" onClick={close} disabled={submitting}>返回工序</Button>
    </div>
  </form>;
}
