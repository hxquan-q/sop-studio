import { FolderOpen, MessageSquare, Plug, SquarePen, Unplug, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Kbd } from "@/components/ui/kbd";
import {
  MessageScroller, MessageScrollerButton, MessageScrollerContent, MessageScrollerProvider, MessageScrollerViewport,
} from "@/components/ui/message-scroller";
import { Spinner } from "@/components/ui/spinner";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { errorText } from "../lib/api";
import { createConversation, deleteConversation, listConversations, sendMessage, stopTurn, updateConversation } from "../lib/chat";
import type { Route } from "../lib/route";
import type { ChatMode } from "../model/ChatMode";
import type { Conversation } from "../model/Conversation";
import type { FolderState } from "../model/FolderState";
import type { ModelRef } from "../model/ModelRef";
import type { Reference } from "../model/Reference";
import type { UserMessage } from "../model/UserMessage";
import { discardAttachmentDraft } from "./attachmentDraft";
import { ChatStarters } from "./ChatStarters";
import { Composer } from "./Composer";
import { adoptDraft, readDraft, saveDraft } from "./drafts";
import { groupByProject, History } from "./History";
import type { Workspace } from "./labels";
import { Ledger } from "./Ledger";
import { Thread, type ThreadContext } from "./Thread";
import { useConversation } from "./useConversation";
import { defaultModel, usableModels, type SettingsState } from "./useChatSettings";

const CONVERSATION_KEY = "sop-studio.conversation";

type StopAttempt = { turnId: string; state: "pending" } | { turnId: string; state: "failed"; error: string };

