import { Button, IconButton } from "@raystack/apsara";
import { Plus, Trash2 } from "lucide-react";
import { useState, type FormEvent } from "react";
import { errorText } from "../../lib/api";
import { formatQuantity, operationKindLabels, sourceKindLabels } from "../../lib/labels";
import type { IngestRecord } from "../../model/IngestRecord";
import type { Operation } from "../../model/Operation";
import type { OperationKind } from "../../model/OperationKind";
import type { Page } from "../../model/Page";
import type { Quantity } from "../../model/Quantity";
import type { RecipeMaterial } from "../../model/RecipeMaterial";
import type { RecipeUpdate } from "../../model/RecipeUpdate";
import type { Source } from "../../model/Source";
import type { SourceKind } from "../../model/SourceKind";
import { protectionNeedsDecision } from "./protection";

type MaterialRow = { id: number; kind: RecipeMaterial["kind"]; reference: string; name?: string; amount?: Quantity; source?: Source };
type ParameterRow = { id: number; name?: string; value?: string; unit?: string; sources?: Source[]; inheritedFrom?: string };

function SourceField({ name, source }: { name: string; source?: Source }) {
  return <div className="recipe-source">
    <label>证据类型<select name={name + "-type"} required defaultValue={source?.kind ?? ""}>
      <option value="">选择类型</option>
      {Object.entries(sourceKindLabels).map(([key, label]) => <option key={key} value={key}>{label}</option>)}
    </select></label>
    <label>出处<input name={name} defaultValue={source?.reference} required /></label>
  </div>;
}

/** Agent 草案转成编辑器行；草案只预填表单，保存仍走工程师本人的配方保存。
 *  草案没写名称的 BOM 行沿用本页同一 BOM 行的现有名称，不让草案悄悄换成 BOM 通用名。 */
function draftMaterial(draft: RecipeUpdate, current: MaterialRow[]): MaterialRow[] {
  return draft.materials.map((line, id) => {
    if (line.kind === "restated") {
      return { id, kind: "restated", reference: line.operationId, name: line.name, amount: { kind: "count", value: line.count }, source: line.basis };
    }
    const reference = String(line.bomRow);
    const name = line.name ?? current.find((row) => row.kind === "bom" && row.reference === reference)?.name;
    return { id, kind: "bom", reference, name, amount: line.quantity, source: line.basis };
  });
}

