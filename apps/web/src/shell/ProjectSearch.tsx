import {
  FileSpreadsheet, FolderKanban, FolderOpen, Keyboard, Layers, ListOrdered, MessageSquare, Palette, PanelLeftClose, PanelRightClose,
  Search, Settings, SquarePen,
} from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList, CommandShortcut } from "@/components/ui/command";
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogTrigger } from "@/components/ui/dialog";
import { Kbd } from "@/components/ui/kbd";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { searchConversations, type ConversationOverview, type ConversationSearchHit } from "../lib/chat";
import { originLabel, stateLabels } from "../lib/labels";
import { useDensityPreference, useThemePreference, type ThemeMode, type UiDensity } from "../lib/preferences";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";

const SETTINGS_SECTIONS = [
  { id: "settings-models", label: "模型服务", keywords: "模型 服务 provider 密钥 上下文 温度 推理" },
  { id: "settings-agents", label: "Agent 运行", keywords: "agent 子 模式 并发 超时 空闲 指令" },
  { id: "settings-prompts", label: "提示词模板", keywords: "提示词 模板 prompt 快捷指令" },
  { id: "settings-capabilities", label: "内置工具与技能", keywords: "工具 技能 tool skill mcp capabilities" },
  { id: "settings-usage", label: "用量统计", keywords: "用量 统计 轮次 工具 模型 usage stats" },
  { id: "settings-appearance", label: "外观与交互", keywords: "外观 主题 密度 字号 发送 通知 提示音" },
  { id: "settings-network", label: "网络与代理", keywords: "网络 代理 proxy 地址" },
  { id: "settings-storage", label: "存储与诊断", keywords: "存储 缓存 清理 诊断 导出 storage diagnostics" },
  { id: "settings-keys", label: "快捷键", keywords: "快捷键 keyboard 按键" },
] as const;

function matchedLabel(matchedIn: string) {
  if (matchedIn === "user") return "我";
  if (matchedIn === "assistant") return "Agent";
  if (matchedIn === "title") return "标题";
  return matchedIn;
}

