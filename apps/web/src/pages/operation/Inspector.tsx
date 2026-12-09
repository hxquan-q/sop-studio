import { X } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import type { CompanyLibrary } from "../../model/CompanyLibrary";
import type { FieldRef } from "../../model/FieldRef";
import type { Finding } from "../../model/Finding";
import type { Page } from "../../model/Page";
import type { Project } from "../../model/Project";
import type { Rect } from "../../model/Rect";
import { FieldList, type FieldRow } from "../../components/FieldList";
import { FindingList } from "../../components/FindingList";
import { Section } from "../../components/Section";
import { SourceList } from "../../components/SourceList";
import { StateBadge } from "../../components/StateBadge";
import { emuToMm } from "../../lib/emu";
import { fixtureUrl } from "../../data/fixtures";
import { findingsFor } from "../../lib/fieldRef";
import {
  documentFieldLabels,
  formatQuantity,
  headerFieldLabels,
  materialAttrLabels,
  operationKindLabels,
  refLabel,
  roleLabel,
  signRoleLabels,
  textSectionLabels,
  viewPurposeLabels,
  viewSourceLabels,
} from "../../lib/labels";
import type { Source } from "../../model/Source";
import { cellFor, roundsLabel, type DraftCell } from "./drafts";
import { protectionNeedsDecision } from "./protection";

type Inspected = { title: string; rows: FieldRow[]; sources: Source[] | null };

export const inspectorClass = "grid content-start gap-5 p-4";

function rectMm(rect: Rect): string {
  return `${emuToMm(rect.x)}, ${emuToMm(rect.y)} · ${emuToMm(rect.cx)} × ${emuToMm(rect.cy)} mm`;
}

