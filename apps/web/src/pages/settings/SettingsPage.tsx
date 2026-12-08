import { Button, EmptyState, IconButton, Input, Kbd, NumberField, Spinner, Switch } from "@raystack/apsara";
import { Circle, CircleCheck, FileSpreadsheet, Keyboard, OctagonAlert, Plug, Plus, Trash2, Users } from "lucide-react";
import { useEffect, useState, type FormEvent, type KeyboardEvent } from "react";
import {
  ApiError,
  errorText,
  extractLibraryTemplate,
  getLibrary,
  inspectTemplateShapes,
  inspectWorkbookSheets,
  type TemplateShapeReport,
} from "../../lib/api";
import type { CompanyLibrary } from "../../model/CompanyLibrary";
import { getChatSettings, removeProvider, saveProvider, testProvider, updateChatSettings } from "../../lib/chat";
import { useResource } from "../../lib/useResource";
import type { ChatSettings } from "../../model/ChatSettings";
import type { ChatSettingsPatch } from "../../model/ChatSettingsPatch";
import type { ConnectionTest } from "../../model/ConnectionTest";
import type { ModelProvider } from "../../model/ModelProvider";
import type { ModelRef } from "../../model/ModelRef";
import type { ModelSpec } from "../../model/ModelSpec";
import { formatTokens, providerPresets, testSummary } from "./providers";
import "./settings.css";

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
  { id: "settings-templates", label: "母版抽取", icon: FileSpreadsheet },
  { id: "settings-keys", label: "快捷键", icon: Keyboard },
];

const shortcuts: [string, string[]][] = [
  ["打开 / 收起画布", ["Ctrl", "L"]],
  ["新对话", ["Ctrl", "N"]],
  ["立即插话", ["Ctrl", "Enter"]],
  ["停止", ["Esc"]],
];

export function SettingsPage() {
  const { result, retry } = useResource(loadSettings);
  if (result.status === "loading") return <div className="sop-loading"><Spinner size={3} aria-label="读取中" /></div>;
  if (result.status === "error") {
    return <div className="flow-empty">
      <p className="flow-error" role="alert">{result.error}</p>
      <Button type="button" variant="outline" onClick={retry}>重试</Button>
    </div>;
  }
  if (result.data.kind === "off") return <EmptyState className="sop-empty" icon={<Plug size={28} />} heading={result.data.message} />;
  return <Settings initial={result.data.settings} />;
}

function TestIcon({ test }: { test?: ConnectionTest }) {
  if (!test) return <Circle size={16} className="settings-none" />;
  return test.kind === "ok" ? <CircleCheck size={16} className="settings-ok" /> : <OctagonAlert size={16} className="settings-bad" />;
}

