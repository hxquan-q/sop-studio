import { ChevronDown, RotateCcw, Search } from "lucide-react";
import { type ReactNode, useId, useLayoutEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { InputGroup, InputGroupAddon, InputGroupInput } from "@/components/ui/input-group";
import { Label } from "@/components/ui/label";
import { Spinner } from "@/components/ui/spinner";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { WorkbenchState, WorkbenchStatus } from "@/components/workbench";
import { ApiError, decideBomLine, errorText, getBomReviews, importViewerReviews } from "@/lib/api";
import { announceWrites, rememberEngineer } from "@/lib/chat";
import { formatDateTime, formatQuantity } from "@/lib/labels";
import type { BomCandidateGroup } from "@/model/BomCandidateGroup";
import type { BomDifference } from "@/model/BomDifference";
import type { BomDifferenceField } from "@/model/BomDifferenceField";
import type { BomLineReview } from "@/model/BomLineReview";
import type { BomMatchState } from "@/model/BomMatchState";
import type { BomReviewReport } from "@/model/BomReviewReport";
import type { BomReviewVerdict } from "@/model/BomReviewVerdict";
import type { IngestRecord } from "@/model/IngestRecord";
import { BomCandidateDialog } from "./BomCandidateDialog";
import { alertClass } from "./operation/form";
import { useViewerData, useViewerImport } from "./useViewerImport";

const PAGE_SIZE = 10;

const groups = [
  { id: "matched", label: "对上", states: ["matched", "confirmed"] },
  { id: "needsReview", label: "需复核", states: ["needsReview"] },
  { id: "notFound", label: "没找到", states: ["notFound"] },
] as const satisfies readonly { id: string; label: string; states: readonly BomMatchState[] }[];
type GroupId = (typeof groups)[number]["id"];

const fieldLabels: Record<BomDifferenceField, string> = {
  drawingNo: "图号",
  revision: "版次",
  name: "名称",
  specification: "规格",
  count: "件数",
  contested: "同为候选",
};

const verdictLabels: Record<BomReviewVerdict, string> = {
  confirmed: "已确认",
  rejected: "已排除",
  withdrawn: "已撤回",
};

function groupOf(state: BomMatchState): GroupId {
  return state === "confirmed" ? "matched" : state;
}

/** 生产 BOM 逐行与图纸的对照。`ingest` 随项目重读而更新，借此重读对照结果。 */
export function BomReview({ projectId, ingest, disabled }: { projectId: string; ingest: IngestRecord; disabled: boolean }) {
  const { result, retry, refresh, accept } = useViewerData(projectId, ingest, getBomReviews);

  if (result.status === "loading") {
    return <p role="status" className="flex items-center gap-2 border-t px-4 py-3 text-xs text-muted-foreground">
      <Spinner aria-hidden="true" />读取 BOM 复核
    </p>;
  }
  if (result.status === "error") {
    return <div className="flex flex-wrap items-center gap-2 border-t px-4 py-3">
      <p role="alert" className={`${alertClass} min-w-0 flex-1`}>读不到 BOM 复核：{result.error}</p>
      <Button type="button" size="sm" variant="outline" onClick={retry}><RotateCcw data-icon="inline-start" />重新读取</Button>
    </div>;
  }
  if (!result.data) return null;
  return <ReviewPanel key={projectId} projectId={projectId} report={result.data} disabled={disabled} refresh={refresh}
    decided={accept} />;
}

function ReviewPanel({ projectId, report, disabled, refresh, decided }: {
  projectId: string;
  report: BomReviewReport;
  disabled: boolean;
  refresh: () => void;
  decided: (report: BomReviewReport) => void;
}) {
  const counts = { matched: 0, needsReview: 0, notFound: 0 };
  for (const row of report.rows) counts[groupOf(row.state)] += 1;
  const [open, setOpen] = useState(counts.needsReview > 0);
  const [group, setGroup] = useState<GroupId>(counts.needsReview > 0 ? "needsReview" : "matched");
  // 裁定后换了分组的行留在原处，结果、报错和撤回都还看得到，切换分组时才归位。
  const [kept, setKept] = useState<readonly number[]>([]);
  const [search, setSearch] = useState("");
  const [limit, setLimit] = useState(PAGE_SIZE);
  const [deciding, setDeciding] = useState(false);
  const upload = useViewerImport({
    projectId, disabled: disabled || deciding, action: "导入核对", signerLabel: "复核人", fileLabel: "查看器核对记录",
    submit: importViewerReviews,
    imported: ({ confirmed, claimed, matched, skipped, report: next }, file) => {
      const affected = new Set(file.decisions.map((decision) => decision.bom_row));
      const previous = report.rows.filter((row) => groupOf(row.state) === group && affected.has(row.bomRow));
      setKept((all) => [...all, ...previous.map((row) => row.bomRow)]);
      decided(next);
      announceWrites([]);
      toast.success(`已确认 ${confirmed}、人工指定 ${claimed}、已匹配 ${matched}、跳过 ${skipped}`);
    },
  });

  const needle = search.trim().toLocaleLowerCase();
  const rows = report.rows.filter((row) => (groupOf(row.state) === group || kept.includes(row.bomRow)) && (!needle
    || [`第 ${row.bomRow} 行`, row.partNo, row.name, row.drawingNo ?? ""].some((text) => text.toLocaleLowerCase().includes(needle))));

  return (
    <Collapsible open={open} onOpenChange={setOpen} className="group/bom border-t">
      <div className="flex min-w-0 flex-wrap items-center justify-between gap-x-4 gap-y-2 px-4 py-2">
        <CollapsibleTrigger asChild>
          <Button type="button" variant="ghost" size="sm" className="-ml-2 gap-2 font-semibold">
            <span>BOM 复核</span>
            <span className="inline-flex min-w-5 items-center justify-center rounded-full bg-muted px-1.5 text-[11px] leading-4 text-muted-foreground tabular-nums">{report.rows.length}</span>
            {counts.needsReview > 0 && <WorkbenchStatus tone="warning">需复核 {counts.needsReview}</WorkbenchStatus>}
            <ChevronDown className="transition-transform duration-150 group-data-[state=open]/bom:rotate-180" data-icon="inline-end" />
          </Button>
        </CollapsibleTrigger>
        {upload.controls}
      </div>
      {upload.alert && <div className="px-4 pb-2">{upload.alert}</div>}
      <CollapsibleContent>
        <div className="flex min-w-0 flex-wrap items-center gap-x-4 gap-y-2 border-t bg-muted/35 px-4 py-2">
          <ToggleGroup type="single" aria-label="按对照结果筛选" size="sm" spacing={0} value={group} className="flex-wrap gap-0.5"
            onValueChange={(value) => {
              if (!value) return;
              setGroup(value as GroupId);
              setKept([]);
              setLimit(PAGE_SIZE);
            }}>
            {groups.map(({ id: value, label }) => <ToggleGroupItem key={value} value={value}
              className="h-7 rounded-md border-0 bg-transparent px-2 text-xs data-[state=on]:bg-primary-soft data-[state=on]:text-primary">
              {label} <span className="opacity-70 tabular-nums">{counts[value]}</span>
            </ToggleGroupItem>)}
          </ToggleGroup>
          <InputGroup className="ml-auto h-7 min-w-36 max-w-72 flex-1 basis-40">
            <InputGroupAddon><Search aria-hidden="true" /></InputGroupAddon>
            <InputGroupInput aria-label="按行号、料号、图号或名称查找" placeholder="行号、料号、图号或名称" value={search}
              onChange={(event) => { setSearch(event.target.value); setLimit(PAGE_SIZE); }} />
          </InputGroup>
        </div>
        {rows.length > 0 ? <ul aria-label="BOM 对照" className="divide-y border-t">
          {rows.slice(0, limit).map((row) => <ReviewRow key={row.bomRow} projectId={projectId} stepSha256={report.stepSha256}
            row={row} by={upload.by} disabled={disabled || upload.busy || deciding} needSigner={upload.needSigner} refresh={refresh}
            setDeciding={setDeciding}
            decided={(next) => { setKept((all) => [...all, row.bomRow]); decided(next); }}
            failed={() => setKept((all) => [...all, row.bomRow])} />)}
        </ul> : <WorkbenchState kind="empty" className="border-t" title={needle ? "没有匹配的 BOM 行" : `没有${groups.find((item) => item.id === group)?.label}的 BOM 行`} />}
        {rows.length > limit && <Button variant="ghost" size="sm" className="mx-4 my-2" onClick={() => setLimit(limit + PAGE_SIZE)}>
          显示更多（{limit} / {rows.length}）
        </Button>}
      </CollapsibleContent>
    </Collapsible>
  );
}

function ReviewRow({ projectId, stepSha256, row, by, disabled, needSigner, refresh, decided, failed, setDeciding }: {
  projectId: string;
  stepSha256: string;
  row: BomLineReview;
  by: string;
  disabled: boolean;
  needSigner: () => void;
  refresh: () => void;
  decided: (report: BomReviewReport) => void;
  failed: () => void;
  setDeciding: (busy: boolean) => void;
}) {
  const id = useId();
  const item = useRef<HTMLLIElement>(null);
  const settled = useRef(false);
  const [picked, setPicked] = useState<readonly string[]>();
  const [pending, setPending] = useState<BomReviewVerdict>();
  const [error, setError] = useState("");
  const review = row.state === "needsReview";
  const instances = row.candidates.flatMap((group) => group.occurrences);
  const choosing = review && instances.length > 1;
  // 只有一组候选时默认选中全部，多组时由工程师挑。
  const chosen = picked ? instances.filter((occurrence) => picked.includes(occurrence)) : row.candidates.length > 1 ? [] : instances;
  const locked = disabled || pending !== undefined;

  // 裁定后原按钮不在了，焦点留在这一行。
  useLayoutEffect(() => {
    if (!settled.current) return;
    settled.current = false;
    if (document.activeElement === document.body) item.current?.focus();
  });

  async function decide(verdict: BomReviewVerdict) {
    if (locked) return;
    const name = by.trim();
    if (!name) {
      setError("请填写复核人");
      needSigner();
      return;
    }
    setPending(verdict);
    setDeciding(true);
    setError("");
    try {
      const report = await decideBomLine(projectId, row.bomRow, {
        verdict,
        occurrences: verdict === "withdrawn" ? [] : chosen,
        stepSha256,
        bomEvidenceSha256: row.bomEvidenceSha256,
        by: name,
      });
      settled.current = true;
      setPicked(undefined);
      decided(report);
      rememberEngineer(name);
      announceWrites([]);
    } catch (failure) {
      setError(errorText(failure));
      failed();
      if (failure instanceof ApiError && failure.status === 409) refresh();
    } finally {
      setPending(undefined);
      setDeciding(false);
    }
  }

  function action(verdict: BomReviewVerdict, label: string, variant: "outline" | "ghost", ready = true) {
    const off = locked || !ready;
    return <Button type="button" size="sm" variant={variant} aria-disabled={off || undefined} className="aria-disabled:opacity-50"
      onClick={() => { if (!off) void decide(verdict); }}>
      {pending === verdict && <Spinner data-icon="inline-start" aria-hidden="true" />}{label}
    </Button>;
  }

  return (
    <li ref={item} tabIndex={-1} aria-labelledby={`${id}-title`}
      className="grid min-w-0 gap-2 px-4 py-3 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring">
      <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
        <h3 id={`${id}-title`} className="flex min-w-0 flex-wrap items-baseline gap-x-2 text-sm font-semibold">
          <span className="shrink-0 text-xs font-normal text-muted-foreground tabular-nums">第 {row.bomRow} 行</span>
          <span className="wrap-anywhere">{row.name}</span>
        </h3>
        {row.state === "confirmed" && <WorkbenchStatus tone="success">工程师确认</WorkbenchStatus>}
        {row.expired && <WorkbenchStatus tone="warning">原裁定已失效</WorkbenchStatus>}
        <div className="ml-auto flex items-center gap-1 empty:hidden">
          {row.decisions.length > 0 && action("withdrawn", "撤回", "ghost")}
          {row.candidates.length > 0 && <BomCandidateDialog projectId={projectId} stepSha256={stepSha256} row={row} />}
        </div>
      </div>
      <dl className="flex min-w-0 flex-wrap gap-x-4 gap-y-0.5 text-xs">
        <Fact label="料号" value={row.partNo} mono />
        <Fact label="图号" value={row.drawingNo} mono />
        <Fact label="规格" value={row.specification} />
        <Fact label="用量" value={formatQuantity(row.qtyProduct ?? undefined)} />
      </dl>
      {row.differences.length > 0 && <Differences differences={row.differences} bomRow={row.bomRow} />}
      {row.candidates.length > 0 && <ul aria-label={review ? "候选" : "对应零件"} className="grid min-w-0 gap-1.5">
        {row.candidates.map((group) => {
          const text = <>
            <code className="font-mono text-xs wrap-anywhere">{group.component}</code>
            <span className="shrink-0 tabular-nums">{group.count} 件</span>
            {row.state !== "confirmed" && <span className="text-muted-foreground wrap-anywhere">{group.reason}</span>}
          </>;
          return <li key={JSON.stringify([group.component, group.reason])} className="min-w-0 text-xs">
            {choosing ? <CandidateGroup group={group} chosen={chosen} disabled={locked} choose={setPicked}>{text}</CandidateGroup>
              : <div className="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-0.5">{text}</div>}
          </li>;
        })}
      </ul>}
      {row.decisions.length > 0 && <ul aria-label="裁定" className="grid gap-0.5 text-xs text-muted-foreground">
        {row.decisions.map((decision) => <li key={`${decision.at}:${decision.verdict}`} className="wrap-anywhere">
          {verdictLabels[decision.verdict]} {decision.occurrences.length} 件 · {decision.by} · {formatDateTime(decision.at)}
        </li>)}
      </ul>}
      {error && <p role="alert" className={alertClass}>{error}</p>}
      {review && <div className="flex flex-wrap items-center gap-2">
        {action("confirmed", "确认", "outline", chosen.length > 0)}
        {action("rejected", "不是这个", "outline", chosen.length > 0)}
      </div>}
    </li>
  );
}

/** 整组勾选；多于一件时可以展开逐件勾选。 */
function CandidateGroup({ group, chosen, disabled, choose, children }: {
  group: BomCandidateGroup;
  chosen: readonly string[];
  disabled: boolean;
  choose: (occurrences: readonly string[]) => void;
  children: ReactNode;
}) {
  const count = group.occurrences.filter((occurrence) => chosen.includes(occurrence)).length;
  const toggle = (occurrences: readonly string[], on: boolean) =>
    choose([...chosen.filter((other) => !occurrences.includes(other)), ...(on ? occurrences : [])]);
  return <Collapsible className="grid min-w-0 gap-1.5">
    <div className="flex min-w-0 items-start gap-2">
      <Label className="flex min-w-0 items-start gap-2 text-xs font-normal">
        <Checkbox checked={count === group.occurrences.length || (count > 0 && "indeterminate")} disabled={disabled}
          onCheckedChange={(on) => toggle(group.occurrences, on === true)} />
        <span className="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-0.5">{children}</span>
      </Label>
      {group.occurrences.length > 1 && <CollapsibleTrigger asChild>
        <Button type="button" size="xs" variant="ghost" aria-label={`逐件选择 ${group.component}`} className="group/pick shrink-0">
          已选 {count}<ChevronDown data-icon="inline-end" className="transition-transform duration-150 group-data-[state=open]/pick:rotate-180" />
        </Button>
      </CollapsibleTrigger>}
    </div>
    <CollapsibleContent>
      <ul aria-label={`${group.component} 的实例`} className="flex max-h-40 flex-wrap gap-x-4 gap-y-1.5 overflow-y-auto p-1 pl-6">
        {group.occurrences.map((occurrence) => <li key={occurrence}>
          <Label className="gap-1.5 font-mono text-xs font-normal">
            <Checkbox checked={chosen.includes(occurrence)} disabled={disabled}
              onCheckedChange={(on) => toggle([occurrence], on === true)} />{occurrence}
          </Label>
        </li>)}
      </ul>
    </CollapsibleContent>
  </Collapsible>;
}

function Fact({ label, value, mono }: { label: string; value: string | null; mono?: boolean }) {
  if (!value) return null;
  return <div className="flex min-w-0 gap-1.5">
    <dt className="shrink-0 text-muted-foreground">{label}</dt>
    <dd className={mono ? "min-w-0 font-mono wrap-anywhere" : "min-w-0 wrap-anywhere"}>{value}</dd>
  </div>;
}

/** 同一项对着多个候选时，BOM 值只写一次。 */
function Differences({ differences, bomRow }: { differences: readonly BomDifference[]; bomRow: number }) {
  const lines: { field: BomDifferenceField; bom: string | null; models: (string | null)[] }[] = [];
  for (const { field, bom, model } of differences) {
    const same = lines.find((line) => line.field === field && line.bom === bom);
    if (same) same.models.push(model);
    else lines.push({ field, bom, models: [model] });
  }
  const absent = <span className="text-muted-foreground">未写</span>;
  return (
    <table aria-label={`第 ${bomRow} 行的差异`} className="w-full table-fixed overflow-hidden rounded-md bg-warning-soft/60 text-left text-xs">
      <thead className="text-muted-foreground">
        <tr>
          <th scope="col" className="w-20 px-2.5 py-1.5 font-normal"><span className="sr-only">项目</span></th>
          <th scope="col" className="px-2.5 py-1.5 font-normal">BOM</th>
          <th scope="col" className="px-2.5 py-1.5 font-normal">图纸</th>
        </tr>
      </thead>
      <tbody>
        {lines.map(({ field, bom, models }) => <tr key={`${field}:${bom}`} className="border-t align-top">
          <th scope="row" className="px-2.5 py-1.5 font-normal text-muted-foreground">{fieldLabels[field]}</th>
          {field === "contested" ? <td colSpan={2} className="px-2.5 py-1.5 font-medium">{models.join("、")}</td> : <>
            <td className="px-2.5 py-1.5 font-medium wrap-anywhere">{bom ?? absent}</td>
            <td className="px-2.5 py-1.5 font-medium wrap-anywhere">
              {models.map((model, index) => <div key={index}>{model ?? absent}</div>)}
            </td>
          </>}
        </tr>)}
      </tbody>
    </table>
  );
}
