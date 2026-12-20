import { ArrowDown, Download, FileUp, FolderOpen, MessageCircleQuestion, MessageSquare, Pencil, Plug, SquarePen, Unplug, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type DragEvent, type ReactNode, type RefObject } from "react";
import { Button } from "@/components/ui/button";
import { WorkbenchStatus } from "@/components/workbench";
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Kbd } from "@/components/ui/kbd";
import {
  MessageScroller, MessageScrollerButton, MessageScrollerContent, MessageScrollerProvider, MessageScrollerViewport,
} from "@/components/ui/message-scroller";
import { Spinner } from "@/components/ui/spinner";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
import { errorText } from "../lib/api";
import { createConversation, deleteConversation, listConversations, saveProvider, sendMessage, stopTurn, updateConversation, type ExtendedChatSettings, type ReasoningEffort } from "../lib/chat";
import { selectedProjectId, type Route } from "../lib/route";
import type { ChatMode } from "../model/ChatMode";
import type { Conversation } from "../model/Conversation";
import type { FolderState } from "../model/FolderState";
import type { ModelRef } from "../model/ModelRef";
import type { Reference } from "../model/Reference";
import type { UserMessage } from "../model/UserMessage";
import { discardAttachmentDraft } from "./attachmentDraft";
import { ChatProjectContext } from "./ChatProjectContext";
import { ChatStarters, starterPrompts, WHOLE_BOOK } from "./ChatStarters";
import { Composer } from "./Composer";
import { adoptDraft, readDraft, rememberConversation, saveDraft, selectedConversationId } from "./drafts";
import { groupByProject, History } from "./History";
import type { Workspace } from "./labels";
import type { ChatProgress } from "./Ledger";
import { MessageQueue, type QueuedMessage } from "./MessageQueue";
import { TodoStatusBar } from "./TodoStatusBar";
import { exportConversationMarkdown, exportFileName } from "./exportMarkdown";
import { controlPending, useControlRequest } from "./useControlRequest";
import { runningTurnActivity, waitingQuestionIds, type Block, type Replay } from "./replay";
import { TranscriptNavigator, type QuestionsOpener, type TranscriptJump } from "./TranscriptNavigator";
import { questionDestination, type TranscriptDestination } from "./turnNavigation";
import { Thread, type ThreadContext } from "./Thread";
import type { SentReferenceVisit } from "./SentReferences";
import type { WorkbookLanding } from "./ArtifactCard";
import { useConversation } from "./useConversation";
import { configuredModelSpec, defaultModel, usableModels, type SettingsState } from "./useChatSettings";

export type ChatPanelActions = {
  newChat: () => void;
  openConversation: (cid: string) => void;
  renameConversation: (cid: string, title: string) => Promise<void>;
  deleteConversation: (cid: string) => Promise<void>;
};

