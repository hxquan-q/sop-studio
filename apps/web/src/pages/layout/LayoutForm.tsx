import { Trash2, X } from "lucide-react";
import { useId, type ChangeEvent, type InputHTMLAttributes, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Field, FieldLabel, FieldLegend, FieldSet } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableRow } from "@/components/ui/table";
import { Textarea } from "@/components/ui/textarea";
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
import { IconAction } from "./IconAction";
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

/** 选择框的选项值不能为空串，「不用」换成这个值。 */
const UNUSED = "unused";

const fieldSetClass = "min-w-0 gap-2.5";
const legendClass = "font-semibold";
const fieldClass = "gap-1.5";
const gridClass = "grid grid-cols-2 gap-x-3.5 gap-y-2.5";

/** 事件对象在处理函数返回后就清空了，先取出值再交给状态更新。 */
function text(apply: (value: string) => void) {
  return (event: ChangeEvent<Control>) => apply(event.currentTarget.value);
}

/** 失焦时才提交，输入中途的空值或半个数不会存进草稿。 */
function NumberInput({ value, onCommit, ...rest }: { value: number; onCommit: (value: number) => void }
  & Omit<InputHTMLAttributes<HTMLInputElement>, "value" | "defaultValue" | "type" | "onBlur">) {
  return (
    <Input {...rest} key={value} type="number" defaultValue={value} onBlur={(event) => {
      const next = event.currentTarget.valueAsNumber;
      if (Number.isFinite(next) && next !== value) onCommit(next);
      else event.currentTarget.value = String(value);
    }} />
  );
}

function ColorInput({ id, label, value, onValue }: { id: string; label: string; value: string; onValue: (value: string) => void }) {
  return (
    <Field className={fieldClass}>
      <FieldLabel htmlFor={id}>{label}</FieldLabel>
      <div className="flex items-center gap-1.5">
        <span className="size-4.5 flex-none rounded-sm border border-input" style={{ background: `#${value}` }} aria-hidden="true" />
        <Input id={id} value={value} maxLength={6} spellCheck={false} onChange={text(onValue)} />
      </div>
    </Field>
  );
}

function PickButton({ active, label, onClick, children }: {
  active: boolean;
  label: string;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <Button type="button" size="sm" variant={active ? "default" : "outline"}
      aria-pressed={active} aria-label={label} onClick={onClick}>{children}</Button>
  );
}