function inspect(ref: FieldRef, page: Page, project: Project, library: CompanyLibrary | null, isIngested: boolean): Inspected | null {
  switch (ref.kind) {
    case "header": {
      const value = page.header[ref.field];
      const { field } = ref;
      const pending = isIngested && (field === "hsf" || field === "esd") && protectionNeedsDecision(page, field);
      return {
        title: headerFieldLabels[ref.field],
        rows: [{ label: "值", value: pending ? "待确认" : typeof value === "boolean" ? (value ? "是" : "否") : value }],
        sources: null,
      };
    }
    case "material": {
      const line = page.materials.find((item) => item.partNo === ref.partNo);
      if (!line) return null;
      const part = library?.standardParts.find((item) => item.partNo === line.partNo);
      const rows: FieldRow[] = [
        { label: "序号", value: line.seq },
        { label: materialAttrLabels.partNo, value: <code className="font-mono text-xs">{line.partNo}</code>, emphasis: ref.attr === "partNo" },
        { label: materialAttrLabels.name, value: line.name, emphasis: ref.attr === "name" },
        { label: "身份", value: roleLabel(line.role) ?? "直接投料" },
        { label: materialAttrLabels.qtyPage, value: formatQuantity(line.qtyPage), emphasis: ref.attr === "qtyPage" },
        { label: materialAttrLabels.qtyProduct, value: formatQuantity(line.qtyProduct), emphasis: ref.attr === "qtyProduct" },
        { label: "装配实例", value: line.occurrences.length > 0 ? line.occurrences.length : "" },
      ];
      if (part) rows.push({ label: "标准件", value: part.spec ? `${part.name} · ${part.spec}` : part.name });
      return { title: `物料 ${line.partNo}`, rows, sources: line.sources };
    }
    case "text": {
      if (ref.section === "standard") {
        return { title: textSectionLabels.standard, rows: [{ label: "值", value: page.standard ?? "" }], sources: null };
      }
      const items = page[ref.section];
      if (ref.index !== undefined) {
        return { title: refLabel(ref), rows: [{ label: "内容", value: items[ref.index] ?? "" }], sources: null };
      }
      return {
        title: textSectionLabels[ref.section],
        rows: [{ label: "条数", value: items.length }],
        sources: null,
      };
    }
    case "parameter": {
      const parameter = page.parameters.find((item) => item.name === ref.name);
      if (!parameter) return null;
      return {
        title: parameter.name,
        rows: [
          { label: "值", value: parameter.value, emphasis: true },
          { label: "单位", value: parameter.unit ?? "" },
          { label: "沿用自", value: parameter.inheritedFrom ?? "" },
        ],
        sources: parameter.sources,
      };
    }
    case "tool": {
      const tool = page.tools.find((item) => item.seq === ref.seq);
      if (!tool) return null;
      const entry = tool.toolId ? library?.tools.find((item) => item.id === tool.toolId) : undefined;
      return {
        title: `工具 ${tool.seq}`,
        rows: [
          { label: "名称", value: tool.name, emphasis: true },
          { label: "数量", value: formatQuantity(tool.qty) },
          { label: "公司库", value: entry ? <code className="font-mono text-xs">{entry.id}</code> : "" },
          { label: "规格", value: entry?.spec ?? "" },
          { label: "工装图号", value: entry?.drawingNo ? <code className="font-mono text-xs">{entry.drawingNo}</code> : "" },
        ],
        sources: null,
      };
    }
    case "callout": {
      const callout = page.callouts.find((item) => item.id === ref.id);
      if (!callout) return null;
      return {
        title: "标注",
        rows: [
          { label: "文字", value: callout.text, emphasis: true },
          { label: "编号", value: <code className="font-mono text-xs">{callout.id}</code> },
          { label: "所在图", value: <code className="font-mono text-xs">{callout.panelId}</code> },
          { label: "标注框", value: rectMm(callout.rect) },
          { label: "指针尖端", value: `${emuToMm(callout.tip.x)}, ${emuToMm(callout.tip.y)} mm` },
          { label: "三维锚点", value: callout.anchorId ?? "" },
        ],
        sources: null,
      };
    }
    case "panel": {
      const panel = page.panels.find((item) => item.id === ref.id);
      if (!panel) return null;
      const view = project.views.find((item) => item.id === panel.viewId);
      const rows: FieldRow[] = [
        { label: "编号", value: <code className="font-mono text-xs">{panel.id}</code> },
        { label: "视图", value: <code className="font-mono text-xs">{panel.viewId}</code> },
        { label: "用途", value: view ? viewPurposeLabels[view.purpose] : "" },
        { label: "来源", value: view ? viewSourceLabels[view.source.kind] : "", emphasis: true },
      ];
      if (view?.source.kind === "historical") rows.push({ label: "不能重出", value: view.source.reason });
      rows.push(
        { label: "图片", value: <code className="font-mono text-xs">{panel.image}</code> },
        { label: "位置", value: rectMm(panel.rect) },
        { label: "标注", value: page.callouts.filter((item) => item.panelId === panel.id).length },
      );
      return { title: "图", rows, sources: null };
    }
    case "document": {
      const { number, templateNo, page: index, pages } = page.document;
      const value = ref.field === "number" ? number : ref.field === "templateNo" ? templateNo : `${index}/${pages}`;
      return { title: documentFieldLabels[ref.field], rows: [{ label: "值", value, emphasis: true }], sources: null };
    }
    case "signoff":
      return {
        title: signRoleLabels[ref.role],
        rows: [{ label: "署名", value: page.signoff[ref.role] ?? "", emphasis: true }],
        sources: null,
      };
    case "history": {
      const entry = page.history[ref.index];
      if (!entry) return null;
      return {
        title: refLabel(ref),
        rows: [
          { label: "版本", value: <code className="font-mono text-xs">{entry.version}</code>, emphasis: true },
          { label: "记录", value: entry.description },
          { label: "日期", value: entry.date },
        ],
        sources: null,
      };
    }
    case "operation": {
      const operation = project.route.find((item) => item.id === ref.operationId);
      if (!operation) return null;
      return {
        title: `${operation.code} ${operation.name}`,
        rows: [
          { label: "类别", value: operationKindLabels[operation.kind] },
          { label: "状态", value: <StateBadge state={operation.state} /> },
          { label: "关键工位", value: operation.keyStation ? "是" : "否" },
          { label: "不新增投料", value: operation.noNewMaterial ? "是" : "否" },
        ],
        sources: page.overrides.filter((entry) => entry.field.kind === "operation" &&
          entry.field.operationId === operation.id).map((entry) => entry.basis),
      };
    }
  }
}

/** 图位草稿的一侧：前后都是项目目录里的图片路径，空表示没有图。 */
function DraftImage({ label, alt, path, assetUrl }: {
  label: string;
  alt: string;
  path: string;
  assetUrl: (path: string) => string;
}) {
  return (
    <span className="flex min-w-0 flex-col gap-1">
      <span className="text-muted-foreground">{label}</span>
      {path ? (
        <img src={assetUrl(path)} alt={alt} className="aspect-4/3 w-full rounded-sm border bg-muted object-contain" />
      ) : (
        <span className="grid aspect-4/3 place-items-center rounded-sm border border-dashed border-input bg-muted/30 text-muted-foreground">
          无图
        </span>
      )}
    </span>
  );
}