/** 中间的对话：标题栏、对话记录和输入框。 */
export function ChatPanel({
  ws, draftProjectId = ws?.projectId, folder, focus, currentPage, onOpenChangePage, settings, projectNames, onOpenProject, visible, settingsActive = false,
  onNavigate, onNavigateReference, onProgress, onOpenImage, sidebarOpen = false, onConversationChange, actionsRef,
}: {
  ws?: Workspace;
  /** 项目明细尚在加载时，也按已经选定的项目隔离未发输入。 */
  draftProjectId?: string;
  folder?: FolderState;
  /** 当前打开的工序，发消息时作为 Agent 的焦点。 */
  focus?: Reference;
  currentPage?: string;
  onOpenChangePage?: (anchor: HTMLAnchorElement) => void;
  settings: SettingsState;
  projectNames: ReadonlyMap<string, string>;
  onOpenProject?: (projectId: string, keepChat?: boolean) => void;
  visible: boolean;
  settingsActive?: boolean;
  onNavigate: (route: Route, projectId?: string, workbook?: WorkbookLanding, stillCurrent?: () => boolean) => void;
  onNavigateReference?: (request: SentReferenceVisit, stillCurrent: () => boolean) => void;
  /** 把当前会话的任务同步给侧边「进度」页签。 */
  onProgress?: (progress: ChatProgress) => void;
  onOpenImage?: ThreadContext["onOpenImage"];
  /** 侧栏已经显示新对话和历史入口时，标题栏不再重复放同一组按钮。 */
  sidebarOpen?: boolean;
  onConversationChange?: (cid: string | undefined) => void;
  actionsRef?: RefObject<ChatPanelActions | null>;
}) {
  const ready = settings.status === "ready" ? settings.settings : undefined;
  const latestSettings = useRef(ready);
  latestSettings.current = ready;
  const [cid, setCid] = useState(selectedConversationId);
  // 请求回执以实时选择为准，不能用请求发出那一刻的会话。
  const activeCid = useRef(cid);
  const selectCid = useCallback((id: string | undefined) => {
    activeCid.current = id;
    setCid(id);
  }, []);
  const { view, state, error, transport, missing, reload } = useConversation(cid);
  const [picked, setPicked] = useState<{ cid?: string; mode?: ChatMode; model?: ModelRef }>({});
  const [draft, setDraft] = useState(() => readDraft(cid, draftProjectId).text);
  const [actionError, setActionError] = useState("");
  const [editingTitle, setEditingTitle] = useState(false);
  const [titleDraft, setTitleDraft] = useState("");
  const titleInput = useRef<HTMLInputElement | null>(null);
  const titleEditDone = useRef(false);
  const [cadConflicts, setCadConflicts] = useState<ReadonlySet<string>>(() => new Set());
  const [cadReplies, setCadReplies] = useState<ReadonlySet<string>>(() => new Set());
  const [conversations, setConversations] = useState<{ list: Conversation[]; error: string }>({ list: [], error: "" });
  const input = useRef<HTMLTextAreaElement | null>(null);
  const chatRegion = useRef<HTMLElement>(null);
  const modelSettingsVisit = useRef<{
    phase: "opening" | "inSettings" | "awaitingInput";
    session: number;
    projectId?: string;
    conversationId?: string;
  } | undefined>(undefined);
  const pick = useRef<(() => void) | null>(null);
  const jump = useRef<TranscriptJump | null>(null);
  const openQuestions = useRef<QuestionsOpener | null>(null);
  const restore = useRef<((text: string) => boolean) | null>(null);
  const [recoveryNotice, setRecoveryNotice] = useState("");
  const [queue, setQueue] = useState<QueuedMessage[]>([]);
  const [queuePaused, setQueuePaused] = useState<string | undefined>();
  const queueRef = useRef<QueuedMessage[]>([]);
  const queuePausedRef = useRef<string | undefined>(undefined);
  const queueSeq = useRef(0);
  const draining = useRef(false);
  const sendingQueued = useRef<Set<string>>(new Set());
  const handledTurn = useRef<string | undefined>(undefined);
  const drainRef = useRef<() => void>(() => {});
  const composerDrop = useRef<((files: File[]) => void) | null>(null);
  const [fileDragging, setFileDragging] = useState(false);
  const fileDragDepth = useRef(0);
  const creating = useRef<Promise<string> | undefined>(undefined);
  const awaitingProject = useRef<string | undefined>(undefined);
  // 每换一次对话加一：输入框连同没发的附件按它重建，换走之前发起的建对话不再切回来。
  const [session, setSession] = useState(0);
  const sessionRef = useRef(0);

  useEffect(() => rememberConversation(cid), [cid]);

  useEffect(() => { onConversationChange?.(cid); }, [cid, onConversationChange]);

  useEffect(() => saveDraft(cid, { text: draft }, draftProjectId), [cid, draft, draftProjectId]);

  const enabled = settings.status === "ready";
  const updatedAt = view?.conversation.updatedAt;
  useEffect(() => {
    if (!enabled) return;
    const abort = new AbortController();
    listConversations(abort.signal).then(
      (list) => {
        if (!abort.signal.aborted) setConversations({ list, error: "" });
      },
      (e: unknown) => {
        if (!abort.signal.aborted) setConversations((c) => ({ ...c, error: errorText(e) }));
      },
    );
    return () => abort.abort();
  }, [enabled, cid, updatedAt]);

  // 选择只对选它时的对话有效，换了对话就用那段对话自己的。
  const own = picked.cid === cid ? picked : {};
  const mode = own.mode ?? view?.conversation.mode ?? "dispatch";
  const model = own.model ?? view?.conversation.model ?? defaultModel(ready);
  const usable = usableModels(ready).length > 0;
  const selectionUnavailable = usable && !configuredModelSpec(ready, model);
  const setupTitle = ready?.providers.length ? "没有可用模型" : "先添加模型服务";
  function openModelSettings() {
    modelSettingsVisit.current = { phase: "opening", session: sessionRef.current, projectId: ws?.projectId, conversationId: cid };
    onNavigate({ page: "settings" });
  }

  const run = useCallback(async (action: () => Promise<unknown>) => {
    const at = sessionRef.current;
    setActionError("");
    try {
      await action();
      return true;
    } catch (e) {
      if (sessionRef.current === at) setActionError(errorText(e));
      return false;
    }
  }, []);

  const open = useCallback((id: string | undefined) => {
    creating.current = undefined;
    awaitingProject.current = undefined;
    sessionRef.current += 1;
    setSession(sessionRef.current);
    selectCid(id);
    setDraft(readDraft(id, draftProjectId).text);
    setActionError("");
    setRecoveryNotice("");
    queueRef.current = [];
    setQueue([]);
    queuePausedRef.current = undefined;
    setQueuePaused(undefined);
    handledTurn.current = undefined;
    queueSeq.current = 0;
  }, [selectCid, draftProjectId]);

  const newChat = useCallback(() => open(undefined), [open]);

  const removeConversation = useCallback(async (id: string) => {
    await deleteConversation(id);
    discardAttachmentDraft(id);
    if (id === activeCid.current) newChat();
    setConversations((c) => ({ ...c, list: c.list.filter((item) => item.id !== id) }));
  }, [newChat]);

  const renameConversation = useCallback(async (id: string, title: string) => {
    const updated = await updateConversation(id, { title });
    setConversations((c) => ({ ...c, list: c.list.map((item) => item.id === id ? updated : item) }));
    if (activeCid.current === id) reload();
  }, [reload]);

  function startEditingTitle() {
    if (!cid || !view || !enabled) return;
    titleEditDone.current = false;
    setTitleDraft(view.conversation.title);
    setEditingTitle(true);
  }

  function finishEditingTitle(save: boolean) {
    if (titleEditDone.current) return;
    titleEditDone.current = true;
    const next = titleDraft.trim();
    const current = view?.conversation.title;
    const id = cid;
    setEditingTitle(false);
    if (!save || !id || !next || next === current) return;
    void run(() => renameConversation(id, next));
  }

  useEffect(() => {
    if (!editingTitle) return;
    const input = titleInput.current;
    input?.focus();
    input?.select();
  }, [editingTitle]);

  useEffect(() => {
    titleEditDone.current = true;
    setEditingTitle(false);
  }, [cid]);

  useEffect(() => {
    if (!actionsRef) return;
    actionsRef.current = { newChat, openConversation: open, renameConversation, deleteConversation: removeConversation };
    return () => { actionsRef.current = null; };
  }, [actionsRef, newChat, open, renameConversation, removeConversation]);

  // 记着的对话已不在这个存储里，按没有对话处理。
  useEffect(() => {
    if (missing) newChat();
  }, [missing, newChat]);

  // 换对话后输入框是新建的，等它挂上再聚焦。
  useEffect(() => {
    if (session) input.current?.focus();
  }, [session]);

  useEffect(() => {
    if (!visible || !enabled) return;
    const onKey = (e: KeyboardEvent) => {
      if (!e.defaultPrevented && !e.isComposing && !e.repeat && (e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "n") {
        e.preventDefault();
        newChat();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [enabled, newChat, visible]);

  /** 第一次发消息或上传文件时才建对话，同时触发的几次共用一个。 */
  function ensure() {
    if (cid) return Promise.resolve(cid);
    const carried = own;
    const at = sessionRef.current;
    creating.current ??= createConversation({ projectId: draftProjectId, mode, model }).then(
      (c) => {
        if (sessionRef.current === at) {
          adoptDraft(c.id, draftProjectId);
          if (!draftProjectId) awaitingProject.current = c.id;
          selectCid(c.id);
          setPicked({ ...carried, cid: c.id });
        }
        return c.id;
      },
      (e: unknown) => {
        if (sessionRef.current === at) creating.current = undefined;
        throw e;
      },
    );
    return creating.current;
  }

  function setQueueItems(updater: (previous: QueuedMessage[]) => QueuedMessage[]) {
    const next = updater(queueRef.current);
    if (next === queueRef.current) return;
    queueRef.current = next;
    setQueue(next);
  }

  function pauseQueue(reason: string | undefined) {
    queuePausedRef.current = reason;
    setQueuePaused(reason);
  }

  async function drainQueue() {
    if (draining.current) return;
    const head = queueRef.current[0];
    if (!head || queuePausedRef.current) return;
    draining.current = true;
    try {
      const ok = await run(async () => {
        if (!stillActive()) return;
        if (!configuredModelSpec(latestSettings.current, head.model)) throw new Error("当前模型不可用，队列中的消息未发送");
        const id = await ensure();
        if (!stillActive()) return;
        const expectWorkbook = head.mode === "dispatch" && head.message.text.startsWith(WHOLE_BOOK.prompt);
        await sendMessage(id, head.message, head.mode, head.model, false, expectWorkbook);
        setQueueItems((previous) => previous.filter((entry) => entry.id !== head.id));
        if (!queueRef.current.length) pauseQueue(undefined);
      });
      if (!ok) pauseQueue("发送失败");
    } finally {
      draining.current = false;
    }
  }
  drainRef.current = () => { void drainQueue(); };

  useEffect(() => {
    if (state.running) return;
    const last = state.items.findLast((item) => item.kind === "turn")?.turn;
    if (!last?.outcome || handledTurn.current === last.id) return;
    handledTurn.current = last.id;
    if (!queueRef.current.length || queuePausedRef.current) return;
    if (last.outcome.kind === "completed") drainRef.current();
    else pauseQueue(last.outcome.kind === "stopped" ? "本轮已停止" : "本轮失败");
  }, [state.running, state.items, queue.length, queuePaused]);

  function resumeQueue() {
    pauseQueue(undefined);
    if (!state.running) drainRef.current();
  }

  function clearQueue() {
    setQueueItems(() => []);
    pauseQueue(undefined);
  }

  function moveQueued(id: string, direction: -1 | 1) {
    setQueueItems((previous) => {
      const index = previous.findIndex((entry) => entry.id === id);
      const target = index + direction;
      if (index < 0 || target < 0 || target >= previous.length) return previous;
      const next = [...previous];
      const current = next[index];
      const other = next[target];
      if (!current || !other) return previous;
      next[index] = other;
      next[target] = current;
      return next;
    });
  }

  function removeQueued(id: string) {
    setQueueItems((previous) => previous.filter((entry) => entry.id !== id));
    if (!queueRef.current.length) pauseQueue(undefined);
  }

  function editQueued(id: string) {
    const item = queueRef.current.find((entry) => entry.id === id);
    if (!item) return;
    removeQueued(id);
    setDraft(item.text);
    setRecoveryNotice("");
    input.current?.focus();
  }

  function sendQueuedNow(id: string) {
    const item = queueRef.current.find((entry) => entry.id === id);
    if (!item || sendingQueued.current.has(id)) return;
    sendingQueued.current.add(id);
    void run(async () => {
      if (!stillActive()) return;
      if (!configuredModelSpec(latestSettings.current, item.model)) throw new Error("当前模型不可用，队列中的消息未发送");
      const conversation = await ensure();
      if (!stillActive()) return;
      const expectWorkbook = item.mode === "dispatch" && item.message.text.startsWith(WHOLE_BOOK.prompt);
      await sendMessage(conversation, item.message, item.mode, item.model, true, expectWorkbook);
      removeQueued(id);
    }).finally(() => { sendingQueued.current.delete(id); });
  }

  function send(message: UserMessage, interrupt: boolean, stillAllowed?: () => boolean) {
    let sent = false;
    return run(async () => {
      if (!stillActive() || stillAllowed?.() === false) return;
      if (!model || !configuredModelSpec(latestSettings.current, model)) throw new Error("当前模型不可用，草稿未发送");
      if (state.running && !interrupt) {
        queueSeq.current += 1;
        const item: QueuedMessage = { id: `q${queueSeq.current}`, text: message.text, message, mode, model };
        setQueueItems((previous) => [...previous, item]);
        if (cid) saveDraft(cid, { text: "", mentions: [], attachments: [] });
        sent = true;
        return;
      }
      const id = await ensure();
      if (!stillActive() || stillAllowed?.() === false) return;
      if (!configuredModelSpec(latestSettings.current, model)) throw new Error("当前模型不可用，草稿未发送");
      const expectWorkbook = mode === "dispatch" && message.text.startsWith(WHOLE_BOOK.prompt);
      await sendMessage(id, message, mode, model, interrupt, expectWorkbook);
      // 发出时输入框可能已经卸下（例如刚换了项目），记着的输入也要清掉。
      saveDraft(id, { text: "", mentions: [], attachments: [] });
      sent = true;
    }).then((ok) => ok && sent);
  }

  function changeMode(next: ChatMode) {
    setPicked({ ...own, cid, mode: next });
    if (cid) void run(() => updateConversation(cid, { mode: next }));
  }

  function changeModel(next: ModelRef) {
    setPicked({ ...own, cid, model: next });
    if (cid) void run(() => updateConversation(cid, { model: next }));
  }

  function changeReasoningEffort(effort: ReasoningEffort) {
    if (!model) return;
    const current = latestSettings.current as ExtendedChatSettings | undefined;
    const provider = current?.providers.find((item) => item.id === model.providerId);
    if (!provider) return;
    void run(() => saveProvider({
      id: provider.id, name: provider.name, baseUrl: provider.baseUrl, apiFormat: provider.apiFormat,
      enabled: provider.enabled, headers: provider.headers,
      models: provider.models.map((spec) => spec.id === model.model ? { ...spec, reasoningEffort: effort } : spec),
    }));
  }

  function downloadConversation() {
    const title = view?.conversation.title ?? "对话";
    const blob = new Blob([exportConversationMarkdown(title, state)], { type: "text/markdown;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = exportFileName(title);
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 0);
  }

  const groups = groupByProject(conversations.list, projectNames);

  const owner = view?.conversation.id === cid ? view?.conversation.projectId : undefined;
  useEffect(() => {
    if (!owner || !cid || awaitingProject.current !== cid || activeCid.current !== cid || selectedProjectId()) return;
    awaitingProject.current = undefined;
    onOpenProject?.(owner, true);
  }, [owner, cid, onOpenProject]);
  const foreignEmptyOwner = owner && owner !== ws?.projectId && !state.items.length && !error && settings.status === "ready"
    ? owner : undefined;
  const headerWorkspace = ws && ws.project.id === ws.projectId && (selectedProjectId() ?? ws.projectId) === ws.projectId
    ? ws.project : undefined;
  const feedAvailable = !error && transport === "connected";
  const inputAvailable = feedAvailable && (!cid || Boolean(view));
  useLayoutEffect(() => {
    const visit = modelSettingsVisit.current;
    if (!visit) return;
    if (visit.session !== session || visit.projectId !== ws?.projectId || visit.conversationId !== cid) {
      modelSettingsVisit.current = undefined;
      return;
    }
    if (settingsActive) {
      if (visit.phase === "opening") {
        visit.phase = "inSettings";
        document.getElementById("workbench-canvas")?.focus({ preventScroll: true });
      }
      return;
    }
    if (!visible || visit.phase === "opening") return;
    const current = document.activeElement;
    const mayReturn = visit.phase === "awaitingInput"
      ? current === chatRegion.current
      : current === document.body || current?.id === "workbench-canvas";
    if (!mayReturn) {
      modelSettingsVisit.current = undefined;
      return;
    }
    if (input.current && !input.current.disabled) {
      input.current.focus({ preventScroll: true });
      modelSettingsVisit.current = undefined;
    } else if (visit.phase === "inSettings") {
      // The settings refresh may still be in flight. Stay on a stable target until typing is available.
      chatRegion.current?.focus({ preventScroll: true });
      visit.phase = "awaitingInput";
    }
  }, [settingsActive, visible, session, ws?.projectId, cid, usable, feedAvailable, settings.status]);
  const scopedWorkspace = !cid || (view && owner === ws?.projectId) ? ws : undefined;
  const stillActive = () => sessionRef.current === session && (selectedProjectId() ?? ws?.projectId) === ws?.projectId;
  useEffect(() => {
    if (!onProgress) return;
    onProgress({ cid, tasks: state.tasks, connected: feedAvailable, run });
  }, [onProgress, cid, state.tasks, feedAvailable, run]);
  const runningKey = cid && state.running ? JSON.stringify([cid, state.running.id]) : undefined;
  const stop = useControlRequest(runningKey);
  const stopping = controlPending(stop.phase);
  const currentProject = selectedProjectId();
  const questionProject = ws?.projectId ?? currentProject ?? undefined;
  const hasCadConflict = useCallback((id: string) => cadConflicts.has(JSON.stringify([cid, id])), [cid, cadConflicts]);
  const unavailableQuestion = useCallback((id: string) => {
    const cad = state.asks[id]?.cadSelection;
    return Boolean(cad && (cad.projectId !== owner || cad.projectId !== questionProject
      || (currentProject !== null && cad.projectId !== currentProject) || hasCadConflict(id)));
  }, [state.asks, owner, questionProject, currentProject, hasCadConflict]);
  const questionIds = feedAvailable && !stopping && view ? waitingQuestionIds(state, view.turns, unavailableQuestion) : [];
  const activity = runningTurnActivity(state);
  const canRenameTitle = Boolean(cid && view && enabled);
  const canRecover = feedAvailable && usable && !state.running && Boolean(cid && view?.conversation.id === cid
    && owner === ws?.projectId && (!ws || ws.project.id === owner));
  const onStop = () => { if (cid && feedAvailable && state.running) void stop.request(() => stopTurn(cid)); };
  const locateQuestion = (target: TranscriptDestination, projectId?: string) => {
    if (projectId && (selectedProjectId() ?? ws?.projectId) !== projectId) return;
    if (jump.current?.(target)) return;
    const card = document.getElementById(target.focusId);
    if (!card || !chatRegion.current?.contains(card)) return;
    card.scrollIntoView?.({ block: "nearest" });
    card.focus({ preventScroll: true });
  };
  const trackCadReply = useCallback((id: string, pending: boolean) => {
    const key = JSON.stringify([cid, id]);
    setCadReplies((previous) => {
      if (previous.has(key) === pending) return previous;
      const next = new Set(previous);
      if (pending) next.add(key);
      else next.delete(key);
      return next;
    });
  }, [cid]);
  const ctx: ThreadContext = {
    onOpenImage,
    onLocateQuestion: locateQuestion,
    cadReplyPending: (id) => cadReplies.has(JSON.stringify([cid, id])),
    onCadReplyPending: trackCadReply,
    onNavigate: (route, projectId, workbook) => {
      const at = sessionRef.current;
      onNavigate(route, projectId, workbook, () => sessionRef.current === at);
    },
    onNavigateReference: onNavigateReference && ((request) => {
      const at = sessionRef.current;
      onNavigateReference(request, () => sessionRef.current === at);
    }),
    ws: owner && owner !== ws?.projectId ? undefined : ws, cid,
    conversationProject: !currentProject || ws?.projectId === currentProject ? owner : undefined,
    activeProjectId: questionProject, conversationLoaded: Boolean(view && view.conversation.id === cid),
    state, feedAvailable, turns: view?.turns ?? [], currentPage, onOpenChangePage, run, unavailableQuestion, hasCadConflict,
    onCadConflict: (id) => setCadConflicts((previous) => new Set(previous).add(JSON.stringify([cid, id]))),
    canRecover,
    stopping,
    onStop,
    onReviseDraft: canRecover && mode === "dispatch" && !selectionUnavailable && !draft && !questionIds.length
      ? (revision) => {
          if (!stillActive()) return;
          if (!restore.current?.(`请对照已归档的 R${revision} 继续修改当前 SOP 草稿：`)) {
            setRecoveryNotice("输入框有待发内容或正在处理附件。保留现有内容，请先处理后再续改。");
            input.current?.focus();
          }
        } : undefined,
    restoreRequest: (message) => {
      if (!canRecover || !message.text.trim()) return;
      const ready = restore.current?.(message.text);
      setRecoveryNotice(ready ? "已将原文填入输入框。不会自动发送，也不带原来的附件或引用。" : "输入框有未发送的草稿或附件。保留现有内容，请先处理后再取回原文。");
    },
    editPlan: () => input.current?.focus(),
  };

  const unassigned = !cid && !draft && draftProjectId && scopedWorkspace && inputAvailable && usable
    ? readDraft(undefined).text : "";
  const alert = (
    <>
      {unassigned.trim() && (
        <Button type="button" size="xs" variant="outline" onClick={() => {
          if (!stillActive()) return;
          if (!restore.current?.(unassigned)) {
            setRecoveryNotice("输入框有待发内容，已保留。请先处理后再复制。");
          }
        }}>复制未选项目时的输入</Button>
      )}
      {(selectionUnavailable || (ready && !usable && state.items.length > 0)) && (
        <div className="flex min-w-0 flex-wrap items-center justify-between gap-2 rounded-md border border-warning/25 bg-warning-soft px-2.5 py-2">
          <p role="status" className="text-xs font-medium text-warning">{selectionUnavailable ? "当前模型不可用" : setupTitle}</p>
          <Button size="xs" variant="outline" onClick={openModelSettings}>打开模型设置</Button>
        </div>
      )}
      {owner && owner !== ws?.projectId && !foreignEmptyOwner && (
        <div role="status" className="flex items-center gap-2 rounded-lg border bg-card px-3 py-2 text-sm">
          <FolderOpen className="size-4 text-muted-foreground" />
          <span className="min-w-0 flex-1 truncate">{`这段对话属于项目「${projectNames.get(owner) ?? owner}」`}</span>
          {onOpenProject && <Button size="sm" variant="outline" onClick={() => onOpenProject(owner)}>打开</Button>}
        </div>
      )}
      {error && state.items.length > 0 && (
        <div className="flex min-w-0 flex-wrap items-center justify-between gap-2 rounded-md border bg-muted/30 px-2.5 py-2">
          <p role="alert" className="text-xs text-destructive wrap-anywhere">{error}</p>
          <Button size="xs" variant="outline" onClick={reload}>重新连接</Button>
        </div>
      )}
      {state.running && stop.phase !== "idle" && (
        <div className="flex min-w-0 flex-wrap items-center justify-between gap-2 rounded-md border bg-muted/30 px-2.5 py-1.5 text-xs">
          {stop.phase === "rejected" ? <>
            <p role="alert" className="text-destructive">未收到停止请求确认。请核对本轮状态。</p>
            <Button size="xs" variant="outline" onClick={onStop} disabled={!feedAvailable}>再尝试停止</Button>
          </> : <p role="status" className="text-muted-foreground">
            {stop.phase === "requesting" ? "正在请求停止本轮" : "停止请求已受理，等待本轮结束"}
          </p>}
        </div>
      )}
      {recoveryNotice && (
        <div className="flex min-w-0 items-center justify-between gap-2 rounded-md border bg-muted/30 px-2.5 py-1.5 text-xs">
          <p role="status" className="min-w-0 text-muted-foreground wrap-anywhere">{recoveryNotice}</p>
          <Button size="icon-xs" variant="ghost" aria-label="关闭恢复提示" onClick={() => setRecoveryNotice("")}><X /></Button>
        </div>
      )}
      {actionError && (
        <p role="alert" className="flex items-start gap-2 rounded-lg bg-destructive-soft px-3 py-2 text-sm text-destructive">
          <span className="min-w-0 flex-1 break-all">{actionError}</span>
          <Button size="icon-xs" variant="ghost" aria-label="关闭提示" className="text-destructive hover:text-destructive"
            onClick={() => setActionError("")}>
            <X />
          </Button>
        </p>
      )}
    </>
  );

  let body: ReactNode;
  let welcome = false;
  if (settings.status === "loading" || missing || (cid && !view && !error)) {
    body = <Centered><Spinner aria-label="读取中" className="size-5 text-muted-foreground" /></Centered>;
  } else if (settings.status === "off") {
    body = <Notice icon={<Unplug />} title="对话没有启用" />;
  } else if (settings.status === "error") {
    body = <Notice icon={<Unplug />} title="读不到对话设置" description={settings.error} />;
  } else if (error && !state.items.length) {
    body = (
      <Notice icon={<Unplug />} title="读不到这段对话" description={error}>
        <div className="flex gap-2">
          <Button size="sm" onClick={reload}>重试</Button>
          <Button size="sm" variant="outline" onClick={newChat}>新对话</Button>
        </div>
      </Notice>
    );
  } else if (view?.conversation.id === cid && view?.turns.length && !state.items.length) {
    body = (
      <Centered>
        <div role="status" aria-label="读取对话记录" className="flex items-center gap-2 text-sm text-muted-foreground">
          <Spinner aria-hidden="true" />读取对话记录
        </div>
      </Centered>
    );
  } else if (foreignEmptyOwner) {
    const name = projectNames.get(foreignEmptyOwner);
    body = (
      <Notice icon={<FolderOpen />} title="这是另一项目的空对话"
        description={name ? `归属项目：${name}` : "归属项目暂不可用"}>
        {name && onOpenProject && <Button size="sm" onClick={() => onOpenProject(foreignEmptyOwner)}>打开所属项目</Button>}
      </Notice>
    );
  } else if (!state.items.length && !usable) {
    body = (
      <Notice icon={<Plug />} title={setupTitle}>
        <Button size="sm" onClick={openModelSettings}>打开模型设置</Button>
      </Notice>
    );
  } else if (!state.items.length) {
    welcome = true;
    body = (
      <ChatStarters workspace={scopedWorkspace} folder={scopedWorkspace ? folder : undefined} focus={scopedWorkspace ? focus : undefined} mode={mode} draft={draft}
        opened={Boolean(cid)} canEdit={feedAvailable} onCompose={() => input.current?.focus()}
        onNavigate={onNavigate} onPickWorkbook={feedAvailable ? () => pick.current?.() : undefined} onFill={(prompt) => {
          setDraft((previous) => previous || prompt);
          input.current?.focus();
        }} />
    );
  } else {
    body = (
      <MessageScroller className="message-feed-fade min-h-0 flex-1">
        <MessageScrollerViewport aria-label="对话记录">
          <MessageScrollerContent className="mx-auto w-full max-w-[52rem] gap-5 px-3 pt-5 pb-7 @min-[28rem]/agent:px-5 @min-[44rem]/agent:gap-7 @min-[44rem]/agent:px-8">
            <Thread ctx={ctx} />
          </MessageScrollerContent>
        </MessageScrollerViewport>
        <MessageScrollerButton aria-label="滚到最新" behavior="instant" variant="outline" size="sm"
          className="bottom-3 gap-1.5 rounded-full border border-border bg-background/95 px-2.5 text-xs shadow-[var(--shadow-pop)] backdrop-blur-sm data-[direction=end]:bottom-3">
          <ArrowDown aria-hidden="true" className="size-3.5" />
          回到底部
        </MessageScrollerButton>
      </MessageScroller>
    );
  }

  const ledger = (
    <>
      {state.tasks.length > 0 && (
        <TodoStatusBar tasks={state.tasks} cid={cid} connected={feedAvailable} run={run} onNavigate={onNavigate} />
      )}
      <MessageQueue items={queue} pausedReason={queuePaused} onMove={moveQueued} onSendNow={sendQueuedNow}
        onEdit={editQueued} onRemove={removeQueued} onResume={resumeQueue} onClear={clearQueue} />
    </>
  );

  const composer = (
    <Composer draftKey={cid} draftProjectId={draftProjectId} ws={scopedWorkspace} projectId={scopedWorkspace?.projectId}
      attachmentsDisabled={Boolean(owner && owner !== ws?.projectId)} stillActive={stillActive}
      focus={focus} settings={ready} mode={mode} model={model} onMode={changeMode} onModel={changeModel}
      running={feedAvailable && Boolean(state.running)} interruptTarget={feedAvailable ? runningKey : undefined} disabled={!usable || !inputAvailable} workbookOnly={!usable && inputAvailable} modelUnavailable={selectionUnavailable} value={draft} onValue={(value) => { setDraft(value); setRecoveryNotice(""); }} inputRef={input} pickRef={pick}
      stopPhase={stop.phase} restoreRef={restore} contextTokens={estimateContextTokens(state)}
      commands={scopedWorkspace ? starterPrompts(scopedWorkspace, folder, focus, mode) : undefined}
      ledger={ledger} alert={alert} onNavigate={onNavigate} dropFilesRef={composerDrop} onReasoningEffort={changeReasoningEffort}
      ensureConversation={ensure} onSend={send} onStop={onStop} />
  );

  const filesDroppable = enabled && inputAvailable && !(owner && owner !== ws?.projectId);
  const filesDroppableRef = useRef(false);
  filesDroppableRef.current = filesDroppable;
  const fileDragHandlers = {
    onDragEnter: (event: DragEvent<HTMLElement>) => {
      if (!filesDroppableRef.current || !event.dataTransfer.types.includes("Files")) return;
      event.preventDefault();
      fileDragDepth.current += 1;
      setFileDragging(true);
    },
    onDragOver: (event: DragEvent<HTMLElement>) => {
      if (!filesDroppableRef.current || !event.dataTransfer.types.includes("Files")) return;
      event.preventDefault();
    },
    onDragLeave: () => {
      if (!fileDragDepth.current) return;
      fileDragDepth.current = Math.max(0, fileDragDepth.current - 1);
      if (fileDragDepth.current === 0) setFileDragging(false);
    },
    onDrop: (event: DragEvent<HTMLElement>) => {
      if (!event.dataTransfer.types.includes("Files")) return;
      const handled = event.defaultPrevented;
      event.preventDefault();
      fileDragDepth.current = 0;
      setFileDragging(false);
      if (handled || !filesDroppableRef.current) return;
      composerDrop.current?.([...event.dataTransfer.files]);
    },
  };

  return (
    <section ref={chatRegion} tabIndex={-1} aria-label="对话" {...fileDragHandlers}
      className="@container/agent relative flex h-full w-full min-w-0 flex-col bg-background focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-ring">
      <MessageScrollerProvider key={session} autoScroll>
      <header className="flex min-h-11 shrink-0 select-none items-center gap-2 border-b border-border bg-background px-3 py-1.5 @min-[28rem]/agent:px-5">
        <MessageSquare aria-hidden="true" className="hidden size-4 shrink-0 text-muted-foreground @min-[28rem]/agent:block" />
        <div className="min-w-0 flex-1 @min-[34rem]/agent:flex @min-[34rem]/agent:items-center @min-[34rem]/agent:gap-2">
          <div className="flex min-w-0 items-center gap-1.5">
            {canRenameTitle && editingTitle ? (
              <input ref={titleInput} aria-label="编辑对话标题" value={titleDraft}
                onChange={(event) => setTitleDraft(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") { event.preventDefault(); finishEditingTitle(true); }
                  else if (event.key === "Escape") { event.preventDefault(); finishEditingTitle(false); }
                }}
                onBlur={() => finishEditingTitle(true)}
                className="h-6 min-w-0 max-w-full flex-1 rounded-md border border-border bg-background px-1.5 text-sm font-semibold outline-none focus-visible:ring-2 focus-visible:ring-ring/50" />
            ) : <>
              <h2 className={cn("min-w-0 truncate text-sm font-semibold", canRenameTitle && "cursor-text")}
                title={view?.conversation.title} onClick={canRenameTitle ? startEditingTitle : undefined}>
                {cid ? view?.conversation.title ?? "Agent" : "Agent"}
              </h2>
              {canRenameTitle && (
                <Button type="button" size="icon-xs" variant="ghost" aria-label="编辑对话标题"
                  className="shrink-0 text-muted-foreground opacity-60 transition-opacity hover:opacity-100 focus-visible:opacity-100"
                  onClick={startEditingTitle}>
                  <Pencil aria-hidden="true" className="size-3" />
                </Button>
              )}
            </>}
            <div role="status" className="min-w-0 shrink-0 empty:hidden">
              {cid && error ? <WorkbenchStatus tone="danger">连接中断</WorkbenchStatus>
                : cid && transport === "reconnecting" ? <WorkbenchStatus tone="warning">重新连接中</WorkbenchStatus>
                : stopping ? <WorkbenchStatus tone="info">等待停止</WorkbenchStatus>
                : questionIds.length > 0 ? <span className="sr-only">待处理提问</span>
                : state.stalled ? <WorkbenchStatus tone="warning">已暂停</WorkbenchStatus>
                : activity === "working" ? <WorkbenchStatus tone="info">执行中</WorkbenchStatus>
                : activity === "toolRequested" ? <WorkbenchStatus tone="info">工具已请求</WorkbenchStatus>
                : activity === "accepted" && <WorkbenchStatus tone="neutral">已接收</WorkbenchStatus>}
            </div>
          </div>
          <div className="min-w-0 empty:hidden @min-[34rem]/agent:max-w-[42%] @min-[34rem]/agent:border-l @min-[34rem]/agent:pl-2">
            <ChatProjectContext cid={cid} conversation={view?.conversation} workspace={headerWorkspace} projectNames={projectNames} />
          </div>
        </div>
        <div className="ml-auto flex shrink-0 items-center gap-0.5">
          {questionIds.length > 0 && (
            <Button type="button" size="sm" variant="ghost"
              className="mr-0.5 gap-1 rounded-md bg-warning-soft px-2 text-xs text-warning hover:bg-warning-soft hover:text-foreground"
              aria-label={questionIds.length > 1 ? "查看待答提问" : "定位提问"}
              onClick={(event) => {
                if (questionIds.length > 1) {
                  openQuestions.current?.(event.currentTarget);
                  return;
                }
                const id = questionIds[0];
                const target = id && questionDestination(state, id, view?.turns, unavailableQuestion);
                if (target) locateQuestion(target, state.asks[id]?.cadSelection?.projectId);
              }}>
              <MessageCircleQuestion aria-hidden="true" className="size-3.5" />
              {questionIds.length > 1 ? `待回答 ${questionIds.length} 项` : "定位提问"}
            </Button>
          )}
          {view && !missing && <TranscriptNavigator ctx={ctx} jumpRef={jump} openQuestionsRef={openQuestions} />}
          {state.items.length > 0 && <Tooltip>
            <TooltipTrigger asChild>
              <Button size="icon-sm" variant="ghost" aria-label="导出对话" onClick={downloadConversation}><Download /></Button>
            </TooltipTrigger>
            <TooltipContent>导出 Markdown</TooltipContent>
          </Tooltip>}
          {enabled && !sidebarOpen && (
            <History groups={groups} error={conversations.error} current={cid} onOpen={open}
              onDelete={(id) => {
                void removeConversation(id).catch((e: unknown) => setActionError(errorText(e)));
              }} />
          )}
          {enabled && !sidebarOpen && <Tooltip>
            <TooltipTrigger asChild>
              <Button size="icon-sm" variant="ghost" aria-label="新对话" onClick={newChat}><SquarePen /></Button>
            </TooltipTrigger>
            <TooltipContent>新对话 <Kbd>Ctrl N</Kbd></TooltipContent>
          </Tooltip>}
        </div>
      </header>
      <div className={welcome
        ? "flex min-h-0 flex-1 flex-col items-center overflow-y-auto px-3 py-6 @min-[28rem]/agent:px-6"
        : "flex min-h-0 flex-1 flex-col"}>
        <div className={welcome
          ? "my-auto flex w-full max-w-[46rem] flex-col items-center gap-5"
          : "flex min-h-0 flex-1 flex-col"}>
          {body}
          {enabled && (
            <div className={welcome
              ? "w-full"
              : "mx-auto w-full max-w-[52rem] shrink-0 px-2 pt-1.5 pb-2 @min-[28rem]/agent:px-5 @min-[28rem]/agent:pb-4 @min-[44rem]/agent:px-8"}>
              {composer}
            </div>
          )}
        </div>
      </div>
      </MessageScrollerProvider>
      {fileDragging && (
        <div aria-hidden="true"
          className="pointer-events-none absolute inset-3 z-30 flex flex-col items-center justify-center gap-1 rounded-xl border-2 border-dashed border-border bg-background/85 text-foreground shadow-[var(--shadow-card)] backdrop-blur-[2px]">
          <FileUp className="size-6" />
          <p className="font-medium">松开以加入草稿</p>
          <span className="text-xs text-muted-foreground">路线 / BOM / STEP / 成品 SOP</span>
        </div>
      )}
    </section>
  );
}

function addBlockChars(block: Block, add: (count: number) => void) {
  if (block.kind === "reply") add(block.text.length);
  else if (block.kind === "tools") for (const call of block.calls) add(call.title.length);
}

/** 粗略估算当前对话占用的上下文 token，用于上下文环指示。 */
function estimateContextTokens(state: Replay) {
  let chars = 0;
  const add = (count: number) => { chars += count; };
  for (const item of state.items) {
    if (item.kind === "turn") {
      add(item.turn.message.text.length);
      for (const part of item.turn.parts) {
        if (part.kind === "steer") add(part.message.text.length);
        else if (part.kind === "reply" || part.kind === "tools") addBlockChars(part, add);
        else if (part.kind === "agents") {
          for (const id of part.ids) for (const block of state.agents[id]?.blocks ?? []) addBlockChars(block, add);
        }
      }
    } else if (item.block.kind === "reply" || item.block.kind === "tools") {
      addBlockChars(item.block, add);
    }
  }
  return Math.ceil(chars / 4);
}

function Centered({ children }: { children: ReactNode }) {
  return <div className="flex min-h-0 flex-1 flex-col items-center overflow-y-auto py-3 [&>*]:my-auto [&>*]:shrink-0">{children}</div>;
}

function Notice({ icon, title, description, children }: {
  icon: ReactNode;
  title: string;
  description?: string;
  children?: ReactNode;
}) {
  return (
    <Centered>
      <Empty className="border-0">
        <EmptyHeader>
          <EmptyMedia variant="icon">{icon}</EmptyMedia>
          <EmptyTitle>{title}</EmptyTitle>
          {description && <EmptyDescription className="break-all">{description}</EmptyDescription>}
        </EmptyHeader>
        {children && <EmptyContent>{children}</EmptyContent>}
      </Empty>
    </Centered>
  );
}
