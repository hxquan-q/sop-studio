import type { HeaderFlag } from "../../model/HeaderFlag";
import type { Orientation } from "../../model/Orientation";
import type { Paper } from "../../model/Paper";
import type { SheetField } from "../../model/SheetField";
import type { TableColumn } from "../../model/TableColumn";
import type { TextFormats } from "../../model/TextFormats";

export const fieldLabels: Record<SheetField, string> = {
  product: "产品",
  operationName: "工序名称",
  operationCode: "工序号",
  standard: "工序标准",
  steps: "操作步骤",
  mutualCheck: "互检",
  selfCheck: "自检",
  notes: "注意事项",
  technicalRequirements: "技术要求",
  parameters: "工艺参数",
  documentNumber: "文件编号",
  drafter: "编制",
  reviewer: "审核",
  rechecker: "复核",
  approver: "批准",
  templateNo: "模板号",
  pageOf: "页码",
};
export const fieldOrder = Object.keys(fieldLabels) as SheetField[];

export type TableKey = "materials" | "tools" | "history";
export const tableLabels: Record<TableKey, string> = { materials: "物料", tools: "工具", history: "版本记录" };
export const tableOrder = Object.keys(tableLabels) as TableKey[];

export const columnLabels: Record<TableColumn, string> = {
  partNo: "料号",
  name: "名称",
  qty: "数量",
  version: "版本",
  description: "说明",
  date: "日期",
};
export const columnOrder = Object.keys(columnLabels) as TableColumn[];

export const flagLabels: Record<HeaderFlag, string> = { hsf: "HSF", esd: "ESD", keyStation: "关键工位" };
export const flagOrder = Object.keys(flagLabels) as HeaderFlag[];

export const formatLabels: Record<keyof TextFormats, string> = {
  item: "条目",
  parameter: "工艺参数",
  standard: "工序标准",
  templateNo: "模板号",
  pageOf: "页码",
  restatedPartNo: "复述料号",
  asNeeded: "适量",
};
export const formatOrder = Object.keys(formatLabels) as (keyof TextFormats)[];

export const paperLabels: Record<Paper, string> = { a3: "A3", a4: "A4" };
export const orientationLabels: Record<Orientation, string> = { landscape: "横向", portrait: "纵向" };
