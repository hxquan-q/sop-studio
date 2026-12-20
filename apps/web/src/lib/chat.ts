import type { AnswerChoice } from "../model/AnswerChoice";
import type { Attachment } from "../model/Attachment";
import type { ChatEvent } from "../model/ChatEvent";
import type { ChatMode } from "../model/ChatMode";
import type { ChatLimits } from "../model/ChatLimits";
import type { ChatSettings } from "../model/ChatSettings";
import type { ChatSettingsPatch } from "../model/ChatSettingsPatch";
import type { ConnectionTest } from "../model/ConnectionTest";
import type { Conversation } from "../model/Conversation";
import type { ConversationPatch } from "../model/ConversationPatch";
import type { ConversationView } from "../model/ConversationView";
import type { DraftWorkbookPreview } from "../model/DraftWorkbookPreview";
import type { LedgerTask } from "../model/LedgerTask";
import type { ModelProvider } from "../model/ModelProvider";
import type { ModelRef } from "../model/ModelRef";
import type { ModelSpec } from "../model/ModelSpec";
import type { NewConversation } from "../model/NewConversation";
import type { PageWrite } from "../model/PageWrite";
import type { ProviderDraft } from "../model/ProviderDraft";
import type { Revision } from "../model/Revision";
import type { SendRequest } from "../model/SendRequest";
import type { Turn } from "../model/Turn";
import type { TurnOutcome } from "../model/TurnOutcome";
import type { UserMessage } from "../model/UserMessage";
import { ApiError, projectPath, request, requestNoContent } from "./api";

export type ApiFormat = "openai" | "anthropic";
export type ReasoningEffort = "low" | "medium" | "high";
export type HttpHeader = { name: string; value: string };
export type ExtendedModelSpec = ModelSpec & { reasoning?: boolean; temperature?: number; reasoningEffort?: ReasoningEffort; topP?: number };
export type ExtendedModelProvider = Omit<ModelProvider, "models"> & {
  models: ExtendedModelSpec[];
  apiFormat?: ApiFormat;
  enabled?: boolean;
  headers?: HttpHeader[];
};
export type ExtendedProviderDraft = Omit<ProviderDraft, "models"> & {
  models: ExtendedModelSpec[];
  apiFormat?: ApiFormat;
  enabled?: boolean;
  headers?: HttpHeader[];
};
export type ExtendedChatLimits = ChatLimits & {
  idleTimeoutMin?: number; idleTimeoutMax?: number; idleTimeoutDefault?: number;
  repeatLimitMin?: number; repeatLimitMax?: number; repeatLimitDefault?: number;
};
export type ExtendedChatSettings = Omit<ChatSettings, "providers" | "limits"> & {
  providers: ExtendedModelProvider[];
  limits: ExtendedChatLimits;
  defaultMode?: ChatMode;
  subAgentModel?: ModelRef;
  customInstructions?: string;
  stallTimeoutSecs?: number;
  idleTimeoutSecs?: number;
  repeatLimit?: number;
  proxyUrl?: string;
};
export type ExtendedChatSettingsPatch = ChatSettingsPatch & {
  defaultMode?: ChatMode;
  subAgentModel?: ModelRef;
  clearSubAgentModel?: boolean;
  customInstructions?: string;
  stallTimeoutSecs?: number;
  idleTimeoutSecs?: number;
  repeatLimit?: number;
  proxyUrl?: string;
};

export type ChatCapabilityTool = { name: string; access: string; description: string };
export type ChatCapabilitySkill = { name: string; title: string };
export type ChatCapabilities = { tools: ChatCapabilityTool[]; skills: ChatCapabilitySkill[] };

export type ConversationWithArchive = Conversation & { archived?: boolean };
export type ExtendedConversationPatch = ConversationPatch & { archived?: boolean };
export type ConversationSearchHit = {
  conversationId: string;
  title: string;
  projectId?: string;
  archived: boolean;
  updatedAt: string;
  matchedIn: "title" | "user" | "assistant" | string;
  snippet: string;
  eventSeq?: number;
};

