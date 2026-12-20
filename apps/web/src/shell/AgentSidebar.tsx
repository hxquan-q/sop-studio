import {
  Archive, ArchiveRestore, Check, ChevronDown, ChevronRight, FolderKanban, History as HistoryIcon, Inbox, MessageSquare, Pencil, Pin, PinOff, Plus,
  SquarePen, Trash2, X,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Kbd } from "@/components/ui/kbd";
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from "@/components/ui/popover";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { WorkbenchStatus } from "@/components/workbench";
import { cn } from "@/lib/utils";
import { errorText } from "../lib/api";
import {
  listConversationOverview, onConversationsChanged, searchConversations,
  type ConversationOverview, type ConversationSearchHit,
} from "../lib/chat";
import { usePinnedConversations } from "../lib/preferences";
import type { Conversation } from "../model/Conversation";
import type { Project } from "../model/Project";
import { BrandMark } from "./BrandMark";
import { groupByProject } from "../chat/History";
import { relativeTime } from "../chat/labels";

function isActive(item: ConversationOverview) {
  return item.running || item.runningSubAgents > 0 || item.pendingQuestions > 0;
}

const SIDEBAR_WIDTH_KEY = "sop-studio.sidebar-width";
const SIDEBAR_WIDTH_DEFAULT = 240;
const SIDEBAR_WIDTH_MIN = 200;
const SIDEBAR_WIDTH_MAX = 380;

function clampSidebarWidth(value: number) {
  return Math.min(SIDEBAR_WIDTH_MAX, Math.max(SIDEBAR_WIDTH_MIN, Math.round(value)));
}

function readSidebarWidth() {
  try {
    if (typeof localStorage === "undefined") return SIDEBAR_WIDTH_DEFAULT;
    const raw = localStorage.getItem(SIDEBAR_WIDTH_KEY);
    if (raw === null) return SIDEBAR_WIDTH_DEFAULT;
    const value = Number(raw);
    return Number.isFinite(value) && value > 0 ? clampSidebarWidth(value) : SIDEBAR_WIDTH_DEFAULT;
  } catch {
    return SIDEBAR_WIDTH_DEFAULT;
  }
}

export function useConversationOverviews(pollMs = 5000) {
  const [state, setState] = useState<{ list: ConversationOverview[]; loading: boolean; error: string }>({
    list: [], loading: true, error: "",
  });
  const [attempt, setAttempt] = useState(0);
  const reload = useCallback(() => setAttempt((value) => value + 1), []);
  const active = state.list.some((item) => item.running || item.runningSubAgents > 0);
  useEffect(() => {
    let cancelled = false;
    let abort: AbortController | undefined;
    const load = () => {
      abort?.abort();
      const controller = new AbortController();
      abort = controller;
      listConversationOverview(controller.signal).then(
        (list) => {
          if (!controller.signal.aborted && !cancelled) setState({ list, loading: false, error: "" });
        },
        (error: unknown) => {
          if (!controller.signal.aborted && !cancelled) {
            setState((previous) => ({ ...previous, loading: false, error: errorText(error) }));
          }
        },
      );
    };
    load();
    const timer = active ? setInterval(load, pollMs) : undefined;
    const unsubscribe = onConversationsChanged(load);
    window.addEventListener("focus", load);
    return () => {
      cancelled = true;
      abort?.abort();
      if (timer !== undefined) clearInterval(timer);
      unsubscribe();
      window.removeEventListener("focus", load);
    };
  }, [attempt, pollMs, active]);
  return { ...state, reload };
}

type ProjectGroup = { id: string; name: string; items: ConversationOverview[] };