function ChangeList({ cells, onPick, assetUrl = fixtureUrl }: {
  cells: DraftCell[];
  onPick?: (target: FieldRef) => void;
  assetUrl?: (path: string) => string;
}) {
  return (
    <ul className="flex flex-col gap-2">
      {cells.map((cell, index) => {
        const body = (
          <>
            <span className="text-xs text-muted-foreground">{refLabel(cell.target)}</span>
            <span className="font-semibold group-hover/change:text-primary">{cell.rationale}</span>
            {cell.target.kind === "panel" ? (
              <span className="grid grid-cols-2 gap-2 text-xs">
                <DraftImage label="原" alt="原图" path={cell.before} assetUrl={assetUrl} />
                <DraftImage label="改为" alt="草稿图" path={cell.after} assetUrl={assetUrl} />
              </span>
            ) : (
              <span className="flex flex-wrap gap-x-3.5 gap-y-1 text-xs wrap-anywhere">
                <span>原 <b className="font-mono text-muted-foreground line-through">{cell.before || "（空）"}</b></span>
                <span>改为 <b className="font-mono text-review">{cell.after || "（空）"}</b></span>
              </span>
            )}
            <span className="text-xs text-muted-foreground">Agent · 第 {cell.round} 轮</span>
          </>
        );
        return (
          <li key={index} className="flex flex-col gap-2 rounded-lg border bg-card px-3 py-2.5">
            {onPick ? (
              <button type="button" className="group/change flex w-full cursor-pointer flex-col gap-1 rounded-md text-left outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
                onClick={() => onPick(cell.target)}>{body}</button>
            ) : (
              <div className="flex flex-col gap-1">{body}</div>
            )}
            <SourceList sources={cell.sources} />
          </li>
        );
      })}
    </ul>
  );
}

/** 本页 Agent 草稿逐格列出；点一格选中它。 */
export function ChangeSection({ cells, onSelect, assetUrl }: {
  cells: DraftCell[];
  onSelect: (ref: FieldRef) => void;
  assetUrl?: (path: string) => string;
}) {
  return (
    <Section title="本页改动" count={cells.length}>
      <ChangeList cells={cells} onPick={onSelect} assetUrl={assetUrl} />
    </Section>
  );
}

export function FindingSection({ findings, onSelect }: { findings: Finding[]; onSelect: (ref: FieldRef) => void }) {
  return (
    <Section title="本页发现" count={findings.length}>
      <FindingList findings={findings} onPick={(target) => onSelect(target)} />
    </Section>
  );
}

export function PageSection({ page, cells }: { page: Page; cells: DraftCell[] }) {
  const rows: FieldRow[] = [
    { label: "工作表", value: page.sheetName },
    { label: "版式", value: <code className="font-mono text-xs">{page.layoutId}</code> },
    { label: "物料", value: page.materials.length },
    { label: "图 / 标注", value: `${page.panels.length} / ${page.callouts.length}` },
    { label: "人工改写", value: page.overrides.length },
  ];
  if (cells.length > 0) rows.push({ label: "Agent 写入", value: `${cells.length} · ${roundsLabel(cells)}`, emphasis: true });
  return (
    <Section title="页面">
      <FieldList rows={rows} />
    </Section>
  );
}

type InspectorProps = {
  page: Page;
  project: Project;
  library: CompanyLibrary | null;
  findings: Finding[];
  selected: FieldRef | null;
  isIngested?: boolean;
  onSelect: (ref: FieldRef | null) => void;
  /** 本页 Agent 草稿。 */
  cells: DraftCell[];
  /** 在线项目的修改建议。 */
  proposals?: ReactNode;
  assetUrl?: (path: string) => string;
};

export function Inspector({ page, project, library, findings, selected, onSelect, isIngested = false, cells, proposals, assetUrl }: InspectorProps) {
  const inspected = selected ? inspect(selected, page, project, library, isIngested) : null;
  if (!selected || !inspected) {
    return (
      <div className={inspectorClass}>
        {cells.length > 0 && <ChangeSection cells={cells} onSelect={onSelect} assetUrl={assetUrl} />}
        {proposals}
        <FindingSection findings={findings} onSelect={onSelect} />
        <PageSection page={page} cells={cells} />
      </div>
    );
  }
  const hits = findingsFor(selected, findings);
  const change = cellFor(cells, selected);
  return (
    <div className={inspectorClass}>
      <header className="flex items-center justify-between gap-2">
        <h2 className="text-base font-semibold wrap-anywhere">{inspected.title}</h2>
        <Tooltip>
          <TooltipTrigger asChild>
            <Button type="button" variant="ghost" size="icon-sm" aria-label="取消选择" onClick={() => onSelect(null)}>
              <X />
            </Button>
          </TooltipTrigger>
          <TooltipContent>取消选择</TooltipContent>
        </Tooltip>
      </header>
      <FieldList rows={inspected.rows} />
      {change && (
        <Section title="Agent 改动">
          <ChangeList cells={[change]} assetUrl={assetUrl} />
        </Section>
      )}
      <Section title="来源" count={inspected.sources?.length ?? 0}>
        <SourceList sources={inspected.sources ?? []} />
      </Section>
      <Section title="发现" count={hits.length}>
        <FindingList findings={hits} />
      </Section>
    </div>
  );
}
