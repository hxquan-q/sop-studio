import { Button, Chat, EmptyState, IconButton, Input, Kbd, Spinner, type PromptInputActions } from "@raystack/apsara";
import { ChevronDown, ChevronRight, FileCheck2, FileText, FolderKanban, FolderOpen, Layers, LayoutGrid, PanelLeftClose, PanelLeftOpen, PanelRightClose, PanelRightOpen, Plug, Plus, Search, Settings, Sparkles, SquarePen, Trash2, Unplug, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { ApiError, errorText } from "../lib/api";
import { createConversation, deleteConversation, getChatSettings, listConversations, onChatSettings, sendMessage, stopTurn, updateConversation } from "../lib/chat";
import { navigate } from "../lib/route";
import { TemplateExtractForm } from "../pages/settings/TemplateExtractForm";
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
const RAIL_OPEN_KEY = "sop-studio.rail-open";
const STARTERS = [
  "从 STEP、BOM 和工艺路线新建项目",
  "起草工序分料、正文与白模细节配图",
  "生成新修订并执行独立复审",
  "把成品 SOP 抽取为公司模板",
];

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

/** Agent Desktop 主工作台：左侧项目工作区与对话导航 + 中央对话主页/线程。 */
export function ChatPanel({
  ws,
  focus,
  currentOperation,
  projects,
  currentProjectId,
  onSelectProject,
  onNewProject,
  onOpenProject,
  onOpenCanvasView,
  onSelectOperation,
  canvasOpen,
  onToggleCanvas,
  onSettings,
  settingsActive,
}: {
  ws?: Workspace;
  /** 当前打开的工序，发消息时作为 Agent 的焦点。 */
  focus?: Reference;
  currentOperation?: string;
  projects?: readonly { id: string; name: string }[];
  currentProjectId?: string;
  onSelectProject?: (projectId: string) => void;
  onNewProject?: () => void;
  onOpenProject?: (projectId: string) => void;
  onOpenCanvasView?: (view: "project" | "operation" | "review") => void;
  onSelectOperation?: (operationId: string) => void;
  canvasOpen: boolean;
  onToggleCanvas: () => void;
  onSettings: () => void;
  settingsActive: boolean;
}) {
  const settings = useChatSettings();
  const ready = settings.status === "ready" ? settings.settings : undefined;
  const [cid, setCid] = useState<string | undefined>(() => localStorage.getItem(CONVERSATION_KEY) ?? undefined);
  const [railOpen, setRailOpen] = useState(() => localStorage.getItem(RAIL_OPEN_KEY) !== "0");
  const [opsOpen, setOpsOpen] = useState(false);
  const { view, state, error, reload } = useConversation(cid);
  const [picked, setPicked] = useState<{ cid?: string; mode?: ChatMode; model?: ModelRef }>({});
  const [draft, setDraft] = useState("");
  const [templateFile, setTemplateFile] = useState<File>();
  const [actionError, setActionError] = useState("");
  const [conversations, setConversations] = useState<{ list: Conversation[]; error: string }>({ list: [], error: "" });
  const actions = useRef<PromptInputActions | null>(null);
  const templateDialog = useRef<HTMLDivElement>(null);
  const creating = useRef<Promise<string> | undefined>(undefined);
  // 每换一次对话加一：输入框连同没发的附件按它重建，换走之前发起的建对话不再切回来。
  const [session, setSession] = useState(0);
  const sessionRef = useRef(0);

  useEffect(() => {
    localStorage.setItem(RAIL_OPEN_KEY, railOpen ? "1" : "0");
  }, [railOpen]);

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
      if (templateFile) return;
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "n") {
        e.preventDefault();
        newChat();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [newChat, templateFile]);

  useEffect(() => {
    if (!templateFile) return;
    const root = templateDialog.current;
    if (!root) return;
    const restore = document.activeElement instanceof HTMLElement ? document.activeElement : undefined;
    const items = () => [...root.querySelectorAll<HTMLElement>("button, input, select, textarea, [href], [tabindex]:not([tabindex='-1'])")]
      .filter((el) => !el.hasAttribute("disabled"));
    items()[0]?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (root.contains(document.activeElement)) e.stopPropagation();
      if (e.key === "Escape") {
        e.preventDefault();
        setTemplateFile(undefined);
        return;
      }
      if (e.key !== "Tab") return;
      const focusable = items();
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (!first || !last) return;
      if (!root.contains(document.activeElement)) {
        e.preventDefault();
        (e.shiftKey ? last : first).focus();
      } else if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("keydown", onKey);
      restore?.focus();
    };
  }, [templateFile]);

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
        <div className="chat-hero">
          <div className="chat-hero-mark"><Sparkles size={20} strokeWidth={2} /></div>
          <h2>SOP Studio</h2>
          {ws && (
            <button type="button" className="chat-hero-project" onClick={() => onOpenCanvasView?.("project")}>
              <FolderKanban size={13} strokeWidth={2} />
              <span>{ws.project.name}</span>
              <code>{ws.projectId}</code>
              <ChevronRight size={13} strokeWidth={2} />
            </button>
          )}
        </div>
        <div className="chat-starters">
          {STARTERS.map((text) => (
            <button type="button" className="chat-starter" key={text} onClick={() => {
              setDraft(text);
              actions.current?.focus();
            }}>
              <span>{text}</span>
              <ChevronRight size={14} strokeWidth={2} className="chat-chev" />
            </button>
          ))}
        </div>
      </div>
    );
  } else {
    body = <Thread ctx={ctx} />;
  }

  const activeModelLabel = model?.model?.split("/").pop() ?? (usable ? "已就绪" : "未配置模型");

  return (
    <div className="harness-primary">
      {railOpen && (
        <aside className="harness-rail" aria-label="导航">
          <div className="rail-brand">
            <div className="rail-brand-title">
              <Layers size={16} strokeWidth={2.2} />
              <span>SOP Studio</span>
            </div>
            <IconButton size={2} aria-label="收起侧栏" onClick={() => setRailOpen(false)}>
              <PanelLeftClose size={15} strokeWidth={2} />
            </IconButton>
          </div>
          <div className="rail-new-chat">
            <Button size="small" variant="outline" color="neutral" className="rail-new-btn"
              leadingIcon={<SquarePen size={14} strokeWidth={2} />} trailingIcon={<Kbd>Ctrl N</Kbd>}
              onClick={newChat}>新任务</Button>
          </div>
          <div className="rail-scroll">
            <section className="rail-section" aria-label="项目工作区">
              <div className="rail-section-head">
                <h3>项目</h3>
                {onNewProject && (
                  <IconButton size={2} aria-label="新建项目" onClick={onNewProject}>
                    <Plus size={14} strokeWidth={2} />
                  </IconButton>
                )}
              </div>
              {projects && projects.length > 0 ? (
                <ul className="rail-projects">
                  {projects.map((proj) => {
                    const isActive = proj.id === (currentProjectId ?? ws?.projectId);
                    return (
                      <li key={proj.id} className={isActive ? "rail-proj-item is-active" : "rail-proj-item"}>
                        <button type="button" className="rail-proj-btn" onClick={() => onSelectProject?.(proj.id)}>
                          <FolderKanban size={14} strokeWidth={1.9} className="rail-proj-icon" />
                          <span className="rail-proj-name">{proj.name}</span>
                          <code className="rail-proj-id">{proj.id}</code>
                        </button>
                        {isActive && ws && (
                          <div className="rail-proj-links">
                            <button type="button" className="rail-chip" onClick={() => onOpenCanvasView?.("project")}>
                              <LayoutGrid size={12} strokeWidth={2} />总览
                            </button>
                            <button type="button" className={opsOpen ? "rail-chip is-open" : "rail-chip"} onClick={() => setOpsOpen((v) => !v)}>
                              {opsOpen ? <ChevronDown size={12} strokeWidth={2} /> : <ChevronRight size={12} strokeWidth={2} />}
                              工序 {ws.project.route.length}
                            </button>
                            <button type="button" className="rail-chip" onClick={() => onOpenCanvasView?.("review")}>
                              <FileCheck2 size={12} strokeWidth={2} />签审
                            </button>
                          </div>
                        )}
                        {isActive && ws && opsOpen && ws.project.route.length > 0 && (
                          <ul className="rail-ops-list">
                            {ws.project.route.map((op) => {
                              const page = ws.pages.find((p) => p.operationId === op.id);
                              const hasContent = Boolean(page && (page.panels.length > 0 || page.materials.length > 0));
                              const active = currentOperation === op.id;
                              return (
                                <li key={op.id}>
                                  <button type="button" className={active ? "rail-op is-current" : "rail-op"}
                                    aria-current={active ? "true" : undefined}
                                    onClick={() => onSelectOperation?.(op.id)}>
                                    <FileText size={12} strokeWidth={1.8} className="rail-op-icon" />
                                    <code className="rail-op-code">{op.code}</code>
                                    <span className="rail-op-name">{op.name}</span>
                                    {hasContent && <span className="rail-op-dot" aria-hidden="true" />}
                                  </button>
                                </li>
                              );
                            })}
                          </ul>
                        )}
                      </li>
                    );
                  })}
                </ul>
              ) : (
                <button type="button" className="rail-empty-proj" onClick={onNewProject}>
                  <Plus size={13} strokeWidth={2} />新建项目
                </button>
              )}
            </section>
            {enabled && (
              <Threads
                groups={groups}
                error={conversations.error}
                current={cid}
                onOpen={open}
                onDelete={(id) => {
                  void deleteConversation(id).then(() => {
                    if (id === cid) newChat();
                    setConversations((c) => ({ ...c, list: c.list.filter((item) => item.id !== id) }));
                  }).catch((e: unknown) => setActionError(errorText(e)));
                }}
              />
            )}
          </div>
          <div className="rail-footer">
            <button type="button" className={settingsActive ? "rail-model-btn is-active" : "rail-model-btn"} onClick={onSettings}>
              <span className={usable ? "rail-model-dot is-ok" : "rail-model-dot"} aria-hidden="true" />
              <span className="rail-model-name">{activeModelLabel}</span>
              <Settings size={14} strokeWidth={2} className="rail-model-gear" />
            </button>
          </div>
        </aside>
      )}
      <section className="harness-stage" aria-label="对话">
        <header className="stage-header">
          <div className="stage-header-left">
            {!railOpen && (
              <IconButton size={3} aria-label="展开侧栏" onClick={() => setRailOpen(true)}>
                <PanelLeftOpen size={16} strokeWidth={2} />
              </IconButton>
            )}
            <h1 className="stage-title">{cid ? view?.conversation.title ?? "对话" : "新对话"}</h1>
            {state.running && <span className="stage-live-dot" aria-label="运行中" />}
          </div>
          <div className="stage-header-right">
            {!railOpen && (
              <IconButton size={3} aria-label="新对话" onClick={newChat}>
                <SquarePen size={15} strokeWidth={2} />
              </IconButton>
            )}
            <Button size="small" variant={canvasOpen ? "outline" : "ghost"} color="neutral"
              leadingIcon={canvasOpen ? <PanelRightClose size={14} strokeWidth={2} /> : <PanelRightOpen size={14} strokeWidth={2} />}
              trailingIcon={<Kbd>Ctrl L</Kbd>}
              onClick={onToggleCanvas}>画布</Button>
          </div>
        </header>
        <div className="stage-chat">
          <Chat>
            <Chat.Messages aria-label="对话记录">{body}</Chat.Messages>
            {enabled && (
              <Chat.Composer>
                <Composer key={session} ws={ws} focus={focus} settings={ready} mode={mode} model={model} onMode={changeMode} onModel={changeModel}
                  running={Boolean(state.running)} disabled={!usable} value={draft} onValue={setDraft} actionsRef={actions}
                  ledger={<Ledger tasks={state.tasks} cid={cid} run={run} />} alert={alert}
                  ensureConversation={ensure} onSend={send} onTemplateFile={setTemplateFile} onStop={() => {
                    if (cid) void run(() => stopTurn(cid));
                  }} run={run} />
              </Chat.Composer>
            )}
          </Chat>
        </div>
      </section>
      {templateFile && (
        <div className="chat-template-backdrop">
          <div ref={templateDialog} className="chat-template-dialog" role="dialog" aria-modal="true" aria-label="母版抽取">
            <div className="chat-template-head">
              <h2>母版抽取</h2>
              <IconButton size={2} aria-label="关闭" onClick={() => setTemplateFile(undefined)}><X size={14} strokeWidth={2} /></IconButton>
            </div>
            <TemplateExtractForm key={`${templateFile.name}-${templateFile.size}-${templateFile.lastModified}`} initialFile={templateFile} />
          </div>
        </div>
      )}
    </div>
  );
}