export function AgentSidebar({
  projects = [], activeProjectId, activeConversationId, overviews = [], error = "", defaultModelLabel,
  onOpenConversation, onNewConversation, onRenameConversation, onDeleteConversation, onArchiveConversation,
}: {
  projects?: readonly Project[];
  activeProjectId?: string;
  activeConversationId?: string;
  overviews?: readonly ConversationOverview[];
  error?: string;
  defaultModelLabel?: string;
  onOpenConversation: (overview: ConversationOverview) => void;
  onNewConversation: (projectId?: string) => void;
  onRenameConversation: (conversationId: string, title: string) => Promise<unknown> | unknown;
  onDeleteConversation: (conversationId: string) => Promise<unknown> | unknown;
  onArchiveConversation?: (conversationId: string, archived: boolean) => Promise<unknown> | unknown;
}) {
  const [view, setView] = useState<"sessions" | "history">("sessions");
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<"all" | "running" | "pinned" | "archived">("all");
  const [renaming, setRenaming] = useState<{ id: string; title: string }>();
  const [titles, setTitles] = useState<Record<string, string>>({});
  const [removed, setRemoved] = useState<ReadonlySet<string>>(() => new Set());
  const [archived, setArchived] = useState<Record<string, boolean>>({});
  const [hits, setHits] = useState<{ query: string; list: ConversationSearchHit[] }>({ query: "", list: [] });
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});
  const [actionError, setActionError] = useState("");
  const [inboxOpen, setInboxOpen] = useState(false);
  const { pinned, isPinned, togglePin } = usePinnedConversations();
  const renamingRef = useRef(renaming);
  renamingRef.current = renaming;
  const committing = useRef(false);
  const [width, setWidth] = useState(readSidebarWidth);
  const stopResize = useRef<(() => void) | undefined>(undefined);

  useEffect(() => {
    try {
      localStorage.setItem(SIDEBAR_WIDTH_KEY, String(width));
    } catch {
      // 存储不可用时仅本次生效。
    }
  }, [width]);

  useEffect(() => () => {
    stopResize.current?.();
  }, []);

  function startResize(event: ReactPointerEvent<HTMLDivElement>) {
    if (event.button !== 0) return;
    event.preventDefault();
    stopResize.current?.();
    const startX = event.clientX;
    const startWidth = width;
    const move = (moveEvent: PointerEvent) => {
      setWidth(clampSidebarWidth(startWidth + moveEvent.clientX - startX));
    };
    const finish = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", finish);
      window.removeEventListener("pointercancel", finish);
      stopResize.current = undefined;
    };
    stopResize.current = finish;
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", finish);
  }

  const titleOf = useCallback((conversation: Conversation) => titles[conversation.id] ?? conversation.title, [titles]);
  const isArchived = useCallback((conversation: Conversation) => archived[conversation.id] ?? Boolean(conversation.archived), [archived]);
  const projectNameOf = useCallback((projectId?: string) => {
    if (!projectId) return "未归项目";
    return projects.find((project) => project.id === projectId)?.name ?? projectId;
  }, [projects]);

  useEffect(() => {
    const text = query.trim();
    if (text.length < 2) {
      setHits({ query: "", list: [] });
      return;
    }
    const controller = new AbortController();
    const timer = window.setTimeout(() => {
      searchConversations(text, 10, controller.signal).then(
        (list) => { if (!controller.signal.aborted) setHits({ query: text, list: Array.isArray(list) ? list : [] }); },
        () => { if (!controller.signal.aborted) setHits({ query: "", list: [] }); },
      );
    }, 200);
    return () => {
      window.clearTimeout(timer);
      controller.abort();
    };
  }, [query]);

  const activeCount = overviews.filter((item) => !removed.has(item.conversation.id) && isActive(item)).length;
  const attentionItems = overviews.filter((item) => {
    if (removed.has(item.conversation.id)) return false;
    return item.pendingQuestions > 0 || item.tasksBlocked > 0 || item.tasksAwaitingAnswer > 0
      || item.lastOutcome?.kind === "failed";
  });
  const archivedCount = overviews.filter((item) => !removed.has(item.conversation.id) && isArchived(item.conversation)).length;
  const term = query.trim().toLowerCase();
  const visible = overviews.filter((item) => {
    const id = item.conversation.id;
    if (removed.has(id)) return false;
    const itemArchived = isArchived(item.conversation);
    if (filter === "archived" ? !itemArchived : itemArchived) return false;
    if (filter === "running" && !isActive(item)) return false;
    if (filter === "pinned" && !isPinned(id)) return false;
    return !term || titleOf(item.conversation).toLowerCase().includes(term);
  });
  const contentHits = hits.query === query.trim() ? hits.list.filter((hit) => hit.matchedIn !== "title") : [];

  const groups = useMemo<ProjectGroup[]>(() => {
    const map = new Map<string, ProjectGroup>();
    for (const project of projects) map.set(project.id, { id: project.id, name: project.name, items: [] });
    for (const item of visible) {
      const projectId = item.conversation.projectId ?? "";
      if (!map.has(projectId)) {
        const name = projectId ? projects.find((project) => project.id === projectId)?.name ?? projectId : "未归项目";
        map.set(projectId, { id: projectId, name, items: [] });
      }
      map.get(projectId)!.items.push(item);
    }
    return [...map.values()]
      .map((group) => ({
        ...group,
        items: [...group.items].sort((a, b) => {
          const pinnedA = pinned.includes(a.conversation.id) ? 1 : 0;
          const pinnedB = pinned.includes(b.conversation.id) ? 1 : 0;
          if (pinnedA !== pinnedB) return pinnedB - pinnedA;
          return Date.parse(b.conversation.updatedAt || "") - Date.parse(a.conversation.updatedAt || "");
        }),
      }))
      .sort((a, b) => Number(!a.id) - Number(!b.id));
  }, [projects, visible, pinned]);

  const names = useMemo(() => new Map(projects.map((project) => [project.id, project.name])), [projects]);
  const historyGroups = useMemo(() => groupByProject(visible.map((item) => item.conversation), names), [visible, names]);

  async function commitRename(item: ConversationOverview) {
    const current = renamingRef.current;
    if (!current || committing.current) return;
    const title = current.title.trim();
    if (!title) {
      setRenaming(undefined);
      return;
    }
    if (title === titleOf(item.conversation)) {
      setRenaming(undefined);
      return;
    }
    committing.current = true;
    setActionError("");
    setTitles((previous) => ({ ...previous, [item.conversation.id]: title }));
    try {
      await onRenameConversation(item.conversation.id, title);
      committing.current = false;
      setRenaming(undefined);
    } catch (failure) {
      committing.current = false;
      setTitles((previous) => {
        const next = { ...previous };
        delete next[item.conversation.id];
        return next;
      });
      setActionError(errorText(failure));
    }
  }

  async function remove(item: ConversationOverview) {
    const id = item.conversation.id;
    setActionError("");
    setRemoved((previous) => new Set(previous).add(id));
    try {
      await onDeleteConversation(id);
    } catch (failure) {
      setRemoved((previous) => {
        const next = new Set(previous);
        next.delete(id);
        return next;
      });
      setActionError(errorText(failure));
    }
  }

  function open(conversation: Conversation) {
    const found = overviews.find((item) => item.conversation.id === conversation.id);
    if (found) {
      onOpenConversation(found);
      setView("sessions");
    }
  }

  async function toggleArchive(item: ConversationOverview) {
    const id = item.conversation.id;
    const next = !isArchived(item.conversation);
    setActionError("");
    setArchived((previous) => ({ ...previous, [id]: next }));
    try {
      await onArchiveConversation?.(id, next);
    } catch (failure) {
      setArchived((previous) => {
        const copy = { ...previous };
        delete copy[id];
        return copy;
      });
      setActionError(errorText(failure));
    }
  }

  function openHit(hit: ConversationSearchHit) {
    const found = overviews.find((item) => item.conversation.id === hit.conversationId);
    if (!found) return;
    onOpenConversation(found);
    setView("sessions");
  }

  const rowClass = "flex min-w-0 flex-1 items-center gap-2 rounded-md px-2 py-1.5 text-left text-[13px] outline-none transition-colors hover:bg-sidebar-accent focus-visible:ring-2 focus-visible:ring-ring/40 aria-[current=true]:bg-sidebar-accent aria-[current=true]:font-medium aria-[current=true]:text-sidebar-foreground aria-[current=true]:shadow-[inset_2px_0_0_var(--primary)]";

  return (
    <>
      <aside aria-label="会话侧栏" style={{ width }} className="flex h-full shrink-0 select-none flex-col border-r border-sidebar-border bg-sidebar">
      <header className="flex h-11 shrink-0 items-center gap-1.5 border-b border-sidebar-border px-2.5">
        <BrandMark className="size-5 shrink-0 rounded-md [&_svg]:size-3" />
        <span className="min-w-0 flex-1 truncate text-[13px] font-semibold tracking-[-0.01em]">会话</span>
        <Popover open={inboxOpen} onOpenChange={setInboxOpen}>
          <Tooltip>
            <TooltipTrigger asChild>
              <PopoverTrigger asChild>
                <Button type="button" size="icon-sm" variant="ghost" aria-label="待处理" className="relative">
                  <Inbox />
                  {attentionItems.length > 0 && (
                    <span aria-hidden="true"
                      className="pointer-events-none absolute -top-0.5 -right-0.5 flex h-3.5 min-w-3.5 items-center justify-center rounded-full bg-warning px-0.5 text-[9px] font-medium text-background tabular-nums">
                      {attentionItems.length}
                    </span>
                  )}
                </Button>
              </PopoverTrigger>
            </TooltipTrigger>
            <TooltipContent>待处理</TooltipContent>
          </Tooltip>
          <PopoverContent align="start" collisionPadding={8} className="w-72 gap-1 p-1.5">
            <PopoverTitle className="px-1.5 py-1 text-xs font-medium text-muted-foreground">待处理</PopoverTitle>
            {attentionItems.length > 0 ? (
              <ul className="flex max-h-80 flex-col gap-px overflow-y-auto">
                {attentionItems.map((item) => {
                  const conversation = item.conversation;
                  const running = item.running || item.runningSubAgents > 0;
                  return (
                    <li key={conversation.id}>
                      <button type="button"
                        onClick={() => {
                          setInboxOpen(false);
                          onOpenConversation(item);
                        }}
                        className="flex w-full min-w-0 flex-col gap-1 rounded-md px-2 py-1.5 text-left outline-none transition-colors hover:bg-sidebar-accent focus-visible:ring-2 focus-visible:ring-ring/40">
                        <span className="flex min-w-0 items-center gap-1.5 text-[11px] text-muted-foreground">
                          <FolderKanban aria-hidden="true" className="size-3 shrink-0" />
                          <span className="min-w-0 truncate">{projectNameOf(conversation.projectId)}</span>
                        </span>
                        <span className="min-w-0 truncate text-[13px]">{titleOf(conversation)}</span>
                        <span className="flex flex-wrap items-center gap-1">
                          {running && <WorkbenchStatus tone="info">执行中</WorkbenchStatus>}
                          {item.pendingQuestions > 0 && <WorkbenchStatus tone="warning">{`待回答 ${item.pendingQuestions}`}</WorkbenchStatus>}
                          {item.tasksBlocked > 0 && <WorkbenchStatus tone="warning">{`受阻 ${item.tasksBlocked}`}</WorkbenchStatus>}
                          {item.tasksAwaitingAnswer > 0 && item.pendingQuestions === 0 && (
                            <WorkbenchStatus tone="warning">{`待答复 ${item.tasksAwaitingAnswer}`}</WorkbenchStatus>
                          )}
                          {item.lastOutcome?.kind === "failed" && <WorkbenchStatus tone="danger">执行失败</WorkbenchStatus>}
                        </span>
                      </button>
                    </li>
                  );
                })}
              </ul>
            ) : (
              <p className="px-2 py-2 text-xs text-muted-foreground">暂无待处理</p>
            )}
          </PopoverContent>
        </Popover>
        <Tooltip>
          <TooltipTrigger asChild>
            <Button type="button" size="icon-sm" variant="ghost" aria-label="新对话" onClick={() => onNewConversation()}>
              <SquarePen />
            </Button>
          </TooltipTrigger>
          <TooltipContent>新对话 <Kbd>Ctrl N</Kbd></TooltipContent>
        </Tooltip>
        <Tooltip>
          <TooltipTrigger asChild>
            <Button type="button" size="icon-sm" variant="ghost" aria-label="对话历史" aria-pressed={view === "history"}
              className="aria-pressed:bg-sidebar-accent aria-pressed:text-sidebar-foreground"
              onClick={() => setView((current) => current === "history" ? "sessions" : "history")}>
              <HistoryIcon />
            </Button>
          </TooltipTrigger>
          <TooltipContent>对话历史</TooltipContent>
        </Tooltip>
      </header>
      <div className="grid shrink-0 gap-1.5 border-b border-sidebar-border px-2 py-2">
        <Input aria-label="搜索对话" placeholder="搜索对话" value={query}
          onChange={(event) => setQuery(event.currentTarget.value)}
          className="h-7 rounded-md bg-background/60 text-xs" />
        <div role="group" aria-label="筛选对话" className="flex items-center gap-1">
          <Button type="button" size="xs" variant="ghost" aria-pressed={filter === "all"}
            className="rounded-full px-2 text-[11px] aria-pressed:bg-sidebar-accent aria-pressed:text-sidebar-foreground"
            onClick={() => setFilter("all")}>全部</Button>
          <Button type="button" size="xs" variant="ghost" aria-pressed={filter === "running"}
            className="rounded-full px-2 text-[11px] aria-pressed:bg-sidebar-accent aria-pressed:text-sidebar-foreground"
            onClick={() => setFilter("running")}>运行中</Button>
          <Button type="button" size="xs" variant="ghost" aria-pressed={filter === "pinned"}
            className="rounded-full px-2 text-[11px] aria-pressed:bg-sidebar-accent aria-pressed:text-sidebar-foreground"
            onClick={() => setFilter("pinned")}>已置顶</Button>
          <Button type="button" size="xs" variant="ghost" aria-pressed={filter === "archived"} aria-label="已归档"
            className="ml-auto gap-1 rounded-full px-2 text-[11px] aria-pressed:bg-sidebar-accent aria-pressed:text-sidebar-foreground"
            onClick={() => setFilter("archived")}>
            已归档
            {archivedCount > 0 && (
              <span aria-hidden="true" className="rounded-full bg-sidebar-accent px-1 text-[10px] tabular-nums text-muted-foreground">
                {archivedCount}
              </span>
            )}
          </Button>
        </div>
      </div>
      {error && <p className="px-3 py-2 text-xs text-muted-foreground">{error}</p>}
      {actionError && <p role="alert" className="px-3 py-2 text-xs text-destructive wrap-anywhere">{actionError}</p>}
      <div className="min-h-0 flex-1 overflow-y-auto p-1.5">
        {view === "history" ? (
          <nav aria-label="全部对话历史" className="flex flex-col gap-2">
            {historyGroups.map((group) => (
              <section key={group.id || "unassigned"} className="min-w-0">
                <h3 className="truncate px-2 py-1 text-xs font-medium text-muted-foreground">{group.name}</h3>
                <ul className="flex flex-col gap-px">
                  {group.items.map((conversation) => {
                    const current = conversation.id === activeConversationId;
                    return (
                      <li key={conversation.id}>
                        <button type="button" aria-current={current ? "true" : undefined} onClick={() => open(conversation)}
                          data-slot="sidebar-session-row" className={rowClass}>
                          <MessageSquare aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
                          <span className="min-w-0 flex-1 truncate">{titleOf(conversation)}</span>
                          <span className="shrink-0 text-[11px] text-muted-foreground">{relativeTime(conversation.updatedAt)}</span>
                        </button>
                      </li>
                    );
                  })}
                </ul>
              </section>
            ))}
            {historyGroups.length === 0 && <p className="px-2 py-3 text-xs text-muted-foreground">暂无会话</p>}
          </nav>
        ) : (
          <nav aria-label="项目和会话" className="flex flex-col gap-3">
            {groups.map((group) => {
              const groupKey = group.id || "unassigned";
              const groupCollapsed = Boolean(collapsed[groupKey]);
              return (
              <section key={groupKey} className="min-w-0" aria-label={group.name}>
                <div className={cn("flex min-w-0 items-center gap-1 rounded-lg px-1 py-1", group.id === activeProjectId ? "bg-sidebar-accent/70 text-sidebar-foreground" : "text-muted-foreground")}>
                  <button type="button" aria-expanded={!groupCollapsed}
                    onClick={() => setCollapsed((previous) => ({ ...previous, [groupKey]: !previous[groupKey] }))}
                    className="flex min-w-0 flex-1 items-center gap-1.5 rounded-md px-1 py-0.5 text-left outline-none transition-colors hover:bg-sidebar-accent/60 focus-visible:ring-2 focus-visible:ring-ring/40">
                    {groupCollapsed
                      ? <ChevronRight aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
                      : <ChevronDown aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />}
                    <span aria-hidden="true" className="flex size-5 shrink-0 items-center justify-center rounded-md border border-sidebar-border bg-sidebar">
                      <FolderKanban className="size-3 text-muted-foreground" />
                    </span>
                    <span className="min-w-0 flex-1 truncate text-[11px] font-semibold tracking-wide">{group.name}</span>
                    <span aria-hidden="true" className="shrink-0 rounded-full bg-sidebar-accent px-1.5 text-[10px] tabular-nums text-muted-foreground">
                      {group.items.length}
                    </span>
                  </button>
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <Button type="button" size="icon-xs" variant="ghost" aria-label={`在 ${group.name} 新建会话`}
                        onClick={() => onNewConversation(group.id || undefined)}>
                        <Plus />
                      </Button>
                    </TooltipTrigger>
                    <TooltipContent>{`在 ${group.name} 新建会话`}</TooltipContent>
                  </Tooltip>
                </div>
                {!groupCollapsed && (group.items.length > 0 ? (
                  <ul className="flex flex-col gap-px">
                    {group.items.map((item) => {
                      const conversation = item.conversation;
                      const title = titleOf(conversation);
                      const current = conversation.id === activeConversationId;
                      const isRenaming = renaming?.id === conversation.id;
                      const running = item.running || item.runningSubAgents > 0;
                      return (
                        <li key={conversation.id} className="group/session relative flex min-w-0 items-center gap-0.5">
                          {isRenaming ? (
                            <form className="flex min-w-0 flex-1 items-center gap-1 px-1 py-0.5"
                              onSubmit={(event) => { event.preventDefault(); void commitRename(item); }}>
                              <input autoFocus aria-label="重命名对话" value={renaming.title} maxLength={120}
                                onChange={(event) => setRenaming({ id: conversation.id, title: event.currentTarget.value })}
                                onKeyDown={(event) => {
                                  if (event.key === "Escape") {
                                    event.preventDefault();
                                    setRenaming(undefined);
                                  }
                                }}
                                className="h-7 min-w-0 flex-1 rounded-md border border-input bg-background px-2 text-[13px] outline-none focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/30" />
                              <Button type="submit" size="icon-xs" variant="ghost" aria-label="保存名称"><Check /></Button>
                              <Button type="button" size="icon-xs" variant="ghost" aria-label="取消重命名" onClick={() => setRenaming(undefined)}><X /></Button>
                            </form>
                          ) : (
                            <>
                              <button type="button" aria-current={current ? "true" : undefined}
                                data-slot="sidebar-session-row"
                                onClick={() => onOpenConversation(item)} className={cn(rowClass, "flex-col items-stretch gap-1 py-1.5 group-hover/session:pr-[6.25rem] group-focus-within/session:pr-[6.25rem]")}>
                                <span className="flex min-w-0 items-center gap-2">
                                  <span className={cn("flex size-2 shrink-0 items-center justify-center rounded-full",
                                    running ? "bg-info" : item.lastOutcome?.kind === "failed" ? "bg-destructive/60" : "bg-transparent")}
                                    aria-hidden="true" />
                                  <span className="min-w-0 flex-1 truncate">{title}</span>
                                  {isPinned(conversation.id) && <Pin aria-hidden="true" className="size-3 shrink-0 text-muted-foreground" />}
                                  {item.tasksTotal > 0 && !running && (
                                    <span className="shrink-0 text-[11px] text-muted-foreground tabular-nums">{`${item.tasksDone}/${item.tasksTotal}`}</span>
                                  )}
                                </span>
                                {(running || item.pendingQuestions > 0 || item.tasksBlocked > 0 || (item.tasksAwaitingAnswer > 0 && item.pendingQuestions === 0)) && (
                                  <span className="flex flex-wrap items-center gap-1 pl-4">
                                    {running && <WorkbenchStatus tone="info">执行中</WorkbenchStatus>}
                                    {item.pendingQuestions > 0 && <WorkbenchStatus tone="warning">{`待回答 ${item.pendingQuestions}`}</WorkbenchStatus>}
                                    {item.tasksBlocked > 0 && <WorkbenchStatus tone="warning">{`受阻 ${item.tasksBlocked}`}</WorkbenchStatus>}
                                    {item.tasksAwaitingAnswer > 0 && item.pendingQuestions === 0 && (
                                      <WorkbenchStatus tone="warning">{`待答复 ${item.tasksAwaitingAnswer}`}</WorkbenchStatus>
                                    )}
                                  </span>
                                )}
                              </button>
                              <div className="pointer-events-none absolute top-1 right-1 flex shrink-0 items-center rounded-md bg-sidebar/90 ring-1 ring-sidebar-border/80 backdrop-blur-sm opacity-0 transition-opacity group-hover/session:pointer-events-auto group-hover/session:opacity-100 focus-within:pointer-events-auto focus-within:opacity-100">
                                <Button type="button" size="icon-xs" variant="ghost"
                                  aria-label={isPinned(conversation.id) ? `取消置顶 ${title}` : `置顶对话 ${title}`}
                                  onClick={() => togglePin(conversation.id)}>
                                  {isPinned(conversation.id) ? <PinOff /> : <Pin />}
                                </Button>
                                <Button type="button" size="icon-xs" variant="ghost" aria-label={`重命名对话 ${title}`}
                                  onClick={() => setRenaming({ id: conversation.id, title })}><Pencil /></Button>
                                <Button type="button" size="icon-xs" variant="ghost" disabled={running}
                                  aria-label={isArchived(conversation) ? "取消归档" : "归档对话"}
                                  onClick={() => void toggleArchive(item)}>
                                  {isArchived(conversation) ? <ArchiveRestore /> : <Archive />}
                                </Button>
                                <Button type="button" size="icon-xs" variant="ghost" aria-label={`删除对话 ${title}`}
                                  onClick={() => void remove(item)}><Trash2 /></Button>
                              </div>
                            </>
                          )}
                        </li>
                      );
                    })}
                  </ul>
                ) : (
                  <p className="flex items-center gap-1 px-3 py-1 text-[11px] text-muted-foreground/70">暂无会话</p>
                ))}
              </section>
              );
            })}
            {groups.length === 0 && <p className="px-2 py-3 text-xs text-muted-foreground">暂无会话</p>}
          </nav>
        )}
        {view === "sessions" && contentHits.length > 0 && (
          <section aria-label="消息匹配" className="mt-3 min-w-0">
            <h3 className="px-2 py-1 text-xs font-medium text-muted-foreground">消息匹配</h3>
            <ul className="flex flex-col gap-px">
              {contentHits.map((hit, index) => (
                <li key={`${hit.conversationId}:${hit.eventSeq ?? index}`}>
                  <button type="button" onClick={() => openHit(hit)}
                    className={cn(rowClass, "flex-col items-stretch gap-0.5 py-1.5")}>
                    <span className="flex min-w-0 items-center gap-1.5">
                      <MessageSquare aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
                      <span className="min-w-0 flex-1 truncate">{hit.title}</span>
                      <span className="shrink-0 rounded-full bg-muted px-1.5 text-[10px] text-muted-foreground">
                        {hit.matchedIn === "user" ? "我" : hit.matchedIn === "assistant" ? "Agent" : "标题"}
                      </span>
                    </span>
                    <span className="line-clamp-2 pl-5 text-[11px]/4 text-muted-foreground wrap-anywhere">{hit.snippet}</span>
                  </button>
                </li>
              ))}
            </ul>
          </section>
        )}
      </div>
      <footer className="flex shrink-0 items-center gap-1.5 border-t border-sidebar-border px-2.5 py-2">
        {activeCount > 0 && (
          <Button type="button" size="xs" variant="ghost" aria-label={`运行中的对话 ${activeCount}`}
            className="h-6 gap-1 rounded-full bg-info-soft px-2 text-[11px] text-info"
            onClick={() => setFilter("running")}>
            <span aria-hidden="true" className="size-1.5 rounded-full bg-info" />
            {`运行中 ${activeCount}`}
          </Button>
        )}
        <span aria-label="当前默认模型" title={defaultModelLabel}
          className="ml-auto min-w-0 truncate text-[11px] text-muted-foreground">
          {defaultModelLabel ?? "未配置模型"}
        </span>
      </footer>
      </aside>
      <div role="separator" aria-orientation="vertical" aria-label="调整会话侧栏宽度"
        onPointerDown={startResize} onDoubleClick={() => setWidth(SIDEBAR_WIDTH_DEFAULT)}
        className="h-full w-1 shrink-0 cursor-col-resize touch-none bg-transparent transition-colors hover:bg-foreground/20 active:bg-foreground/40" />
    </>
  );
}
