import {
  Archive, BarChart3, Bot, ChevronDown, Circle, CircleCheck, Download, Eye, EyeOff, FileText, Globe, HardDrive, Keyboard, OctagonAlert,
  Palette, Pencil, Plug, Plus, RefreshCw, Search, Trash2, Upload, Wrench, X, type LucideIcon,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Empty, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { Kbd } from "@/components/ui/kbd";
import { Label } from "@/components/ui/label";
import { Spinner } from "@/components/ui/spinner";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableFooter, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Textarea } from "@/components/ui/textarea";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import {
  ApiError, cleanSystemStorage, errorText, getSystemDiagnostics, getSystemStorage,
} from "../../lib/api";
import {
  addPromptTemplate, playChime, requestNotificationPermission, setNotificationPrefs, useDensityPreference, useFontScalePreference,
  useNotificationPrefs, usePromptTemplates, useSendKeyPreference, useThemePreference,
  type FontScale, type SendKey, type ThemeMode, type UiDensity,
} from "../../lib/preferences";
import {
  consumeSettingsSectionRequest, fetchProviderModels, getChatCapabilities, getChatSettings, getSystemUsage, onSettingsSectionRequest,
  removeProvider, requestSettingsSection, saveProvider, testProvider, updateChatSettings,
  type ApiFormat, type ChatCapabilities, type ChatCapabilityTool, type ExtendedChatSettings, type ExtendedChatSettingsPatch,
  type ExtendedModelProvider, type ExtendedModelSpec, type HttpHeader, type ReasoningEffort, type UsageSummary,
} from "../../lib/chat";
import { useResource } from "../../lib/useResource";
import type { ChatMode } from "../../model/ChatMode";
import type { ConnectionTest } from "../../model/ConnectionTest";
import type { ModelRef } from "../../model/ModelRef";
import { requestShortcuts } from "../../shell/ShortcutsDialog";
import { formatTokens, providerPresets, testSummary } from "./providers";
import { SettingRow, SettingSection, StorageBar, formatBytes } from "./SettingChrome";

/** 服务端没有启用对话 Agent 时设置接口回 503，页面显示空状态。 */
type Loaded = { kind: "ready"; settings: ExtendedChatSettings } | { kind: "off"; message: string };

function loadSettings(signal: AbortSignal): Promise<Loaded> {
  return getChatSettings(signal).then(
    (settings): Loaded => ({ kind: "ready", settings }),
    (error: unknown): Loaded => {
      if (error instanceof ApiError && error.status === 503) return { kind: "off", message: error.message };
      throw error;
    },
  );
}

const loadStorage = (signal: AbortSignal) => getSystemStorage(signal).catch(() => null);
const loadCapabilities = (signal: AbortSignal) => getChatCapabilities(signal).catch(() => null);
const usageCount = (value: unknown) => typeof value === "number" && Number.isFinite(value) ? value : 0;
const loadUsage = (signal: AbortSignal): Promise<UsageSummary | null> => getSystemUsage(signal).then((raw) => ({
  conversations: usageCount(raw?.conversations),
  archivedConversations: usageCount(raw?.archivedConversations),
  turns: usageCount(raw?.turns),
  completedTurns: usageCount(raw?.completedTurns),
  failedTurns: usageCount(raw?.failedTurns),
  stoppedTurns: usageCount(raw?.stoppedTurns),
  toolCalls: usageCount(raw?.toolCalls),
  subAgents: usageCount(raw?.subAgents),
  pageWrites: usageCount(raw?.pageWrites),
  byModel: Array.isArray(raw?.byModel) ? raw.byModel : [],
}), () => null);

type SectionId =
  | "settings-models" | "settings-agents" | "settings-prompts" | "settings-capabilities" | "settings-usage"
  | "settings-appearance" | "settings-network" | "settings-storage" | "settings-keys";

const NAV_GROUPS: { title: string; items: { id: SectionId; label: string; icon: LucideIcon; keywords: string }[] }[] = [
  {
    title: "模型与 Agent",
    items: [
      { id: "settings-models", label: "模型服务", icon: Plug, keywords: "模型 服务 provider api 密钥 上下文 温度 推理 top-p" },
      { id: "settings-agents", label: "Agent 运行", icon: Bot, keywords: "agent 子 模式 并发 超时 空闲 重复 指令" },
      { id: "settings-prompts", label: "提示词模板", icon: FileText, keywords: "提示词 模板 prompt 快捷指令" },
      { id: "settings-capabilities", label: "内置工具与技能", icon: Wrench, keywords: "工具 技能 tool skill mcp capabilities" },
    ],
  },
  {
    title: "通用与桌面",
    items: [
      { id: "settings-usage", label: "用量统计", icon: BarChart3, keywords: "用量 统计 轮次 工具 模型 usage stats" },
      { id: "settings-appearance", label: "外观与交互", icon: Palette, keywords: "外观 主题 密度 字号 发送 快捷键 通知 提示音" },
      { id: "settings-network", label: "网络与代理", icon: Globe, keywords: "网络 代理 proxy 地址" },
      { id: "settings-storage", label: "存储与诊断", icon: HardDrive, keywords: "存储 缓存 清理 诊断 导出 storage diagnostics" },
      { id: "settings-keys", label: "快捷键", icon: Keyboard, keywords: "快捷键 keyboard 按键" },
    ],
  },
];

const THEME_OPTIONS: [ThemeMode, string][] = [["system", "跟随系统"], ["light", "浅色"], ["dark", "深色"]];
const DENSITY_OPTIONS: [UiDensity, string][] = [["comfortable", "舒适"], ["compact", "紧凑"]];
const FONT_SCALE_OPTIONS: [FontScale, string][] = [["sm", "小"], ["md", "标准"], ["lg", "大"]];
const SEND_KEY_OPTIONS: [SendKey, string][] = [["enter", "Enter 发送"], ["ctrl-enter", "Ctrl+Enter 发送"]];

const shortcuts: [string, string[]][] = [
  ["切换侧栏", ["Ctrl", "B"]],
  ["切换右侧面板", ["Ctrl", "\\"]],
  ["查找工序或修订", ["Ctrl", "K"]],
  ["模型与设置", ["Ctrl", ","]],
  ["新对话", ["Ctrl", "N"]],
  ["切换对话模式", ["Shift", "Tab"]],
  ["立即插话", ["Ctrl", "Enter"]],
  ["停止", ["Esc"]],
  ["快捷键速查", ["?"]],
];

const MODE_OPTIONS: [ChatMode, string][] = [["dispatch", "派活"], ["plan", "计划"], ["ask", "问答"]];
const STALL_PRESETS: [number, string][] = [[180, "3 分钟"], [300, "5 分钟"], [600, "10 分钟"], [900, "15 分钟"]];
const IDLE_PRESETS: [number, string][] = [[300, "5 分钟"], [600, "10 分钟"], [1800, "30 分钟"], [3600, "60 分钟"]];
const DISCOVERED_CONTEXT = 128_000;
const DISCOVERED_OUTPUT = 16_384;
const ACCESS_LABELS: Record<string, string> = {
  all: "全部可用", read: "全部可用", draft: "起草可用", drafter: "起草可用", main: "仅主 Agent", primary: "仅主 Agent",
};

const ERROR = "text-destructive wrap-anywhere";
const captionClass = "font-normal text-muted-foreground";
const selectClass = "h-8 min-w-0 rounded-lg border border-input bg-transparent px-2 text-[13px] outline-none focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/30";
/** 读图、默认、移除三列居中。 */
const centerClass = "w-16 text-center";

function formatHeaders(headers?: HttpHeader[]) {
  return (headers ?? []).map((header) => `${header.name}: ${header.value}`).join("\n");
}

function parseHeaders(text: string): HttpHeader[] {
  const result: HttpHeader[] = [];
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line) continue;
    const colon = line.indexOf(":");
    if (colon < 0) {
      result.push({ name: line, value: "" });
      continue;
    }
    result.push({ name: line.slice(0, colon).trim(), value: line.slice(colon + 1).trim() });
  }
  return result;
}

function downloadJson(filename: string, data: unknown) {
  if (typeof URL === "undefined" || typeof URL.createObjectURL !== "function") return;
  const blob = new Blob([JSON.stringify(data, null, 2)], { type: "application/json" });
  const url = URL.createObjectURL(blob);
  try {
    const link = document.createElement("a");
    link.href = url;
    link.download = filename;
    document.body.appendChild(link);
    link.click();
    link.remove();
  } finally {
    URL.revokeObjectURL?.(url);
  }
}

export function SettingsPage() {
  const { result, retry } = useResource(loadSettings);
  if (result.status === "loading") return <div className="grid h-full place-items-center"><Spinner className="size-6" aria-label="读取中" /></div>;
  if (result.status === "error") {
    return <div className="grid h-full content-start justify-items-center gap-5 overflow-auto px-5 py-[clamp(24px,6vh,68px)]">
      <p className={ERROR} role="alert">{result.error}</p>
      <Button type="button" variant="outline" onClick={retry}>重试</Button>
    </div>;
  }
  if (result.data.kind === "off") {
    return (
      <Empty className="h-full">
        <EmptyHeader>
          <EmptyMedia variant="icon"><Plug /></EmptyMedia>
          <EmptyTitle>{result.data.message}</EmptyTitle>
        </EmptyHeader>
      </Empty>
    );
  }
  return <Settings initial={result.data.settings} />;
}

function TestIcon({ test }: { test?: ConnectionTest }) {
  if (!test) return <Circle className="size-4 text-muted-foreground" />;
  return test.kind === "ok"
    ? <CircleCheck className="size-4 text-success" />
    : <OctagonAlert className="size-4 text-destructive" />;
}