/** 左侧对话列表。 */
function Threads({ groups, error, current, onOpen, onDelete }: {
  groups: Group[];
  error: string;
  current?: string;
  onOpen: (cid: string) => void;
  onDelete: (cid: string) => void;
}) {
  const [query, setQuery] = useState("");
  const q = query.trim().toLowerCase();
  const shown = groups
    .map((g) => ({ ...g, items: g.items.filter((c) => !q || c.title.toLowerCase().includes(q)) }))
    .filter((g) => g.items.length > 0);
  return (
    <nav className="chat-threads" aria-label="对话列表">
      <div className="chat-threads-search">
        <Input size="small" placeholder="搜索对话" leadingIcon={<Search size={12} strokeWidth={2} />} aria-label="搜索对话"
          value={query} onChange={(e) => setQuery(e.currentTarget.value)} />
      </div>
      {error && <p className="chat-threads-error" role="alert">{error}</p>}
      {shown.map((group) => (
        <section className="chat-threads-group" key={group.id}>
          <h3>{group.name}</h3>
          <ul>
            {group.items.map((c) => (
              <li key={c.id} className="chat-thread-row">
                <button type="button" className={c.id === current ? "is-current" : undefined}
                  aria-current={c.id === current ? "true" : undefined} onClick={() => onOpen(c.id)}>
                  <span className="chat-threads-title">{c.title}</span>
                  <span className="chat-threads-when">{relativeTime(c.updatedAt)}</span>
                </button>
                <button type="button" className="chat-thread-del" aria-label={`删除对话 ${c.title}`}
                  onClick={(e) => { e.stopPropagation(); onDelete(c.id); }}>
                  <Trash2 size={12} strokeWidth={2} />
                </button>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </nav>
  );
}