function Settings({ initial }: { initial: ChatSettings }) {
  const [settings, setSettings] = useState(initial);
  /** 正在编辑的服务；为空时是新建表单。 */
  const [selected, setSelected] = useState(initial.providers[0]?.id);
  const [current, setCurrent] = useState("settings-models");
  const [agentError, setAgentError] = useState("");
  const provider = settings.providers.find((item) => item.id === selected);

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

  return (
    <div className="settings">
      <nav className="settings-nav" aria-label="设置">
        {sections.map(({ id, label, icon: Icon }) => (
          <button key={id} type="button" aria-current={id === current ? "true" : undefined} onClick={() => jump(id)}>
            <Icon size={15} />{label}
          </button>
        ))}
      </nav>
      <div className="settings-main">
        <div className="settings-inner">
          <section className="settings-section" id="settings-models">
            <div className="settings-head">
              <h2>模型服务</h2>
              <Button type="button" variant="outline" color="neutral" size="small" leadingIcon={<Plus size={14} />}
                disabled={!provider} onClick={() => setSelected(undefined)}>添加服务</Button>
            </div>
            {settings.providers.length > 0 && <ul className="settings-services">
              {settings.providers.map((item) => (
                <li key={item.id} className={item.id === selected ? "is-current" : undefined}>
                  <button type="button" aria-current={item.id === selected ? "true" : undefined} onClick={() => setSelected(item.id)}>
                    <TestIcon test={item.lastTest} />
                    <span>{item.name}</span>
                    <code>{item.baseUrl}</code>
                    <span className="settings-status">{item.keySet ? "密钥已保存" : "未填密钥"}</span>
                    {item.lastTest ? (
                      <span className={item.lastTest.kind === "ok" ? "settings-status" : "settings-status settings-bad"}
                        title={testSummary(item.lastTest)}>{testSummary(item.lastTest)}</span>
                    ) : <span className="settings-status">未测试</span>}
                  </button>
                </li>
              ))}
            </ul>}
            <ProviderForm key={provider?.id ?? "new"} provider={provider} defaultModel={settings.defaultModel}
              saved={saved} removed={removed} tested={tested} patch={patch} />
          </section>
          <section className="settings-section" id="settings-agents">
            <div className="settings-head"><h2>子 Agent</h2></div>
            <div className="settings-row">
              <label htmlFor="settings-sub-agents">同时运行上限</label>
              <NumberField id="settings-sub-agents" className="settings-number" defaultValue={settings.subAgents}
                min={settings.limits.subAgentsMin} max={settings.limits.subAgentsMax}
                onValueCommitted={(value) => {
                  if (value === null || value === settings.subAgents) return;
                  setAgentError("");
                  patch({ subAgents: value }).catch((error: unknown) => setAgentError(errorText(error)));
                }} />
              {agentError && <span className="flow-error" role="alert">{agentError}</span>}
            </div>
          </section>
          <TemplateExtractSection />
          <section className="settings-section" id="settings-keys">
            <div className="settings-head"><h2>快捷键</h2></div>
            <dl className="settings-keys">
              {shortcuts.map(([label, keys]) => (
                <div key={label}>
                  <dt>{label}</dt>
                  <dd>{keys.map((key) => <Kbd key={key}>{key}</Kbd>)}</dd>
                </div>
              ))}
            </dl>
          </section>
        </div>
      </div>
    </div>
  );
}

