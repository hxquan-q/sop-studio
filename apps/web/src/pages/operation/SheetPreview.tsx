import { useId } from "react";
import { PanelComparison } from "./PanelComparison";
import { SheetIndex, sheetSections } from "./SheetIndex";
import type { HeaderField } from "../../model/HeaderField";
import type { MaterialAttr } from "../../model/MaterialAttr";
import type { Page } from "../../model/Page";
import type { TextSection } from "../../model/TextSection";
import { cn } from "@/lib/utils";
import { figureBounds } from "../../lib/emu";
import { refHits } from "../../lib/fieldRef";
import {
  documentFieldLabels,
  formatQuantity,
  headerFieldLabels,
  materialAttrLabels,
  panelPosition,
  roleLabel,
  signRoleLabels,
  textSectionLabels,
} from "../../lib/labels";
import { cellFor } from "./drafts";
import { FigureArea } from "./FigureArea";
import { Changed, Pick, usePreview } from "./preview";
import { protectionNeedsDecision } from "./protection";

const headerFields: HeaderField[] = ["product", "operationCode", "operationName", "hsf", "esd", "keyStation"];

const blockTitle = "border-b border-border/80 bg-muted/50 px-2 py-1 text-[11px] font-semibold tracking-wide text-foreground/85";
const blank = "px-2 py-2.5 text-muted-foreground";
const table = "w-full border-collapse [&_td+td]:border-l [&_td+td]:border-border/80 [&_th+th]:border-l [&_th+th]:border-border/80 [&_tr:last-child>td]:border-b-0";
const th = "border-b border-border/80 bg-muted/50 px-1.5 py-[3px] text-left text-xs font-medium text-muted-foreground";
const td = "border-b border-border/80 p-0 align-top";
const seq = "w-10 py-1 text-center text-muted-foreground";
const qty = "w-16 text-right";
const pair = "flex h-full justify-between gap-3 px-1.5 py-1";
const docCell = "grid content-between rounded-none border-r border-border/80 border-b";
const docTerm = "bg-muted/50 px-1.5 py-0.5 text-muted-foreground";
const docValue = "px-1.5 py-[3px] wrap-anywhere";
const historyRow = "grid grid-cols-[3.5rem_minmax(0,1fr)_auto] gap-2 border-b border-border/80 px-1.5 py-[3px]";

function headerValue(page: Page, field: HeaderField, isIngested: boolean): string {
  if (isIngested && (field === "hsf" || field === "esd") && protectionNeedsDecision(page, field)) return "待确认";
  const value = page.header[field];
  return typeof value === "boolean" ? (value ? "是" : "否") : value;
}