export function ProjectSearch({
  project, projects = [], revisions = [], overviews = [], currentConversationId,
  onOperation, onRevision, onSelectProject, onOpenConversation, onNewConversation, onOpenFolder,
  onOpenSettingsSection, onToggleSidebar, onTogglePanel, onOpenShortcuts,
}: {
  project?: Project;
  projects?: readonly Project[];
  revisions?: readonly Revision[];
  overviews?: readonly ConversationOverview[];
  currentConversationId?: string;
  onOperation: (id: string) => void;
  onRevision: (number: number) => void;
  onSelectProject?: (id: string) => void;
  onOpenConversation?: (overview: ConversationOverview) => void;
  onNewConversation?: () => void;
  onOpenFolder?: () => void;
  onOpenSettingsSection?: (sectionId: string) => void;
  onToggleSidebar?: () => void;
  onTogglePanel?: () => void;
  onOpenShortcuts?: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<{ query: string; list: ConversationSearchHit[] }>({ query: "", list: [] });
  const route = project?.route ?? [];
  const names = useMemo(() => new Map(projects.map((item) => [item.id, item.name])), [projects]);
  const { theme, setTheme } = useThemePreference();
  const { density, setDensity } = useDensityPreference();
  const themeLabel = theme === "light" ? "浅色" : theme === "dark" ? "深色" : "跟随系统";
  const nextTheme: ThemeMode = theme === "light" ? "dark" : theme === "dark" ? "system" : "light";
  const densityLabel = density === "compact" ? "紧凑" : "舒适";
  const nextDensity: UiDensity = density === "compact" ? "comfortable" : "compact";

  useEffect(() => {
    const key = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.repeat || event.shiftKey || event.altKey ||
        !(event.ctrlKey || event.metaKey) || event.key.toLowerCase() !== "k" || document.querySelector('[role="dialog"][data-state="open"]')) return;
      event.preventDefault();
      setOpen(true);
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, []);

  useEffect(() => {
    if (!open) {
      setQuery("");
      setHits({ query: "", list: [] });
    }
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const text = query.trim();
    if (text.length < 2) {
      setHits({ query: "", list: [] });
      return;
    }
    const controller = new AbortController();
    const timer = window.setTimeout(() => {
      searchConversations(text, 8, controller.signal).then(
        (list) => { if (!controller.signal.aborted) setHits({ query: text, list: Array.isArray(list) ? list : [] }); },
        () => { if (!controller.signal.aborted) setHits({ query: "", list: [] }); },
      );
    }, 200);
    return () => {
      window.clearTimeout(timer);
      controller.abort();
    };
  }, [open, query]);

  const text = query.trim();
  const messageHits = hits.query === text
    ? hits.list.filter((hit) => hit.matchedIn !== "title" || !overviews.some((item) => item.conversation.id === hit.conversationId))
    : [];

  function openHit(hit: ConversationSearchHit) {
    const found = overviews.find((item) => item.conversation.id === hit.conversationId);
    if (!found) return;
    setOpen(false);
    onOpenConversation?.(found);
  }

  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <Tooltip>
        <TooltipTrigger asChild>
          <DialogTrigger asChild>
            <Button variant="ghost" size="sm" aria-label="查找工序或修订"
              className="h-7 gap-1.5 px-2 text-xs text-muted-foreground hover:text-foreground">
              <Search aria-hidden="true" className="size-3.5" />
              <span className="hidden md:inline">查找…</span>
              <Kbd className="hidden md:inline-flex">Ctrl K</Kbd>
            </Button>
          </DialogTrigger>
        </TooltipTrigger>
        <TooltipContent>查找工序或修订 <Kbd>Ctrl K</Kbd></TooltipContent>
      </Tooltip>
      <DialogContent aria-describedby={undefined} showCloseButton={false} className="top-[20%] translate-y-0 gap-0 p-1 sm:max-w-lg">
        <DialogHeader className="sr-only"><DialogTitle>查找工序或修订</DialogTitle></DialogHeader>
        <Command loop label="查找工序或修订">
          <CommandInput placeholder="工序、修订、消息或设置" value={query} onValueChange={setQuery} />
          <CommandList className="max-h-[50dvh]">
            <CommandEmpty>没有匹配项</CommandEmpty>
            {route.length > 0 && <CommandGroup heading="工序">
              {route.map((operation) => (
                <CommandItem key={operation.id} value={`op:${operation.id}`}
                  keywords={[operation.code, operation.name, stateLabels[operation.state.kind]]}
                  onSelect={() => { setOpen(false); onOperation(operation.id); }}>
                  <ListOrdered aria-hidden="true" className="text-muted-foreground" />
                  <code className="font-mono text-xs">{operation.code}</code>
                  <span className="min-w-0 flex-1 truncate">{operation.name}</span>
                  <CommandShortcut>{stateLabels[operation.state.kind]}</CommandShortcut>
                </CommandItem>
              ))}
            </CommandGroup>}
            {revisions.length > 0 && <CommandGroup heading="修订">
              {[...revisions].sort((a, b) => b.number - a.number).map((revision) => (
                <CommandItem key={revision.number} value={`R${revision.number}`}
                  keywords={["修订", String(revision.number), originLabel(revision.origin)]}
                  onSelect={() => { setOpen(false); onRevision(revision.number); }}>
                  <FileSpreadsheet aria-hidden="true" className="text-muted-foreground" />
                  <code className="font-mono text-xs">R{revision.number}</code>
                  <span>{originLabel(revision.origin)}</span>
                </CommandItem>
              ))}
            </CommandGroup>}
            {messageHits.length > 0 && <CommandGroup heading="消息内容">
              {messageHits.map((hit, index) => (
                <CommandItem key={`${hit.conversationId}:${hit.eventSeq ?? index}`}
                  value={`hit:${hit.conversationId}:${hit.eventSeq ?? index}`}
                  keywords={[hit.title, hit.snippet, hit.matchedIn, text]}
                  onSelect={() => openHit(hit)}>
                  <MessageSquare aria-hidden="true" className="mt-0.5 text-muted-foreground" />
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="flex min-w-0 items-center gap-1.5">
                      <span className="min-w-0 truncate">{hit.title}</span>
                      <span className="shrink-0 rounded-full bg-muted px-1.5 text-[10px] text-muted-foreground">{matchedLabel(hit.matchedIn)}</span>
                    </span>
                    <span className="truncate text-xs text-muted-foreground">{hit.snippet}</span>
                  </span>
                </CommandItem>
              ))}
            </CommandGroup>}
            {overviews.length > 0 && <CommandGroup heading="切换对话">
              {overviews.map((item) => {
                const conversation = item.conversation;
                const projectName = conversation.projectId ? names.get(conversation.projectId) : undefined;
                const current = conversation.id === currentConversationId;
                return (
                  <CommandItem key={conversation.id} value={`conversation:${conversation.id}`}
                    keywords={[conversation.title, projectName ?? "", current ? "当前" : ""]}
                    onSelect={() => { setOpen(false); onOpenConversation?.(item); }}>
                    <MessageSquare aria-hidden="true" className="text-muted-foreground" />
                    <span className="min-w-0 flex-1 truncate">{conversation.title}</span>
                    {projectName && <CommandShortcut>{projectName}</CommandShortcut>}
                    {item.running && <span className="shrink-0 text-[11px] text-info">执行中</span>}
                    {item.pendingQuestions > 0 && <span className="shrink-0 text-[11px] text-warning">{`待回答 ${item.pendingQuestions}`}</span>}
                  </CommandItem>
                );
              })}
            </CommandGroup>}
            {projects.length > 1 && <CommandGroup heading="切换项目">
              {(() => {
                const counts = new Map<string, number>();
                for (const item of projects) counts.set(item.name, (counts.get(item.name) ?? 0) + 1);
                return projects.map((item) => {
                  const duplicated = (counts.get(item.name) ?? 0) > 1;
                  const hint = duplicated ? (item.folder || [item.model, item.revision].filter(Boolean).join(" · ") || item.id) : undefined;
                  return (
                    <CommandItem key={item.id} value={`project:${item.id}`} keywords={[item.name, item.folder ?? "", item.model]}
                      onSelect={() => { setOpen(false); onSelectProject?.(item.id); }}>
                      <FolderKanban aria-hidden="true" className="shrink-0 text-muted-foreground" />
                      <span className="flex min-w-0 flex-1 flex-col">
                        <span className="truncate">{item.name}</span>
                        {hint && <span className="truncate font-mono text-[11px] text-muted-foreground">{hint}</span>}
                      </span>
                      {item.id === project?.id && <CommandShortcut>当前</CommandShortcut>}
                    </CommandItem>
                  );
                });
              })()}
            </CommandGroup>}
            {onOpenSettingsSection && <CommandGroup heading="设置">
              {SETTINGS_SECTIONS.map((section) => (
                <CommandItem key={section.id} value={`settings:${section.id}`}
                  keywords={[section.label, section.keywords]}
                  onSelect={() => { setOpen(false); onOpenSettingsSection(section.id); }}>
                  <Settings aria-hidden="true" className="text-muted-foreground" />
                  <span className="min-w-0 flex-1 truncate">{section.label}</span>
                </CommandItem>
              ))}
            </CommandGroup>}
            <CommandGroup heading="操作">
              {onNewConversation && (
                <CommandItem value="action:new-conversation" keywords={["新对话", "新建"]}
                  onSelect={() => { setOpen(false); onNewConversation(); }}>
                  <SquarePen aria-hidden="true" className="text-muted-foreground" />
                  <span>新对话</span>
                  <CommandShortcut>Ctrl N</CommandShortcut>
                </CommandItem>
              )}
              {onOpenFolder && (
                <CommandItem value="action:open-folder" keywords={["打开项目文件夹", "文件夹"]}
                  onSelect={() => { setOpen(false); onOpenFolder(); }}>
                  <FolderOpen aria-hidden="true" className="text-muted-foreground" />
                  <span>打开项目文件夹</span>
                </CommandItem>
              )}
              <CommandItem value="action:theme" keywords={["切换主题", "主题", "浅色", "深色", "跟随系统"]}
                onSelect={() => { setOpen(false); setTheme(nextTheme); }}>
                <Palette aria-hidden="true" className="text-muted-foreground" />
                <span>切换主题</span>
                <CommandShortcut>{themeLabel}</CommandShortcut>
              </CommandItem>
              <CommandItem value="action:density" keywords={["切换界面密度", "密度", "舒适", "紧凑"]}
                onSelect={() => { setOpen(false); setDensity(nextDensity); }}>
                <Layers aria-hidden="true" className="text-muted-foreground" />
                <span>切换界面密度</span>
                <CommandShortcut>{densityLabel}</CommandShortcut>
              </CommandItem>
              {onToggleSidebar && (
                <CommandItem value="action:toggle-sidebar" keywords={["切换侧栏", "侧栏"]}
                  onSelect={() => { setOpen(false); onToggleSidebar(); }}>
                  <PanelLeftClose aria-hidden="true" className="text-muted-foreground" />
                  <span>切换侧栏</span>
                  <CommandShortcut>Ctrl B</CommandShortcut>
                </CommandItem>
              )}
              {onTogglePanel && (
                <CommandItem value="action:toggle-panel" keywords={["切换右侧面板", "右侧面板", "画布"]}
                  onSelect={() => { setOpen(false); onTogglePanel(); }}>
                  <PanelRightClose aria-hidden="true" className="text-muted-foreground" />
                  <span>切换右侧面板</span>
                  <CommandShortcut>Ctrl \</CommandShortcut>
                </CommandItem>
              )}
              {onOpenShortcuts && (
                <CommandItem value="action:shortcuts" keywords={["快捷键速查", "快捷键"]}
                  onSelect={() => { setOpen(false); onOpenShortcuts(); }}>
                  <Keyboard aria-hidden="true" className="text-muted-foreground" />
                  <span>快捷键速查</span>
                  <CommandShortcut>?</CommandShortcut>
                </CommandItem>
              )}
            </CommandGroup>
          </CommandList>
        </Command>
      </DialogContent>
    </Dialog>
  );
}