/** 中间的对话：标题栏、对话记录和输入框。 */
export function ChatPanel({
  ws, folder, focus, currentPage, onOpenChangePage, settings, projectNames, onOpenProject, visible, onNavigate,
}: {
  ws?: Workspace;
  folder?: FolderState;
  /** 当前打开的工序，发消息时作为 Agent 的焦点。 */
  focus?: Reference;
  currentPage?: string;
  onOpenChangePage?: (anchor: HTMLAnchorElement) => void;
  settings: SettingsState;
  projectNames: ReadonlyMap<string, string>;
  onOpenProject?: (projectId: string) => void;
  visible: boolean;
  onNavigate: (route: Route) => void;
}) {
  const ready = settings.status === "ready" ? settings.settings : undefined;
  const [cid, setCid] = useState<string | undefined>(() => localStorage.getItem(CONVERSATION_KEY) ?? undefined);
  // 请求回执以实时选择为准，不能用请求发出那一刻的会话。
  const activeCid = useRef(cid);
  const selectCid = useCallback((id: string | undefined) => {
    activeCid.current = id;
    setCid(id);
  }, []);
  const { view, state, error, missing, reload } = useConversation(cid);
  const [picked, setPicked] = useState<{ cid?: string; mode?: ChatMode; model?: ModelRef }>({});
  const [draft, setDraft] = useState(() => readDraft(cid).text);
  const [actionError, setActionError] = useState("");
  const stopRequests = useRef(new Map<string, StopAttempt>());
  const [stopAttempts, setStopAttempts] = useState<ReadonlyMap<string, StopAttempt>>(new Map());
  const [conversations, setConversations] = useState<{ list: Conversation[]; error: string }>({ list: [], error: "" });
  const input = useRef<HTMLTextAreaElement | null>(null);
  const pick = useRef<(() => void) | null>(null);
  const creating = useRef<Promise<string> | undefined>(undefined);
  // 每换一次对话加一：输入框连同没发的附件按它重建，换走之前发起的建对话不再切回来。
  const [session, setSession] = useState(0);
  const sessionRef = useRef(0);

  useEffect(() => {
    if (cid) localStorage.setItem(CONVERSATION_KEY, cid);
    else localStorage.removeItem(CONVERSATION_KEY);
  }, [cid]);

  useEffect(() => saveDraft(cid, { text: draft }), [cid, draft]);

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

  const run = useCallback(async (action: () => Promise<unknown>) => {
    setActionError("");
    try {
      await action();
      return true;
    } catch (e) {
      setActionError(errorText(e));
      return false;
    }
  }, []);

  const open = useCallback((id: string | undefined) => {
    creating.current = undefined;
    sessionRef.current += 1;
    setSession(sessionRef.current);
    selectCid(id);
    setDraft(readDraft(id).text);
    setActionError("");
  }, [selectCid]);

  const newChat = useCallback(() => open(undefined), [open]);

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
    creating.current ??= createConversation({ projectId: ws?.projectId, mode, model }).then(
      (c) => {
        if (sessionRef.current === at) {
          adoptDraft(c.id);
          selectCid(c.id);
          setPicked({ ...carried, cid: c.id });
        }
        return c.id;
      },
      (e: unknown) => {
        creating.current = undefined;
        throw e;
      },
    );
    return creating.current;
  }

  /** `typed` 为输入框里发出的消息；重发旧消息时输入框里的内容没发出，留着。 */
  function send(message: UserMessage, interrupt: boolean, typed: boolean) {
    return run(async () => {
      if (!model) throw new Error("先在设置里添加模型服务");
      const id = await ensure();
      await sendMessage(id, message, mode, model, interrupt);
      // 发出时输入框可能已经卸下（例如刚换了项目），记着的输入也要清掉。
      if (typed) saveDraft(id, { text: "", mentions: [], attachments: [] });
    });
  }

  const running = state.running?.id;
  const latestStop = cid ? stopAttempts.get(cid) : undefined;
  const currentStop = latestStop?.turnId === running ? latestStop : undefined;
  const stopping = currentStop?.state === "pending";
  const stopError = currentStop?.state === "failed" ? currentStop.error : undefined;

  function updateStop(id: string, request?: StopAttempt) {
    if (request) stopRequests.current.set(id, request);
    else stopRequests.current.delete(id);
    setStopAttempts(new Map(stopRequests.current));
  }

  function stop() {
    if (!cid || running === undefined) return;
    const previous = stopRequests.current.get(cid);
    if (previous?.turnId === running && previous.state === "pending") return;
    const request: StopAttempt = { turnId: running, state: "pending" };
    updateStop(cid, request);
    // HTTP 成功不等于已停止；终态只由轮次事件确认。迟到的失败也只能更新发出时的请求。
    void stopTurn(cid).catch((e: unknown) => {
      if (stopRequests.current.get(cid) === request) {
        updateStop(cid, { turnId: running, state: "failed", error: errorText(e) });
      }
    });
  }

  function changeMode(next: ChatMode) {
    setPicked({ ...own, cid, mode: next });
    if (cid) void run(() => updateConversation(cid, { mode: next }));
  }

  function changeModel(next: ModelRef) {
    setPicked({ ...own, cid, model: next });
    if (cid) void run(() => updateConversation(cid, { model: next }));
  }

  const groups = groupByProject(conversations.list, projectNames);

  const owner = view?.conversation.id === cid ? view?.conversation.projectId : undefined;
  const currentProject = new URLSearchParams(window.location.search).get("project");
  const ctx: ThreadContext = {
    ws: owner && owner !== ws?.projectId ? undefined : ws, cid,
    conversationProject: !currentProject || ws?.projectId === currentProject ? owner : undefined,
    state, turns: view?.turns ?? [], currentPage, onOpenChangePage, run, onNavigate,
    resend: (message) => void send(message, false, false),
    editPlan: () => input.current?.focus(),
    stop,
    stopping,
  };

  const alert = (
    <>
      {owner && owner !== ws?.projectId && (
        <div role="status" className="flex items-center gap-2 rounded-lg border bg-card px-3 py-2 text-sm">
          <FolderOpen className="size-4 text-muted-foreground" />
          <span className="min-w-0 flex-1 truncate">{`这段对话属于项目「${projectNames.get(owner) ?? owner}」`}</span>
          {onOpenProject && <Button size="sm" variant="outline" onClick={() => onOpenProject(owner)}>打开</Button>}
        </div>
      )}
      {(stopError ?? actionError) && (
        <p role="alert" className="flex items-start gap-2 rounded-lg bg-destructive-soft px-3 py-2 text-sm text-destructive">
          <span className="min-w-0 flex-1 break-all">{stopError ?? actionError}</span>
          <Button size="icon-xs" variant="ghost" aria-label="关闭提示" className="text-destructive hover:text-destructive"
            onClick={() => {
              if (stopError !== undefined && cid) updateStop(cid);
              else setActionError("");
            }}>
            <X />
          </Button>
        </p>
      )}
    </>
  );

  let body: ReactNode;
  if (settings.status === "loading" || missing || (cid && !view && !error)) {
    body = <Centered><Spinner aria-label="读取中" className="size-5 text-muted-foreground" /></Centered>;
  } else if (settings.status === "off") {
    body = <Notice icon={<Unplug />} title="对话没有启用" />;
  } else if (settings.status === "error") {
    body = <Notice icon={<Unplug />} title="读不到对话设置" description={settings.error} />;
  } else if (error) {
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
  } else if (!state.items.length && !usable) {
    body = (
      <Notice icon={<Plug />} title="先添加模型服务">
        <Button size="sm" onClick={() => onNavigate({ page: "settings" })}>去设置</Button>
      </Notice>
    );
  } else if (!state.items.length) {
    body = (
      <Centered>
        <ChatStarters workspace={owner && owner !== ws?.projectId ? undefined : ws} folder={folder} focus={focus} draft={draft}
          onNavigate={onNavigate} onPickWorkbook={() => pick.current?.()} onFill={(prompt) => {
            setDraft((previous) => previous || prompt);
            input.current?.focus();
          }} />
      </Centered>
    );
  } else {
    body = (
      <MessageScrollerProvider autoScroll>
        <MessageScroller className="min-h-0 flex-1">
          <MessageScrollerViewport aria-label="对话记录">
            <MessageScrollerContent className="mx-auto w-full max-w-3xl gap-4 px-3 pt-4 pb-7 @min-[28rem]/agent:px-4">
              <Thread ctx={ctx} />
            </MessageScrollerContent>
          </MessageScrollerViewport>
          <MessageScrollerButton aria-label="滚到最新" />
        </MessageScroller>
      </MessageScrollerProvider>
    );
  }

  return (
    <section aria-label="对话" className="@container/agent flex h-full w-full min-w-0 flex-col bg-background">
      <header className="flex h-10 shrink-0 items-center gap-2 border-b px-3">
        <MessageSquare aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
        <h2 className="min-w-0 truncate text-sm font-semibold" title={view?.conversation.title}>
          {cid ? view?.conversation.title ?? "Agent" : "Agent"}
        </h2>
        {state.running && <Badge variant="outline" className="bg-primary-soft text-primary">{stopping ? "正在停止" : "运行中"}</Badge>}
        <div className="ml-auto flex shrink-0 items-center gap-0.5">
          {enabled && (
            <History groups={groups} error={conversations.error} current={cid} onOpen={open}
              onDelete={(id) => {
                void deleteConversation(id).then(() => {
                  discardAttachmentDraft(id);
                  if (id === activeCid.current) newChat();
                  setConversations((c) => ({ ...c, list: c.list.filter((item) => item.id !== id) }));
                }).catch((e: unknown) => setActionError(errorText(e)));
              }} />
          )}
          {enabled && <Tooltip>
            <TooltipTrigger asChild>
              <Button size="icon-sm" variant="ghost" aria-label="新对话" onClick={newChat}><SquarePen /></Button>
            </TooltipTrigger>
            <TooltipContent>新对话 <Kbd>Ctrl N</Kbd></TooltipContent>
          </Tooltip>}
        </div>
      </header>
      <div className="flex min-h-0 flex-1 flex-col">{body}</div>
      {enabled && (
        <div className="shrink-0 border-t bg-card px-3 py-2.5 @min-[28rem]/agent:px-4">
          <div className="mx-auto w-full max-w-3xl">
          <Composer key={session} draftKey={cid} ws={ws} projectId={owner ? (owner === ws?.projectId ? owner : undefined) : ws?.projectId}
            focus={focus} settings={ready} mode={mode} model={model} onMode={changeMode} onModel={changeModel}
            running={Boolean(state.running)} stopping={stopping} disabled={!usable} value={draft} onValue={setDraft}
            inputRef={input} pickRef={pick} ledger={<Ledger tasks={state.tasks} cid={cid} run={run} onNavigate={onNavigate} />}
            alert={alert} onNavigate={onNavigate}
            ensureConversation={ensure} onSend={(message, interrupt) => send(message, interrupt, true)} onStop={stop}
            run={run} />
          </div>
        </div>
      )}
    </section>
  );
}

function Centered({ children }: { children: ReactNode }) {
  return <div className="flex min-h-0 flex-1 items-center justify-center overflow-y-auto py-8">{children}</div>;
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