export function LayoutForm({
  layout, checkboxes, shapes, texts, regions, pending, selection, disabled,
  pick, onReveal, editLayout, editCheckboxes, removeGroup, clearTable,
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
  /** 滚动工作表到已映射单元格或区域。 */
  onReveal?: (range: string) => void;
  editLayout: (change: (layout: Layout) => Layout) => void;
  editCheckboxes: (change: (list: DraftCheckbox[]) => DraftCheckbox[]) => void;
  removeGroup: (table: TableKey, group: number) => void;
  clearTable: (table: TableKey) => void;
}) {
  const uid = useId();
  const { map } = layout;
  const editMap = (change: (map: SheetMap) => SheetMap) => editLayout((current) => ({ ...current, map: change(current.map) }));
  const setStyle = (patch: Partial<CalloutStyle>) =>
    editMap((current) => ({ ...current, calloutStyle: { ...current.calloutStyle, ...patch } }));
  const editBox = (at: number, patch: Partial<DraftCheckbox>) =>
    editCheckboxes((list) => list.map((box, index) => index === at ? { ...box, ...patch } : box));
  const pickingBoxes = pending?.kind === "checkbox";
  const pickingSlot = pending?.kind === "slot";
  const mappedFields = fieldOrder.filter((field) => map.fields.some((item) => item.field === field)).length;
  const mappedTables = tableOrder.filter((key) => map[key].rows > 0 && map[key].groups.length > 0).length;

  return (
    <div className="grid gap-4">
      <FieldSet className={fieldSetClass} disabled={disabled}>
        <FieldLegend variant="label" className={legendClass}>基本</FieldLegend>
        <div className={gridClass}>
          <Field className={fieldClass}>
            <FieldLabel htmlFor={`${uid}-id`}>版式编号</FieldLabel>
            <Input id={`${uid}-id`} value={layout.id} onChange={text((id) => editLayout((current) => ({ ...current, id })))} />
          </Field>
          <Field className={fieldClass}>
            <FieldLabel htmlFor={`${uid}-name`}>名称</FieldLabel>
            <Input id={`${uid}-name`} value={layout.name} onChange={text((name) => editLayout((current) => ({ ...current, name })))} />
          </Field>
          <Field className={fieldClass}>
            <FieldLabel htmlFor={`${uid}-template-no`}>模板号</FieldLabel>
            <Input id={`${uid}-template-no`} value={layout.templateNo}
              onChange={text((templateNo) => editLayout((current) => ({ ...current, templateNo })))} />
          </Field>
          <Field className={fieldClass}>
            <FieldLabel htmlFor={`${uid}-digit-width`}>数字宽度（像素）</FieldLabel>
            <NumberInput id={`${uid}-digit-width`} value={map.grid.maxDigitWidthPx} min={1} step="any"
              onCommit={(maxDigitWidthPx) => editMap((current) => ({ ...current, grid: { ...current.grid, maxDigitWidthPx } }))} />
          </Field>
          <Field className={fieldClass}>
            <FieldLabel htmlFor={`${uid}-paper`}>纸张</FieldLabel>
            <Select value={layout.paper} disabled={disabled}
              onValueChange={(paper) => editLayout((current) => ({ ...current, paper: paper as Paper }))}>
              <SelectTrigger id={`${uid}-paper`}><SelectValue /></SelectTrigger>
              <SelectContent>
                {(Object.keys(paperLabels) as Paper[]).map((paper) => <SelectItem key={paper} value={paper}>{paperLabels[paper]}</SelectItem>)}
              </SelectContent>
            </Select>
          </Field>
          <Field className={fieldClass}>
            <FieldLabel htmlFor={`${uid}-orientation`}>方向</FieldLabel>
            <Select value={layout.orientation} disabled={disabled}
              onValueChange={(orientation) => editLayout((current) => ({ ...current, orientation: orientation as Orientation }))}>
              <SelectTrigger id={`${uid}-orientation`}><SelectValue /></SelectTrigger>
              <SelectContent>
                {(Object.keys(orientationLabels) as Orientation[]).map((orientation) => (
                  <SelectItem key={orientation} value={orientation}>{orientationLabels[orientation]}</SelectItem>
                ))}
              </SelectContent>
            </Select>
          </Field>
        </div>
        <div className="flex items-end gap-2">
          <Field className={`${fieldClass} flex-1`}>
            <FieldLabel htmlFor={`${uid}-print-area`}>打印区域</FieldLabel>
            <Input id={`${uid}-print-area`} value={map.printArea}
              onChange={text((printArea) => editMap((current) => ({ ...current, printArea })))} />
          </Field>
          <Button type="button" size="sm" variant="outline" disabled={!selection}
            onClick={() => {
              if (selection) editMap((current) => ({ ...current, printArea: selection }));
            }}>用当前选区</Button>
        </div>
      </FieldSet>

      <FieldSet className={fieldSetClass} disabled={disabled}>
        <FieldLegend variant="label" className="flex items-center gap-2 font-semibold">
          <span>字段</span>
          <span className="inline-flex min-w-8 items-center justify-center rounded-full bg-muted px-1.5 text-[11px] leading-4 font-normal text-muted-foreground tabular-nums">
            {mappedFields}/{fieldOrder.length}
          </span>
        </FieldLegend>
        <Table>
          <TableBody>
            {fieldOrder.map((field) => {
              const label = fieldLabels[field];
              const cell = map.fields.find((item) => item.field === field)?.cell;
              const active = pending?.kind === "field" && pending.field === field;
              return (
                <TableRow key={field} className="aria-[current=true]:bg-primary-soft" aria-current={active ? "true" : undefined}>
                  <TableHead scope="row" className="h-auto px-1 py-0.5 font-normal text-muted-foreground">{label}</TableHead>
                  <TableCell className="px-1 py-0.5">
                    {cell && onReveal ? (
                      <button type="button" aria-label={`定位 ${label} ${cell}`}
                        className="rounded px-1 py-0.5 font-mono text-xs text-primary hover:bg-primary-soft hover:underline focus-visible:outline-2 focus-visible:outline-ring"
                        onClick={() => onReveal(cell)}>
                        {cell}
                      </button>
                    ) : <code className="font-mono text-xs">{cell}</code>}
                  </TableCell>
                  <TableCell className="max-w-30 truncate px-1 py-0.5 text-muted-foreground">{cell && texts.get(cell)}</TableCell>
                  <TableCell className="px-1 py-0.5">
                    <div className="flex items-center justify-end gap-1">
                      <PickButton active={active} label={`指认 ${label}`}
                        onClick={() => pick(active ? undefined : { kind: "field", field })}>指认</PickButton>
                      {cell && (
                        <IconAction label={`清除 ${label}`}
                          onClick={() => editMap((current) => ({ ...current, fields: withField(current.fields, field) }))}>
                          <X className="size-3.5" />
                        </IconAction>
                      )}
                    </div>
                  </TableCell>
                </TableRow>
              );
            })}
          </TableBody>
        </Table>
      </FieldSet>

      <FieldSet className={fieldSetClass} disabled={disabled}>
        <FieldLegend variant="label" className="flex items-center gap-2 font-semibold">
          <span>表格</span>
          <span className="inline-flex min-w-8 items-center justify-center rounded-full bg-muted px-1.5 text-[11px] leading-4 font-normal text-muted-foreground tabular-nums">
            {mappedTables}/{tableOrder.length}
          </span>
        </FieldLegend>
        {tableOrder.map((key) => (
          <TableEditor key={key} name={key} table={map[key]} regions={regions[key]} pending={pending} disabled={disabled} pick={pick}
            edit={(change) => editMap((current) => withTable(current, key, change(current[key])))}
            removeGroup={(group) => removeGroup(key, group)} clear={() => clearTable(key)} />
        ))}
      </FieldSet>

      <FieldSet className={fieldSetClass} disabled={disabled}>
        <FieldLegend variant="label" className={legendClass}>勾选框</FieldLegend>
        {checkboxes.map((box, at) => {
          const shape = shapes.find((item) => item.id === box.shapeId);
          const name = shape ? `${shape.name} · ${shape.id}` : String(box.shapeId);
          const boxId = `${uid}-box-${box.shapeId}`;
          return (
            <div className="grid gap-2 rounded-lg border p-3" key={box.shapeId}>
              <div className="flex items-center justify-between gap-2">
                <code className="font-mono text-xs">{name}</code>
                <IconAction label={`删除 ${name}`} onClick={() => editCheckboxes((list) => list.filter((_, index) => index !== at))}>
                  <Trash2 className="size-3.5" />
                </IconAction>
              </div>
              <div className={gridClass}>
                <Field className={fieldClass}>
                  <FieldLabel htmlFor={`${boxId}-flag`}>标志</FieldLabel>
                  <Select value={box.flag} disabled={disabled} onValueChange={(flag) => editBox(at, { flag: flag as HeaderFlag })}>
                    <SelectTrigger id={`${boxId}-flag`}><SelectValue /></SelectTrigger>
                    <SelectContent>
                      {flagOrder.map((flag) => <SelectItem key={flag} value={flag}>{flagLabels[flag]}</SelectItem>)}
                    </SelectContent>
                  </Select>
                </Field>
                <Field className={fieldClass}>
                  <FieldLabel htmlFor={`${boxId}-value`}>取值</FieldLabel>
                  <Select value={box.value ? "yes" : "no"} disabled={disabled} onValueChange={(value) => editBox(at, { value: value === "yes" })}>
                    <SelectTrigger id={`${boxId}-value`}><SelectValue /></SelectTrigger>
                    <SelectContent>
                      <SelectItem value="yes">是</SelectItem>
                      <SelectItem value="no">否</SelectItem>
                    </SelectContent>
                  </Select>
                </Field>
                <ColorInput id={`${boxId}-checked`} label="选中色" value={box.checkedFill}
                  onValue={(checkedFill) => editBox(at, { checkedFill })} />
                <ColorInput id={`${boxId}-unchecked`} label="未选中色" value={box.uncheckedFill}
                  onValue={(uncheckedFill) => editBox(at, { uncheckedFill })} />
              </div>
            </div>
          );
        })}
        <div className="flex flex-wrap items-center gap-2">
          <PickButton active={pickingBoxes} label="指认勾选框" onClick={() => pick(pickingBoxes ? undefined : { kind: "checkbox" })}>
            指认
          </PickButton>
        </div>
      </FieldSet>

      <FieldSet className={fieldSetClass} disabled={disabled}>
        <FieldLegend variant="label" className="flex items-center gap-2 font-semibold">
          <span>放图区域</span>
          <span className="inline-flex min-w-5 items-center justify-center rounded-full bg-muted px-1.5 text-[11px] leading-4 font-normal text-muted-foreground tabular-nums">
            {map.panelSlots.length}
          </span>
        </FieldLegend>
        {map.panelSlots.length > 0 && (
          <ul className="grid gap-1">
            {map.panelSlots.map((slot, at) => (
              <li key={`${at}:${slot}`} className="flex items-center justify-between gap-2">
                {onReveal ? (
                  <button type="button" aria-label={`定位放图区域 ${slot}`}
                    className="rounded px-1 py-0.5 font-mono text-xs text-primary hover:bg-primary-soft hover:underline focus-visible:outline-2 focus-visible:outline-ring"
                    onClick={() => onReveal(slot)}>
                    {slot}
                  </button>
                ) : <code className="font-mono text-xs">{slot}</code>}
                <IconAction label={`删除放图区域 ${slot}`}
                  onClick={() => editMap((current) => ({ ...current, panelSlots: current.panelSlots.filter((_, index) => index !== at) }))}>
                  <Trash2 className="size-3.5" />
                </IconAction>
              </li>
            ))}
          </ul>
        )}
        <div className="flex flex-wrap items-center gap-2">
          <PickButton active={pickingSlot} label="框选放图区域" onClick={() => pick(pickingSlot ? undefined : { kind: "slot" })}>
            框选
          </PickButton>
        </div>
      </FieldSet>

      <FieldSet className={fieldSetClass} disabled={disabled}>
        <FieldLegend variant="label" className={legendClass}>写法</FieldLegend>
        {formatOrder.map((key) => (
          <Field key={key} className={fieldClass}>
            <FieldLabel htmlFor={`${uid}-format-${key}`}>{formatLabels[key]}</FieldLabel>
            <Textarea id={`${uid}-format-${key}`} rows={2} value={map.formats[key]}
              onChange={text((value) => editMap((current) => ({ ...current, formats: { ...current.formats, [key]: value } })))} />
          </Field>
        ))}
      </FieldSet>

      <FieldSet className={fieldSetClass} disabled={disabled}>
        <FieldLegend variant="label" className={legendClass}>标注样式</FieldLegend>
        <div className={gridClass}>
          <ColorInput id={`${uid}-fill`} label="填充色" value={map.calloutStyle.fill} onValue={(fill) => setStyle({ fill })} />
          <ColorInput id={`${uid}-line`} label="线条色" value={map.calloutStyle.line} onValue={(line) => setStyle({ line })} />
          <Field className={fieldClass}>
            <FieldLabel htmlFor={`${uid}-line-width`}>线宽（EMU）</FieldLabel>
            <NumberInput id={`${uid}-line-width`} value={map.calloutStyle.lineWidth} min={0}
              onCommit={(lineWidth) => setStyle({ lineWidth })} />
          </Field>
          <ColorInput id={`${uid}-text-color`} label="文字色" value={map.calloutStyle.textColor}
            onValue={(textColor) => setStyle({ textColor })} />
          <Field className={fieldClass}>
            <FieldLabel htmlFor={`${uid}-font-size`}>字号（1/100 磅）</FieldLabel>
            <NumberInput id={`${uid}-font-size`} value={map.calloutStyle.fontSize} min={1}
              onCommit={(fontSize) => setStyle({ fontSize })} />
          </Field>
          <Field orientation="horizontal" className="self-end">
            <Checkbox id={`${uid}-bold`} checked={map.calloutStyle.bold} onCheckedChange={(checked) => setStyle({ bold: checked === true })} />
            <FieldLabel htmlFor={`${uid}-bold`}>加粗</FieldLabel>
          </Field>
          <Field className={fieldClass}>
            <FieldLabel htmlFor={`${uid}-east-asian-font`}>东亚字体</FieldLabel>
            <Input id={`${uid}-east-asian-font`} value={map.calloutStyle.eastAsianFont}
              onChange={text((eastAsianFont) => setStyle({ eastAsianFont }))} />
          </Field>
          <Field className={fieldClass}>
            <FieldLabel htmlFor={`${uid}-latin-font`}>西文字体</FieldLabel>
            <Input id={`${uid}-latin-font`} value={map.calloutStyle.latinFont}
              onChange={text((latinFont) => setStyle({ latinFont }))} />
          </Field>
        </div>
      </FieldSet>
    </div>
  );
}

