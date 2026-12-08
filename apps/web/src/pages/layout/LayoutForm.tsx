import { Button, IconButton } from "@raystack/apsara";
import { Trash2, X } from "lucide-react";
import type { ChangeEvent, InputHTMLAttributes, ReactNode } from "react";
import type { CalloutStyle } from "../../model/CalloutStyle";
import type { DraftCheckbox } from "../../model/DraftCheckbox";
import type { HeaderFlag } from "../../model/HeaderFlag";
import type { Layout } from "../../model/Layout";
import type { Orientation } from "../../model/Orientation";
import type { Paper } from "../../model/Paper";
import type { PreviewShape } from "../../model/PreviewShape";
import type { SheetMap } from "../../model/SheetMap";
import type { TableColumn } from "../../model/TableColumn";
import type { TableMap } from "../../model/TableMap";
import { groupColumns, withColumn, withField, withTable, type Pending, type Regions } from "./draft";
import {
  columnLabels,
  columnOrder,
  fieldLabels,
  fieldOrder,
  flagLabels,
  flagOrder,
  formatLabels,
  formatOrder,
  orientationLabels,
  paperLabels,
  tableLabels,
  tableOrder,
  type TableKey,
} from "./labels";

type Control = HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement;

/** 事件对象在处理函数返回后就清空了，先取出值再交给状态更新。 */
function text(apply: (value: string) => void) {
  return (event: ChangeEvent<Control>) => apply(event.currentTarget.value);
}

/** 失焦时才提交，输入中途的空值或半个数不会存进草稿。 */
function NumberInput({ value, onCommit, ...rest }: { value: number; onCommit: (value: number) => void }
  & Omit<InputHTMLAttributes<HTMLInputElement>, "value" | "defaultValue" | "type" | "onBlur">) {
  return (
    <input {...rest} key={value} type="number" defaultValue={value} onBlur={(event) => {
      const next = event.currentTarget.valueAsNumber;
      if (Number.isFinite(next) && next !== value) onCommit(next);
      else event.currentTarget.value = String(value);
    }} />
  );
}

function ColorInput({ label, value, onValue }: { label: string; value: string; onValue: (value: string) => void }) {
  return (
    <label className="layout-color">
      {label}
      <span>
        <span className="layout-swatch" style={{ background: `#${value}` }} aria-hidden="true" />
        <input value={value} maxLength={6} spellCheck={false} onChange={text(onValue)} />
      </span>
    </label>
  );
}

function PickButton({ active, label, onClick, children }: {
  active: boolean;
  label: string;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <Button type="button" size="small" variant={active ? "solid" : "outline"} color={active ? "accent" : "neutral"}
      aria-pressed={active} aria-label={label} onClick={onClick}>{children}</Button>
  );
}