export function RecipeEditor({ page, operation, route, ingest, locked, save, close, draft, problem }: {
  page: Page;
  operation: Operation;
  route: Operation[];
  ingest: IngestRecord;
  locked: boolean;
  save: (recipe: RecipeUpdate) => Promise<void>;
  close: () => void;
  /** Agent 给出的配方草案。 */
  draft?: RecipeUpdate;
  /** 草案按保存规则核对出的问题。 */
  problem?: string;
}) {
  const prior = route.slice(0, route.findIndex((item) => item.id === operation.id));
  const lastDecision = page.overrides.findLast((entry) => entry.field.kind === "operation" && entry.basis.kind === "engineer");
  const awaitingKind = !lastDecision && ingest.findings.some((finding) => finding.id === `operation:${operation.code}:kind`);
  const [material, setMaterial] = useState<MaterialRow[]>(() => {
    const current: MaterialRow[] = page.materials.map((line, id) => {
      if (line.role.kind === "restated") {
        const { fromOperation } = line.role;
        return { id, kind: "restated", reference: prior.find((op) => op.code === fromOperation)?.id ?? "",
          name: line.name, amount: line.qtyPage, source: line.sources[0] };
      }
      const bom = ingest.bom.find((row) => row.partNo === line.partNo &&
        line.sources.some((source) => row.source.reference === source.reference && source.kind === "bom"));
      return { id, kind: "bom", reference: bom ? String(bom.row) : "", name: line.name,
        amount: line.qtyPage, source: line.sources[1] };
    });
    return draft ? draftMaterial(draft, current) : current;
  });
  const [parameters, setParameters] = useState<ParameterRow[]>(() =>
    (draft?.parameters ?? page.parameters).map((item, id) => ({ ...item, id })));
  const [nextId, setNextId] = useState(() => draft
    ? Math.max(draft.materials.length, draft.parameters.length)
    : Math.max(page.materials.length, page.parameters.length));
  const [noNew, setNoNew] = useState(draft?.noNewMaterial ?? operation.noNewMaterial);
  const [error, setError] = useState("");

  function add(kind: MaterialRow["kind"] | "parameter") {
    if (kind === "parameter") setParameters([...parameters, { id: nextId }]);
    else setMaterial([...material, { id: nextId, kind, reference: "" }]);
    setNextId(nextId + 1);
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const field = (name: string) => String(form.get(name) ?? "").trim();
    const source = (name: string, previous?: Source): Source => {
      const kind = field(name + "-type") as SourceKind;
      const reference = field(name);
      return previous?.kind === kind && previous.reference === reference ? previous : { kind, reference };
    };
    const items: RecipeMaterial[] = material.map((row) => {
      const name = field(`m-name-${row.id}`);
      const raw = field(`m-amount-${row.id}`);
      const basis = source(`m-source-${row.id}`, row.source);
      if (row.kind === "restated") return { kind: "restated", operationId: row.reference, name, count: Number(raw), basis };
      const bom = ingest.bom.find((item) => item.row === Number(row.reference))!;
      const quantity: Quantity = raw === "适量" ? { kind: "asNeeded" } : bom.unit.toUpperCase() === "PC"
        ? { kind: "count", value: Number(raw) }
        : { kind: "measured", value: Number(raw), unit: bom.unit };
      return { kind: "bom", bomRow: bom.row, name: name || undefined, quantity, basis };
    });
    setError("");
    try {
      await save({
        by: field("by"), basis: field("basis"), kind: field("kind") as OperationKind,
        hsf: field("hsf") === "yes", esd: field("esd") === "yes", noNewMaterial: noNew,
        steps: field("steps").split(/\r?\n/).map((step) => step.trim()).filter(Boolean),
        materials: items,
        parameters: parameters.map((row) => ({
          name: field(`p-name-${row.id}`), value: field(`p-value-${row.id}`),
          unit: field(`p-unit-${row.id}`) || undefined, inheritedFrom: row.inheritedFrom,
          sources: [source(`p-source-${row.id}`, row.sources?.[0]), ...row.sources?.slice(1) ?? []],
        })),
      });
      close();
    } catch (failure) {
      setError(errorText(failure));
    }
  }

  return <form className="recipe-form" onSubmit={submit}>
    <h2>工序配方</h2>
    {draft && <p className="recipe-draft-note">已填入 Agent 草案。逐项核对后，以你的姓名保存才会写入配方。</p>}
    {problem && <p className="flow-error" role="alert">草案未通过保存核对：{problem}</p>}
    <fieldset className="flow-fields" disabled={locked}>
      <legend>作业要求</legend>
      <label>工序类别<select name="kind" required defaultValue={draft?.kind ?? (awaitingKind ? "" : operation.kind)}>
        <option value="">待确认</option>
        {Object.entries(operationKindLabels).map(([key, label]) => <option key={key} value={key}>{label}</option>)}
      </select></label>
      <div className="flow-grid">
        {(["hsf", "esd"] as const).map((flag) => <label key={flag}>{flag === "hsf" ? "HSF" : "静电防护"}
          <select name={flag} required defaultValue={draft ? (draft[flag] ? "yes" : "no")
            : protectionNeedsDecision(page, flag) ? "" : page.header[flag] ? "yes" : "no"}>
            <option value="">待确认</option>
            <option value="yes">有</option>
            <option value="no">无</option>
          </select></label>)}
      </div>
      <label>作业步骤（每行一步）<textarea name="steps" rows={4} defaultValue={(draft?.steps ?? page.steps).join("\n")} required /></label>
    </fieldset>
    <fieldset className="flow-fields" disabled={locked}>
      <legend>工序用料</legend>
      <label className="flow-check"><input type="checkbox" checked={noNew} disabled={material.some((row) => row.kind === "bom")}
        onChange={(event) => setNoNew(event.currentTarget.checked)} />无新增投料</label>
      {material.map((row, index) => {
        const bom = row.kind === "bom" ? ingest.bom.find((item) => item.row === Number(row.reference)) : undefined;
        const discretion = bom !== undefined && !bom.qtyProduct;
        return <div className="recipe-row" key={row.id}>
          <header><h3>{row.kind === "bom" ? "BOM 用料" : "前序预制件"}</h3>
            <IconButton type="button" size={2} aria-label={`移除第 ${index + 1} 行用料`}
              onClick={() => setMaterial(material.filter((item) => item.id !== row.id))}><Trash2 size={15} /></IconButton></header>
          <label>{row.kind === "bom" ? "BOM 物料" : "前序工序"}<select required value={row.reference} onChange={(event) => {
            const reference = event.currentTarget.value;
            setMaterial(material.map((item) => item.id === row.id ? { ...item, reference } : item));
          }}>
            <option value="">请选择</option>
            {row.kind === "bom" ? ingest.bom.map((item) => <option value={item.row} key={item.row}>
              {item.partNo} · {item.name}（第 {item.row} 行）
            </option>) : prior.map((item) => <option value={item.id} key={item.id}>{item.code} · {item.name}</option>)}
          </select></label>
          <label>{row.kind === "bom" ? "页面显示名称（选填）" : "预制件名称"}
            <input name={`m-name-${row.id}`} defaultValue={row.name} required={row.kind === "restated"} /></label>
          <label>本工序用量{bom ? `（${bom.unit}）` : ""}
            <input key={row.reference} name={`m-amount-${row.id}`} required
              defaultValue={row.amount?.kind === "asNeeded" ? "适量" : row.amount?.value}
              type={discretion ? "text" : "number"} min="0" step={!bom || bom.unit.toUpperCase() === "PC" ? "1" : "any"}
              pattern={discretion ? "(?:[0-9]+(?:\\.[0-9]+)?|适量)" : undefined} /></label>
          {bom && <div className="recipe-total">BOM 整机用量 <strong>{formatQuantity(bom.qtyProduct ?? undefined) || "未定额"}</strong></div>}
          <SourceField name={`m-source-${row.id}`} source={row.source} />
        </div>;
      })}
      <div className="recipe-add">
        <Button type="button" variant="outline" disabled={noNew} onClick={() => add("bom")}><Plus size={14} />从 BOM 分料</Button>
        {prior.length > 0 && <Button type="button" variant="outline" onClick={() => add("restated")}><Plus size={14} />引用预制件</Button>}
      </div>
    </fieldset>
    <fieldset className="flow-fields" disabled={locked}>
      <legend>工艺参数</legend>
      {parameters.map((row, index) => <div className="recipe-row" key={row.id}>
        <header><h3>参数</h3><IconButton type="button" size={2} aria-label={`移除参数 ${index + 1}`}
          onClick={() => setParameters(parameters.filter((item) => item.id !== row.id))}><Trash2 size={15} /></IconButton></header>
        <label>参数名<input name={`p-name-${row.id}`} defaultValue={row.name} required /></label>
        <div className="flow-grid">
          <label>数值与公差<input name={`p-value-${row.id}`} defaultValue={row.value} required /></label>
          <label>单位<input name={`p-unit-${row.id}`} defaultValue={row.unit} /></label>
        </div>
        <SourceField name={`p-source-${row.id}`} source={row.sources?.[0]} />
      </div>)}
      <Button type="button" variant="outline" onClick={() => add("parameter")}><Plus size={14} />添加参数</Button>
    </fieldset>
    <fieldset className="flow-fields" disabled={locked}>
      <legend>编制记录</legend>
      <label>工程师姓名<input name="by" defaultValue={draft ? "" : lastDecision?.basis.reference} required /></label>
      <label>工序与步骤依据<input name="basis" defaultValue={draft?.basis ?? lastDecision?.basis.note} required /></label>
    </fieldset>
    {error && <p className="flow-error" role="alert">{error}</p>}
    <div className="flow-actions">
      <Button type="submit" disabled={locked}>{locked ? "正在保存…" : "保存工序"}</Button>
      <Button type="button" variant="outline" disabled={locked} onClick={close}>返回检查</Button>
    </div>
  </form>;
}
