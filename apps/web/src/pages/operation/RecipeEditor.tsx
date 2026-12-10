import { Plus, Trash2 } from "lucide-react";
import { useId, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Field, FieldLabel, FieldLegend, FieldSet } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { errorText } from "../../lib/api";
import type { BomLine } from "../../model/BomLine";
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
import { selectClass } from "./form";
import { EditorForm } from "./EditorForm";
import { protectionNeedsDecision } from "./protection";

type MaterialRow = { id: number; kind: RecipeMaterial["kind"]; reference: string; name?: string; amount?: Quantity; source?: Source };
/** 一行 BOM 物料；`sheet` 为生产物料清单之外的物料表名。 */
type BomChoice = { key: string; sheet?: string; line: BomLine };
type ParameterRow = { id: number; name?: string; value?: string; unit?: string; sources?: Source[]; inheritedFrom?: string };

function SourceField({ name, source }: { name: string; source?: Source }) {
  const id = useId();
  return <div className="grid grid-cols-2 gap-3">
    <Field>
      <FieldLabel htmlFor={`${id}-type`}>证据类型</FieldLabel>
      <select id={`${id}-type`} className={selectClass} name={name + "-type"} required defaultValue={source?.kind ?? ""}>
        <option value="">选择类型</option>
        {Object.entries(sourceKindLabels).map(([key, label]) => <option key={key} value={key}>{label}</option>)}
      </select>
    </Field>
    <Field>
      <FieldLabel htmlFor={`${id}-reference`}>出处</FieldLabel>
      <Input id={`${id}-reference`} name={name} defaultValue={source?.reference} required />
    </Field>
  </div>;
}

function RemoveButton({ label, onClick }: { label: string; onClick: () => void }) {
  return <Tooltip>
    <TooltipTrigger asChild>
      <Button type="button" variant="ghost" size="icon-sm" aria-label={label} onClick={onClick}><Trash2 /></Button>
    </TooltipTrigger>
    <TooltipContent>{label}</TooltipContent>
  </Tooltip>;
}

