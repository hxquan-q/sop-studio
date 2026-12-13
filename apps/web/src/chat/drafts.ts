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
 * 回来输入还在。还没建出来的新对话记在空键下，建出来时挪到它的编号下。
 */
export function readDraft(cid: string | undefined): Draft {
  const raw = sessionStorage.getItem(PREFIX + (cid ?? ""));
  return raw ? { ...EMPTY, ...(JSON.parse(raw) as Partial<Draft>) } : EMPTY;
}

export function saveDraft(cid: string | undefined, patch: Partial<Draft>) {
  const next = { ...readDraft(cid), ...patch };
  const key = PREFIX + (cid ?? "");
  if (!next.text && !next.mentions.length && !next.attachments.length) sessionStorage.removeItem(key);
  else sessionStorage.setItem(key, JSON.stringify(next));
}

/** 新对话建出来了：空键下的输入归到它名下。 */
export function adoptDraft(cid: string) {
  const draft = readDraft(undefined);
  sessionStorage.removeItem(PREFIX);
  saveDraft(cid, draft);
}