export type ModelUsageEntry = {
  providerId: string;
  model: string;
  turns: number;
  completedTurns: number;
  failedTurns: number;
};

export type UsageSummary = {
  conversations: number;
  archivedConversations: number;
  turns: number;
  completedTurns: number;
  failedTurns: number;
  stoppedTurns: number;
  toolCalls: number;
  subAgents: number;
  pageWrites: number;
  byModel: ModelUsageEntry[];
};

/** 侧栏、任务中心和命令面板共用的会话概况。 */
export type ConversationOverview = {
  conversation: ConversationWithArchive;
  running: boolean;
  pendingQuestions: number;
  lastOutcome?: TurnOutcome;
  runningSubAgents: number;
  tasksTotal: number;
  tasksDone: number;
  tasksActive: number;
  tasksBlocked: number;
  tasksAwaitingAnswer: number;
  activeTasks: LedgerTask[];
};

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
const CONVERSATIONS = "sop-studio:conversations-changed";

/** 会话新增、改名、删除或发消息后广播，让侧栏和总览马上重读。 */
export function onConversationsChanged(listener: () => void) {
  window.addEventListener(CONVERSATIONS, listener);
  return () => window.removeEventListener(CONVERSATIONS, listener);
}

function announceConversations() {
  window.dispatchEvent(new Event(CONVERSATIONS));
}

const SETTINGS_SECTION = "sop-studio:settings-section";
let pendingSettingsSection: string | undefined;

/** 跳转到设置页的指定分区；设置页尚未挂载时保留请求，挂载后读取。 */
export function requestSettingsSection(sectionId: string) {
  pendingSettingsSection = sectionId;
  window.dispatchEvent(new CustomEvent<string>(SETTINGS_SECTION, { detail: sectionId }));
}

export function onSettingsSectionRequest(listener: (sectionId: string) => void) {
  const handle = (event: Event) => {
    pendingSettingsSection = undefined;
    listener((event as CustomEvent<string>).detail);
  };
  window.addEventListener(SETTINGS_SECTION, handle);
  return () => window.removeEventListener(SETTINGS_SECTION, handle);
}

export function consumeSettingsSectionRequest() {
  const section = pendingSettingsSection;
  pendingSettingsSection = undefined;
  return section;
}

/** 设置改好后把新设置广播给对话面板，设置页和面板同时开着也能马上用上。 */
function announceSettings(settings: ExtendedChatSettings) {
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
  return request<ExtendedChatSettings>("/chat/settings", { signal });
}

export function updateChatSettings(patch: ExtendedChatSettingsPatch) {
  return send<ExtendedChatSettings>("PATCH", "/chat/settings", patch).then(announceSettings);
}

/** 新建（`id` 为空）或修改模型服务；`apiKey` 为空时沿用已保存的密钥。 */
export function saveProvider(draft: ExtendedProviderDraft) {
  return send<ExtendedChatSettings>("POST", "/chat/providers", draft).then(announceSettings);
}

export function removeProvider(providerId: string) {
  return send<ExtendedChatSettings>("DELETE", `/chat/providers/${id(providerId)}`).then(announceSettings);
}

/** 拉取服务公开的模型列表；只接受模型 ID，服务未实现时由调用方退回手动填写。 */
export async function fetchProviderModels(providerId: string, signal?: AbortSignal) {
  const data = await request<unknown>(`/chat/providers/${id(providerId)}/models`, { signal });
  const list = Array.isArray(data) ? data
    : data && typeof data === "object" && Array.isArray((data as { models?: unknown }).models) ? (data as { models: unknown[] }).models
      : data && typeof data === "object" && Array.isArray((data as { data?: unknown }).data) ? (data as { data: unknown[] }).data
        : [];
  const ids: string[] = [];
  for (const item of list) {
    const value = typeof item === "string" ? item
      : item && typeof item === "object" && typeof (item as { id?: unknown }).id === "string" ? (item as { id: string }).id
        : undefined;
    const trimmed = value?.trim();
    if (trimmed && !ids.includes(trimmed)) ids.push(trimmed);
  }
  return ids;
}

