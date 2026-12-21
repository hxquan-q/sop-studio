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
import { PanelComparison } from "./PanelComparison";
import { emuToMm } from "../../lib/emu";
import { findingsFor } from "../../lib/fieldRef";
import {
  documentFieldLabels,
  formatQuantity,
  headerFieldLabels,
  materialAttrLabels,
  operationKindLabels,
  panelPosition,
  panelPositionLabel,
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
        {
          label: "装配实例",
          value: line.occurrences.length > 0 ? (
            <div className="flex flex-wrap gap-1">
              {line.occurrences.slice(0, 6).map((occ) => (
                <code key={occ} className="rounded bg-muted px-1.5 py-0.5 font-mono text-[11px] wrap-anywhere">{occ}</code>
              ))}
              {line.occurrences.length > 6 && (
                <span className="self-center text-[11px] text-muted-foreground tabular-nums">等 {line.occurrences.length} 处</span>
              )}
            </div>
          ) : "",
        },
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
      const pos = panelPosition(page.id, panel.id);
      const rows: FieldRow[] = [
        { label: "编号", value: <code className="font-mono text-xs">{panel.id}</code> },
        { label: "视图", value: <code className="font-mono text-xs">{panel.viewId}</code> },
        ...(pos ? [{ label: "图位归属", value: panelPositionLabel(pos) }] : []),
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

export function ChangeList({ cells, onPick, assetUrl }: {
  cells: DraftCell[]; onPick?: (target: FieldRef) => void; assetUrl?: (path: string) => string;
}) {
  return (
    <ul className="divide-y">
      {cells.map((cell, index) => {
        const body = (
          <>
            <span className="text-xs text-muted-foreground">{refLabel(cell.target)}</span>
            <span className="font-semibold group-hover/change:text-primary">{cell.rationale}</span>
            {cell.target.kind !== "panel" && <span className="flex flex-wrap gap-x-3.5 gap-y-1 text-xs wrap-anywhere">
              <span>原 <b className="font-mono text-muted-foreground line-through">{cell.before || "（空）"}</b></span>
              <span>改为 <b className="font-mono text-review">{cell.after || "（空）"}</b></span>
            </span>}
            <span className="text-xs text-muted-foreground">Agent · 第 {cell.round} 轮</span>
          </>
        );
        return (
          <li key={index} className="flex min-w-0 flex-col gap-2 py-2.5 first:pt-0 last:pb-0">
            {onPick ? (
              <button type="button" className="group/change flex w-full cursor-pointer flex-col gap-1 rounded-md text-left outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
                onClick={() => onPick(cell.target)}>{body}</button>
            ) : (
              <div className="flex flex-col gap-1">{body}</div>
            )}
            {cell.target.kind === "panel" && <PanelComparison before={cell.before} after={cell.after} assetUrl={assetUrl} />}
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
  const figurePages = new Set(page.panels.map((panel) => panelPosition(page.id, panel.id)?.figurePage ?? 1));
  const rows: FieldRow[] = [
    { label: "工作表", value: page.sheetName },
    { label: "版式", value: <code className="font-mono text-xs">{page.layoutId}</code> },
    { label: "物料", value: page.materials.length },
    { label: "步骤", value: page.steps.length },
    { label: "图 / 标注", value: `${page.panels.length} / ${page.callouts.length}` },
    ...(figurePages.size > 1 ? [{ label: "图纸页", value: `${figurePages.size} 张` }] : []),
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
  selected: FieldRef;
  isIngested?: boolean;
  /** 本页 Agent 草稿。 */
  cells: DraftCell[];
  assetUrl?: (path: string) => string;
};

export function Inspector({ page, project, library, findings, selected, isIngested = false, cells, assetUrl }: InspectorProps) {
  const inspected = inspect(selected, page, project, library, isIngested);
  if (!inspected) return <div className="p-4"><PageSection page={page} cells={cells} /></div>;
  const hits = findingsFor(selected, findings);
  const change = cellFor(cells, selected);
  const image = selected.kind === "panel" && !change && page.panels.find((p) => p.id === selected.id)?.image;
  return (
    <div className="grid content-start gap-4 p-4">
      <h3 className="text-sm font-semibold wrap-anywhere">{inspected.title}</h3>
      {image && assetUrl && <img src={assetUrl(image)} alt="当前工序配图" className="h-40 w-full rounded-md border object-contain" />}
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