export function RecipeEditor({ page, operation, route, ingest, locked, save, close }: {
  page: Page;
  operation: Operation;
  route: Operation[];
  ingest: IngestRecord;
  locked: boolean;
  save: (recipe: RecipeUpdate) => Promise<void>;
  close: () => void;
}) {
  const fieldId = useId();
  const prior = route.slice(0, route.findIndex((item) => item.id === operation.id));
  const lastDecision = page.overrides.findLast((entry) => entry.field.kind === "operation" && entry.basis.kind === "engineer");
  const awaitingKind = !lastDecision && ingest.findings.some((finding) => finding.id === `operation:${operation.code}:kind`);
  const bomChoices: BomChoice[] = [
    ...ingest.bom.map((line) => ({ key: String(line.row), line })),
    ...ingest.bomSheets.flatMap((sheet) => sheet.lines.map((line) => ({ key: `${sheet.name}#${line.row}`, sheet: sheet.name, line }))),
  ];
  const bomByKey = new Map(bomChoices.map((choice) => [choice.key, choice]));
  const [material, setMaterial] = useState<MaterialRow[]>(() => page.materials.map((line, id) => {
    if (line.role.kind === "restated") {
      const { fromOperation } = line.role;
      return { id, kind: "restated", reference: prior.find((op) => op.code === fromOperation)?.id ?? "",
        name: line.name, amount: line.qtyPage, source: line.sources[0] };
    }
    const bom = bomChoices.find(({ line: row }) => row.partNo === line.partNo &&
      line.sources.some((source) => row.source.reference === source.reference && source.kind === "bom"));
    return { id, kind: "bom", reference: bom?.key ?? "", name: line.name,
      amount: line.qtyPage, source: line.sources[1] };
  }));
  const [parameters, setParameters] = useState<ParameterRow[]>(() => page.parameters.map((item, id) => ({ ...item, id })));
  const [nextId, setNextId] = useState(Math.max(page.materials.length, page.parameters.length));
  const [noNew, setNoNew] = useState(operation.noNewMaterial);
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
      const { sheet, line: bom } = bomByKey.get(row.reference)!;
      const quantity: Quantity = raw === "适量" ? { kind: "asNeeded" } : bom.unit.toUpperCase() === "PC"
        ? { kind: "count", value: Number(raw) }
        : { kind: "measured", value: Number(raw), unit: bom.unit };
      return { kind: "bom", bomRow: bom.row, sheet, name: name || undefined, quantity, basis };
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

  return <EditorForm title="工序配方" sheetName={page.sheetName} submit={submit} submitLabel={locked ? "正在保存…" : "保存工序"}
    cancelLabel="返回检查" busy={locked} close={close} error={error}>
    <FieldSet className="gap-3" disabled={locked}>
      <FieldLegend variant="label">作业要求</FieldLegend>
      <Field>
        <FieldLabel htmlFor={`${fieldId}-kind`}>工序类别</FieldLabel>
        <select id={`${fieldId}-kind`} className={selectClass} name="kind" required defaultValue={awaitingKind ? "" : operation.kind}>
          <option value="">待确认</option>
          {Object.entries(operationKindLabels).map(([key, label]) => <option key={key} value={key}>{label}</option>)}
        </select>
      </Field>
      <div className="grid grid-cols-2 gap-3">
        {(["hsf", "esd"] as const).map((flag) => <Field key={flag}>
          <FieldLabel htmlFor={`${fieldId}-${flag}`}>{flag === "hsf" ? "HSF" : "静电防护"}</FieldLabel>
          <select id={`${fieldId}-${flag}`} className={selectClass} name={flag} required
            defaultValue={protectionNeedsDecision(page, flag) ? "" : page.header[flag] ? "yes" : "no"}>
            <option value="">待确认</option>
            <option value="yes">有</option>
            <option value="no">无</option>
          </select>
        </Field>)}
      </div>
      <Field>
        <FieldLabel htmlFor={`${fieldId}-steps`}>作业步骤（每行一步）</FieldLabel>
        <Textarea id={`${fieldId}-steps`} name="steps" rows={4} defaultValue={page.steps.join("\n")} required />
      </Field>
    </FieldSet>
    <FieldSet className="gap-3" disabled={locked}>
      <FieldLegend variant="label">工序用料</FieldLegend>
      <Field orientation="horizontal">
        <Checkbox id={`${fieldId}-no-new`} checked={noNew} disabled={material.some((row) => row.kind === "bom")}
          onCheckedChange={(checked) => setNoNew(checked === true)} />
        <FieldLabel htmlFor={`${fieldId}-no-new`}>无新增投料</FieldLabel>
      </Field>
      {material.map((row, index) => {
        const bom = row.kind === "bom" ? bomByKey.get(row.reference)?.line : undefined;
        const discretion = bom !== undefined && !bom.qtyProduct;
        const rowId = `${fieldId}-m-${row.id}`;
        return <div className="flex flex-col gap-2 rounded-md border p-2.5" key={row.id}>
          <header className="flex items-center justify-between gap-2">
            <h3 className="text-sm font-medium">{row.kind === "bom" ? "BOM 用料" : "前序预制件"}</h3>
            <RemoveButton label={`移除第 ${index + 1} 行用料`} onClick={() => setMaterial(material.filter((item) => item.id !== row.id))} />
          </header>
          <Field>
            <FieldLabel htmlFor={`${rowId}-reference`}>{row.kind === "bom" ? "BOM 物料" : "前序工序"}</FieldLabel>
            <select id={`${rowId}-reference`} className={selectClass} required value={row.reference} onChange={(event) => {
              const reference = event.currentTarget.value;
              setMaterial(material.map((item) => item.id === row.id ? { ...item, reference } : item));
            }}>
              <option value="">请选择</option>
              {row.kind === "bom" ? bomChoices.map(({ key, sheet, line: item }) => <option value={key} key={key}>
                {item.partNo} · {item.name}（{sheet ?? ""}第 {item.row} 行）
              </option>) : prior.map((item) => <option value={item.id} key={item.id}>{item.code} · {item.name}</option>)}
            </select>
          </Field>
          <Field>
            <FieldLabel htmlFor={`${rowId}-name`}>{row.kind === "bom" ? "页面显示名称（选填）" : "预制件名称"}</FieldLabel>
            <Input id={`${rowId}-name`} name={`m-name-${row.id}`} defaultValue={row.name} required={row.kind === "restated"} />
          </Field>
          <Field>
            <FieldLabel htmlFor={`${rowId}-amount`}>本工序用量{bom ? `（${bom.unit}）` : ""}</FieldLabel>
            <Input id={`${rowId}-amount`} key={row.reference} name={`m-amount-${row.id}`} required
              defaultValue={row.amount?.kind === "asNeeded" ? "适量" : row.amount?.value}
              type={discretion ? "text" : "number"} min="0" step={!bom || bom.unit.toUpperCase() === "PC" ? "1" : "any"}
              pattern={discretion ? "(?:[0-9]+(?:\\.[0-9]+)?|适量)" : undefined} />
          </Field>
          {bom && <div className="flex items-center justify-between gap-2 text-sm">BOM 整机用量 <strong>{formatQuantity(bom.qtyProduct ?? undefined) || "未定额"}</strong></div>}
          <SourceField name={`m-source-${row.id}`} source={row.source} />
        </div>;
      })}
      <div className="flex flex-wrap items-center gap-2">
        <Button type="button" variant="outline" disabled={noNew} onClick={() => add("bom")}><Plus data-icon="inline-start" />从 BOM 分料</Button>
        {prior.length > 0 && <Button type="button" variant="outline" onClick={() => add("restated")}><Plus data-icon="inline-start" />引用预制件</Button>}
      </div>
    </FieldSet>
    <FieldSet className="gap-3" disabled={locked}>
      <FieldLegend variant="label">工艺参数</FieldLegend>
      {parameters.map((row, index) => {
        const rowId = `${fieldId}-p-${row.id}`;
        return <div className="flex flex-col gap-2 rounded-md border p-2.5" key={row.id}>
          <header className="flex items-center justify-between gap-2">
            <h3 className="text-sm font-medium">参数</h3>
            <RemoveButton label={`移除参数 ${index + 1}`} onClick={() => setParameters(parameters.filter((item) => item.id !== row.id))} />
          </header>
          <Field>
            <FieldLabel htmlFor={`${rowId}-name`}>参数名</FieldLabel>
            <Input id={`${rowId}-name`} name={`p-name-${row.id}`} defaultValue={row.name} required />
          </Field>
          <div className="grid grid-cols-2 gap-3">
            <Field>
              <FieldLabel htmlFor={`${rowId}-value`}>数值与公差</FieldLabel>
              <Input id={`${rowId}-value`} name={`p-value-${row.id}`} defaultValue={row.value} required />
            </Field>
            <Field>
              <FieldLabel htmlFor={`${rowId}-unit`}>单位</FieldLabel>
              <Input id={`${rowId}-unit`} name={`p-unit-${row.id}`} defaultValue={row.unit} />
            </Field>
          </div>
          <SourceField name={`p-source-${row.id}`} source={row.sources?.[0]} />
        </div>;
      })}
      <Button type="button" variant="outline" className="self-start" onClick={() => add("parameter")}><Plus data-icon="inline-start" />添加参数</Button>
    </FieldSet>
    <FieldSet className="gap-3" disabled={locked}>
      <FieldLegend variant="label">编制记录</FieldLegend>
      <Field>
        <FieldLabel htmlFor={`${fieldId}-by`}>工程师姓名</FieldLabel>
        <Input id={`${fieldId}-by`} name="by" defaultValue={lastDecision?.basis.reference} required />
      </Field>
      <Field>
        <FieldLabel htmlFor={`${fieldId}-basis`}>工序与步骤依据</FieldLabel>
        <Input id={`${fieldId}-basis`} name="basis" defaultValue={lastDecision?.basis.note} required />
      </Field>
    </FieldSet>
  </EditorForm>;
}