/** 测一次已保存的模型服务，结果也记进设置。 */
export function testProvider(providerId: string) {
  return send<ConnectionTest>("POST", `/chat/providers/${id(providerId)}/test`);
}

/** 内置工具和技能清单。 */
export function getChatCapabilities(signal?: AbortSignal) {
  return request<ChatCapabilities>("/chat/capabilities", { signal });
}

// 对话

export function listConversations(signal?: AbortSignal) {
  return request<Conversation[]>("/conversations", { signal });
}

export function searchConversations(query: string, limit = 20, signal?: AbortSignal) {
  const params = new URLSearchParams({ q: query, limit: String(limit) });
  return request<ConversationSearchHit[]>(`/conversations/search?${params}`, { signal });
}

export function getSystemUsage(signal?: AbortSignal) {
  return request<UsageSummary>("/system/usage", { signal });
}

function emptyOverview(conversation: Conversation): ConversationOverview {
  return {
    conversation, running: false, pendingQuestions: 0, runningSubAgents: 0,
    tasksTotal: 0, tasksDone: 0, tasksActive: 0, tasksBlocked: 0, tasksAwaitingAnswer: 0, activeTasks: [],
  };
}

function count(value: unknown) {
  return typeof value === "number" && Number.isFinite(value) ? value : 0;
}

function normalizeOverview(item: unknown): ConversationOverview | undefined {
  if (!item || typeof item !== "object") return undefined;
  const raw = item as Record<string, unknown>;
  const conversation = raw.conversation;
  if (conversation && typeof conversation === "object" && typeof (conversation as Conversation).id === "string") {
    return {
      conversation: conversation as Conversation,
      running: Boolean(raw.running),
      pendingQuestions: count(raw.pendingQuestions),
      lastOutcome: raw.lastOutcome as TurnOutcome | undefined,
      runningSubAgents: count(raw.runningSubAgents),
      tasksTotal: count(raw.tasksTotal),
      tasksDone: count(raw.tasksDone),
      tasksActive: count(raw.tasksActive),
      tasksBlocked: count(raw.tasksBlocked),
      tasksAwaitingAnswer: count(raw.tasksAwaitingAnswer),
      activeTasks: Array.isArray(raw.activeTasks) ? raw.activeTasks as LedgerTask[] : [],
    };
  }
  if (typeof raw.id === "string" && typeof raw.title === "string") return emptyOverview(raw as unknown as Conversation);
  return undefined;
}

/** 全部会话的实时概况；旧服务没有 overview 接口时退回会话列表。 */
export async function listConversationOverview(signal?: AbortSignal): Promise<ConversationOverview[]> {
  try {
    const data = await request<unknown>("/conversations/overview", { signal });
    const list = Array.isArray(data) ? data
      : data && typeof data === "object" && Array.isArray((data as { conversations?: unknown }).conversations)
        ? (data as { conversations: unknown[] }).conversations : undefined;
    if (list) return list.map(normalizeOverview).filter((item): item is ConversationOverview => item !== undefined);
  } catch (error) {
    if (!(error instanceof ApiError && error.status === 404)) throw error;
  }
  const conversations = await listConversations(signal);
  return conversations.map(emptyOverview);
}

export function createConversation(conversation: NewConversation = {}) {
  return send<Conversation>("POST", "/conversations", conversation).then((created) => {
    announceConversations();
    return created;
  });
}

export function getConversation(cid: string, signal?: AbortSignal) {
  return request<ConversationView>(conversationPath(cid), { signal });
}

export function updateConversation(cid: string, patch: ExtendedConversationPatch) {
  return send<Conversation>("PATCH", conversationPath(cid), patch).then((updated) => {
    announceConversations();
    return updated;
  });
}

export function deleteConversation(cid: string) {
  return requestNoContent(conversationPath(cid), { method: "DELETE" }).then(() => announceConversations());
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
  return send<Turn>("POST", `${conversationPath(cid)}/messages`, request).then((turn) => {
    announceConversations();
    return turn;
  });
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
