import {
  ChevronDown, Circle, CircleCheck, Eye, EyeOff, Globe, Keyboard, OctagonAlert, Plug, Plus, RefreshCw, Trash2, Users,
} from "lucide-react";
import { useState, type FormEvent, type KeyboardEvent } from "react";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Empty, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { Kbd } from "@/components/ui/kbd";
import { Label } from "@/components/ui/label";
import { Spinner } from "@/components/ui/spinner";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableFooter, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Textarea } from "@/components/ui/textarea";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { ApiError, errorText } from "../../lib/api";
import {
  fetchProviderModels, getChatSettings, removeProvider, saveProvider, testProvider, updateChatSettings,
  type ApiFormat, type ExtendedChatSettings, type ExtendedChatSettingsPatch, type ExtendedModelProvider,
  type ExtendedModelSpec, type HttpHeader, type ReasoningEffort,
} from "../../lib/chat";
import { useResource } from "../../lib/useResource";
import type { ChatLimits } from "../../model/ChatLimits";
import type { ChatMode } from "../../model/ChatMode";
import type { ConnectionTest } from "../../model/ConnectionTest";
import type { ModelRef } from "../../model/ModelRef";
import { formatTokens, providerPresets, testSummary } from "./providers";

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

const sections = [
  { id: "settings-models", label: "模型服务", icon: Plug },
  { id: "settings-agents", label: "Agent 设定", icon: Users },
  { id: "settings-network", label: "网络与代理", icon: Globe },
  { id: "settings-keys", label: "快捷键", icon: Keyboard },
];

const shortcuts: [string, string[]][] = [
  ["切换侧栏", ["Ctrl", "B"]],
  ["切换右侧面板", ["Ctrl", "\\"]],
  ["查找工序或修订", ["Ctrl", "K"]],
  ["新对话", ["Ctrl", "N"]],
  ["立即插话", ["Ctrl", "Enter"]],
  ["停止", ["Esc"]],
];

const MODE_OPTIONS: [ChatMode, string][] = [["dispatch", "派活"], ["plan", "计划"], ["ask", "问答"]];
const STALL_PRESETS: [number, string][] = [[180, "3 分钟"], [300, "5 分钟"], [600, "10 分钟"], [900, "15 分钟"]];
const DISCOVERED_CONTEXT = 128_000;
const DISCOVERED_OUTPUT = 16_384;

