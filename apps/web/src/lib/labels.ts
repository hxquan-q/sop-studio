import type { DocumentField } from "../model/DocumentField";
import type { FieldRef } from "../model/FieldRef";
import type { HeaderField } from "../model/HeaderField";
import type { MaterialAttr } from "../model/MaterialAttr";
import type { MaterialRole } from "../model/MaterialRole";
import type { OperationKind } from "../model/OperationKind";
import type { Quantity } from "../model/Quantity";
import type { RevisionOrigin } from "../model/RevisionOrigin";
import type { SheetKind } from "../model/SheetKind";
import type { SignGate } from "../model/SignGate";
import type { SignRole } from "../model/SignRole";
import type { SourceKind } from "../model/SourceKind";
import type { TextSection } from "../model/TextSection";
import type { Verdict } from "../model/Verdict";
import type { ViewPurpose } from "../model/ViewPurpose";
import type { ViewSource } from "../model/ViewSource";
import type { WorkState } from "../model/WorkState";

export type StateKind = WorkState["kind"];

export const stateLabels: Record<StateKind, string> = {
  generating: "生成中",
  failed: "失败",
  conflict: "冲突",
  needsConfirmation: "待确认",
  readyForReview: "待审",
  signed: "已签",
  draft: "草稿",
};

/** 需要处理的状态在前。 */
export const stateOrder = Object.keys(stateLabels) as StateKind[];

export const operationKindLabels: Record<OperationKind, string> = {
  prefabrication: "预制",
  assembly: "装配",
  inspection: "检验",
  testing: "调试",
  packing: "包装",
  repair: "维修",
  other: "其他",
};

export const sheetKindLabels: Record<SheetKind, string> = {
  cover: "封面",
  contents: "目录",
  flowChart: "流程图",
  repairFlow: "维修流程图",
  operation: "工序页",
  continuation: "续页",
};

export const viewPurposeLabels: Record<ViewPurpose, string> = {
  overview: "整机概览",
  localAssembly: "局部装配",
  foolproof: "防错",
  perHole: "逐孔",
  wiring: "布线",
};

export type PanelPosition = { slot: number; figurePage?: number; cell?: string };

// 图位可以留空或分格，不能把已有面板的排列顺序当作版式图位。
export function panelPosition(pageId: string, id: string): PanelPosition | undefined {
  const prefix = `Panel_${pageId}_`;
  if (!id.startsWith(prefix)) return;
  const match = /^(\d+)(?:p(\d+))?(?:_(\d+)of(\d+))?$/.exec(id.slice(prefix.length));
  if (!match) return;
  const slot = Number(match[1]);
  const figurePage = match[2] === undefined ? 1 : Number(match[2]);
  const index = match[3] === undefined ? undefined : Number(match[3]);
  const count = Number(match[4]);
  if (slot > 0xffff_ffff || figurePage > 0xffff_ffff || figurePage < 1 ||
      (index !== undefined && (count < 2 || count > 4 || index >= count))) return;
  return {
    slot: slot + 1,
    ...(figurePage > 1 && { figurePage }),
    ...(index !== undefined && { cell: `第 ${index + 1}/${count} 格` }),
  };
}

export function panelPositionLabel({ slot, figurePage, cell }: PanelPosition) {
  return [`图位 ${slot}`, figurePage && `图纸页 ${figurePage}`, cell].filter(Boolean).join(" · ");
}

export const viewSourceLabels: Record<ViewSource["kind"], string> = {
  cad: "CAD 重出",
  historical: "历史图",
  figureCard: "图卡",
  fixedAsset: "固定素材",
};

export const sourceKindLabels: Record<SourceKind, string> = {
  controlledSop: "受控 SOP",
  bom: "BOM",
  routing: "工艺路线",
  cad: "CAD",
  drawing: "图纸",
  engineer: "工程师",
  companyStandard: "公司标准",
};

export const headerFieldLabels: Record<HeaderField, string> = {
  product: "产品",
  operationCode: "工序号",
  operationName: "工序名称",
  hsf: "HSF",
  esd: "ESD",
  keyStation: "关键工位",
};

export const documentFieldLabels: Record<DocumentField, string> = {
  number: "文件号",
  templateNo: "模板号",
  pageOf: "页码",
};

export const materialAttrLabels: Record<MaterialAttr, string> = {
  partNo: "物料编号",
  name: "名称",
  qtyPage: "本工序用量",
  qtyProduct: "整机用量",
  occurrences: "三维实例",
};

export const textSectionLabels: Record<TextSection, string> = {
  standard: "工序标准",
  steps: "工序步骤",
  mutualCheck: "互检",
  selfCheck: "自检",
  notes: "注意事项",
  technicalRequirements: "技术要求",
};

export const signRoleLabels: Record<SignRole, string> = {
  drafter: "拟制",
  reviewer: "初审",
  rechecker: "复审",
  approver: "批准",
};

export const verdictLabels: Record<Verdict, string> = {
  pass: "通过",
  draft: "草稿 · 不得放行",
  blocked: "阻断",
  needsReview: "需复核",
};

export const signGateLabels: Record<SignGate, string> = {
  ready: "可签署",
  needsConfirmation: "待确认",
  draft: "草稿",
  blocked: "阻断",
  unaudited: "未审计",
  openComments: "待解决评论",
};

/** 不能签署时显示在签署按钮旁。 */
export const signGateReasons: Record<Exclude<SignGate, "ready">, string> = {
  needsConfirmation: "有审计未覆盖的改动，确认后才能签署",
  draft: "补齐工序配方后重新生成",
  blocked: "审计未通过",
  unaudited: "尚未审计",
  openComments: "还有未解决的评论",
};

export function originLabel(origin: RevisionOrigin): string {
  switch (origin.kind) {
    case "generated":
      return "生成";
    case "excelReturn":
      return "Excel 回传";
    case "regenerated":
      return "重新生成";
  }
}

export function formatQuantity(quantity: Quantity | undefined): string {
  if (!quantity) return "";
  switch (quantity.kind) {
    case "count":
      return String(quantity.value);
    case "measured":
      return `${quantity.value} ${quantity.unit}`;
    case "asNeeded":
      return "适量";
  }
}

export function roleLabel(role: MaterialRole): string | null {
  switch (role.kind) {
    case "direct":
      return null;
    case "restated":
      return `复述 ${role.fromOperation}`;
    case "consumable":
      return "耗材";
    case "nonGeometric":
      return "非几何";
  }
}

export function refLabel(ref: FieldRef): string {
  switch (ref.kind) {
    case "header":
      return `表头 · ${headerFieldLabels[ref.field]}`;
    case "material":
      return `物料 ${ref.partNo} · ${materialAttrLabels[ref.attr]}`;
    case "text":
      return ref.index === undefined
        ? textSectionLabels[ref.section]
        : `${textSectionLabels[ref.section]} 第 ${ref.index + 1} 条`;
    case "parameter":
      return `参数 · ${ref.name}`;
    case "tool":
      return `工具 第 ${ref.seq} 项`;
    case "callout":
      return `标注 ${ref.id}`;
    case "panel":
      return `图 ${ref.id}`;
    case "document":
      return `页脚 · ${documentFieldLabels[ref.field]}`;
    case "signoff":
      return `签核 · ${signRoleLabels[ref.role]}`;
    case "history":
      return `版本记录 第 ${ref.index + 1} 条`;
    case "operation":
      return `工序 ${ref.operationId}`;
  }
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(2)} MB`;
}

export function formatDateTime(value: string): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}
