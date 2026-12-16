import { Circle, CircleCheck, Keyboard, OctagonAlert, Plug, Plus, Trash2, Users } from "lucide-react";
import { useState, type FormEvent, type KeyboardEvent } from "react";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Empty, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { Kbd } from "@/components/ui/kbd";
import { Label } from "@/components/ui/label";
import { Spinner } from "@/components/ui/spinner";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableFooter, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { ApiError, errorText } from "../../lib/api";
import { getChatSettings, removeProvider, saveProvider, testProvider, updateChatSettings } from "../../lib/chat";
import { useResource } from "../../lib/useResource";
import type { ChatSettings } from "../../model/ChatSettings";
import type { ChatSettingsPatch } from "../../model/ChatSettingsPatch";
import type { ConnectionTest } from "../../model/ConnectionTest";
import type { ModelProvider } from "../../model/ModelProvider";
import type { ModelRef } from "../../model/ModelRef";
import type { ModelSpec } from "../../model/ModelSpec";
import { formatTokens, providerPresets, testSummary } from "./providers";

/** 服务端没有启用对话 Agent 时设置接口回 503，页面显示空状态。 */
type Loaded = { kind: "ready"; settings: ChatSettings } | { kind: "off"; message: string };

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
  { id: "settings-agents", label: "子 Agent", icon: Users },
  { id: "settings-keys", label: "快捷键", icon: Keyboard },
];

const shortcuts: [string, string[]][] = [
  ["查找工序或修订", ["Ctrl", "K"]],
  ["新对话", ["Ctrl", "N"]],
  ["立即插话", ["Ctrl", "Enter"]],
  ["停止", ["Esc"]],
];

const ERROR = "text-destructive wrap-anywhere";
const sectionClass = "scroll-mt-6 border-b border-border pb-7 last:border-b-0 last:pb-0";
const headClass = "mb-4 flex items-center justify-between gap-4";
const titleClass = "text-[13px] font-semibold";
const captionClass = "font-normal text-muted-foreground";
/** 读图、默认、移除三列居中。 */
const centerClass = "w-16 text-center";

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