const ERROR = "text-destructive wrap-anywhere";
const sectionClass = "scroll-mt-6 border-b border-border pb-7 last:border-b-0 last:pb-0";
const headClass = "mb-4 flex items-center justify-between gap-4";
const titleClass = "text-[13px] font-semibold";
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
  const [agentError, setAgentError] = useState("");
  const [networkError, setNetworkError] = useState("");
  const [providerError, setProviderError] = useState("");
  const [toggling, setToggling] = useState<string>();
  const [instructions, setInstructions] = useState(initial.customInstructions ?? "");
  const [proxy, setProxy] = useState(initial.proxyUrl ?? "");
  const provider = settings.providers.find((item) => item.id === selected);
  const { subAgentsMin, subAgentsMax } = settings.limits;
  const limits = settings.limits as ChatLimits & {
    stallTimeoutMin?: number; stallTimeoutMax?: number; stallTimeoutDefault?: number;
  };
  const stallMin = limits.stallTimeoutMin ?? 60;
  const stallMax = limits.stallTimeoutMax ?? 1800;
  const stallDefault = limits.stallTimeoutDefault ?? 300;
  const stallValue = settings.stallTimeoutSecs ?? stallDefault;
  const [stallDraft, setStallDraft] = useState(String(stallValue));
  const defaultMode = settings.defaultMode ?? "dispatch";
  const subAgentModel = settings.subAgentModel;
  const subAgentValue = subAgentModel ? `${subAgentModel.providerId}::${subAgentModel.model}` : "";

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
    document.getElementById(id)?.scrollIntoView({ block: "start" });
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
      <nav className="grid w-52 flex-none content-start gap-px border-r border-border px-3 py-5 @max-[880px]/canvas:flex @max-[880px]/canvas:w-auto @max-[880px]/canvas:overflow-x-auto @max-[880px]/canvas:border-r-0 @max-[880px]/canvas:border-b @max-[880px]/canvas:px-3 @max-[880px]/canvas:py-2"
        aria-label="设置">
        {sections.map(({ id, label, icon: Icon }) => (
          <Button key={id} type="button" variant="ghost"
            className="h-8 justify-start gap-2 rounded-md px-2 text-[13px] font-normal text-muted-foreground aria-[current=true]:bg-muted aria-[current=true]:font-medium aria-[current=true]:text-foreground @max-[880px]/canvas:h-8 @max-[880px]/canvas:flex-none"
            aria-current={id === current ? "true" : undefined} onClick={() => jump(id)}>
            <Icon />{label}
          </Button>
        ))}
      </nav>
      <div className="min-w-0 flex-1 overflow-auto bg-background px-8 py-7 @max-[880px]/canvas:px-4 @max-[880px]/canvas:py-5">
        <div className="mx-auto grid max-w-3xl gap-6">
          <section className={sectionClass} id="settings-models">
            <div className={headClass}>
              <h2 className={titleClass}>模型服务</h2>
              <Button type="button" variant="outline" size="sm" disabled={!provider} onClick={() => setSelected(undefined)}>
                <Plus data-icon="inline-start" />添加服务
              </Button>
            </div>
            {providerError && <p className={cn("mb-3", ERROR)} role="alert">{providerError}</p>}
            {settings.providers.length > 0 && <ul className="overflow-hidden rounded-lg border">
              {settings.providers.map((item) => (
                <li key={item.id} className={cn("flex items-center gap-2 border-t pr-3 first:border-t-0", item.id === selected && "bg-muted/60")}>
                  <button type="button"
                    className="grid min-w-0 flex-1 grid-cols-[16px_minmax(0,112px)_auto_minmax(0,1fr)_auto_minmax(0,max-content)] items-center gap-2.5 px-3.5 py-2.5 text-left *:truncate"
                    aria-current={item.id === selected ? "true" : undefined} onClick={() => setSelected(item.id)}>
                    <TestIcon test={item.lastTest} />
                    <span>{item.name}</span>
                    <Badge variant="outline">{item.apiFormat === "anthropic" ? "Anthropic" : "OpenAI"}</Badge>
                    <code className="font-mono text-xs text-muted-foreground">{item.baseUrl}</code>
                    <span className="text-xs text-muted-foreground">{item.keySet ? "密钥已保存" : "未填密钥"}</span>
                    {item.lastTest ? (
                      <span className={cn("max-w-65 text-xs", item.lastTest.kind === "ok" ? "text-muted-foreground" : "text-destructive")}
                        title={testSummary(item.lastTest)}>{testSummary(item.lastTest)}</span>
                    ) : <span className="max-w-65 text-xs text-muted-foreground">未测试</span>}
                  </button>
                  <Switch size="sm" checked={item.enabled !== false} disabled={toggling === item.id}
                    aria-label={`启用 ${item.name}`} onCheckedChange={(enabled) => void toggleProvider(item, enabled)} />
                </li>
              ))}
            </ul>}
            <ProviderForm key={provider?.id ?? "new"} provider={provider} defaultModel={settings.defaultModel}
              saved={saved} removed={removed} tested={tested} patch={patch} />
          </section>
          <section className={sectionClass} id="settings-agents">
            <div className={headClass}><h2 className={titleClass}>子 Agent</h2></div>
            <div className="grid gap-5">
              <div className="flex flex-wrap items-center gap-3">
                <span className={cn(captionClass, "w-36 text-[13px]")}>默认对话模式</span>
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
              </div>
              <div className="flex flex-wrap items-center gap-4">
                <Label htmlFor="settings-sub-agents" className={captionClass}>同时运行上限</Label>
                <Input id="settings-sub-agents" type="number" className="w-28" defaultValue={settings.subAgents}
                  min={subAgentsMin} max={subAgentsMax} onBlur={(event) => commitSubAgents(event.currentTarget)} />
              </div>
              <div className="flex flex-wrap items-center gap-4">
                <Label htmlFor="settings-sub-agent-model" className={captionClass}>子 Agent 专用模型</Label>
                <select id="settings-sub-agent-model" value={subAgentValue} className={selectClass}
                  onChange={(event) => changeSubAgentModel(event.currentTarget.value)}>
                  <option value="">跟随主模型</option>
                  {settings.providers.flatMap((item) => item.models.map((spec) => (
                    <option key={`${item.id}::${spec.id}`} value={`${item.id}::${spec.id}`}>{`${spec.id} · ${item.name}`}</option>
                  )))}
                </select>
              </div>
              <div className="flex flex-wrap items-center gap-4">
                <Label htmlFor="settings-stall-timeout" className={captionClass}>空转超时保护</Label>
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
              </div>
              <div className="grid gap-1.5">
                <div className="flex items-center justify-between gap-4">
                  <Label htmlFor="settings-custom-instructions" className={captionClass}>自定义 Agent 指令</Label>
                  <span className="text-xs text-muted-foreground tabular-nums">{`${instructions.length} / 4000`}</span>
                </div>
                <Textarea id="settings-custom-instructions" aria-label="自定义 Agent 指令" maxLength={4000} rows={4}
                  value={instructions} onChange={(event) => setInstructions(event.currentTarget.value)} />
                <div className="flex flex-wrap items-center gap-2.5">
                  <Button type="button" size="sm" onClick={saveInstructions}>保存指令</Button>
                </div>
              </div>
              {agentError && <span className={ERROR} role="alert">{agentError}</span>}
            </div>
          </section>
          <section className={sectionClass} id="settings-network">
            <div className={headClass}><h2 className={titleClass}>网络与代理</h2></div>
            <div className="flex flex-wrap items-end gap-2.5">
              <div className="grid gap-1.5">
                <Label htmlFor="settings-proxy-url" className={captionClass}>代理地址</Label>
                <Input id="settings-proxy-url" aria-label="代理地址" placeholder="http://127.0.0.1:7890" className="w-80"
                  value={proxy} onChange={(event) => setProxy(event.currentTarget.value)} />
              </div>
              <Button type="button" size="sm" onClick={saveProxy}>保存代理</Button>
              <Button type="button" variant="outline" size="sm" onClick={clearProxy}>清除</Button>
            </div>
            {networkError && <p className={cn("mt-3", ERROR)} role="alert">{networkError}</p>}
          </section>
          <section className={sectionClass} id="settings-keys">
            <div className={headClass}><h2 className={titleClass}>快捷键</h2></div>
            <dl className="grid max-w-110 grid-cols-[200px_auto]">
              {shortcuts.map(([label, keys]) => (
                <div key={label} className="contents *:flex *:h-9 *:items-center *:border-b">
                  <dt className="text-muted-foreground">{label}</dt>
                  <dd className="gap-1">{keys.map((key) => <Kbd key={key}>{key}</Kbd>)}</dd>
                </div>
              ))}
            </dl>
          </section>
        </div>
      </div>
    </div>
  );
}

