import type { Attachment } from "../model/Attachment";

const CONVERSATION_KEY = "sop-studio.conversation";

export function selectedConversationId() {
  return localStorage.getItem(CONVERSATION_KEY) ?? undefined;
}

export function rememberConversation(cid: string | undefined) {
  if (cid) localStorage.setItem(CONVERSATION_KEY, cid);
  else localStorage.removeItem(CONVERSATION_KEY);
}

/** 还没发出的输入。 */
export type Draft = { text: string; mentions: string[]; attachments: Attachment[] };

const EMPTY: Draft = { text: "", mentions: [], attachments: [] };
const PREFIX = "sop-studio.draft:";

/**
 * 每段对话没发出的输入记在本标签页里：切项目、窄屏切画布时对话面板会重建，刷新页面也会，
 * 回来输入还在。未建对话按项目分开，只有未选项目的草稿用空键。
 */
function storageKey(cid: string | undefined, projectId?: string) {
  return PREFIX + (cid ?? (projectId ? `project:${projectId}` : ""));
}

export function readDraft(cid: string | undefined, projectId?: string): Draft {
  const raw = sessionStorage.getItem(storageKey(cid, projectId));
  return raw ? { ...EMPTY, ...(JSON.parse(raw) as Partial<Draft>) } : EMPTY;
}

export function saveDraft(cid: string | undefined, patch: Partial<Draft>, projectId?: string) {
  const next = { ...readDraft(cid, projectId), ...patch };
  const key = storageKey(cid, projectId);
  if (!next.text && !next.mentions.length && !next.attachments.length) sessionStorage.removeItem(key);
  else sessionStorage.setItem(key, JSON.stringify(next));
}

/** 只接收发起这次建对话的项目草稿，不动其他项目和未选项目的输入。 */
export function adoptDraft(cid: string, projectId?: string) {
  const draft = readDraft(undefined, projectId);
  saveDraft(cid, draft);
  sessionStorage.removeItem(storageKey(undefined, projectId));
}