export function TemplateExtractSection() {
  const [library, setLibrary] = useState<CompanyLibrary>();
  const [layoutId, setLayoutId] = useState("");
  const [file, setFile] = useState<File>();
  const [sheets, setSheets] = useState<string[]>([]);
  const [sheet, setSheet] = useState("");
  const [shapeReport, setShapeReport] = useState<TemplateShapeReport>();
  const [mapping, setMapping] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [done, setDone] = useState("");

  useEffect(() => {
    const abort = new AbortController();
    getLibrary(abort.signal).then(
      (lib) => {
        if (!lib || abort.signal.aborted) return;
        setLibrary(lib);
        setLayoutId((prev) => prev || lib.layouts[0]?.id || "");
      },
      () => {},
    );
    return () => abort.abort();
  }, []);

  useEffect(() => {
    if (!file || !sheet || !layoutId) {
      setShapeReport(undefined);
      setMapping({});
      return;
    }
    let cancelled = false;
    setError("");
    inspectTemplateShapes(file, sheet, layoutId).then(
      (report) => {
        if (cancelled) return;
        setShapeReport(report);
        setMapping({});
      },
      (failure) => {
        if (cancelled) return;
        setShapeReport(undefined);
        setError(errorText(failure));
      },
    );
    return () => {
      cancelled = true;
    };
  }, [file, sheet, layoutId]);

  async function onPickFile(next: File | undefined) {
    setFile(next);
    setSheets([]);
    setSheet("");
    setShapeReport(undefined);
    setMapping({});
    setError("");
    setDone("");
    if (!next) return;
    setBusy(true);
    try {
      const res = await inspectWorkbookSheets(next);
      setSheets(res.sheets);
      setSheet(res.sheets[0] ?? "");
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!file || !sheet || !layoutId) return;
    setBusy(true);
    setError("");
    setDone("");
    try {
      const pairs = Object.entries(mapping)
        .filter(([, id]) => id !== "")
        .map(([target, id]) => ({ id: Number(id), target }));
      const updated = await extractLibraryTemplate(file, sheet, layoutId, pairs);
      setLibrary(updated);
      setDone(`已从「${sheet}」更新版式 ${layoutId} 母版`);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }

  const missing = shapeReport?.missing ?? [];
  const candidates = shapeReport?.candidates ?? [];
  const missingUnmapped = missing.some((target) => !mapping[target]);

  return (
    <section className="settings-section" id="settings-templates">
      <div className="settings-head"><h2>母版抽取</h2></div>
      <form className="settings-form" onSubmit={submit}>
        <fieldset className="flow-fields" disabled={busy || !library?.layouts.length}>
          <label>
            目标版式
            <select value={layoutId} onChange={(e) => setLayoutId(e.currentTarget.value)} required>
              {(library?.layouts ?? []).map((l) => (
                <option key={l.id} value={l.id}>{l.name} ({l.id})</option>
              ))}
            </select>
          </label>
          <label>
            参考 SOP 工作簿（.xlsx）
            <input type="file" accept=".xlsx" onChange={(e) => void onPickFile(e.currentTarget.files?.[0])} />
          </label>
          {sheets.length > 0 && (
            <label>
              抽取工作表
              <select value={sheet} onChange={(e) => setSheet(e.currentTarget.value)} required>
                {sheets.map((name) => <option key={name} value={name}>{name}</option>)}
              </select>
            </label>
          )}
          {missing.length > 0 && (
            <div className="template-mapping">
              {missing.map((target) => (
                <label key={target}>
                  {target}
                  <select
                    value={mapping[target] ?? ""}
                    onChange={(e) => {
                      const id = e.currentTarget.value;
                      setMapping((prev) => ({ ...prev, [target]: id }));
                    }}
                  >
                    <option value="">选择候选形状…</option>
                    {candidates.map((c) => (
                      <option key={c.id} value={String(c.id)}>
                        {`${c.name}${c.cell ? ` · ${c.cell}` : ""} · id=${c.id}${c.solidFill ? "" : "（无纯色填充）"}`}
                      </option>
                    ))}
                  </select>
                </label>
              ))}
            </div>
          )}
        </fieldset>
        {error && <p className="flow-error" role="alert">{error}</p>}
        {done && <p className="settings-ok" role="status">{done}</p>}
        <div className="flow-actions">
          <Button type="submit" size="small" disabled={busy || !file || !sheet || !layoutId || (missing.length > 0 && missingUnmapped)}>
            {busy && <Spinner size={1} />}{busy ? "正在处理…" : "抽取并更新母版"}
          </Button>
        </div>
      </form>
    </section>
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
    <form className="settings-provider" aria-label={provider ? provider.name : "添加服务"} onSubmit={submit}>
      <div className="settings-form">
        {!provider && <>
          <span className="settings-label">预设</span>
          <div className="settings-presets">
            {providerPresets.map((preset) => (
              <Button key={preset.label} type="button" variant="outline" color="neutral" size="small" onClick={() => {
                setName(preset.name);
                setBaseUrl(preset.baseUrl);
                setModels(preset.models);
              }}>{preset.label}</Button>
            ))}
          </div>
        </>}
        <label htmlFor="settings-provider-name">名称</label>
        <Input size="small" id="settings-provider-name" value={name} onChange={(event) => setName(event.currentTarget.value)} />
        <label htmlFor="settings-provider-url">地址</label>
        <Input size="small" id="settings-provider-url" value={baseUrl} onChange={(event) => setBaseUrl(event.currentTarget.value)} />
        {replacing ? <>
          <label htmlFor="settings-provider-key">密钥</label>
          <Input size="small" id="settings-provider-key" type="password" autoComplete="off" value={apiKey}
            onChange={(event) => setApiKey(event.currentTarget.value)} />
        </> : <>
          <span className="settings-label">密钥</span>
          <div className="settings-key">
            已保存在本机
            <Button type="button" variant="outline" color="neutral" size="small" onClick={() => setReplacing(true)}>替换</Button>
          </div>
        </>}
        {provider && <>
          <span />
          <div className="settings-test">
            <Button type="button" variant="outline" color="neutral" size="small" disabled={busy}
              onClick={() => void run(async () => tested(provider.id, await testProvider(provider.id)))}>测试连接</Button>
            {test && <span role="status" className={test.kind === "ok" ? "settings-ok" : "settings-bad"}>
              <TestIcon test={test} />{testSummary(test)}
            </span>}
          </div>
        </>}
      </div>
      <h3>模型</h3>
      <table className="settings-models">
        <thead>
          <tr><th>模型</th><th>上下文窗口</th><th>最大输出</th><th>读图</th><th>默认</th><th aria-label="移除" /></tr>
        </thead>
        <tbody>
          {models.map((model, index) => {
            const isSaved = provider?.models.some((item) => item.id === model.id) ?? false;
            return (
              <tr key={index}>
                <td>{model.id}</td>
                <td>{formatTokens(model.contextWindow)}</td>
                <td>{formatTokens(model.maxOutputTokens)}</td>
                <td>
                  <Switch size="small" checked={model.vision} aria-label={`${model.id} 读图`}
                    onCheckedChange={(vision) => setModels(models.map((item, at) => at === index ? { ...item, vision } : item))} />
                </td>
                <td>
                  <input type="radio" name="settings-default-model" aria-label={`${model.id} 设为默认`}
                    disabled={!isSaved || busy}
                    checked={defaultModel?.providerId === provider?.id && defaultModel?.model === model.id}
                    onChange={() => {
                      if (provider) void run(() => patch({ defaultModel: { providerId: provider.id, model: model.id } }));
                    }} />
                </td>
                <td>
                  <IconButton type="button" size={2} aria-label={`移除 ${model.id}`}
                    onClick={() => setModels(models.filter((_, at) => at !== index))}><Trash2 size={14} /></IconButton>
                </td>
              </tr>
            );
          })}
        </tbody>
        <tfoot>
          <tr onKeyDown={addOnEnter}>
            <td><Input size="small" aria-label="模型名称" value={draft.id}
              onChange={(event) => setDraft({ ...draft, id: event.currentTarget.value })} /></td>
            <td><Input size="small" type="number" min={1} aria-label="上下文窗口（token）" value={draft.contextWindow}
              onChange={(event) => setDraft({ ...draft, contextWindow: event.currentTarget.value })} /></td>
            <td><Input size="small" type="number" min={1} aria-label="最大输出（token）" value={draft.maxOutputTokens}
              onChange={(event) => setDraft({ ...draft, maxOutputTokens: event.currentTarget.value })} /></td>
            <td><Switch size="small" checked={draft.vision} aria-label="新模型读图"
              onCheckedChange={(vision) => setDraft({ ...draft, vision })} /></td>
            <td colSpan={2}>
              <Button type="button" variant="outline" color="neutral" size="small" disabled={!draft.id.trim()}
                onClick={addModel}>添加</Button>
            </td>
          </tr>
        </tfoot>
      </table>
      {error && <p className="flow-error" role="alert">{error}</p>}
      <div className="settings-actions">
        <Button type="submit" size="small" disabled={busy}>保存</Button>
        {provider && <Button type="button" variant="outline" color="danger" size="small" disabled={busy}
          onClick={() => void run(async () => removed(await removeProvider(provider.id)))}>删除服务</Button>}
      </div>
    </form>
  );
}
