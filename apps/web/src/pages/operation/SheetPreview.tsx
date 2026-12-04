import type { HeaderField } from "../../model/HeaderField";
import type { MaterialAttr } from "../../model/MaterialAttr";
import type { Page } from "../../model/Page";
import type { TextSection } from "../../model/TextSection";
import { refHits } from "../../lib/fieldRef";
import {
  documentFieldLabels,
  formatQuantity,
  headerFieldLabels,
  materialAttrLabels,
  roleLabel,
  signRoleLabels,
  textSectionLabels,
} from "../../lib/labels";
import { cellFor } from "./drafts";
import { FigureArea } from "./FigureArea";
import { Changed, Pick, usePreview } from "./preview";
import { protectionNeedsDecision } from "./protection";

const headerFields: HeaderField[] = ["product", "operationCode", "operationName", "hsf", "esd", "keyStation"];

function headerValue(page: Page, field: HeaderField, isIngested: boolean): string {
  if (isIngested && (field === "hsf" || field === "esd") && protectionNeedsDecision(page, field)) return "待确认";
  const value = page.header[field];
  return typeof value === "boolean" ? (value ? "是" : "否") : value;
}

function TextBlock({ section, items }: { section: TextSection; items: string[] }) {
  return (
    <div className="sheet-block">
      <Pick target={{ kind: "text", section }} className="sheet-block-title">
        {textSectionLabels[section]}
      </Pick>
      {items.length === 0 ? (
        <p className="sheet-blank">—</p>
      ) : (
        <ul className="sheet-lines">
          {items.map((item, index) => (
            <li key={index}>
              <Pick target={{ kind: "text", section, index }}>
                <span className="sheet-line-no">{index + 1}.</span>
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
    <div className="sheet-block">
      <div className="sheet-block-title is-static">物料</div>
      <table className="sheet-table">
        <thead>
          <tr>
            <th className="col-seq">序号</th>
            {materialColumns.map((attr) => (
              <th key={attr} className={attr.startsWith("qty") ? "col-qty" : undefined}>
                {materialAttrLabels[attr]}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {page.materials.map((line) => {
            const row = { kind: "material" as const, partNo: line.partNo, attr: "partNo" as const };
            const rowClass = [
              selected && refHits(selected, row) && "is-row-selected",
              flagged.some((ref) => refHits(row, ref)) && "is-row-flagged",
            ]
              .filter(Boolean)
              .join(" ");
            const role = roleLabel(line.role);
            const cell = (attr: MaterialAttr) => {
              switch (attr) {
                case "partNo":
                  return <code>{line.partNo}</code>;
                case "name":
                  return (
                    <>
                      {line.name}
                      {role && <span className="sheet-tag">{role}</span>}
                    </>
                  );
                case "qtyPage":
                  return formatQuantity(line.qtyPage);
                case "qtyProduct":
                  return formatQuantity(line.qtyProduct);
              }
            };
            return (
              <tr key={`${line.seq}-${line.partNo}`} className={rowClass || undefined}>
                <td className="col-seq">{line.seq}</td>
                {materialColumns.map((attr) => (
                  <td key={attr} className={attr.startsWith("qty") ? "col-qty" : undefined}>
                    <Pick target={{ kind: "material", partNo: line.partNo, attr }}>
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
    <div className="sheet-block">
      <div className="sheet-block-title is-static">工艺参数</div>
      {page.parameters.length === 0 ? (
        <p className="sheet-blank">—</p>
      ) : (
        <table className="sheet-table">
          <tbody>
            {page.parameters.map((parameter) => (
              <tr key={parameter.name}>
                <td>
                  <Pick target={{ kind: "parameter", name: parameter.name }} className="sheet-pair">
                    <span>{parameter.name}</span>
                    <b>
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
    <div className="sheet-block">
      <div className="sheet-block-title is-static">设备、工具与工装</div>
      {page.tools.length === 0 ? (
        <p className="sheet-blank">—</p>
      ) : (
        <table className="sheet-table">
          <tbody>
            {page.tools.map((tool) => (
              <tr key={tool.seq}>
                <td className="col-seq">{tool.seq}</td>
                <td>
                  <Pick target={{ kind: "tool", seq: tool.seq }} className="sheet-pair">
                    <Changed target={{ kind: "tool", seq: tool.seq }}>
                      <span>{tool.name}</span>
                      <b>{tool.qty.kind === "count" ? `×${tool.qty.value}` : formatQuantity(tool.qty)}</b>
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
  const { select, drafts } = usePreview();
  const standard = { kind: "text", section: "standard", index: 0 } as const;
  const signers = (Object.keys(signRoleLabels) as (keyof typeof signRoleLabels)[]).map((role) => ({
    role,
    name: page.signoff[role],
  }));
  return (
    <article className="sheet" onClick={() => select(null)}>
      <div className="sheet-header">
        {headerFields.map((field) => (
          <Pick key={field} target={{ kind: "header", field }} className={`sheet-cell cell-${field}`}>
            <span className="sheet-label">{headerFieldLabels[field]}</span>
            <span className="sheet-value">
              <Changed target={{ kind: "header", field }}>{headerValue(page, field, isIngested)}</Changed>
            </span>
          </Pick>
        ))}
      </div>

      <div className="sheet-figure">
        <FigureArea panels={page.panels} callouts={page.callouts} assetUrl={assetUrl} />
      </div>

      <div className="sheet-grid sheet-grid--tables">
        <MaterialTable page={page} />
        <div className="sheet-stack">
          <ParameterTable page={page} />
          <ToolTable page={page} />
        </div>
      </div>

      <div className="sheet-grid sheet-grid--texts">
        <TextBlock section="steps" items={page.steps} />
        <div className="sheet-stack">
          <TextBlock section="mutualCheck" items={page.mutualCheck} />
          <TextBlock section="selfCheck" items={page.selfCheck} />
        </div>
        <div className="sheet-stack">
          <TextBlock section="notes" items={page.notes} />
          <TextBlock section="technicalRequirements" items={page.technicalRequirements} />
          <div className="sheet-block">
            <Pick target={{ kind: "text", section: "standard" }} className="sheet-block-title">
              {textSectionLabels.standard}
            </Pick>
            <p className={cellFor(drafts, standard) ? "sheet-standard is-agent-changed" : "sheet-standard"}>
              <Changed target={standard}>{page.standard ?? "—"}</Changed>
            </p>
          </div>
        </div>
      </div>

      <footer className="sheet-footer">
        <dl className="sheet-doc">
          <Pick target={{ kind: "document", field: "number" }}>
            <dt>{documentFieldLabels.number}</dt>
            <dd>
              <code>
                <Changed target={{ kind: "document", field: "number" }}>{page.document.number}</Changed>
              </code>
            </dd>
          </Pick>
          <Pick target={{ kind: "document", field: "templateNo" }}>
            <dt>{documentFieldLabels.templateNo}</dt>
            <dd>
              <code>{page.document.templateNo}</code>
            </dd>
          </Pick>
          <Pick target={{ kind: "document", field: "pageOf" }}>
            <dt>{documentFieldLabels.pageOf}</dt>
            <dd>
              {page.document.page}/{page.document.pages}
            </dd>
          </Pick>
          {signers.map(({ role, name }) => (
            <Pick key={role} target={{ kind: "signoff", role }}>
              <dt>{signRoleLabels[role]}</dt>
              <dd>{name ?? "—"}</dd>
            </Pick>
          ))}
        </dl>
        <div className="sheet-history">
          <div className="sheet-history-row is-head">
            <span>版本</span>
            <span>记录</span>
            <span>日期</span>
          </div>
          {page.history.map((entry, index) => (
            <Pick key={`${entry.version}-${index}`} target={{ kind: "history", index }} className="sheet-history-row">
              <code>{entry.version}</code>
              <span>{entry.description}</span>
              <span className="nowrap">{entry.date}</span>
            </Pick>
          ))}
        </div>
      </footer>
    </article>
  );
}
