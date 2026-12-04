import { Button, Chat, ChatPanel as Panel, EmptyState, IconButton, Input, Kbd, Menu, Spinner, type PromptInputActions } from "@raystack/apsara";
import { ChevronRight, FolderOpen, History, Maximize2, Minimize2, PanelRightClose, Plug, Search, SquarePen, Unplug, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { ApiError, errorText } from "../lib/api";
import { createConversation, getChatSettings, listConversations, onChatSettings, sendMessage, stopTurn, updateConversation } from "../lib/chat";
import { navigate } from "../lib/route";
import type { ChatMode } from "../model/ChatMode";
import type { ChatSettings } from "../model/ChatSettings";
import type { Conversation } from "../model/Conversation";
import type { ModelRef } from "../model/ModelRef";
import type { Reference } from "../model/Reference";
import type { UserMessage } from "../model/UserMessage";
import "./chat.css";
import { Composer, usableModels } from "./Composer";
import { relativeTime, type Workspace } from "./labels";
import { Ledger } from "./Ledger";
import { Thread, type ThreadContext } from "./Thread";
import { useConversation } from "./useConversation";

const CONVERSATION_KEY = "sop-studio.conversation";
const STARTERS = ["从路线和 BOM 新建项目", "复审没过的工序都修一下", "把成品 SOP 做成公司模板"];

type SettingsState =
  | { status: "loading" }
  | { status: "off" }
  | { status: "error"; error: string }
  | { status: "ready"; settings: ChatSettings };

/** 对话设置。设置页改了直接换上；回到窗口或换页时重读，不再显示读取中。 */
function useChatSettings(): SettingsState {
  const [state, setState] = useState<SettingsState>({ status: "loading" });
  useEffect(() => {
    let abort = new AbortController();
    const unsubscribe = onChatSettings((settings) => {
      abort.abort();
      setState({ status: "ready", settings });
    });
    const load = () => {
      abort.abort();
      abort = new AbortController();
      const { signal } = abort;
      getChatSettings(signal).then(
        (settings) => {
          if (!signal.aborted) setState({ status: "ready", settings });
        },
        (e: unknown) => {
          if (signal.aborted) return;
          setState(e instanceof ApiError && e.status === 503 ? { status: "off" } : { status: "error", error: errorText(e) });
        },
      );
    };
    load();
    window.addEventListener("focus", load);
    window.addEventListener("hashchange", load);
    return () => {
      abort.abort();
      unsubscribe();
      window.removeEventListener("focus", load);
      window.removeEventListener("hashchange", load);
    };
  }, []);
  return state;
}

/** 新对话用的模型：设置里的默认模型能用就用它，否则用第一个能用的。 */
function defaultModel(settings: ChatSettings | undefined): ModelRef | undefined {
  const providers = usableModels(settings);
  const preferred = settings?.defaultModel;
  if (preferred && providers.some((p) => p.id === preferred.providerId)) return preferred;
  const first = providers[0];
  const spec = first?.models[0];
  return first && spec ? { providerId: first.id, model: spec.id } : undefined;
}

type Group = { id: string; name: string; items: Conversation[] };

/** 按项目分组，未归项目的放最后。 */
function groupByProject(list: readonly Conversation[], names: ReadonlyMap<string, string>): Group[] {
  const groups = new Map<string, Conversation[]>();
  for (const c of list) {
    const key = c.projectId ?? "";
    groups.set(key, [...(groups.get(key) ?? []), c]);
  }
  return [...groups]
    .map(([id, items]) => ({ id, name: id ? names.get(id) ?? id : "未归项目", items }))
    .sort((a, b) => Number(!a.id) - Number(!b.id));
}

/** 编审页右侧的对话面板：派活、看 Agent 干活、回答它的提问。 */
export function ChatPanel({ ws, focus, currentOperation, projects, expanded, onExpand, onClose, onOpenProject }: {
  ws?: Workspace;
  /** 当前打开的工序，发消息时作为 Agent 的焦点。 */
  focus?: Reference;
  currentOperation?: string;
  projects?: readonly { id: string; name: string }[];
  expanded: boolean;
  onExpand: (expanded: boolean) => void;
  onClose: () => void;
  onOpenProject?: (projectId: string) => void;
}) {
  const settings = useChatSettings();
  const ready = settings.status === "ready" ? settings.settings : undefined;
  const [cid, setCid] = useState<string | undefined>(() => localStorage.getItem(CONVERSATION_KEY) ?? undefined);
  const { view, state, error, reload } = useConversation(cid);
  const [picked, setPicked] = useState<{ cid?: string; mode?: ChatMode; model?: ModelRef }>({});
  const [draft, setDraft] = useState("");
  const [actionError, setActionError] = useState("");
  const [conversations, setConversations] = useState<{ list: Conversation[]; error: string }>({ list: [], error: "" });
  const actions = useRef<PromptInputActions | null>(null);
  const creating = useRef<Promise<string> | undefined>(undefined);
  // 每换一次对话加一：输入框连同没发的附件按它重建，换走之前发起的建对话不再切回来。
  const [session, setSession] = useState(0);
  const sessionRef = useRef(0);

  useEffect(() => {
    if (cid) localStorage.setItem(CONVERSATION_KEY, cid);
    else localStorage.removeItem(CONVERSATION_KEY);
  }, [cid]);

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
    setCid(id);
    setDraft("");
    setActionError("");
  }, []);

  const newChat = useCallback(() => open(undefined), [open]);

  // 换对话后输入框是新建的，等它挂上再聚焦。
  useEffect(() => {
    if (session) actions.current?.focus();
  }, [session]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "n") {
        e.preventDefault();
        newChat();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [newChat]);

  /** 第一次发消息或上传文件时才建对话，同时触发的几次共用一个。 */
  function ensure() {
    if (cid) return Promise.resolve(cid);
    const carried = own;
    const at = sessionRef.current;
    creating.current ??= createConversation({ projectId: ws?.projectId, mode, model }).then(
      (c) => {
        if (sessionRef.current === at) {
          setCid(c.id);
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

  function send(message: UserMessage, interrupt: boolean) {
    return run(async () => {
      if (!model) throw new Error("先在设置里添加模型服务");
      const id = await ensure();
      await sendMessage(id, message, mode, model, interrupt);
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

  const names = new Map((projects ?? []).map((p) => [p.id, p.name]));
  if (ws) names.set(ws.projectId, ws.project.name);
  const groups = groupByProject(conversations.list, names);

  const ctx: ThreadContext = {
    ws, cid, state, turns: view?.turns ?? [], currentOperation, run,
    resend: (message) => void send(message, false),
    editPlan: () => actions.current?.focus(),
  };

  const owner = view?.conversation.projectId;
  const alert = (
    <>
      {owner && owner !== ws?.projectId && (
        <div className="chat-banner" role="status">
          <FolderOpen size={14} strokeWidth={2} />
          <span>{`这段对话属于项目「${names.get(owner) ?? owner}」`}</span>
          {onOpenProject && (
            <Button size="small" variant="outline" color="neutral" onClick={() => onOpenProject(owner)}>打开</Button>
          )}
        </div>
      )}
      {actionError && (
        <p className="chat-alert" role="alert">
          <span>{actionError}</span>
          <button type="button" aria-label="关闭提示" onClick={() => setActionError("")}><X size={12} strokeWidth={2} /></button>
        </p>
      )}
    </>
  );

  let body: ReactNode;
  if (settings.status === "loading" || (cid && !view && !error)) {
    body = <div className="chat-empty"><Spinner size={3} aria-label="读取中" /></div>;
  } else if (settings.status === "off") {
    body = (
      <div className="chat-empty">
        <EmptyState icon={<Unplug size={20} strokeWidth={2} />} heading="对话没有启用" />
      </div>
    );
  } else if (settings.status === "error") {
    body = (
      <div className="chat-empty">
        <EmptyState icon={<Unplug size={20} strokeWidth={2} />} heading="读不到对话设置" subHeading={settings.error} />
      </div>
    );
  } else if (error) {
    body = (
      <div className="chat-empty">
        <EmptyState icon={<Unplug size={20} strokeWidth={2} />} heading="读不到这段对话" subHeading={error}
          primaryAction={<Button size="small" onClick={reload}>重试</Button>}
          secondaryAction={<Button size="small" variant="outline" color="neutral" onClick={newChat}>新对话</Button>} />
      </div>
    );
  } else if (!state.items.length && !usable) {
    body = (
      <div className="chat-empty">
        <EmptyState icon={<Plug size={20} strokeWidth={2} />} heading="先添加模型服务"
          primaryAction={<Button size="small" onClick={() => navigate({ page: "settings" })}>去设置</Button>} />
      </div>
    );
  } else if (!state.items.length) {
    body = (
      <div className="chat-new">
        <div className="chat-starters">
          {STARTERS.map((text) => (
            <button type="button" className="chat-starter" key={text} onClick={() => {
              setDraft(text);
              actions.current?.focus();
            }}>
              {text}<ChevronRight size={14} strokeWidth={2} className="chat-chev" />
            </button>
          ))}
        </div>
      </div>
    );
  } else {
    body = <Thread ctx={ctx} />;
  }

  const chat = (
    <Chat>
      <Chat.Messages aria-label="对话记录">{body}</Chat.Messages>
      {enabled && (
        <Chat.Composer>
          <Composer key={session} ws={ws} focus={focus} settings={ready} mode={mode} model={model} onMode={changeMode} onModel={changeModel}
            running={Boolean(state.running)} disabled={!usable} value={draft} onValue={setDraft} actionsRef={actions}
            ledger={<Ledger tasks={state.tasks} cid={cid} run={run} />} alert={alert}
            ensureConversation={ensure} onSend={send} onStop={() => {
              if (cid) void run(() => stopTurn(cid));
            }} run={run} />
        </Chat.Composer>
      )}
    </Chat>
  );

  return (
    <Panel side="right" defaultMode="docked" aria-label="对话">
      <Panel.Header>
        <Panel.Title>{cid ? view?.conversation.title ?? "" : "新对话"}</Panel.Title>
        <Panel.Actions>
          {!expanded && enabled && (
            <Menu>
              <Menu.Trigger render={<IconButton size={2} aria-label="对话列表" />}>
                <History size={15} strokeWidth={2} />
              </Menu.Trigger>
              <Menu.Content align="end" className="chat-history">
                {conversations.error && <Menu.Label>{conversations.error}</Menu.Label>}
                {!groups.length && !conversations.error && <Menu.EmptyState>还没有对话</Menu.EmptyState>}
                {groups.map((group) => (
                  <Menu.Group key={group.id}>
                    <Menu.Label>{group.name}</Menu.Label>
                    {group.items.map((c) => (
                      <Menu.Item key={c.id} onClick={() => open(c.id)}
                        trailingIcon={<span className="chat-history-when">{relativeTime(c.updatedAt)}</span>}>
                        {c.title}
                      </Menu.Item>
                    ))}
                  </Menu.Group>
                ))}
              </Menu.Content>
            </Menu>
          )}
          <IconButton size={2} aria-label="新对话" onClick={newChat}><SquarePen size={15} strokeWidth={2} /></IconButton>
          {expanded
            ? <IconButton size={2} aria-label="还原" onClick={() => onExpand(false)}><Minimize2 size={15} strokeWidth={2} /></IconButton>
            : <IconButton size={2} aria-label="放大" onClick={() => onExpand(true)}><Maximize2 size={15} strokeWidth={2} /></IconButton>}
          <IconButton size={2} aria-label="收起" onClick={onClose}><PanelRightClose size={15} strokeWidth={2} /></IconButton>
        </Panel.Actions>
      </Panel.Header>
      <Panel.Content>
        {expanded && enabled
          ? (
            <div className="chat-focus">
              <Threads groups={groups} error={conversations.error} current={cid} onOpen={open} onNew={newChat} />
              {chat}
            </div>
          )
          : chat}
      </Panel.Content>
    </Panel>
  );
}

/** 放大后左侧的对话列表。 */
function Threads({ groups, error, current, onOpen, onNew }: {
  groups: Group[];
  error: string;
  current?: string;
  onOpen: (cid: string) => void;
  onNew: () => void;
}) {
  const [query, setQuery] = useState("");
  const q = query.trim().toLowerCase();
  const shown = groups
    .map((g) => ({ ...g, items: g.items.filter((c) => !q || c.title.toLowerCase().includes(q)) }))
    .filter((g) => g.items.length > 0);
  return (
    <nav className="chat-threads" aria-label="对话列表">
      <div className="chat-threads-top">
        <Button size="small" variant="ghost" color="neutral" leadingIcon={<SquarePen size={14} strokeWidth={2} />}
          trailingIcon={<Kbd>Ctrl N</Kbd>} onClick={onNew}>新对话</Button>
        <Input size="small" placeholder="搜索对话" leadingIcon={<Search size={12} strokeWidth={2} />} aria-label="搜索对话"
          value={query} onChange={(e) => setQuery(e.currentTarget.value)} />
      </div>
      {error && <p className="chat-threads-error" role="alert">{error}</p>}
      {shown.map((group) => (
        <section className="chat-threads-group" key={group.id}>
          <h3>{group.name}</h3>
          <ul>
            {group.items.map((c) => (
              <li key={c.id}>
                <button type="button" className={c.id === current ? "is-current" : undefined}
                  aria-current={c.id === current ? "true" : undefined} onClick={() => onOpen(c.id)}>
                  <span className="chat-threads-title">{c.title}</span>
                  <span className="chat-threads-when">{relativeTime(c.updatedAt)}</span>
                </button>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </nav>
  );
}