export function LayoutForm({
  layout, checkboxes, shapes, texts, regions, pending, selection, disabled,
  pick, editLayout, editCheckboxes, removeGroup, clearTable,
}: {
  layout: Layout;
  checkboxes: readonly DraftCheckbox[];
  shapes: readonly PreviewShape[];
  texts: ReadonlyMap<string, string>;
  regions: Regions;
  pending?: Pending;
  selection?: string;
  disabled: boolean;
  /** 开始一项指认，传空取消。 */
  pick: (pending?: Pending) => void;
  editLayout: (change: (layout: Layout) => Layout) => void;
  editCheckboxes: (change: (list: DraftCheckbox[]) => DraftCheckbox[]) => void;
  removeGroup: (table: TableKey, group: number) => void;
  clearTable: (table: TableKey) => void;
}) {
  const { map } = layout;
  const editMap = (change: (map: SheetMap) => SheetMap) => editLayout((current) => ({ ...current, map: change(current.map) }));
  const setStyle = (patch: Partial<CalloutStyle>) =>
    editMap((current) => ({ ...current, calloutStyle: { ...current.calloutStyle, ...patch } }));
  const editBox = (at: number, patch: Partial<DraftCheckbox>) =>
    editCheckboxes((list) => list.map((box, index) => index === at ? { ...box, ...patch } : box));
  const pickingBoxes = pending?.kind === "checkbox";
  const pickingSlot = pending?.kind === "slot";

  return (
    <div className="layout-form">
      <fieldset className="flow-fields" disabled={disabled}>
        <legend>基本</legend>
        <div className="flow-grid">
          <label>版式编号<input value={layout.id} onChange={text((id) => editLayout((current) => ({ ...current, id })))} /></label>
          <label>名称<input value={layout.name} onChange={text((name) => editLayout((current) => ({ ...current, name })))} /></label>
          <label>模板号<input value={layout.templateNo}
            onChange={text((templateNo) => editLayout((current) => ({ ...current, templateNo })))} /></label>
          <label>数字宽度（像素）<NumberInput value={map.grid.maxDigitWidthPx} min={1} step="any"
            onCommit={(maxDigitWidthPx) => editMap((current) => ({ ...current, grid: { ...current.grid, maxDigitWidthPx } }))} /></label>
          <label>纸张<select value={layout.paper}
            onChange={text((paper) => editLayout((current) => ({ ...current, paper: paper as Paper })))}>
            {(Object.keys(paperLabels) as Paper[]).map((paper) => <option key={paper} value={paper}>{paperLabels[paper]}</option>)}
          </select></label>
          <label>方向<select value={layout.orientation}
            onChange={text((orientation) => editLayout((current) => ({ ...current, orientation: orientation as Orientation })))}>
            {(Object.keys(orientationLabels) as Orientation[]).map((orientation) => (
              <option key={orientation} value={orientation}>{orientationLabels[orientation]}</option>
            ))}
          </select></label>
        </div>
        <div className="layout-inline">
          <label>打印区域<input value={map.printArea}
            onChange={text((printArea) => editMap((current) => ({ ...current, printArea })))} /></label>
          <Button type="button" size="small" variant="outline" color="neutral" disabled={!selection}
            onClick={() => {
              if (selection) editMap((current) => ({ ...current, printArea: selection }));
            }}>用当前选区</Button>
        </div>
      </fieldset>

      <fieldset className="flow-fields" disabled={disabled}>
        <legend>字段</legend>
        <table className="layout-fields">
          <tbody>
            {fieldOrder.map((field) => {
              const label = fieldLabels[field];
              const cell = map.fields.find((item) => item.field === field)?.cell;
              const active = pending?.kind === "field" && pending.field === field;
              return (
                <tr key={field} aria-current={active ? "true" : undefined}>
                  <th scope="row">{label}</th>
                  <td><code>{cell}</code></td>
                  <td className="layout-readback">{cell && texts.get(cell)}</td>
                  <td>
                    <div className="layout-row-actions">
                      <PickButton active={active} label={`指认 ${label}`}
                        onClick={() => pick(active ? undefined : { kind: "field", field })}>指认</PickButton>
                      {cell && (
                        <IconButton type="button" size={2} aria-label={`清除 ${label}`}
                          onClick={() => editMap((current) => ({ ...current, fields: withField(current.fields, field) }))}>
                          <X size={14} />
                        </IconButton>
                      )}
                    </div>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </fieldset>

      <fieldset className="flow-fields" disabled={disabled}>
        <legend>表格</legend>
        {tableOrder.map((key) => (
          <TableEditor key={key} name={key} table={map[key]} regions={regions[key]} pending={pending} pick={pick}
            edit={(change) => editMap((current) => withTable(current, key, change(current[key])))}
            removeGroup={(group) => removeGroup(key, group)} clear={() => clearTable(key)} />
        ))}
      </fieldset>

      <fieldset className="flow-fields" disabled={disabled}>
        <legend>勾选框</legend>
        {checkboxes.map((box, at) => {
          const shape = shapes.find((item) => item.id === box.shapeId);
          const name = shape ? `${shape.name} · ${shape.id}` : String(box.shapeId);
          return (
            <div className="layout-checkbox" key={box.shapeId}>
              <div className="layout-checkbox-head">
                <code>{name}</code>
                <IconButton type="button" size={2} aria-label={`删除 ${name}`}
                  onClick={() => editCheckboxes((list) => list.filter((_, index) => index !== at))}>
                  <Trash2 size={14} />
                </IconButton>
              </div>
              <div className="flow-grid">
                <label>标志<select value={box.flag} onChange={text((flag) => editBox(at, { flag: flag as HeaderFlag }))}>
                  {flagOrder.map((flag) => <option key={flag} value={flag}>{flagLabels[flag]}</option>)}
                </select></label>
                <label>取值<select value={box.value ? "yes" : "no"} onChange={text((value) => editBox(at, { value: value === "yes" }))}>
                  <option value="yes">是</option>
                  <option value="no">否</option>
                </select></label>
                <ColorInput label="选中色" value={box.checkedFill} onValue={(checkedFill) => editBox(at, { checkedFill })} />
                <ColorInput label="未选中色" value={box.uncheckedFill} onValue={(uncheckedFill) => editBox(at, { uncheckedFill })} />
              </div>
            </div>
          );
        })}
        <div className="flow-actions">
          <PickButton active={pickingBoxes} label="指认勾选框" onClick={() => pick(pickingBoxes ? undefined : { kind: "checkbox" })}>
            指认
          </PickButton>
        </div>
      </fieldset>

      <fieldset className="flow-fields" disabled={disabled}>
        <legend>放图区域</legend>
        {map.panelSlots.length > 0 && (
          <ul className="layout-list">
            {map.panelSlots.map((slot, at) => (
              <li key={`${at}:${slot}`}>
                <code>{slot}</code>
                <IconButton type="button" size={2} aria-label={`删除放图区域 ${slot}`}
                  onClick={() => editMap((current) => ({ ...current, panelSlots: current.panelSlots.filter((_, index) => index !== at) }))}>
                  <Trash2 size={14} />
                </IconButton>
              </li>
            ))}
          </ul>
        )}
        <div className="flow-actions">
          <PickButton active={pickingSlot} label="框选放图区域" onClick={() => pick(pickingSlot ? undefined : { kind: "slot" })}>
            框选
          </PickButton>
        </div>
      </fieldset>

      <fieldset className="flow-fields" disabled={disabled}>
        <legend>写法</legend>
        {formatOrder.map((key) => (
          <label key={key}>{formatLabels[key]}<textarea rows={2} value={map.formats[key]}
            onChange={text((value) => editMap((current) => ({ ...current, formats: { ...current.formats, [key]: value } })))} /></label>
        ))}
      </fieldset>

      <fieldset className="flow-fields" disabled={disabled}>
        <legend>标注样式</legend>
        <div className="flow-grid">
          <ColorInput label="填充色" value={map.calloutStyle.fill} onValue={(fill) => setStyle({ fill })} />
          <ColorInput label="线条色" value={map.calloutStyle.line} onValue={(line) => setStyle({ line })} />
          <label>线宽（EMU）<NumberInput value={map.calloutStyle.lineWidth} min={0}
            onCommit={(lineWidth) => setStyle({ lineWidth })} /></label>
          <ColorInput label="文字色" value={map.calloutStyle.textColor} onValue={(textColor) => setStyle({ textColor })} />
          <label>字号（1/100 磅）<NumberInput value={map.calloutStyle.fontSize} min={1}
            onCommit={(fontSize) => setStyle({ fontSize })} /></label>
          <label className="flow-check"><input type="checkbox" checked={map.calloutStyle.bold} onChange={(event) => {
            const bold = event.currentTarget.checked;
            setStyle({ bold });
          }} />加粗</label>
          <label>东亚字体<input value={map.calloutStyle.eastAsianFont}
            onChange={text((eastAsianFont) => setStyle({ eastAsianFont }))} /></label>
          <label>西文字体<input value={map.calloutStyle.latinFont}
            onChange={text((latinFont) => setStyle({ latinFont }))} /></label>
        </div>
      </fieldset>
    </div>
  );
}

function TableEditor({ name, table, regions, pending, pick, edit, removeGroup, clear }: {
  name: TableKey;
  table: TableMap;
  regions: readonly string[][];
  pending?: Pending;
  pick: (pending?: Pending) => void;
  edit: (change: (table: TableMap) => TableMap) => void;
  removeGroup: (group: number) => void;
  clear: () => void;
}) {
  const label = tableLabels[name];
  const framing = pending?.kind === "table" && pending.table === name ? pending : undefined;
  const framingFirst = framing !== undefined && !framing.addGroup;
  const framingGroup = framing !== undefined && framing.addGroup;
  const setAttr = (group: number, column: string, attr: string) => edit((current) => ({
    ...current,
    groups: current.groups.map((item, index) => index === group
      ? withColumn(item, column, attr ? attr as TableColumn : undefined)
      : item),
  }));

  return (
    <section className="layout-table" aria-label={label}>
      <header>
        <h3>{label}</h3>
        {table.rows > 0 && <code>{`${table.firstRow}–${table.firstRow + table.rows - 1}`}</code>}
        <div className="layout-table-actions">
          <PickButton active={framingFirst} label={`框选${label}`}
            onClick={() => pick(framingFirst ? undefined : { kind: "table", table: name, addGroup: false })}>框选</PickButton>
          {table.groups.length > 0 && <>
            <PickButton active={framingGroup} label={`${label}加一组`}
              onClick={() => pick(framingGroup ? undefined : { kind: "table", table: name, addGroup: true })}>加一组</PickButton>
            <Button type="button" size="small" variant="ghost" color="danger" aria-label={`清空${label}`} onClick={clear}>清空</Button>
          </>}
        </div>
      </header>
      {table.groups.length > 0 && (
        <label className="flow-check"><input type="checkbox" checked={table.bottomUp} onChange={(event) => {
          const bottomUp = event.currentTarget.checked;
          edit((current) => ({ ...current, bottomUp }));
        }} />自下而上</label>
      )}
      {table.groups.map((group, at) => {
        const columns = groupColumns(group, regions[at]);
        const span = columns.length ? `${columns[0]}–${columns[columns.length - 1]}` : "";
        return (
          <div className="layout-group" key={at}>
            <div className="layout-group-head">
              <code>{span}</code>
              <IconButton type="button" size={2} aria-label={`删除${label} ${span} 组`} onClick={() => removeGroup(at)}>
                <Trash2 size={14} />
              </IconButton>
            </div>
            <div className="layout-columns">
              {columns.map((column) => (
                <label key={column}><code>{column}</code>
                  <select value={group.find((item) => item.column === column)?.attr ?? ""}
                    onChange={text((attr) => setAttr(at, column, attr))}>
                    <option value="">不用</option>
                    {columnOrder.map((attr) => <option key={attr} value={attr}>{columnLabels[attr]}</option>)}
                  </select>
                </label>
              ))}
            </div>
          </div>
        );
      })}
    </section>
  );
}
