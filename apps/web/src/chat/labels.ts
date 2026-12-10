import type { ChatMode } from "../model/ChatMode";
import type { Page } from "../model/Page";
import type { Project } from "../model/Project";
import type { Reference } from "../model/Reference";
import type { Revision } from "../model/Revision";
import type { SubAgentInfo } from "../model/SubAgentInfo";

/** 对话面板看得到的项目：给引用、焦点和改动卡片起名字。 */
export type Workspace = { projectId: string; project: Project; pages: Page[]; revisions?: readonly Revision[]; layouts?: readonly import("../model/Layout").Layout[] };

export const modeLabels: Record<ChatMode, string> = { dispatch: "派活", plan: "计划", ask: "问答" };

export function operationCode(ws: Workspace | undefined, operationId: string) {
  return ws?.project.route.find((o) => o.id === operationId)?.code ?? operationId;
}

/** 一页落在哪道工序上，找不到时就是页号。 */
export function pageOperation(ws: Workspace | undefined, pageId: string) {
  const page = ws?.pages.find((p) => p.id === pageId);
  const operation = page && ws?.project.route.find((o) => o.id === page.operationId);
  return { operationId: page?.operationId, code: operation?.code ?? page?.sheetName ?? pageId, name: operation?.name ?? "" };
}

export function referenceKey(ref: Reference) {
  switch (ref.kind) {
    case "operation": return `operation:${ref.operationId}`;
    case "part": return `part:${ref.partNo}`;
    case "page": return `page:${ref.pageId}`;
  }
}

export function referenceLabel(ws: Workspace | undefined, ref: Reference) {
  switch (ref.kind) {
    case "operation":
      return operationCode(ws, ref.operationId);
    case "part":
      return ref.partNo;
    case "page":
      return pageOperation(ws, ref.pageId).code;
  }
}

/** 消息上方的焦点标签，如「工序编审 · A05」。 */
export function focusLabel(ws: Workspace | undefined, ref: Reference) {
  const where = ref.kind === "operation" ? "工序编审" : ref.kind === "page" ? "页面" : "零件";
  return `${where} · ${referenceLabel(ws, ref)}`;
}

/** @ 菜单的一项。`value` 是「类型:id」，插进输入框的是 `label`。 */
export type MentionItem = { value: string; label: string; detail: string; group: string };

/** @ 菜单的候选：工序、零件、页面三组。 */
export function mentionItems(ws: Workspace | undefined): MentionItem[] {
  if (!ws) return [];
  const operations = ws.project.route.map((o) => ({ value: `operation:${o.id}`, label: o.code, detail: o.name, group: "工序" }));
  const parts = new Map<string, MentionItem>();
  for (const page of ws.pages) {
    for (const line of page.materials) {
      if (!parts.has(line.partNo)) {
        parts.set(line.partNo, { value: `part:${line.partNo}`, label: line.partNo, detail: line.name, group: "零件" });
      }
    }
  }
  const pages = ws.pages.map((p) => ({
    value: `page:${p.id}`,
    label: p.sheetName,
    detail: `工序 ${operationCode(ws, p.operationId)}${p.document?.page ? ` · 第 ${p.document.page} 页` : ""}`,
    group: "页面",
  }));
  return [...operations, ...parts.values(), ...pages];
}

/** 输入框里选中的 @ 引用换成交给 Agent 的引用，同一对象只留一个。 */
export function mentionReferences(values: readonly string[]): Reference[] {
  const refs = new Map<string, Reference>();
  for (const value of values) {
    const at = value.indexOf(":");
    const kind = value.slice(0, at);
    const id = value.slice(at + 1);
    const ref: Reference | undefined = kind === "operation"
      ? { kind: "operation", operationId: id }
      : kind === "part"
        ? { kind: "part", partNo: id }
        : kind === "page"
          ? { kind: "page", pageId: id }
          : undefined;
    if (ref) refs.set(value, ref);
  }
  return [...refs.values()];
}

export function subAgentName(ws: Workspace | undefined, info: SubAgentInfo) {
  if (info.scope.kind === "review") {
    return `复审 ${info.scope.operationIds.map((id) => operationCode(ws, id)).join("、")}`;
  }
  return info.brief.split(/\r?\n/)[0]?.slice(0, 40) || `起草 ${info.taskId}`;
}

export function formatDuration(ms: number) {
  const secs = Math.max(1, Math.round(ms / 1000));
  if (secs < 60) return `${secs} 秒`;
  const mins = Math.floor(secs / 60);
  return secs % 60 ? `${mins} 分 ${secs % 60} 秒` : `${mins} 分`;
}

/** 对话列表里的时间：近的说“几分钟前”，一周外写日期。 */
export function relativeTime(iso: string, now = new Date()) {
  const at = new Date(iso);
  const mins = Math.floor((now.getTime() - at.getTime()) / 60_000);
  if (mins < 1) return "刚刚";
  if (mins < 60) return `${mins} 分钟前`;
  const day = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((day(now) - day(at)) / 86_400_000);
  if (days === 0) return `${Math.floor(mins / 60)} 小时前`;
  if (days === 1) return "昨天";
  if (days < 7) return `${days} 天前`;
  return `${at.getMonth() + 1}月${at.getDate()}日`;
}