function Settings({ initial }: { initial: ChatSettings }) {
  const [settings, setSettings] = useState(initial);
  /** 正在编辑的服务；为空时是新建表单。 */
  const [selected, setSelected] = useState(initial.providers[0]?.id);
  const [current, setCurrent] = useState("settings-models");
  const [agentError, setAgentError] = useState("");
  const provider = settings.providers.find((item) => item.id === selected);
  const { subAgentsMin, subAgentsMax } = settings.limits;

  function saved(next: ChatSettings) {
    if (!provider) setSelected(next.providers.find((item) => !settings.providers.some((old) => old.id === item.id))?.id);
    setSettings(next);
  }

  function removed(next: ChatSettings) {
    setSelected(next.providers[0]?.id);
    setSettings(next);
  }

  function tested(id: string, test: ConnectionTest) {
    setSettings((value) => ({
      ...value,
      providers: value.providers.map((item) => item.id === id ? { ...item, lastTest: test } : item),
    }));
  }

  async function patch(change: ChatSettingsPatch) {
    setSettings(await updateChatSettings(change));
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
            {settings.providers.length > 0 && <ul className="overflow-hidden rounded-lg border">
              {settings.providers.map((item) => (
                <li key={item.id} className={cn("border-t first:border-t-0", item.id === selected && "bg-muted/60")}>
                  <button type="button"
                    className="grid h-11 w-full cursor-pointer grid-cols-[16px_112px_minmax(0,1fr)_auto_minmax(0,max-content)] items-center gap-2.5 px-3.5 text-left *:truncate"
                    aria-current={item.id === selected ? "true" : undefined} onClick={() => setSelected(item.id)}>
                    <TestIcon test={item.lastTest} />
                    <span>{item.name}</span>
                    <code className="font-mono text-xs text-muted-foreground">{item.baseUrl}</code>
                    <span className="text-xs text-muted-foreground">{item.keySet ? "密钥已保存" : "未填密钥"}</span>
                    {item.lastTest ? (
                      <span className={cn("max-w-65 text-xs", item.lastTest.kind === "ok" ? "text-muted-foreground" : "text-destructive")}
                        title={testSummary(item.lastTest)}>{testSummary(item.lastTest)}</span>
                    ) : <span className="max-w-65 text-xs text-muted-foreground">未测试</span>}
                  </button>
                </li>
              ))}
            </ul>}
            <ProviderForm key={provider?.id ?? "new"} provider={provider} defaultModel={settings.defaultModel}
              saved={saved} removed={removed} tested={tested} patch={patch} />
          </section>
          <section className={sectionClass} id="settings-agents">
            <div className={headClass}><h2 className={titleClass}>子 Agent</h2></div>
            <div className="flex flex-wrap items-center gap-4">
              <Label htmlFor="settings-sub-agents" className={captionClass}>同时运行上限</Label>
              <Input id="settings-sub-agents" type="number" className="w-28" defaultValue={settings.subAgents}
                min={subAgentsMin} max={subAgentsMax} onBlur={(event) => commitSubAgents(event.currentTarget)} />
              {agentError && <span className={ERROR} role="alert">{agentError}</span>}
            </div>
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

type NewModel = { id: string; contextWindow: string; maxOutputTokens: string; vision: boolean };
const emptyModel: NewModel = { id: "", contextWindow: "", maxOutputTokens: "", vision: false };

function ProviderForm({ provider, defaultModel, saved, removed, tested, patch }: {
  provider?: ModelProvider;
  defaultModel?: ModelRef;
  saved: (settings: ChatSettings) => void;
  removed: (settings: ChatSettings) => void;
  tested: (id: string, test: ConnectionTest) => void;
  patch: (change: ChatSettingsPatch) => Promise<void>;
}) {
  const [name, setName] = useState(provider?.name ?? "");
  const [baseUrl, setBaseUrl] = useState(provider?.baseUrl ?? "");
  const [replacing, setReplacing] = useState(!provider?.keySet);
  const [apiKey, setApiKey] = useState("");
  const [models, setModels] = useState<ModelSpec[]>(provider?.models ?? []);
  const [draft, setDraft] = useState(emptyModel);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function run(action: () => Promise<void>) {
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
      saved(await saveProvider({ id: provider?.id, name, baseUrl, apiKey: apiKey || undefined, models }));
      setApiKey("");
      setReplacing(false);
    });
  }

  function addModel() {
    if (!draft.id.trim()) return;
    setModels([...models, { id: draft.id.trim(), contextWindow: Number(draft.contextWindow),
      maxOutputTokens: Number(draft.maxOutputTokens), vision: draft.vision }]);
    setDraft(emptyModel);
  }

  function addOnEnter(event: KeyboardEvent<HTMLTableRowElement>) {
    if (event.key !== "Enter") return;
    event.preventDefault();
    addModel();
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
                setModels(preset.models);
              }}>{preset.label}</Button>
            ))}
          </div>
        </>}
        <Label htmlFor="settings-provider-name" className={captionClass}>名称</Label>
        <Input id="settings-provider-name" value={name} onChange={(event) => setName(event.currentTarget.value)} />
        <Label htmlFor="settings-provider-url" className={captionClass}>地址</Label>
        <Input id="settings-provider-url" value={baseUrl} onChange={(event) => setBaseUrl(event.currentTarget.value)} />
        {replacing ? <>
          <Label htmlFor="settings-provider-key" className={captionClass}>密钥</Label>
          <Input id="settings-provider-key" type="password" autoComplete="off" value={apiKey}
            onChange={(event) => setApiKey(event.currentTarget.value)} />
        </> : <>
          <span className="text-muted-foreground">密钥</span>
          <div className="flex flex-wrap items-center gap-2.5 text-muted-foreground">
            已保存在本机
            <Button type="button" variant="outline" size="sm" onClick={() => setReplacing(true)}>替换</Button>
          </div>
        </>}
        {provider && <>
          <span />
          <div className="flex flex-wrap items-center gap-2.5">
            <Button type="button" variant="outline" size="sm" disabled={busy}
              onClick={() => void run(async () => tested(provider.id, await testProvider(provider.id)))}>测试连接</Button>
            {test && <span role="status"
              className={cn("inline-flex items-center gap-1.5 text-xs wrap-anywhere [&_svg]:size-3.5", test.kind === "ok" ? "text-success" : "text-destructive")}>
              <TestIcon test={test} />{testSummary(test)}
            </span>}
          </div>
        </>}
      </div>
      <h3 className="mt-6 mb-2 text-sm font-semibold text-muted-foreground">模型</h3>
      <Table>
        <TableHeader>
          <TableRow className="hover:bg-transparent">
            <TableHead className="h-8 text-xs font-medium text-muted-foreground">模型</TableHead>
            <TableHead className="h-8 text-xs font-medium text-muted-foreground">上下文窗口</TableHead>
            <TableHead className="h-8 text-xs font-medium text-muted-foreground">最大输出</TableHead>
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
                <TableCell className={centerClass}>
                  <Switch size="sm" checked={model.vision} aria-label={`${model.id} 读图`}
                    onCheckedChange={(vision) => setModels(models.map((item, at) => at === index ? { ...item, vision } : item))} />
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
            <TableCell className={centerClass}><Switch size="sm" checked={draft.vision} aria-label="新模型读图"
              onCheckedChange={(vision) => setDraft({ ...draft, vision })} /></TableCell>
            <TableCell colSpan={2}>
              <Button type="button" variant="outline" size="sm" disabled={!draft.id.trim()} onClick={addModel}>添加</Button>
            </TableCell>
          </TableRow>
        </TableFooter>
      </Table>
      {error && <p className={cn("mt-4", ERROR)} role="alert">{error}</p>}
      <div className="mt-5 flex flex-wrap items-center gap-2.5">
        <Button type="submit" size="sm" disabled={busy}>保存</Button>
        {provider && <Button type="button" variant="destructive" size="sm" disabled={busy}
          onClick={() => void run(async () => removed(await removeProvider(provider.id)))}>删除服务</Button>}
      </div>
    </form>
  );
}
