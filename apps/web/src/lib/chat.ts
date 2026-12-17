import type { AnswerChoice } from "../model/AnswerChoice";
import type { Attachment } from "../model/Attachment";
import type { ChatEvent } from "../model/ChatEvent";
import type { ChatMode } from "../model/ChatMode";
import type { ChatSettings } from "../model/ChatSettings";
import type { ChatSettingsPatch } from "../model/ChatSettingsPatch";
import type { ConnectionTest } from "../model/ConnectionTest";
import type { Conversation } from "../model/Conversation";
import type { ConversationPatch } from "../model/ConversationPatch";
import type { ConversationView } from "../model/ConversationView";
import type { DraftWorkbookPreview } from "../model/DraftWorkbookPreview";
import type { LedgerTask } from "../model/LedgerTask";
import type { ModelRef } from "../model/ModelRef";
import type { NewConversation } from "../model/NewConversation";
import type { PageWrite } from "../model/PageWrite";
import type { ProviderDraft } from "../model/ProviderDraft";
import type { Revision } from "../model/Revision";
import type { SendRequest } from "../model/SendRequest";
import type { Turn } from "../model/Turn";
import type { UserMessage } from "../model/UserMessage";
import { projectPath, request, requestNoContent } from "./api";

function send<T>(method: string, path: string, body?: unknown) {
  return request<T>(path, body === undefined ? { method } : {
    method,
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
}

const id = encodeURIComponent;
const conversationPath = (cid: string) => `/conversations/${id(cid)}`;
const pagePath = (projectId: string, pageId: string) => `${projectPath(projectId)}/pages/${id(pageId)}`;

// 模型服务设置

const SETTINGS = "sop-studio:chat-settings";

/** 设置改好后把新设置广播给对话面板，设置页和面板同时开着也能马上用上。 */
function announceSettings(settings: ChatSettings) {
  window.dispatchEvent(new CustomEvent<ChatSettings>(SETTINGS, { detail: settings }));
  return settings;
}

/** 订阅设置改动，返回取消订阅的函数。 */
export function onChatSettings(listener: (settings: ChatSettings) => void) {
  const handle = (event: Event) => listener((event as CustomEvent<ChatSettings>).detail);
  window.addEventListener(SETTINGS, handle);
  return () => window.removeEventListener(SETTINGS, handle);
}

export function getChatSettings(signal?: AbortSignal) {
  return request<ChatSettings>("/chat/settings", { signal });
}

export function updateChatSettings(patch: ChatSettingsPatch) {
  return send<ChatSettings>("PATCH", "/chat/settings", patch).then(announceSettings);
}

/** 新建（`id` 为空）或修改模型服务；`apiKey` 为空时沿用已保存的密钥。 */
export function saveProvider(draft: ProviderDraft) {
  return send<ChatSettings>("POST", "/chat/providers", draft).then(announceSettings);
}

export function removeProvider(providerId: string) {
  return send<ChatSettings>("DELETE", `/chat/providers/${id(providerId)}`).then(announceSettings);
}

/** 测一次已保存的模型服务，结果也记进设置。 */
export function testProvider(providerId: string) {
  return send<ConnectionTest>("POST", `/chat/providers/${id(providerId)}/test`);
}

// 对话

export function listConversations(signal?: AbortSignal) {
  return request<Conversation[]>("/conversations", { signal });
}

export function createConversation(conversation: NewConversation = {}) {
  return send<Conversation>("POST", "/conversations", conversation);
}

export function getConversation(cid: string, signal?: AbortSignal) {
  return request<ConversationView>(conversationPath(cid), { signal });
}

export function updateConversation(cid: string, patch: ConversationPatch) {
  return send<Conversation>("PATCH", conversationPath(cid), patch);
}

export function deleteConversation(cid: string) {
  return requestNoContent(conversationPath(cid), { method: "DELETE" });
}

export function cancelRender(jobId: string) {
  return send<unknown>("DELETE", `/renders/${id(jobId)}`);
}

export function cancelImport(jobId: string) {
  return send<unknown>("DELETE", `/imports/${id(jobId)}`);
}

/** 交一条消息：进行中就插进去（`interrupt` 时先停下正在答的一段），否则开始新的一轮。 */
export function sendMessage(cid: string, message: UserMessage, mode: ChatMode, model: ModelRef, interrupt = false, expectWorkbook = false) {
  const request: SendRequest = { message, mode, model, interrupt, ...(expectWorkbook && { expectWorkbook }) };
  return send<Turn>("POST", `${conversationPath(cid)}/messages`, request);
}

export function stopTurn(cid: string) {
  return send<null>("POST", `${conversationPath(cid)}/stop`);
}

export function resumeTurn(cid: string) {
  return send<null>("POST", `${conversationPath(cid)}/resume`);
}

export function stopSubAgent(cid: string, agentId: string) {
  return send<null>("POST", `${conversationPath(cid)}/sub-agents/${id(agentId)}/stop`);
}

export function answerQuestion(cid: string, questionId: string, answer: AnswerChoice) {
  return send<Turn>("POST", `${conversationPath(cid)}/questions/${id(questionId)}/answer`, { answer });
}

export function approvePlan(cid: string) {
  return send<Turn>("POST", `${conversationPath(cid)}/plan/approve`);
}

export function cancelTask(cid: string, taskId: string) {
  return send<LedgerTask>("POST", `${conversationPath(cid)}/tasks/${id(taskId)}/cancel`);
}

/** 上传一个随消息发出的文件，交消息时放进 `attachments`。 */
export function uploadAttachment(cid: string, file: File) {
  const body = new FormData();
  body.set("file", file);
  return request<Attachment>(`${conversationPath(cid)}/attachments`, { method: "POST", body });
}

/**
 * 订阅对话事件：先补发序号在 `after` 之后的，再随写随推。断线时浏览器按最后一条的序号自动续接；
 * 续接被拒、浏览器不再重连时调 `onClosed`。返回取消订阅的函数。
 */
export function subscribe(cid: string, after: number, onEvent: (event: ChatEvent) => void, onClosed: () => void,
  onTransport?: (state: "connected" | "reconnecting") => void,
) {
  const source = new EventSource(`/api${conversationPath(cid)}/events?after=${after}`);
  source.onopen = () => onTransport?.("connected");
  source.onmessage = (message) => onEvent(JSON.parse(message.data) as ChatEvent);
  source.onerror = () => {
    if (source.readyState === EventSource.CLOSED) onClosed();
    else onTransport?.("reconnecting");
  };
  return () => source.close();
}

// Agent 写入的草稿

export function turnWrites(turnId: string, signal?: AbortSignal) {
  return request<PageWrite[]>(`/turns/${id(turnId)}/writes`, { signal });
}

/** 撤回一轮里还没确认的草稿，返回撤回的写入。 */
export function revertTurn(turnId: string, by: string) {
  return send<PageWrite[]>("POST", `/turns/${id(turnId)}/revert`, { by });
}

/** 这一页还没确认的草稿。 */
export function pageDrafts(projectId: string, pageId: string, signal?: AbortSignal) {
  return request<PageWrite[]>(`${pagePath(projectId, pageId)}/drafts`, { signal });
}

const revisionDraftPath = (projectId: string, revision: Revision) =>
  `${projectPath(projectId)}/revisions/${revision.number}/drafts`;

export function revisionDrafts(projectId: string, revision: Revision, signal: AbortSignal) {
  return request<DraftWorkbookPreview>(`${revisionDraftPath(projectId, revision)}?sha256=${id(revision.file.sha256)}`, { signal });
}

/** 核对过的整本草稿和重出修订是一项原子操作，不能降级到项目级确认。 */
export function confirmRevisionDrafts(projectId: string, revision: Revision, by: string) {
  return send<Revision>("POST", `${revisionDraftPath(projectId, revision)}/confirm`, { by, sha256: revision.file.sha256 });
}

export function confirmDrafts(projectId: string, pageId: string, by: string) {
  return send<PageWrite[]>("POST", `${pagePath(projectId, pageId)}/drafts/confirm`, { by });
}

export function revertDrafts(projectId: string, pageId: string, by: string) {
  return send<PageWrite[]>("POST", `${pagePath(projectId, pageId)}/drafts/revert`, { by });
}

const WRITES = "sop-studio:page-writes";

/** 对话面板收到写入、撤回或一轮结束时通知编审页，`pageIds` 为空表示不确定哪些页，全部重读。 */
export function announceWrites(pageIds: string[]) {
  window.dispatchEvent(new CustomEvent<string[]>(WRITES, { detail: pageIds }));
}

/** 订阅 [`announceWrites`]，返回取消订阅的函数。 */
export function onWrites(listener: (pageIds: string[]) => void) {
  const handle = (event: Event) => listener((event as CustomEvent<string[]>).detail);
  window.addEventListener(WRITES, handle);
  return () => window.removeEventListener(WRITES, handle);
}

const ENGINEER = "sop-studio.engineer";

/** 工程师署名，确认或撤回草稿时记下是谁。 */
export function engineerName() {
  return localStorage.getItem(ENGINEER) ?? "";
}

export function rememberEngineer(name: string) {
  localStorage.setItem(ENGINEER, name.trim());
}