function TableEditor({ name, table, regions, pending, disabled, pick, edit, removeGroup, clear }: {
  name: TableKey;
  table: TableMap;
  regions: readonly string[][];
  pending?: Pending;
  disabled: boolean;
  pick: (pending?: Pending) => void;
  edit: (change: (table: TableMap) => TableMap) => void;
  removeGroup: (group: number) => void;
  clear: () => void;
}) {
  const uid = useId();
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
    <section className="grid gap-2 rounded-lg border p-3" aria-label={label}>
      <header className="flex flex-wrap items-center gap-1.5">
        <h3 className="text-sm font-semibold">{label}</h3>
        {table.rows > 0 && <code className="font-mono text-xs text-muted-foreground">{`${table.firstRow}–${table.firstRow + table.rows - 1}`}</code>}
        <div className="ml-auto flex gap-1">
          <PickButton active={framingFirst} label={`框选${label}`}
            onClick={() => pick(framingFirst ? undefined : { kind: "table", table: name, addGroup: false })}>框选</PickButton>
          {table.groups.length > 0 && <>
            <PickButton active={framingGroup} label={`${label}加一组`}
              onClick={() => pick(framingGroup ? undefined : { kind: "table", table: name, addGroup: true })}>加一组</PickButton>
            <Button type="button" size="sm" variant="ghost" className="text-destructive hover:bg-destructive-soft hover:text-destructive"
              aria-label={`清空${label}`} onClick={clear}>清空</Button>
          </>}
        </div>
      </header>
      {table.groups.length > 0 && (
        <Field orientation="horizontal">
          <Checkbox id={`${uid}-bottom-up`} checked={table.bottomUp} onCheckedChange={(checked) => {
            const bottomUp = checked === true;
            edit((current) => ({ ...current, bottomUp }));
          }} />
          <FieldLabel htmlFor={`${uid}-bottom-up`}>自下而上</FieldLabel>
        </Field>
      )}
      {table.groups.map((group, at) => {
        const columns = groupColumns(group, regions[at]);
        const span = columns.length ? `${columns[0]}–${columns[columns.length - 1]}` : "";
        return (
          <div className="grid gap-1.5 border-t border-dashed pt-2" key={at}>
            <div className="flex items-center justify-between gap-2">
              <code className="font-mono text-xs">{span}</code>
              <IconAction label={`删除${label} ${span} 组`} onClick={() => removeGroup(at)}>
                <Trash2 className="size-3.5" />
              </IconAction>
            </div>
            <div className="grid grid-cols-[repeat(auto-fill,minmax(112px,1fr))] gap-1.5">
              {columns.map((column) => {
                const columnId = `${uid}-${at}-${column}`;
                return (
                  <div key={column} className="grid grid-cols-[auto_minmax(0,1fr)] items-center gap-1.5">
                    <Label htmlFor={columnId} className="font-mono text-xs font-normal">{column}</Label>
                    <Select value={group.find((item) => item.column === column)?.attr ?? UNUSED} disabled={disabled}
                      onValueChange={(attr) => setAttr(at, column, attr === UNUSED ? "" : attr)}>
                      <SelectTrigger id={columnId} size="sm" className="w-full"><SelectValue /></SelectTrigger>
                      <SelectContent>
                        <SelectItem value={UNUSED}>不用</SelectItem>
                        {columnOrder.map((attr) => <SelectItem key={attr} value={attr}>{columnLabels[attr]}</SelectItem>)}
                      </SelectContent>
                    </Select>
                  </div>
                );
              })}
            </div>
          </div>
        );
      })}
    </section>
  );
}