type NewModel = {
  id: string; contextWindow: string; maxOutputTokens: string; vision: boolean;
  temperature: string; reasoning: boolean; reasoningEffort: string;
};
const emptyModel: NewModel = {
  id: "", contextWindow: "", maxOutputTokens: "", vision: false,
  temperature: "", reasoning: false, reasoningEffort: "",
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
    setError("");
    setModels([...models, {
      id, contextWindow, maxOutputTokens, vision: draft.vision,
      reasoning: draft.reasoning,
      ...(draft.reasoning && draft.reasoningEffort ? { reasoningEffort: draft.reasoningEffort as ReasoningEffort } : {}),
      ...(temperature !== undefined && Number.isFinite(temperature) ? { temperature } : {}),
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

  const test = provider?.lastTest;
  return (
    <form aria-label={provider ? provider.name : "添加服务"} onSubmit={submit}>
      <div className="mt-5 grid grid-cols-[88px_minmax(0,440px)] items-center gap-x-4 gap-y-2.5 @max-[880px]/canvas:grid-cols-1">
        {!provider && <>
          <span className="text-muted-foreground">预设</span>
          <div className="flex flex-wrap items-center gap-2.5">
            {providerPresets.map((preset) => (
              <Button key={preset.label} type="button" variant="outline" size="sm" onClick={() => {
                setName(preset.name);
                setBaseUrl(preset.baseUrl);
                setApiFormat(preset.apiFormat ?? "openai");
                setModels(preset.models);
              }}>{preset.label}</Button>
            ))}
          </div>
        </>}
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
      <h3 className="mt-6 mb-2 text-sm font-semibold text-muted-foreground">模型</h3>
      <div className="overflow-x-auto">
      <Table>
        <TableHeader>
          <TableRow className="hover:bg-transparent">
            <TableHead className="h-8 text-xs font-medium text-muted-foreground">模型</TableHead>
            <TableHead className="h-8 text-xs font-medium text-muted-foreground">上下文窗口</TableHead>
            <TableHead className="h-8 text-xs font-medium text-muted-foreground">最大输出</TableHead>
            <TableHead className="h-8 text-xs font-medium text-muted-foreground">温度</TableHead>
            <TableHead className="h-8 text-xs font-medium text-muted-foreground">推理</TableHead>
            <TableHead className={cn("h-8 text-xs font-medium text-muted-foreground", centerClass)}>读图</TableHead>
            <TableHead className={cn("h-8 text-xs font-medium text-muted-foreground", centerClass)}>默认</TableHead>
            <TableHead className={cn("h-8", centerClass)} aria-label="移除" />
          </TableRow>
        </TableHeader>
        <TableBody>
          {models.map((model, index) => {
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