function Settings({ initial }: { initial: ExtendedChatSettings }) {
  const [settings, setSettings] = useState(initial);
  /** 正在编辑的服务；为空时是新建表单。 */
  const [selected, setSelected] = useState(initial.providers[0]?.id);
  const [current, setCurrent] = useState("settings-models");
  const scrollRef = useRef<HTMLDivElement>(null);
  const sectionIds = useMemo(() => NAV_GROUPS.flatMap((group) => group.items.map((item) => item.id)), []);
  const [query, setQuery] = useState("");
  const [agentError, setAgentError] = useState("");
  const [networkError, setNetworkError] = useState("");
  const [providerError, setProviderError] = useState("");
  const [toggling, setToggling] = useState<string>();
  const [instructions, setInstructions] = useState(initial.customInstructions ?? "");
  const [proxy, setProxy] = useState(initial.proxyUrl ?? "");
  const provider = settings.providers.find((item) => item.id === selected);
  const { subAgentsMin, subAgentsMax } = settings.limits;
  const limits = settings.limits;
  const stallMin = limits.stallTimeoutMin ?? 60;
  const stallMax = limits.stallTimeoutMax ?? 1800;
  const stallDefault = limits.stallTimeoutDefault ?? 300;
  const stallValue = settings.stallTimeoutSecs ?? stallDefault;
  const [stallDraft, setStallDraft] = useState(String(stallValue));
  const idleMin = limits.idleTimeoutMin ?? 60;
  const idleMax = limits.idleTimeoutMax ?? 3600;
  const idleDefault = limits.idleTimeoutDefault ?? 600;
  const idleValue = settings.idleTimeoutSecs ?? idleDefault;
  const [idleDraft, setIdleDraft] = useState(String(idleValue));
  const repeatMin = limits.repeatLimitMin ?? 2;
  const repeatMax = limits.repeatLimitMax ?? 20;
  const repeatDefault = limits.repeatLimitDefault ?? 4;
  const repeatValue = settings.repeatLimit ?? repeatDefault;
  const [repeatDraft, setRepeatDraft] = useState(String(repeatValue));
  const defaultMode = settings.defaultMode ?? "dispatch";
  const { theme, setTheme } = useThemePreference();
  const { density, setDensity } = useDensityPreference();
  const { fontScale, setFontScale } = useFontScalePreference();
  const { sendKey, setSendKey } = useSendKeyPreference();
  const notifications = useNotificationPrefs();
  const subAgentModel = settings.subAgentModel;
  const subAgentValue = subAgentModel ? `${subAgentModel.providerId}::${subAgentModel.model}` : "";
  const term = query.trim().toLowerCase();
  const visibleIds = new Set<SectionId>();
  for (const group of NAV_GROUPS) {
    for (const item of group.items) {
      if (!term || item.label.toLowerCase().includes(term) || item.keywords.toLowerCase().includes(term)) visibleIds.add(item.id);
    }
  }

  useEffect(() => {
    const unsubscribe = onSettingsSectionRequest((id) => {
      if (sectionIds.includes(id as SectionId)) jump(id);
    });
    const pending = consumeSettingsSectionRequest();
    if (pending && sectionIds.includes(pending as SectionId)) jump(pending);
    return unsubscribe;
  }, [query]);

  function saved(next: ExtendedChatSettings) {
    if (!provider) setSelected(next.providers.find((item) => !settings.providers.some((old) => old.id === item.id))?.id);
    setSettings(next);
  }

  function removed(next: ExtendedChatSettings) {
    setSelected(next.providers[0]?.id);
    setSettings(next);
  }

  function tested(id: string, test: ConnectionTest) {
    setSettings((value) => ({
      ...value,
      providers: value.providers.map((item) => item.id === id ? { ...item, lastTest: test } : item),
    }));
  }

  async function patch(change: ExtendedChatSettingsPatch) {
    const next = await updateChatSettings(change);
    setSettings(next);
    return next;
  }

  async function toggleProvider(item: ExtendedModelProvider, enabled: boolean) {
    setProviderError("");
    setToggling(item.id);
    try {
      setSettings(await saveProvider({
        id: item.id, name: item.name, baseUrl: item.baseUrl, models: item.models,
        apiFormat: item.apiFormat, enabled, headers: item.headers,
      }));
    } catch (error) {
      setProviderError(errorText(error));
    } finally {
      setToggling(undefined);
    }
  }

  function jump(id: string) {
    setCurrent(id);
    setQuery("");
    const scroll = () => document.getElementById(id)?.scrollIntoView?.({ block: "start", behavior: "smooth" });
    if (query) requestAnimationFrame(scroll);
    else scroll();
  }

  function handleScroll() {
    const container = scrollRef.current;
    if (!container) return;
    const line = container.getBoundingClientRect().top + 96;
    let next: SectionId | undefined;
    for (const id of sectionIds) {
      if (!visibleIds.has(id)) continue;
      const element = document.getElementById(id);
      if (element && element.getBoundingClientRect().top <= line) next = id;
    }
    if (!next) next = sectionIds.find((id) => visibleIds.has(id));
    if (next && next !== current) setCurrent(next);
  }

  /** 失焦时提交；超出上下限的数按上下限算，空值不提交。 */
  function commitSubAgents(input: HTMLInputElement) {
    if (input.value === "" || !Number.isFinite(input.valueAsNumber)) return;
    const value = Math.min(subAgentsMax, Math.max(subAgentsMin, input.valueAsNumber));
    input.value = String(value);
    if (value === settings.subAgents) return;
    setAgentError("");
    patch({ subAgents: value }).catch((error: unknown) => setAgentError(errorText(error)));
  }

  function applyStall(seconds: number) {
    const value = Math.min(stallMax, Math.max(stallMin, Math.round(seconds)));
    setStallDraft(String(value));
    if (value === stallValue) return;
    setAgentError("");
    patch({ stallTimeoutSecs: value }).catch((error: unknown) => setAgentError(errorText(error)));
  }

  function commitStall(raw: string) {
    if (raw === "" || !Number.isFinite(Number(raw))) {
      setStallDraft(String(stallValue));
      return;
    }
    applyStall(Number(raw));
  }

  function applyIdle(seconds: number) {
    const value = Math.min(idleMax, Math.max(idleMin, Math.round(seconds)));
    setIdleDraft(String(value));
    if (value === idleValue) return;
    setAgentError("");
    patch({ idleTimeoutSecs: value }).catch((error: unknown) => setAgentError(errorText(error)));
  }

  function commitIdle(raw: string) {
    if (raw === "" || !Number.isFinite(Number(raw))) {
      setIdleDraft(String(idleValue));
      return;
    }
    applyIdle(Number(raw));
  }

  function applyRepeat(limit: number) {
    const value = Math.min(repeatMax, Math.max(repeatMin, Math.round(limit)));
    setRepeatDraft(String(value));
    if (value === repeatValue) return;
    setAgentError("");
    patch({ repeatLimit: value }).catch((error: unknown) => setAgentError(errorText(error)));
  }

  function commitRepeat(raw: string) {
    if (raw === "" || !Number.isFinite(Number(raw))) {
      setRepeatDraft(String(repeatValue));
      return;
    }
    applyRepeat(Number(raw));
  }

  function changeSubAgentModel(value: string) {
    setAgentError("");
    if (!value) {
      patch({ clearSubAgentModel: true }).catch((error: unknown) => setAgentError(errorText(error)));
      return;
    }
    const at = value.indexOf("::");
    if (at < 0) return;
    patch({ subAgentModel: { providerId: value.slice(0, at), model: value.slice(at + 2) } })
      .catch((error: unknown) => setAgentError(errorText(error)));
  }

  function saveInstructions() {
    setAgentError("");
    void patch({ customInstructions: instructions })
      .then((next) => setInstructions(next.customInstructions ?? ""))
      .catch((error: unknown) => setAgentError(errorText(error)));
  }

  function saveProxy() {
    setNetworkError("");
    void patch({ proxyUrl: proxy })
      .then((next) => setProxy(next.proxyUrl ?? ""))
      .catch((error: unknown) => setNetworkError(errorText(error)));
  }

  function clearProxy() {
    setNetworkError("");
    void patch({ proxyUrl: "" })
      .then((next) => setProxy(next.proxyUrl ?? ""))
      .catch((error: unknown) => setNetworkError(errorText(error)));
  }

  return (
    <div className="flex h-full min-h-0 flex-1 bg-background @max-[880px]/canvas:flex-col">
      <nav aria-label="设置"
        className="flex w-56 flex-none flex-col gap-3 border-r border-border bg-sidebar/60 px-2.5 py-4 @max-[880px]/canvas:w-full @max-[880px]/canvas:flex-none @max-[880px]/canvas:gap-1.5 @max-[880px]/canvas:border-r-0 @max-[880px]/canvas:border-b @max-[880px]/canvas:px-3 @max-[880px]/canvas:py-2">
        <div className="relative @max-[880px]/canvas:hidden">
          <Search aria-hidden="true" className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" />
          <Input aria-label="搜索设置" placeholder="搜索设置…" value={query}
            onChange={(event) => setQuery(event.currentTarget.value)} className="h-8 bg-background/70 pl-8 text-xs" />
        </div>
        <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto @max-[880px]/canvas:flex-row @max-[880px]/canvas:items-center @max-[880px]/canvas:gap-1 @max-[880px]/canvas:overflow-x-auto @max-[880px]/canvas:overflow-y-hidden @max-[880px]/canvas:[scrollbar-width:none] @max-[880px]/canvas:[&::-webkit-scrollbar]:hidden">
          {NAV_GROUPS.map((group) => {
            const items = group.items.filter((item) => visibleIds.has(item.id));
            if (!items.length) return null;
            return (
              <div key={group.title} className="grid gap-0.5 @max-[880px]/canvas:flex @max-[880px]/canvas:items-center @max-[880px]/canvas:gap-1">
                <p className="px-2 pb-1 text-[11px] font-medium text-muted-foreground @max-[880px]/canvas:hidden">{group.title}</p>
                {items.map(({ id, label, icon: Icon }) => (
                  <Button key={id} type="button" variant="ghost" aria-current={id === current ? "true" : undefined}
                    onClick={() => jump(id)}
                    className="group h-auto min-h-8 w-full justify-start gap-2 rounded-lg px-1.5 py-1.5 text-left text-[13px] font-normal text-muted-foreground transition-colors hover:bg-sidebar-accent/70 hover:text-foreground aria-[current=true]:bg-background aria-[current=true]:font-medium aria-[current=true]:text-foreground aria-[current=true]:shadow-[var(--shadow-card)] @max-[880px]/canvas:h-7 @max-[880px]/canvas:min-h-0 @max-[880px]/canvas:w-auto @max-[880px]/canvas:shrink-0 @max-[880px]/canvas:justify-center @max-[880px]/canvas:rounded-full @max-[880px]/canvas:px-2.5 @max-[880px]/canvas:py-1 @max-[880px]/canvas:text-xs @max-[880px]/canvas:whitespace-nowrap @max-[880px]/canvas:aria-[current=true]:bg-primary @max-[880px]/canvas:aria-[current=true]:text-primary-foreground @max-[880px]/canvas:aria-[current=true]:shadow-none">
                    <span className="flex size-6 shrink-0 items-center justify-center rounded-md border border-border/70 bg-card text-muted-foreground group-aria-[current=true]:text-foreground @max-[880px]/canvas:hidden">
                      <Icon className="size-3.5" aria-hidden="true" />
                    </span>
                    <span className="truncate">{label}</span>
                  </Button>
                ))}
              </div>
            );
          })}
          {visibleIds.size === 0 && <p className="px-2 py-2 text-xs text-muted-foreground">没有匹配的设置</p>}
        </div>
      </nav>
      <div ref={scrollRef} onScroll={handleScroll}
        className="min-w-0 flex-1 overflow-auto bg-canvas/30 px-8 py-7 @max-[880px]/canvas:px-4 @max-[880px]/canvas:py-5">
        <div className="mx-auto flex w-full min-w-0 max-w-3xl flex-col gap-6">
          {visibleIds.has("settings-models") && (
            <SettingSection id="settings-models" title="模型服务"
              action={<Button type="button" variant="outline" size="sm" disabled={!provider} onClick={() => setSelected(undefined)}>
                <Plus data-icon="inline-start" />添加服务
              </Button>}>
              {providerError && <p className={cn("border-b border-border/60 px-4 py-2.5", ERROR)} role="alert">{providerError}</p>}
              {settings.providers.length > 0 ? (
                <ul className="divide-y divide-border/60">
                  {settings.providers.map((item) => (
                    <li key={item.id} className={cn("flex min-w-0 items-center gap-2 pr-3 transition-colors", item.id === selected && "bg-muted/50")}>
                      <button type="button"
                        className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2.5 gap-y-1 px-4 py-3 text-left"
                        aria-current={item.id === selected ? "true" : undefined} onClick={() => setSelected(item.id)}>
                        <TestIcon test={item.lastTest} />
                        <span className="truncate text-[13px] font-medium">{item.name}</span>
                        <Badge variant="outline">{item.apiFormat === "anthropic" ? "Anthropic" : "OpenAI"}</Badge>
                        <code className="min-w-0 max-w-full flex-1 truncate font-mono text-xs text-muted-foreground">{item.baseUrl}</code>
                        <Badge variant="secondary">{`${item.models.length} 模型`}</Badge>
                        <span className="shrink-0 text-xs text-muted-foreground">{item.keySet ? "密钥已保存" : "未填密钥"}</span>
                        {item.lastTest ? (
                          <span className={cn("inline-flex max-w-52 shrink-0 items-center truncate rounded-full border px-2 py-0.5 text-[11px]",
                            item.lastTest.kind === "ok"
                              ? "border-border/70 bg-muted/60 text-muted-foreground"
                              : "border-destructive/30 bg-destructive-soft text-destructive")}
                            title={testSummary(item.lastTest)}>{testSummary(item.lastTest)}</span>
                        ) : <span className="shrink-0 text-[11px] text-muted-foreground">未测试</span>}
                      </button>
                      <Switch size="sm" checked={item.enabled !== false} disabled={toggling === item.id}
                        aria-label={`启用 ${item.name}`} onCheckedChange={(enabled) => void toggleProvider(item, enabled)} />
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="px-4 py-3 text-xs text-muted-foreground">尚未添加模型服务</p>
              )}
              <div className="min-w-0 border-t border-border/60 px-4 pb-4">
                <ProviderForm key={provider?.id ?? "new"} provider={provider} defaultModel={settings.defaultModel}
                  saved={saved} removed={removed} tested={tested} patch={patch} />
              </div>
            </SettingSection>
          )}
          {visibleIds.has("settings-agents") && (
            <SettingSection id="settings-agents" title="Agent 运行">
              <SettingRow title="默认对话模式">
                <div role="group" aria-label="默认对话模式" className="flex flex-wrap items-center gap-1">
                  {MODE_OPTIONS.map(([value, label]) => (
                    <Button key={value} type="button" size="sm" variant={defaultMode === value ? "default" : "outline"}
                      aria-pressed={defaultMode === value}
                      onClick={() => {
                        setAgentError("");
                        patch({ defaultMode: value }).catch((error: unknown) => setAgentError(errorText(error)));
                      }}>{label}</Button>
                  ))}
                </div>
              </SettingRow>
              <SettingRow title={<Label htmlFor="settings-sub-agents" className="text-[13px] leading-normal font-medium text-foreground">同时运行上限</Label>}>
                <Input id="settings-sub-agents" type="number" className="w-24" defaultValue={settings.subAgents}
                  min={subAgentsMin} max={subAgentsMax} onBlur={(event) => commitSubAgents(event.currentTarget)} />
              </SettingRow>
              <SettingRow title={<Label htmlFor="settings-sub-agent-model" className="text-[13px] leading-normal font-medium text-foreground">子 Agent 专用模型</Label>}>
                <select id="settings-sub-agent-model" value={subAgentValue} className={cn(selectClass, "w-52 max-w-full")}
                  onChange={(event) => changeSubAgentModel(event.currentTarget.value)}>
                  <option value="">跟随主模型</option>
                  {settings.providers.flatMap((item) => item.models.map((spec) => (
                    <option key={`${item.id}::${spec.id}`} value={`${item.id}::${spec.id}`}>{`${spec.id} · ${item.name}`}</option>
                  )))}
                </select>
              </SettingRow>
              <SettingRow title={<Label htmlFor="settings-stall-timeout" className="text-[13px] leading-normal font-medium text-foreground">空转超时保护</Label>}>
                <div role="group" aria-label="空转超时预设" className="flex flex-wrap items-center gap-1">
                  {STALL_PRESETS.map(([seconds, label]) => (
                    <Button key={seconds} type="button" size="sm" variant={stallValue === seconds ? "default" : "outline"}
                      aria-pressed={stallValue === seconds} onClick={() => applyStall(seconds)}>{label}</Button>
                  ))}
                </div>
                <Input id="settings-stall-timeout" type="number" className="w-24" min={stallMin} max={stallMax}
                  value={stallDraft}
                  onChange={(event) => setStallDraft(event.currentTarget.value)}
                  onBlur={(event) => commitStall(event.currentTarget.value)} />
                <span className="text-xs text-muted-foreground">秒</span>
              </SettingRow>
              <SettingRow title={<Label htmlFor="settings-idle-timeout" className="text-[13px] leading-normal font-medium text-foreground">空闲回收时限</Label>}>
                <div role="group" aria-label="空闲回收预设" className="flex flex-wrap items-center gap-1">
                  {IDLE_PRESETS.map(([seconds, label]) => (
                    <Button key={seconds} type="button" size="sm" variant={idleValue === seconds ? "default" : "outline"}
                      aria-pressed={idleValue === seconds} onClick={() => applyIdle(seconds)}>{label}</Button>
                  ))}
                </div>
                <Input id="settings-idle-timeout" aria-label="空闲回收时限" type="number" className="w-24" min={idleMin} max={idleMax}
                  value={idleDraft}
                  onChange={(event) => setIdleDraft(event.currentTarget.value)}
                  onBlur={(event) => commitIdle(event.currentTarget.value)} />
                <span className="text-xs text-muted-foreground">秒</span>
              </SettingRow>
              <SettingRow title={<Label htmlFor="settings-repeat-limit" className="text-[13px] leading-normal font-medium text-foreground">重复调用上限</Label>}>
                <Input id="settings-repeat-limit" aria-label="重复调用上限" type="number" className="w-24" min={repeatMin} max={repeatMax}
                  value={repeatDraft}
                  onChange={(event) => setRepeatDraft(event.currentTarget.value)}
                  onBlur={(event) => commitRepeat(event.currentTarget.value)} />
              </SettingRow>
              <div className="grid gap-2 px-4 py-3">
                <div className="flex items-center justify-between gap-4">
                  <Label htmlFor="settings-custom-instructions" className="text-[13px] leading-normal font-medium text-foreground">自定义 Agent 指令</Label>
                  <span className="text-xs text-muted-foreground tabular-nums">{`${instructions.length} / 4000`}</span>
                </div>
                <Textarea id="settings-custom-instructions" aria-label="自定义 Agent 指令" maxLength={4000} rows={4}
                  value={instructions} onChange={(event) => setInstructions(event.currentTarget.value)} />
                <div className="flex flex-wrap items-center gap-2.5">
                  <Button type="button" size="sm" onClick={saveInstructions}>保存指令</Button>
                </div>
              </div>
              {agentError && <p className={cn("border-t border-border/60 px-4 py-2.5", ERROR)} role="alert">{agentError}</p>}
            </SettingSection>
          )}
          {visibleIds.has("settings-prompts") && <PromptsSection />}
          {visibleIds.has("settings-capabilities") && <CapabilitiesSection />}
          {visibleIds.has("settings-usage") && <UsageSection />}
          {visibleIds.has("settings-appearance") && (
            <SettingSection id="settings-appearance" title="外观与交互">
              <SettingRow title="界面主题">
                <div role="group" aria-label="界面主题" className="flex flex-wrap items-center gap-1">
                  {THEME_OPTIONS.map(([value, label]) => (
                    <Button key={value} type="button" size="sm" variant={theme === value ? "default" : "outline"}
                      aria-pressed={theme === value} onClick={() => setTheme(value)}>{label}</Button>
                  ))}
                </div>
              </SettingRow>
              <SettingRow title="界面密度">
                <div role="group" aria-label="界面密度" className="flex flex-wrap items-center gap-1">
                  {DENSITY_OPTIONS.map(([value, label]) => (
                    <Button key={value} type="button" size="sm" variant={density === value ? "default" : "outline"}
                      aria-pressed={density === value} onClick={() => setDensity(value)}>{label}</Button>
                  ))}
                </div>
              </SettingRow>
              <SettingRow title="对话字号">
                <div role="group" aria-label="对话字号" className="flex flex-wrap items-center gap-1">
                  {FONT_SCALE_OPTIONS.map(([value, label]) => (
                    <Button key={value} type="button" size="sm" variant={fontScale === value ? "default" : "outline"}
                      aria-pressed={fontScale === value} onClick={() => setFontScale(value)}>{label}</Button>
                  ))}
                </div>
              </SettingRow>
              <SettingRow title="发送快捷键">
                <div role="group" aria-label="发送快捷键" className="flex flex-wrap items-center gap-1">
                  {SEND_KEY_OPTIONS.map(([value, label]) => (
                    <Button key={value} type="button" size="sm" variant={sendKey === value ? "default" : "outline"}
                      aria-pressed={sendKey === value} onClick={() => setSendKey(value)}>{label}</Button>
                  ))}
                </div>
              </SettingRow>
              <SettingRow title="桌面通知">
                <Switch size="sm" aria-label="启用桌面通知" checked={notifications.desktop}
                  onCheckedChange={(desktop) => {
                    setNotificationPrefs({ desktop });
                    if (desktop) void requestNotificationPermission();
                  }} />
              </SettingRow>
              <SettingRow title="完成提示音">
                <Button type="button" size="sm" variant="outline" onClick={() => playChime("done")}>试听</Button>
                <Switch size="sm" aria-label="完成时播放提示音" checked={notifications.sound}
                  onCheckedChange={(sound) => setNotificationPrefs({ sound })} />
              </SettingRow>
            </SettingSection>
          )}
          {visibleIds.has("settings-network") && (
            <SettingSection id="settings-network" title="网络与代理">
              <SettingRow title={<Label htmlFor="settings-proxy-url" className="text-[13px] leading-normal font-medium text-foreground">代理地址</Label>}>
                <Input id="settings-proxy-url" aria-label="代理地址" placeholder="http://127.0.0.1:7890" className="w-72 max-w-full"
                  value={proxy} onChange={(event) => setProxy(event.currentTarget.value)} />
                <Button type="button" size="sm" onClick={saveProxy}>保存代理</Button>
                <Button type="button" variant="outline" size="sm" onClick={clearProxy}>清除</Button>
              </SettingRow>
              {networkError && <p className={cn("border-t border-border/60 px-4 py-2.5", ERROR)} role="alert">{networkError}</p>}
            </SettingSection>
          )}
          {visibleIds.has("settings-storage") && <StorageSection settings={settings} onSettings={setSettings} />}
          {visibleIds.has("settings-keys") && (
            <SettingSection id="settings-keys" title="快捷键"
              action={<Button type="button" variant="outline" size="sm" onClick={() => requestShortcuts()}>
                <Keyboard data-icon="inline-start" aria-hidden="true" />快捷键速查
              </Button>}>
              <dl className="grid grid-cols-1 gap-x-8 px-4 sm:grid-cols-2">
                {shortcuts.map(([label, keys]) => (
                  <div key={label}
                    className="flex h-10 items-center justify-between gap-3 border-b border-border/60 last:border-b-0 sm:[&:nth-last-child(-n+2)]:border-b-0">
                    <dt className="text-[13px] text-muted-foreground">{label}</dt>
                    <dd className="flex gap-1">{keys.map((key) => <Kbd key={key}>{key}</Kbd>)}</dd>
                  </div>
                ))}
              </dl>
            </SettingSection>
          )}
        </div>
      </div>
    </div>
  );
}

function PromptsSection() {
  const { templates, add, update, remove, reset } = usePromptTemplates();
  const [label, setLabel] = useState("");
  const [prompt, setPrompt] = useState("");
  const [editing, setEditing] = useState<{ id: string; label: string; prompt: string }>();

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const nextLabel = label.trim();
    const nextPrompt = prompt.trim();
    if (!nextLabel || !nextPrompt) return;
    add({ label: nextLabel, prompt: nextPrompt });
    setLabel("");
    setPrompt("");
  }

  function saveEdit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!editing) return;
    const nextLabel = editing.label.trim();
    const nextPrompt = editing.prompt.trim();
    if (!nextLabel || !nextPrompt) return;
    update(editing.id, { label: nextLabel, prompt: nextPrompt });
    setEditing(undefined);
  }

  return (
    <SettingSection id="settings-prompts" title="提示词模板"
      action={<Button type="button" variant="outline" size="sm" onClick={reset}>恢复默认</Button>}>
      {templates.length > 0 ? (
        <ul className="divide-y divide-border/60">
          {templates.map((template) => {
            const active = editing?.id === template.id;
            return (
              <li key={template.id} className="min-w-0 px-4 py-3">
                {active && editing ? (
                  <form aria-label={`编辑模板 ${template.label}`} onSubmit={saveEdit} className="grid min-w-0 gap-2">
                    <Input autoFocus aria-label="编辑模板名称" placeholder="模板名称" value={editing.label}
                      onChange={(event) => setEditing({ ...editing, label: event.currentTarget.value })} />
                    <Textarea aria-label="编辑模板内容" placeholder="模板内容" rows={3} className="min-h-16 text-xs"
                      value={editing.prompt}
                      onChange={(event) => setEditing({ ...editing, prompt: event.currentTarget.value })} />
                    <div className="flex justify-end gap-1.5">
                      <Button type="button" variant="ghost" size="sm" onClick={() => setEditing(undefined)}>取消</Button>
                      <Button type="submit" size="sm" disabled={!editing.label.trim() || !editing.prompt.trim()}>保存</Button>
                    </div>
                  </form>
                ) : (
                  <div className="flex min-w-0 items-start justify-between gap-3">
                    <div className="min-w-0">
                      <p className="text-[13px] font-medium text-foreground">{template.label}</p>
                      <p className="mt-0.5 line-clamp-2 text-xs text-muted-foreground">{template.prompt}</p>
                    </div>
                    <div className="flex shrink-0 items-center gap-0.5">
                      <Tooltip>
                        <TooltipTrigger asChild>
                          <Button type="button" variant="ghost" size="icon-sm" aria-label={`编辑模板 ${template.label}`}
                            onClick={() => setEditing({ id: template.id, label: template.label, prompt: template.prompt })}>
                            <Pencil className="size-3.5" />
                          </Button>
                        </TooltipTrigger>
                        <TooltipContent>{`编辑模板 ${template.label}`}</TooltipContent>
                      </Tooltip>
                      <Tooltip>
                        <TooltipTrigger asChild>
                          <Button type="button" variant="ghost" size="icon-sm" aria-label={`删除模板 ${template.label}`}
                            onClick={() => remove(template.id)}>
                            <Trash2 className="size-3.5" />
                          </Button>
                        </TooltipTrigger>
                        <TooltipContent>{`删除模板 ${template.label}`}</TooltipContent>
                      </Tooltip>
                    </div>
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      ) : (
        <p className="px-4 py-3 text-xs text-muted-foreground">暂无提示词模板</p>
      )}
      <form aria-label="添加提示词模板" onSubmit={submit} className="grid gap-2.5 border-t border-border/60 px-4 py-3">
        <Input aria-label="模板名称" placeholder="模板名称" value={label} onChange={(event) => setLabel(event.currentTarget.value)} />
        <Textarea aria-label="模板内容" placeholder="模板内容" rows={2} className="min-h-16 text-xs"
          value={prompt} onChange={(event) => setPrompt(event.currentTarget.value)} />
        <div className="flex justify-end">
          <Button type="submit" size="sm" disabled={!label.trim() || !prompt.trim()}>添加模板</Button>
        </div>
      </form>
    </SettingSection>
  );
}

function CapabilitiesSection() {
  const { result } = useResource(loadCapabilities);
  const [query, setQuery] = useState("");
  const [closed, setClosed] = useState<Record<string, boolean>>({});
  const capabilities: ChatCapabilities | null = result.status === "ready" ? result.data : null;
  const term = query.trim().toLowerCase();
  if (result.status === "loading") {
    return (
      <SettingSection id="settings-capabilities" title="内置工具与技能">
        <div className="grid place-items-center px-4 py-6"><Spinner className="size-4" aria-label="读取工具与技能" /></div>
      </SettingSection>
    );
  }
  if (!capabilities) {
    return (
      <SettingSection id="settings-capabilities" title="内置工具与技能">
        <p className="px-4 py-3 text-xs text-muted-foreground">暂不可用</p>
      </SettingSection>
    );
  }
  const skills = capabilities.skills.filter((skill) => !term || `${skill.title} ${skill.name}`.toLowerCase().includes(term));
  const tools = capabilities.tools.filter((tool) => !term || `${tool.name} ${tool.description} ${tool.access}`.toLowerCase().includes(term));
  const groups = new Map<string, ChatCapabilityTool[]>();
  for (const tool of tools) {
    const label = ACCESS_LABELS[tool.access] ?? tool.access;
    const list = groups.get(label) ?? [];
    list.push(tool);
    groups.set(label, list);
  }
  return (
    <SettingSection id="settings-capabilities" title="内置工具与技能">
      {skills.length > 0 && (
        <div className="border-b border-border/60 px-4 py-3">
          <p className="mb-2 text-xs font-medium text-muted-foreground">技能</p>
          <div className="flex flex-wrap gap-1.5">
            {skills.map((skill) => (
              <span key={skill.name} title={skill.name}
                className="inline-flex items-center rounded-full border border-border/70 bg-muted/40 px-2.5 py-1 text-xs text-foreground">
                {skill.title || skill.name}
              </span>
            ))}
          </div>
        </div>
      )}
      <div className="px-4 py-2.5">
        <Input aria-label="搜索工具" placeholder="搜索工具…" value={query}
          onChange={(event) => setQuery(event.currentTarget.value)} className="h-7 text-xs" />
      </div>
      {groups.size > 0 ? [...groups.entries()].map(([label, list]) => (
        <Collapsible key={label} open={!closed[label]} onOpenChange={(open) => setClosed((previous) => ({ ...previous, [label]: !open }))}
          className="border-t border-border/60">
          <CollapsibleTrigger asChild>
            <Button type="button" variant="ghost"
              className="h-auto w-full justify-between gap-2 rounded-none px-4 py-2.5 text-left text-xs font-medium text-muted-foreground hover:bg-muted/40">
              <span>{label}</span>
              <span className="flex items-center gap-1.5 tabular-nums">
                {list.length}
                <ChevronDown aria-hidden="true" className={cn("size-3.5 transition-transform", !closed[label] && "rotate-180")} />
              </span>
            </Button>
          </CollapsibleTrigger>
          <CollapsibleContent>
            <ul className="divide-y divide-border/50 border-t border-border/60">
              {list.map((tool) => (
                <li key={tool.name} className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5 px-4 py-2">
                  <code className="font-mono text-xs text-foreground">{tool.name}</code>
                  <span className="min-w-0 flex-1 text-xs text-muted-foreground">{tool.description}</span>
                </li>
              ))}
            </ul>
          </CollapsibleContent>
        </Collapsible>
      )) : (
        <p className="border-t border-border/60 px-4 py-3 text-xs text-muted-foreground">没有匹配的工具</p>
      )}
    </SettingSection>
  );
}

function UsageSection() {
  const { result, refresh } = useResource(loadUsage);
  const usage = result.status === "ready" ? result.data : null;
  const maxTurns = usage ? Math.max(1, ...usage.byModel.map((item) => item.turns)) : 1;
  return (
    <SettingSection id="settings-usage" title="用量统计"
      action={<Button type="button" variant="outline" size="sm" onClick={() => refresh()}>
        <RefreshCw data-icon="inline-start" aria-hidden="true" />刷新
      </Button>}>
      {usage ? (
        <>
          <div className="grid grid-cols-2 gap-px border-b border-border/60 bg-border/50 sm:grid-cols-4">
            <div className="bg-card px-4 py-3">
              <p className="text-[11px] font-medium text-muted-foreground">对话</p>
              <p className="mt-1 text-[22px] leading-none font-semibold tracking-[-0.01em] tabular-nums">{usage.conversations}</p>
              {usage.archivedConversations > 0 && (
                <p className="mt-1.5 text-[11px] text-muted-foreground tabular-nums">{`已归档 ${usage.archivedConversations}`}</p>
              )}
            </div>
            <div className="bg-card px-4 py-3">
              <p className="text-[11px] font-medium text-muted-foreground">轮次</p>
              <p className="mt-1 text-[22px] leading-none font-semibold tracking-[-0.01em] tabular-nums">{usage.turns}</p>
              <p className="mt-1.5 text-[11px] text-muted-foreground tabular-nums">{`完成 ${usage.completedTurns} · 失败 ${usage.failedTurns}`}</p>
            </div>
            <div className="bg-card px-4 py-3">
              <p className="text-[11px] font-medium text-muted-foreground">工具调用</p>
              <p className="mt-1 text-[22px] leading-none font-semibold tracking-[-0.01em] tabular-nums">{usage.toolCalls}</p>
            </div>
            <div className="bg-card px-4 py-3">
              <p className="text-[11px] font-medium text-muted-foreground">草稿写入</p>
              <p className="mt-1 text-[22px] leading-none font-semibold tracking-[-0.01em] tabular-nums">{usage.pageWrites}</p>
              <p className="mt-1.5 text-[11px] text-muted-foreground tabular-nums">{`子 Agent ${usage.subAgents}`}</p>
            </div>
          </div>
          {usage.byModel.length > 0 && (
            <div className="overflow-x-auto rounded-lg border border-border/60 bg-card">
              <Table>
                <TableHeader className="bg-muted/30 [&_tr]:border-border/60">
                  <TableRow className="hover:bg-transparent">
                    <TableHead className="h-8 text-xs font-medium text-muted-foreground">模型</TableHead>
                    <TableHead className="h-8 text-xs font-medium text-muted-foreground">轮次</TableHead>
                    <TableHead className="h-8 text-xs font-medium text-muted-foreground">完成</TableHead>
                    <TableHead className="h-8 text-xs font-medium text-muted-foreground">失败</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {usage.byModel.map((entry) => (
                    <TableRow key={`${entry.providerId}::${entry.model}`}>
                      <TableCell className="min-w-0">
                        <div className="flex min-w-0 flex-col">
                          <span className="truncate font-mono text-xs">{entry.model}</span>
                          <span className="truncate text-[11px] text-muted-foreground">{entry.providerId}</span>
                        </div>
                      </TableCell>
                      <TableCell>
                        <div className="flex min-w-0 items-center gap-2">
                          <div className="h-1.5 w-20 shrink-0 overflow-hidden rounded-full bg-muted" aria-hidden="true">
                            <div className="h-full rounded-full bg-primary" style={{ width: `${Math.max(4, (entry.turns / maxTurns) * 100)}%` }} />
                          </div>
                          <span className="text-xs tabular-nums">{entry.turns}</span>
                        </div>
                      </TableCell>
                      <TableCell className="text-xs text-muted-foreground tabular-nums">{entry.completedTurns}</TableCell>
                      <TableCell className="text-xs text-muted-foreground tabular-nums">{entry.failedTurns}</TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </div>
          )}
        </>
      ) : (
        <p className="px-4 py-3 text-xs text-muted-foreground">{result.status === "loading" ? "读取中…" : "用量信息暂不可用"}</p>
      )}
    </SettingSection>
  );
}

type ImportedProvider = { name: string; baseUrl: string; apiFormat: ApiFormat; enabled: boolean; models: ExtendedModelSpec[] };
type ImportedConfig = { providers: ImportedProvider[]; patch: ExtendedChatSettingsPatch; promptTemplates: { label: string; prompt: string }[] };

function importedModelRef(value: unknown): ModelRef | undefined {
  if (!value || typeof value !== "object") return undefined;
  const raw = value as Record<string, unknown>;
  return typeof raw.providerId === "string" && raw.providerId && typeof raw.model === "string" && raw.model
    ? { providerId: raw.providerId, model: raw.model } : undefined;
}

function parseConfig(raw: unknown): ImportedConfig | undefined {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return undefined;
  const source = raw as Record<string, unknown>;
  if (source.providers !== undefined && !Array.isArray(source.providers)) return undefined;
  if (source.promptTemplates !== undefined && !Array.isArray(source.promptTemplates)) return undefined;
  const providers: ImportedProvider[] = [];
  for (const item of Array.isArray(source.providers) ? source.providers : []) {
    if (!item || typeof item !== "object") continue;
    const entry = item as Record<string, unknown>;
    if (typeof entry.name !== "string" || !entry.name.trim() || typeof entry.baseUrl !== "string") continue;
    const models: ExtendedModelSpec[] = [];
    for (const model of Array.isArray(entry.models) ? entry.models : []) {
      if (!model || typeof model !== "object") continue;
      const spec = model as Record<string, unknown>;
      if (typeof spec.id !== "string" || !spec.id.trim()) continue;
      const contextWindow = usageCount(spec.contextWindow);
      const maxOutputTokens = usageCount(spec.maxOutputTokens);
      models.push({
        id: spec.id.trim(),
        contextWindow: contextWindow > 0 ? contextWindow : DISCOVERED_CONTEXT,
        maxOutputTokens: maxOutputTokens > 0 ? maxOutputTokens : DISCOVERED_OUTPUT,
        vision: Boolean(spec.vision),
        ...(typeof spec.reasoning === "boolean" ? { reasoning: spec.reasoning } : {}),
        ...(typeof spec.reasoningEffort === "string" ? { reasoningEffort: spec.reasoningEffort as ReasoningEffort } : {}),
        ...(typeof spec.temperature === "number" && Number.isFinite(spec.temperature) ? { temperature: spec.temperature } : {}),
        ...(typeof spec.topP === "number" && Number.isFinite(spec.topP) ? { topP: spec.topP } : {}),
      });
    }
    providers.push({
      name: entry.name.trim(), baseUrl: entry.baseUrl,
      apiFormat: entry.apiFormat === "anthropic" ? "anthropic" : "openai",
      enabled: entry.enabled !== false, models,
    });
  }
  const patch: ExtendedChatSettingsPatch = {};
  const defaultModel = importedModelRef(source.defaultModel);
  if (defaultModel) patch.defaultModel = defaultModel;
  const subAgentModel = importedModelRef(source.subAgentModel);
  if (subAgentModel) patch.subAgentModel = subAgentModel;
  if (typeof source.subAgents === "number" && Number.isFinite(source.subAgents)) patch.subAgents = source.subAgents;
  if (source.defaultMode === "dispatch" || source.defaultMode === "plan" || source.defaultMode === "ask") patch.defaultMode = source.defaultMode;
  if (typeof source.customInstructions === "string") patch.customInstructions = source.customInstructions;
  if (typeof source.stallTimeoutSecs === "number" && Number.isFinite(source.stallTimeoutSecs)) patch.stallTimeoutSecs = source.stallTimeoutSecs;
  if (typeof source.idleTimeoutSecs === "number" && Number.isFinite(source.idleTimeoutSecs)) patch.idleTimeoutSecs = source.idleTimeoutSecs;
  if (typeof source.repeatLimit === "number" && Number.isFinite(source.repeatLimit)) patch.repeatLimit = source.repeatLimit;
  const promptTemplates: { label: string; prompt: string }[] = [];
  for (const item of Array.isArray(source.promptTemplates) ? source.promptTemplates : []) {
    if (!item || typeof item !== "object") continue;
    const entry = item as Record<string, unknown>;
    if (typeof entry.label !== "string" || !entry.label.trim() || typeof entry.prompt !== "string" || !entry.prompt.trim()) continue;
    promptTemplates.push({ label: entry.label.trim(), prompt: entry.prompt.trim() });
  }
  return { providers, patch, promptTemplates };
}

function StorageSection({ settings, onSettings }: {
  settings: ExtendedChatSettings;
  onSettings: (next: ExtendedChatSettings) => void;
}) {
  const { result, refresh } = useResource(loadStorage);
  const usageResource = useResource(loadUsage);
  const { templates } = usePromptTemplates();
  const usage = usageResource.result.status === "ready" ? usageResource.result.data : null;
  const overview = result.status === "ready" ? result.data : null;
  const [selected, setSelected] = useState<string[]>([]);
  const [cleaning, setCleaning] = useState(false);
  const [notice, setNotice] = useState("");
  const [error, setError] = useState("");
  const [exporting, setExporting] = useState(false);
  const [diagnosticsNotice, setDiagnosticsNotice] = useState("");
  const [diagnosticsError, setDiagnosticsError] = useState("");
  const [configNotice, setConfigNotice] = useState("");
  const [configError, setConfigError] = useState("");
  const [importing, setImporting] = useState(false);
  const configFile = useRef<HTMLInputElement>(null);
  const cleanable = overview?.segments.filter((segment) => segment.cleanable && segment.bytes > 0) ?? [];
  const activeSelection = selected.filter((id) => cleanable.some((segment) => segment.id === id));

  function toggle(id: string) {
    setSelected((previous) => previous.includes(id) ? previous.filter((item) => item !== id) : [...previous, id]);
  }

  async function clean() {
    if (!activeSelection.length || cleaning) return;
    setCleaning(true);
    setError("");
    setNotice("");
    try {
      const cleaned = await cleanSystemStorage(activeSelection);
      setNotice(`已释放 ${formatBytes(cleaned.freedBytes)} · 移除 ${cleaned.removedFiles} 个文件`);
      setSelected([]);
      refresh();
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setCleaning(false);
    }
  }

  async function exportDiagnostics() {
    if (exporting) return;
    setExporting(true);
    setDiagnosticsError("");
    setDiagnosticsNotice("");
    try {
      const data = await getSystemDiagnostics();
      downloadJson("sop-studio-diagnostics.json", data);
      setDiagnosticsNotice("已导出");
    } catch (failure) {
      setDiagnosticsError(errorText(failure));
    } finally {
      setExporting(false);
    }
  }

  function exportConfig() {
    const config = {
      version: 1,
      providers: settings.providers.map((item) => ({
        name: item.name,
        baseUrl: item.baseUrl,
        apiFormat: item.apiFormat === "anthropic" ? "anthropic" : "openai",
        enabled: item.enabled !== false,
        models: item.models.map((model) => ({ ...model })),
      })),
      defaultModel: settings.defaultModel,
      subAgentModel: settings.subAgentModel,
      subAgents: settings.subAgents,
      defaultMode: settings.defaultMode,
      customInstructions: settings.customInstructions,
      stallTimeoutSecs: settings.stallTimeoutSecs,
      idleTimeoutSecs: settings.idleTimeoutSecs,
      repeatLimit: settings.repeatLimit,
      promptTemplates: templates.map((template) => ({ label: template.label, prompt: template.prompt })),
    };
    downloadJson("sop-studio-config.json", config);
    setConfigError("");
    setConfigNotice("已导出配置");
  }

  async function importConfig(file: File) {
    if (importing) return;
    setImporting(true);
    setConfigError("");
    setConfigNotice("");
    try {
      let raw: unknown;
      try {
        raw = JSON.parse(await file.text());
      } catch {
        setConfigError("无法解析配置文件");
        return;
      }
      const config = parseConfig(raw);
      if (!config) {
        setConfigError("配置文件格式不正确");
        return;
      }
      for (const entry of config.providers) {
        const existing = settings.providers.find((item) => item.name === entry.name && item.baseUrl === entry.baseUrl);
        await saveProvider({
          id: existing?.id, name: entry.name, baseUrl: entry.baseUrl,
          apiFormat: entry.apiFormat, enabled: entry.enabled, models: entry.models,
          ...(existing ? { headers: existing.headers } : {}),
        });
      }
      if (Object.keys(config.patch).length > 0) await updateChatSettings(config.patch);
      let templateCount = 0;
      const known = new Set(templates.map((item) => `${item.label}\u0000${item.prompt}`));
      for (const template of config.promptTemplates) {
        const key = `${template.label}\u0000${template.prompt}`;
        if (known.has(key)) continue;
        addPromptTemplate(template);
        known.add(key);
        templateCount += 1;
      }
      onSettings(await getChatSettings());
      setConfigNotice(`已导入 ${config.providers.length} 个服务 · ${templateCount} 个模板`);
    } catch (failure) {
      setConfigError(errorText(failure));
    } finally {
      setImporting(false);
    }
  }

  return (
    <SettingSection id="settings-storage" title="存储与诊断">
      {overview ? (
        <div className="grid gap-3 border-b border-border/60 px-4 py-3.5">
          <div className="flex flex-wrap items-end justify-between gap-3">
            <div className="min-w-0">
              <p className="text-[22px] leading-none font-semibold tracking-[-0.01em] tabular-nums">{formatBytes(overview.totalBytes)}</p>
              <p className="mt-1 text-xs text-muted-foreground">{`可清理 ${formatBytes(overview.cleanableBytes)}`}</p>
            </div>
            <code className="min-w-0 truncate font-mono text-xs text-muted-foreground" title={overview.storeDir}>{overview.storeDir}</code>
          </div>
          <StorageBar segments={overview.segments} totalBytes={overview.totalBytes} />
          {cleanable.length > 0 && (
            <div role="group" aria-label="可清理缓存" className="flex flex-wrap gap-2">
              {cleanable.map((segment) => {
                const on = selected.includes(segment.id);
                return (
                  <button key={segment.id} type="button" aria-pressed={on} aria-label={`清理缓存：${segment.label}`}
                    onClick={() => toggle(segment.id)}
                    className={cn(
                      "flex items-center gap-2 rounded-lg border px-2.5 py-1.5 text-left text-xs outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring/40",
                      on ? "border-primary/60 bg-primary-soft text-foreground" : "border-border/70 bg-card text-muted-foreground hover:bg-muted/50 hover:text-foreground",
                    )}>
                    <span aria-hidden="true" className={cn("flex size-3.5 items-center justify-center rounded-[4px] border",
                      on ? "border-primary bg-primary text-primary-foreground" : "border-input")}>
                      {on && <span className="size-1.5 rounded-[2px] bg-primary-foreground" />}
                    </span>
                    <span>{segment.label}</span>
                    <span className="text-muted-foreground tabular-nums">{formatBytes(segment.bytes)}</span>
                  </button>
                );
              })}
            </div>
          )}
          <div className="flex flex-wrap items-center gap-2">
            <Button type="button" size="sm" variant="outline" disabled={!activeSelection.length || cleaning}
              onClick={() => void clean()}>
              {cleaning ? <Spinner aria-hidden="true" /> : <Trash2 data-icon="inline-start" aria-hidden="true" />}清理选中缓存
            </Button>
            <Button type="button" size="sm" variant="ghost" onClick={() => { setError(""); refresh(); }}>
              <RefreshCw data-icon="inline-start" aria-hidden="true" />重新扫描
            </Button>
          </div>
          {notice && <p role="status" className="text-xs text-success">{notice}</p>}
          {error && <p className={ERROR} role="alert">{error}</p>}
        </div>
      ) : (
        <div className="flex flex-wrap items-center justify-between gap-3 border-b border-border/60 px-4 py-3">
          <span className="text-xs text-muted-foreground">{result.status === "loading" ? "读取中…" : "存储信息暂不可用"}</span>
          <Button type="button" size="sm" variant="outline" onClick={() => refresh()}>
            <RefreshCw data-icon="inline-start" aria-hidden="true" />重新扫描
          </Button>
        </div>
      )}
      <SettingRow title="诊断包" meta="脱敏配置与运行态摘要">
        <Button type="button" size="sm" variant="outline" disabled={exporting} onClick={() => void exportDiagnostics()}>
          {exporting ? <Spinner aria-hidden="true" /> : <Download data-icon="inline-start" aria-hidden="true" />}导出诊断包
        </Button>
      </SettingRow>
      {(diagnosticsNotice || diagnosticsError) && (
        <div className="border-t border-border/60 px-4 py-2.5">
          {diagnosticsError ? <p className={ERROR} role="alert">{diagnosticsError}</p>
            : <p role="status" className="text-xs text-success">{diagnosticsNotice}</p>}
        </div>
      )}
      <SettingRow title="配置导出 / 导入" meta="不含密钥与请求头">
        <Button type="button" size="sm" variant="outline" onClick={exportConfig}>
          <Download data-icon="inline-start" aria-hidden="true" />导出配置
        </Button>
        <Button type="button" size="sm" variant="outline" disabled={importing} onClick={() => configFile.current?.click()}>
          {importing ? <Spinner aria-hidden="true" /> : <Upload data-icon="inline-start" aria-hidden="true" />}导入配置
        </Button>
        <input ref={configFile} type="file" accept=".json,application/json" hidden aria-label="导入配置文件"
          onChange={(event) => {
            const file = event.currentTarget.files?.[0];
            event.currentTarget.value = "";
            if (file) void importConfig(file);
          }} />
      </SettingRow>
      {(configNotice || configError) && (
        <div className="border-t border-border/60 px-4 py-2.5">
          {configError ? <p className={ERROR} role="alert">{configError}</p>
            : <p role="status" className="text-xs text-success">{configNotice}</p>}
        </div>
      )}
      <SettingRow title="已归档会话" icon={Archive}
        meta={usage ? `${usage.archivedConversations} 个` : usageResource.result.status === "loading" ? "读取中…" : "暂不可用"}>
        {usage && usage.archivedConversations > 0 && (
          <Button type="button" size="sm" variant="outline" onClick={() => requestSettingsSection("settings-usage")}>用量统计</Button>
        )}
      </SettingRow>
    </SettingSection>
  );
}

type NewModel = {
  id: string; contextWindow: string; maxOutputTokens: string; vision: boolean;
  temperature: string; topP: string; reasoning: boolean; reasoningEffort: string;
};
const emptyModel: NewModel = {
  id: "", contextWindow: "", maxOutputTokens: "", vision: false,
  temperature: "", topP: "", reasoning: false, reasoningEffort: "",
};

function ProviderForm({ provider, defaultModel, saved, removed, tested, patch }: {
  provider?: ExtendedModelProvider;
  defaultModel?: ModelRef;
  saved: (settings: ExtendedChatSettings) => void;
  removed: (settings: ExtendedChatSettings) => void;
  tested: (id: string, test: ConnectionTest) => void;
  patch: (change: ExtendedChatSettingsPatch) => Promise<unknown>;
}) {
  const [name, setName] = useState(provider?.name ?? "");
  const [baseUrl, setBaseUrl] = useState(provider?.baseUrl ?? "");
  const [apiFormat, setApiFormat] = useState<ApiFormat>(provider?.apiFormat === "anthropic" ? "anthropic" : "openai");
  const [enabled, setEnabled] = useState(provider?.enabled !== false);
  const [headersOpen, setHeadersOpen] = useState(Boolean(provider?.headers?.length));
  const [headersText, setHeadersText] = useState(formatHeaders(provider?.headers));
  const [replacing, setReplacing] = useState(!provider?.keySet);
  const [apiKey, setApiKey] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [models, setModels] = useState<ExtendedModelSpec[]>(provider?.models ?? []);
  const [draft, setDraft] = useState(emptyModel);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [discovered, setDiscovered] = useState<string[]>([]);
  const [modelFilter, setModelFilter] = useState("");

  async function run(action: () => Promise<unknown>) {
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    void run(async () => {
      saved(await saveProvider({
        id: provider?.id, name, baseUrl, apiKey: apiKey || undefined, models,
        apiFormat, enabled, headers: parseHeaders(headersText),
      }));
      setApiKey("");
      setReplacing(false);
    });
  }

  function addModel() {
    const id = draft.id.trim();
    if (!id) return;
    if (models.some((item) => item.id === id)) {
      setError(`模型 ${id} 重复`);
      return;
    }
    const contextWindow = Number(draft.contextWindow) || DISCOVERED_CONTEXT;
    const maxOutputTokens = Number(draft.maxOutputTokens) || DISCOVERED_OUTPUT;
    const temperature = draft.temperature === "" ? undefined : Math.min(2, Math.max(0, Number(draft.temperature)));
    const topP = draft.topP === "" ? undefined : Math.min(1, Math.max(0, Number(draft.topP)));
    setError("");
    setModels([...models, {
      id, contextWindow, maxOutputTokens, vision: draft.vision,
      reasoning: draft.reasoning,
      ...(draft.reasoning && draft.reasoningEffort ? { reasoningEffort: draft.reasoningEffort as ReasoningEffort } : {}),
      ...(temperature !== undefined && Number.isFinite(temperature) ? { temperature } : {}),
      ...(topP !== undefined && Number.isFinite(topP) ? { topP } : {}),
    }]);
    setDraft(emptyModel);
  }

  function addDiscovered(id: string) {
    if (models.some((item) => item.id === id)) return;
    setModels([...models, { id, contextWindow: DISCOVERED_CONTEXT, maxOutputTokens: DISCOVERED_OUTPUT, vision: false }]);
  }

  function addOnEnter(event: KeyboardEvent<HTMLTableRowElement>) {
    if (event.key !== "Enter") return;
    event.preventDefault();
    addModel();
  }

  function updateModel(index: number, change: Partial<ExtendedModelSpec>) {
    setModels(models.map((item, at) => at === index ? { ...item, ...change } : item));
  }

  const filterable = models.length > 5;
  const modelTerm = modelFilter.trim().toLowerCase();
  const filteredModels = models
    .map((model, index) => ({ model, index }))
    .filter(({ model }) => !filterable || !modelTerm || model.id.toLowerCase().includes(modelTerm));
  const test = provider?.lastTest;
  return (
    <form aria-label={provider ? provider.name : "添加服务"} onSubmit={submit} className="min-w-0 pt-4">
      {!provider && (
        <div className="mb-4 grid gap-2">
          <span className="text-xs text-muted-foreground">预设服务</span>
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3">
            {providerPresets.map((preset) => (
              <Button key={preset.label} type="button" variant="outline" size="sm" aria-label={preset.label}
                onClick={() => {
                  setName(preset.name);
                  setBaseUrl(preset.baseUrl);
                  setApiFormat(preset.apiFormat ?? "openai");
                  setModels(preset.models);
                }}
                className="h-auto min-h-12 flex-col items-start justify-center gap-0.5 rounded-lg px-3 py-2 text-left whitespace-normal">
                <span className="text-[13px] font-medium">{preset.label}</span>
                <span aria-hidden="true" className="w-full truncate font-mono text-[11px] font-normal text-muted-foreground">
                  {preset.baseUrl || "自定义地址"}
                </span>
              </Button>
            ))}
          </div>
        </div>
      )}
      <div className="grid min-w-0 grid-cols-[88px_minmax(0,1fr)] items-center gap-x-4 gap-y-2.5 @max-[880px]/canvas:grid-cols-1">
        <Label htmlFor="settings-provider-name" className={captionClass}>名称</Label>
        <Input id="settings-provider-name" value={name} onChange={(event) => setName(event.currentTarget.value)} />
        <Label htmlFor="settings-provider-url" className={captionClass}>地址</Label>
        <Input id="settings-provider-url" value={baseUrl} onChange={(event) => setBaseUrl(event.currentTarget.value)} />
        <Label htmlFor="settings-provider-format" className={captionClass}>协议格式</Label>
        <select id="settings-provider-format" aria-label="协议格式" className={selectClass}
          value={apiFormat} onChange={(event) => setApiFormat(event.currentTarget.value as ApiFormat)}>
          <option value="openai">OpenAI 兼容</option>
          <option value="anthropic">Anthropic Messages</option>
        </select>
        <Label htmlFor="settings-provider-enabled" className={captionClass}>启用此服务</Label>
        <div>
          <Switch id="settings-provider-enabled" size="sm" aria-label="启用此服务" checked={enabled}
            onCheckedChange={setEnabled} />
        </div>
        {replacing ? <>
          <Label htmlFor="settings-provider-key" className={captionClass}>密钥</Label>
          <div className="flex items-center gap-1.5">
            <Input id="settings-provider-key" type={showKey ? "text" : "password"} autoComplete="off" value={apiKey}
              onChange={(event) => setApiKey(event.currentTarget.value)} />
            <Tooltip>
              <TooltipTrigger asChild>
                <Button type="button" size="icon-sm" variant="ghost" aria-label={showKey ? "隐藏密钥" : "显示密钥"}
                  onClick={() => setShowKey((value) => !value)}>
                  {showKey ? <EyeOff /> : <Eye />}
                </Button>
              </TooltipTrigger>
              <TooltipContent>{showKey ? "隐藏密钥" : "显示密钥"}</TooltipContent>
            </Tooltip>
          </div>
        </> : <>
          <span className="text-muted-foreground">密钥</span>
          <div className="flex flex-wrap items-center gap-2.5 text-muted-foreground">
            已保存在本机
            <Button type="button" variant="outline" size="sm" onClick={() => setReplacing(true)}>替换</Button>
          </div>
        </>}
        <span />
        <div>
          <Button type="button" variant="ghost" size="sm" className="gap-1.5 px-2 text-xs text-muted-foreground"
            aria-expanded={headersOpen} onClick={() => setHeadersOpen((value) => !value)}>
            <ChevronDown aria-hidden="true" className={cn("size-3.5 transition-transform", headersOpen && "rotate-180")} />
            自定义请求头
          </Button>
        </div>
        {headersOpen && <>
          <span />
          <Textarea aria-label="自定义请求头" placeholder={"Header: Value"} value={headersText}
            className="min-h-20 font-mono text-xs" onChange={(event) => setHeadersText(event.currentTarget.value)} />
        </>}
        {provider && <>
          <span />
          <div className="flex flex-wrap items-center gap-2.5">
            <Button type="button" variant="outline" size="sm" disabled={busy}
              onClick={() => void run(async () => tested(provider.id, await testProvider(provider.id)))}>测试连接</Button>
            <Button type="button" variant="outline" size="sm" disabled={busy}
              onClick={() => void run(async () => { setDiscovered(await fetchProviderModels(provider.id)); })}>
              <RefreshCw aria-hidden="true" data-icon="inline-start" />拉取模型
            </Button>
            {test && <span role="status"
              className={cn("inline-flex items-center gap-1.5 text-xs wrap-anywhere [&_svg]:size-3.5", test.kind === "ok" ? "text-success" : "text-destructive")}>
              <TestIcon test={test} />{testSummary(test)}
            </span>}
          </div>
        </>}
      </div>
      <div className="mt-6 mb-2 flex min-w-0 items-center gap-2">
        <h3 className="shrink-0 text-sm font-semibold text-muted-foreground">模型</h3>
        {filterable && (
          <div className="relative ms-auto w-44 max-w-full min-w-0">
            <Search aria-hidden="true" className="pointer-events-none absolute top-1/2 left-2 size-3 -translate-y-1/2 text-muted-foreground" />
            <Input aria-label="筛选模型" placeholder="筛选模型…" value={modelFilter}
              onChange={(event) => setModelFilter(event.currentTarget.value)}
              className="h-7 bg-background/70 pr-7 pl-7 text-xs" />
            {modelFilter && (
              <Button type="button" size="icon-xs" variant="ghost" aria-label="清除模型筛选"
                className="absolute top-1/2 right-0.5 size-5 -translate-y-1/2"
                onClick={() => setModelFilter("")}><X className="size-3" /></Button>
            )}
          </div>
        )}
      </div>
      <div className="overflow-x-auto rounded-lg border border-border/60 bg-card">
      <Table>
        <TableHeader className="bg-muted/30 [&_tr]:border-border/60">
          <TableRow className="hover:bg-transparent">
            <TableHead className="h-8 text-xs font-medium text-muted-foreground">模型</TableHead>
            <TableHead className="h-8 text-xs font-medium text-muted-foreground">上下文窗口</TableHead>
            <TableHead className="h-8 text-xs font-medium text-muted-foreground">最大输出</TableHead>
            <TableHead className="h-8 text-xs font-medium text-muted-foreground">温度</TableHead>
            <TableHead className="h-8 text-xs font-medium text-muted-foreground">Top-P</TableHead>
            <TableHead className="h-8 text-xs font-medium text-muted-foreground">推理</TableHead>
            <TableHead className={cn("h-8 text-xs font-medium text-muted-foreground", centerClass)}>读图</TableHead>
            <TableHead className={cn("h-8 text-xs font-medium text-muted-foreground", centerClass)}>默认</TableHead>
            <TableHead className={cn("h-8", centerClass)} aria-label="移除" />
          </TableRow>
        </TableHeader>
        <TableBody>
          {filteredModels.map(({ model, index }) => {
            const isSaved = provider?.models.some((item) => item.id === model.id) ?? false;
            return (
              <TableRow key={index}>
                <TableCell className="font-mono text-xs">{model.id}</TableCell>
                <TableCell className="text-muted-foreground">{formatTokens(model.contextWindow)}</TableCell>
                <TableCell className="text-muted-foreground">{formatTokens(model.maxOutputTokens)}</TableCell>
                <TableCell>
                  <Input type="number" step="0.1" min={0} max={2} className="h-7 w-20" aria-label={`${model.id} 温度`}
                    value={model.temperature ?? ""} placeholder="默认"
                    onChange={(event) => {
                      const raw = event.currentTarget.value;
                      if (raw === "") {
                        updateModel(index, { temperature: undefined });
                        return;
                      }
                      const value = Number(raw);
                      if (!Number.isFinite(value)) return;
                      updateModel(index, { temperature: Math.min(2, Math.max(0, value)) });
                    }} />
                </TableCell>
                <TableCell>
                  <Input type="number" step="0.05" min={0} max={1} className="h-7 w-20" aria-label={`${model.id} Top-P`}
                    value={model.topP ?? ""} placeholder="默认"
                    onChange={(event) => {
                      const raw = event.currentTarget.value;
                      if (raw === "") {
                        updateModel(index, { topP: undefined });
                        return;
                      }
                      const value = Number(raw);
                      if (!Number.isFinite(value)) return;
                      updateModel(index, { topP: Math.min(1, Math.max(0, value)) });
                    }} />
                </TableCell>
                <TableCell>
                  <div className="flex items-center gap-1.5">
                    <Switch size="sm" checked={Boolean(model.reasoning)} aria-label={`${model.id} 推理`}
                      onCheckedChange={(reasoning) => updateModel(index, {
                        reasoning, reasoningEffort: reasoning ? model.reasoningEffort : undefined,
                      })} />
                    <select aria-label={`${model.id} 推理强度`} disabled={!model.reasoning}
                      value={model.reasoningEffort ?? ""} className={cn(selectClass, "h-7 w-16 text-xs disabled:opacity-50")}
                      onChange={(event) => {
                        const value = event.currentTarget.value;
                        updateModel(index, { reasoningEffort: value === "" ? undefined : value as ReasoningEffort });
                      }}>
                      <option value="">默认</option>
                      <option value="low">低</option>
                      <option value="medium">中</option>
                      <option value="high">高</option>
                    </select>
                  </div>
                </TableCell>
                <TableCell className={centerClass}>
                  <Switch size="sm" checked={model.vision} aria-label={`${model.id} 读图`}
                    onCheckedChange={(vision) => updateModel(index, { vision })} />
                </TableCell>
                <TableCell className={centerClass}>
                  <input type="radio" name="settings-default-model" className="size-4 align-middle accent-primary"
                    aria-label={`${model.id} 设为默认`} disabled={!isSaved || busy}
                    checked={defaultModel?.providerId === provider?.id && defaultModel?.model === model.id}
                    onChange={() => {
                      if (provider) void run(() => patch({ defaultModel: { providerId: provider.id, model: model.id } }));
                    }} />
                </TableCell>
                <TableCell className={centerClass}>
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <Button type="button" variant="ghost" size="icon-sm" aria-label={`移除 ${model.id}`}
                        onClick={() => setModels(models.filter((_, at) => at !== index))}><Trash2 className="size-3.5" /></Button>
                    </TooltipTrigger>
                    <TooltipContent>{`移除 ${model.id}`}</TooltipContent>
                  </Tooltip>
                </TableCell>
              </TableRow>
            );
          })}
          {filterable && modelTerm && filteredModels.length === 0 && (
            <TableRow className="hover:bg-transparent">
              <TableCell colSpan={9} className="h-10 text-center text-xs text-muted-foreground">没有匹配的模型</TableCell>
            </TableRow>
          )}
        </TableBody>
        <TableFooter className="bg-transparent font-normal">
          <TableRow className="border-b-0 hover:bg-transparent" onKeyDown={addOnEnter}>
            <TableCell><Input className="h-7" aria-label="模型名称" value={draft.id}
              onChange={(event) => setDraft({ ...draft, id: event.currentTarget.value })} /></TableCell>
            <TableCell><Input className="h-7" type="number" min={1} aria-label="上下文窗口（token）" value={draft.contextWindow}
              onChange={(event) => setDraft({ ...draft, contextWindow: event.currentTarget.value })} /></TableCell>
            <TableCell><Input className="h-7" type="number" min={1} aria-label="最大输出（token）" value={draft.maxOutputTokens}
              onChange={(event) => setDraft({ ...draft, maxOutputTokens: event.currentTarget.value })} /></TableCell>
            <TableCell><Input className="h-7 w-20" type="number" step="0.1" min={0} max={2} aria-label="新模型温度"
              value={draft.temperature} placeholder="默认"
              onChange={(event) => setDraft({ ...draft, temperature: event.currentTarget.value })} /></TableCell>
            <TableCell><Input className="h-7 w-20" type="number" step="0.05" min={0} max={1} aria-label="新模型 Top-P"
              value={draft.topP} placeholder="默认"
              onChange={(event) => setDraft({ ...draft, topP: event.currentTarget.value })} /></TableCell>
            <TableCell>
              <div className="flex items-center gap-1.5">
                <Switch size="sm" checked={draft.reasoning} aria-label="新模型推理"
                  onCheckedChange={(reasoning) => setDraft({ ...draft, reasoning, reasoningEffort: reasoning ? draft.reasoningEffort : "" })} />
                <select aria-label="新模型推理强度" disabled={!draft.reasoning} value={draft.reasoningEffort}
                  className={cn(selectClass, "h-7 w-16 text-xs disabled:opacity-50")}
                  onChange={(event) => setDraft({ ...draft, reasoningEffort: event.currentTarget.value })}>
                  <option value="">默认</option>
                  <option value="low">低</option>
                  <option value="medium">中</option>
                  <option value="high">高</option>
                </select>
              </div>
            </TableCell>
            <TableCell className={centerClass}><Switch size="sm" checked={draft.vision} aria-label="新模型读图"
              onCheckedChange={(vision) => setDraft({ ...draft, vision })} /></TableCell>
            <TableCell colSpan={2}>
              <Button type="button" variant="outline" size="sm" disabled={!draft.id.trim()} onClick={addModel}>添加</Button>
            </TableCell>
          </TableRow>
        </TableFooter>
      </Table>
      </div>
      {discovered.length > 0 && (
        <div className="mt-2 flex flex-wrap items-center gap-1.5" role="group" aria-label="拉取到的模型">
          {discovered.map((id) => {
            const added = models.some((item) => item.id === id);
            return (
              <Button key={id} type="button" size="xs" variant={added ? "ghost" : "outline"} disabled={added}
                className="font-mono" onClick={() => addDiscovered(id)}>{id}</Button>
            );
          })}
        </div>
      )}
      {error && <p className={cn("mt-4", ERROR)} role="alert">{error}</p>}
      <div className="mt-5 flex flex-wrap items-center gap-2.5">
        <Button type="submit" size="sm" disabled={busy}>保存</Button>
        {provider && <Button type="button" variant="destructive" size="sm" disabled={busy}
          onClick={() => void run(async () => removed(await removeProvider(provider.id)))}>删除服务</Button>}
      </div>
    </form>
  );
}