function TextBlock({ section, items }: { section: TextSection; items: string[] }) {
  return (
    <div>
      <Pick target={{ kind: "text", section }} className={blockTitle}>
        {textSectionLabels[section]}
      </Pick>
      {items.length === 0 ? (
        <p className={blank}>—</p>
      ) : (
        <ul className="[&>li+li]:border-t [&>li+li]:border-dashed">
          {items.map((item, index) => (
            <li key={index}>
              <Pick target={{ kind: "text", section, index }} className="px-2 py-1.5 wrap-anywhere">
                <span className="mr-1 text-muted-foreground">{index + 1}.</span>
                <Changed target={{ kind: "text", section, index }}>{item}</Changed>
              </Pick>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

const materialColumns: MaterialAttr[] = ["partNo", "name", "qtyPage", "qtyProduct"];

function MaterialTable({ page }: { page: Page }) {
  const { selected, flagged } = usePreview();
  return (
    <div>
      <div className={blockTitle}>物料</div>
      <table className={cn(table, "table-fixed")}>
        <thead>
          <tr>
            <th className={cn(th, "w-10 text-center")}>序号</th>
            {materialColumns.map((attr) => (
              <th key={attr} className={cn(th, attr.startsWith("qty") && qty)}>
                {materialAttrLabels[attr]}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {page.materials.map((line) => {
            const row = { kind: "material" as const, partNo: line.partNo, attr: "partNo" as const };
            const rowTone = selected && refHits(selected, row)
              ? "bg-primary-soft/60"
              : flagged.some((ref) => refHits(row, ref)) ? "bg-destructive-soft/60"
                : "odd:bg-muted/15 hover:bg-muted/30";
            const role = roleLabel(line.role);
            const cell = (attr: MaterialAttr) => {
              switch (attr) {
                case "partNo":
                  return <code>{line.partNo}</code>;
                case "name":
                  return (
                    <>
                      {line.name}
                      {role && (
                        <span className="ml-1.5 rounded-sm border bg-muted/50 px-[5px] text-[11px] whitespace-nowrap text-muted-foreground">
                          {role}
                        </span>
                      )}
                    </>
                  );
                case "qtyPage":
                  return formatQuantity(line.qtyPage);
                case "qtyProduct":
                  return formatQuantity(line.qtyProduct);
                case "occurrences":
                  return line.occurrences.join("、");
              }
            };
            return (
              <tr key={`${line.seq}-${line.partNo}`} className={rowTone}>
                <td className={cn(td, seq)}>{line.seq}</td>
                {materialColumns.map((attr) => (
                  <td key={attr} className={cn(td, attr.startsWith("qty") && qty)}>
                    <Pick target={{ kind: "material", partNo: line.partNo, attr }} className="h-full px-1.5 py-1">
                      <Changed target={{ kind: "material", partNo: line.partNo, attr }}>{cell(attr)}</Changed>
                    </Pick>
                  </td>
                ))}
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

function ParameterTable({ page }: { page: Page }) {
  return (
    <div>
      <div className={blockTitle}>工艺参数</div>
      {page.parameters.length === 0 ? (
        <p className={blank}>—</p>
      ) : (
        <table className={table}>
          <tbody>
            {page.parameters.map((parameter) => (
              <tr key={parameter.name}>
                <td className={td}>
                  <Pick target={{ kind: "parameter", name: parameter.name }} className={pair}>
                    <span className="min-w-0 wrap-anywhere">{parameter.name}</span>
                    <b className="shrink-0 font-semibold whitespace-nowrap tabular-nums">
                      <Changed target={{ kind: "parameter", name: parameter.name }}>{parameter.value}</Changed>
                      {parameter.unit && ` ${parameter.unit}`}
                    </b>
                  </Pick>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}

function ToolTable({ page }: { page: Page }) {
  return (
    <div>
      <div className={blockTitle}>设备、工具与工装</div>
      {page.tools.length === 0 ? (
        <p className={blank}>—</p>
      ) : (
        <table className={table}>
          <tbody>
            {page.tools.map((tool) => (
              <tr key={tool.seq}>
                <td className={cn(td, seq)}>{tool.seq}</td>
                <td className={td}>
                  <Pick target={{ kind: "tool", seq: tool.seq }} className={pair}>
                    <Changed target={{ kind: "tool", seq: tool.seq }}>
                      <span>{tool.name}</span>
                      <b className="font-semibold whitespace-nowrap">
                        {tool.qty.kind === "count" ? `×${tool.qty.value}` : formatQuantity(tool.qty)}
                      </b>
                    </Changed>
                  </Pick>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}

export function SheetPreview({ page, assetUrl, isIngested = false }: {
  page: Page;
  assetUrl?: (path: string) => string;
  isIngested?: boolean;
}) {
  const { select, drafts, compare } = usePreview();
  const sheetId = useId();
  const panelChanges = compare ? drafts.filter((entry) => entry.target.kind === "panel") : [];
  const figures = new Map<number, { panels: Page["panels"]; callouts: Page["callouts"]; changes: typeof panelChanges }>();
  const figureNumber = (id: string) => panelPosition(page.id, id)?.figurePage ?? 1;
  function figurePage(number: number) {
    const figuresHere = figures.get(number) ?? { panels: [], callouts: [], changes: [] };
    figures.set(number, figuresHere);
    return figuresHere;
  }
  figurePage(1);
  for (const panel of page.panels) figurePage(figureNumber(panel.id)).panels.push(panel);
  for (const callout of page.callouts) figurePage(figureNumber(callout.panelId)).callouts.push(callout);
  for (const change of panelChanges) if (change.target.kind === "panel") figurePage(figureNumber(change.target.id)).changes.push(change);
  const bounds = figureBounds(page.panels, page.callouts);
  const sectionProps = (kind: keyof typeof sheetSections) => ({
    id: `${sheetId}-${kind}`, "aria-label": sheetSections[kind], tabIndex: -1,
  });
  const standard = { kind: "text", section: "standard", index: 0 } as const;
  const signers = (Object.keys(signRoleLabels) as (keyof typeof signRoleLabels)[]).map((role) => ({
    role,
    name: page.signoff[role],
  }));
  return (
    <article aria-label={`作业指导书 · ${page.sheetName}`} data-canvas-focus={`page:${page.id}`} tabIndex={-1}
      className="@container/sheet mx-auto min-w-0 max-w-[1180px] rounded-[3px] border border-border bg-card text-[13px] leading-normal shadow-[0_1px_2px_rgb(9_9_11/0.05),0_10px_28px_-16px_rgb(9_9_11/0.16)] focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
      onClick={() => select(null)}>
      <header className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 border-b border-border/80 px-3 py-2">
        <h2 className="text-base font-semibold">作业指导书</h2>
        <div className="flex min-w-0 flex-wrap items-center gap-2 text-xs text-muted-foreground">
          {page.document.number && <code className="wrap-anywhere">{page.document.number}</code>}
          <span className="whitespace-nowrap">第 {page.document.page} / {page.document.pages} 页</span>
          <SheetIndex prefix={sheetId} />
        </div>
      </header>
      <div className="grid grid-cols-[minmax(0,1.4fr)_minmax(0,1fr)_minmax(0,1.4fr)_minmax(2.5rem,0.6fr)_minmax(2.5rem,0.6fr)_minmax(2.5rem,0.6fr)] border-b border-border/80 @max-[640px]/sheet:grid-cols-[minmax(0,1.4fr)_minmax(0,1fr)_minmax(0,1.4fr)] @max-[640px]/sheet:[&>*:nth-child(-n+3)]:border-b @max-[640px]/sheet:[&>*:nth-child(-n+3)]:border-border/80 @max-[640px]/sheet:[&>*:nth-child(3n)]:border-r-0">
        {headerFields.map((field) => {
          const flag = field === "hsf" || field === "esd" || field === "keyStation";
          return (
            <Pick key={field} target={{ kind: "header", field }} className="grid grid-rows-[auto_1fr] border-r border-border/80 last:border-r-0">
              <span className={cn("border-b border-border/80 bg-muted/50 px-2 py-[3px] text-xs text-muted-foreground", flag && "text-center")}>
                {headerFieldLabels[field]}
              </span>
              <span className={cn("px-2 py-1.5 font-semibold wrap-anywhere", flag && "text-center whitespace-nowrap")}>
                <Changed target={{ kind: "header", field }}>{headerValue(page, field, isIngested)}</Changed>
              </span>
            </Pick>
          );
        })}
      </div>

      <section {...sectionProps("figure")} className="grid min-w-0 gap-2 border-b border-border/80 p-3">
        {[...figures].sort(([a], [b]) => a - b).map(([number, { panels, callouts, changes }]) => (
          <div key={number} role={figures.size > 1 ? "group" : undefined} aria-label={figures.size > 1 ? `图纸页 ${number}` : undefined}
            className="grid min-w-0 gap-2 [&+&]:border-t [&+&]:border-border/70 [&+&]:pt-2.5">
            {figures.size > 1 && (
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="text-xs font-semibold text-foreground/90">图纸页 {number}</h3>
                <span className="inline-flex items-center rounded-full bg-muted px-1.5 py-0.5 text-[11px] leading-none text-muted-foreground tabular-nums">
                  {panels.length} 图{callouts.length > 0 ? ` · ${callouts.length} 标注` : ""}
                </span>
              </div>
            )}
            <FigureArea panels={panels} callouts={callouts} assetUrl={assetUrl} bounds={panels.length || callouts.length ? bounds : null} />
            {changes.map((change) => change.target.kind === "panel" && <div key={change.target.id} className="grid gap-2 border-t pt-2">
              <span className="text-xs font-medium wrap-anywhere">配图对比 · {change.target.id}</span>
              <PanelComparison before={change.before} after={change.after} assetUrl={assetUrl} large />
            </div>)}
          </div>
        ))}
      </section>

      <section {...sectionProps("materials")} className="grid grid-cols-[minmax(0,2fr)_minmax(0,1fr)] border-b border-border/80 [&>*+*]:border-l [&>*+*]:border-border/80 @max-[640px]/sheet:grid-cols-1 @max-[640px]/sheet:[&>*+*]:border-l-0 @max-[640px]/sheet:[&>*+*]:border-t">
        <MaterialTable page={page} />
        <div className="[&>*+*]:border-t [&>*+*]:border-border/80">
          <ParameterTable page={page} />
          <ToolTable page={page} />
        </div>
      </section>

      <section {...sectionProps("steps")} className="grid grid-cols-1 border-b border-border/80 [&>*+*]:border-t [&>*+*]:border-border/80 @min-[38rem]/sheet:grid-cols-[minmax(0,1.4fr)_minmax(0,1fr)_minmax(0,1fr)] @min-[38rem]/sheet:[&>*+*]:border-t-0 @min-[38rem]/sheet:[&>*+*]:border-l">
        <TextBlock section="steps" items={page.steps} />
        <div className="[&>*+*]:border-t [&>*+*]:border-border/80">
          <TextBlock section="mutualCheck" items={page.mutualCheck} />
          <TextBlock section="selfCheck" items={page.selfCheck} />
        </div>
        <div className="[&>*+*]:border-t [&>*+*]:border-border/80">
          <TextBlock section="notes" items={page.notes} />
          <TextBlock section="technicalRequirements" items={page.technicalRequirements} />
          <div>
            <Pick target={{ kind: "text", section: "standard" }} className={blockTitle}>
              {textSectionLabels.standard}
            </Pick>
            <p className={cn("px-2 py-1.5", cellFor(drafts, standard) && "bg-review-soft inset-ring inset-ring-review/40")}>
              <Changed target={standard}>{page.standard ?? "—"}</Changed>
            </p>
          </div>
        </div>
      </section>

      <footer {...sectionProps("record")} className="grid grid-cols-1 text-xs [&>*+*]:border-t [&>*+*]:border-border/80 @min-[32rem]/sheet:grid-cols-2 @min-[32rem]/sheet:[&>*+*]:border-l @min-[32rem]/sheet:[&>*+*]:border-t-0">
        <dl className="grid grid-cols-[repeat(auto-fill,minmax(96px,1fr))] content-start">
          <Pick target={{ kind: "document", field: "number" }} className={docCell}>
            <dt className={docTerm}>{documentFieldLabels.number}</dt>
            <dd className={docValue}>
              <code>
                <Changed target={{ kind: "document", field: "number" }}>{page.document.number}</Changed>
              </code>
            </dd>
          </Pick>
          <Pick target={{ kind: "document", field: "templateNo" }} className={docCell}>
            <dt className={docTerm}>{documentFieldLabels.templateNo}</dt>
            <dd className={docValue}>
              <code>{page.document.templateNo}</code>
            </dd>
          </Pick>
          <Pick target={{ kind: "document", field: "pageOf" }} className={docCell}>
            <dt className={docTerm}>{documentFieldLabels.pageOf}</dt>
            <dd className={docValue}>
              {page.document.page}/{page.document.pages}
            </dd>
          </Pick>
          {signers.map(({ role, name }) => (
            <Pick key={role} target={{ kind: "signoff", role }} className={docCell}>
              <dt className={docTerm}>{signRoleLabels[role]}</dt>
              <dd className={docValue}>{name ?? "—"}</dd>
            </Pick>
          ))}
        </dl>
        <div>
          <div className={cn(historyRow, "bg-muted/50 text-muted-foreground")}>
            <span>版本</span>
            <span>记录</span>
            <span>日期</span>
          </div>
          {page.history.map((entry, index) => (
            <Pick key={`${entry.version}-${index}`} target={{ kind: "history", index }}
              className={cn(historyRow, "rounded-none")}>
              <code>{entry.version}</code>
              <span>{entry.description}</span>
              <span className="whitespace-nowrap">{entry.date}</span>
            </Pick>
          ))}
        </div>
      </footer>
    </article>
  );
}
