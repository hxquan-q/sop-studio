import { Button, Spinner, toastManager } from "@raystack/apsara";
import {
  CheckCircle2,
  ChevronRight,
  Download,
  Plus,
  RefreshCw,
  Settings,
  Trash2,
  TriangleAlert,
  X,
  Zap,
} from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import type {
  AgentChannelDto,
  AgentTaskKind,
  ChannelModelEntry,
  ChannelPresetDto,
  ChannelProtocol,
  ModelSelection,
  ModelTestResult,
  ProviderModels,
  ThinkingLevel,
} from "../lib/api";
import { useWorkbenchStore } from "../store/workbench";

const PROTOCOL_LABELS: Record<ChannelProtocol, string> = {
  "openai-completions": "OpenAI Completions",
  "openai-responses": "OpenAI Responses",
  "anthropic-messages": "Anthropic Messages",
};

const THINKING_OPTIONS: Array<{ value: "" | ThinkingLevel; label: string }> = [
  { value: "", label: "默认" },
  { value: "off", label: "关闭" },
  { value: "low", label: "低" },
  { value: "medium", label: "中" },
  { value: "high", label: "高" },
];

const TASK_ITEMS: Array<{ key: AgentTaskKind; label: string }> = [
  { key: "routing", label: "工艺路线解析" },
  { key: "material_assign", label: "未引用物料指派" },
  { key: "step_author", label: "工步撰写" },
  { key: "step_chat", label: "逐工序对话" },
];

interface ChannelDraft {
  id?: string;
  name: string;
  protocol: ChannelProtocol;
  baseUrl: string;
  apiKey: string;
  hasApiKey: boolean;
  apiKeyMasked: string;
  enabled: boolean;
  models: ChannelModelEntry[];
}

function emptyDraft(preset?: ChannelPresetDto): ChannelDraft {
  if (!preset) {
    return {
      name: "",
      protocol: "openai-completions",
      baseUrl: "https://api.openai.com/v1",
      apiKey: "",
      hasApiKey: false,
      apiKeyMasked: "",
      enabled: true,
      models: [],
    };
  }
  return {
    name: preset.name,
    protocol: preset.protocol,
    baseUrl: preset.baseUrl,
    apiKey: "",
    hasApiKey: false,
    apiKeyMasked: "",
    enabled: true,
    models: preset.defaultModels.map((m) => ({ ...m })),
  };
}

function draftFromChannel(ch: AgentChannelDto): ChannelDraft {
  return {
    id: ch.id,
    name: ch.name,
    protocol: ch.protocol,
    baseUrl: ch.baseUrl,
    apiKey: "",
    hasApiKey: ch.hasApiKey,
    apiKeyMasked: ch.apiKeyMasked,
    enabled: ch.enabled,
    models: ch.models.map((m) => ({ ...m })),
  };
}

function modelListFor(providers: ProviderModels[], providerId: string) {
  return providers.find((p) => p.id === providerId)?.models ?? [];
}

export function SettingsView() {
  const api = useWorkbenchStore((s) => s.api);
  const models = useWorkbenchStore((s) => s.models);
  const modelsLoading = useWorkbenchStore((s) => s.modelsLoading);
  const loadModels = useWorkbenchStore((s) => s.loadModels);
  const createChannel = useWorkbenchStore((s) => s.createChannel);
  const updateChannel = useWorkbenchStore((s) => s.updateChannel);
  const deleteChannel = useWorkbenchStore((s) => s.deleteChannel);
  const fetchChannelModels = useWorkbenchStore((s) => s.fetchChannelModels);
  const saveModelRouting = useWorkbenchStore((s) => s.saveModelRouting);
  const testModel = useWorkbenchStore((s) => s.testModel);

  const [loadError, setLoadError] = useState<string | null>(null);
  const [selectedChannelId, setSelectedChannelId] = useState<string | "new">("new");
  const [draft, setDraft] = useState<ChannelDraft>(() => emptyDraft());
  const [newModelId, setNewModelId] = useState("");
  const [channelSaving, setChannelSaving] = useState(false);
  const [channelDeleting, setChannelDeleting] = useState(false);
  const [fetchingModels, setFetchingModels] = useState(false);
  const [channelError, setChannelError] = useState<string | null>(null);

  const [defaultRef, setDefaultRef] = useState<ModelSelection | null>(null);
  const [fallbackRef, setFallbackRef] = useState<ModelSelection | null>(null);
  const [taskRoutes, setTaskRoutes] = useState<Partial<Record<AgentTaskKind, ModelSelection>>>({});
  const [routingInitialized, setRoutingInitialized] = useState(false);
  const [routingSaving, setRoutingSaving] = useState(false);

  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<ModelTestResult | null>(null);
  const [catalogQuery, setCatalogQuery] = useState("");

  useEffect(() => {
    if (!api || models) return;
    void loadModels()
      .then(() => setLoadError(null))
      .catch((e: unknown) => setLoadError(e instanceof Error ? e.message : String(e)));
  }, [api, models, loadModels]);

  const channels = models?.channels ?? [];
  const presets = models?.presets ?? [];
  const providers = models?.providers ?? [];

  useEffect(() => {
    if (!models || routingInitialized) return;
    setDefaultRef(models.default ?? null);
    setFallbackRef(models.fallback ?? null);
    setTaskRoutes(models.taskRoutes ?? {});
    setRoutingInitialized(true);
    if (channels.length > 0) {
      setSelectedChannelId(channels[0]!.id);
      setDraft(draftFromChannel(channels[0]!));
    } else if (presets.length > 0) {
      setSelectedChannelId("new");
      setDraft(emptyDraft(presets[0]));
    }
  }, [models, routingInitialized, channels, presets]);

  const catalog = useMemo(() => {
    const q = catalogQuery.trim().toLowerCase();
    return providers
      .map((p) => {
        const hit = q.length > 0 && (p.name.toLowerCase().includes(q) || p.id.toLowerCase().includes(q));
        const shown =
          q && !hit
            ? p.models.filter((m) => m.name.toLowerCase().includes(q) || m.id.toLowerCase().includes(q))
            : p.models;
        return { provider: p, shown };
      })
      .filter((g) => g.shown.length > 0);
  }, [providers, catalogQuery]);

  const savedChannel = useMemo(
    () => (draft.id ? channels.find((c) => c.id === draft.id) : undefined),
    [channels, draft.id],
  );
  const isDraftDirty = useMemo(() => {
    if (!savedChannel) return true;
    if (
      draft.name.trim() !== savedChannel.name ||
      draft.protocol !== savedChannel.protocol ||
      draft.baseUrl.trim() !== savedChannel.baseUrl ||
      draft.enabled !== savedChannel.enabled ||
      draft.apiKey.trim().length > 0
    ) {
      return true;
    }
    if (draft.models.length !== savedChannel.models.length) return true;
    return draft.models.some((m, i) =>
      m.id !== savedChannel.models[i]?.id ||
      Boolean(m.reasoning) !== Boolean(savedChannel.models[i]?.reasoning),
    );
  }, [draft, savedChannel]);

  const catalogTotal = catalog.reduce((n, g) => n + g.shown.length, 0);

  function selectChannel(ch: AgentChannelDto) {
    setSelectedChannelId(ch.id);
    setDraft(draftFromChannel(ch));
    setChannelError(null);
    setTestResult(null);
  }

  function startFromPreset(preset?: ChannelPresetDto) {
    setSelectedChannelId("new");
    setDraft(emptyDraft(preset));
    setChannelError(null);
    setTestResult(null);
  }

  function addManualModel() {
    const id = newModelId.trim();
    if (!id) return;
    if (draft.models.some((m) => m.id === id)) {
      setNewModelId("");
      return;
    }
    setDraft((prev) => ({ ...prev, models: [...prev.models, { id }] }));
    setNewModelId("");
  }

  function removeModel(id: string) {
    setDraft((prev) => ({ ...prev, models: prev.models.filter((m) => m.id !== id) }));
  }

  async function handleFetchModels() {
    setFetchingModels(true);
    setChannelError(null);
    try {
      const fetched = await fetchChannelModels({
        ...(draft.id ? { channelId: draft.id } : {}),
        protocol: draft.protocol,
        baseUrl: draft.baseUrl,
        ...(draft.apiKey.trim() ? { apiKey: draft.apiKey.trim() } : {}),
      });
      if (fetched.length === 0) {
        setChannelError("未拉取到任何模型");
      } else {
        setDraft((prev) => {
          const existing = new Set(prev.models.map((m) => m.id));
          const merged = [...prev.models, ...fetched.filter((m) => !existing.has(m.id))];
          return { ...prev, models: merged };
        });
        toastManager.add({ title: `已拉取 ${fetched.length} 个模型`, type: "success" });
      }
    } catch (e) {
      setChannelError(e instanceof Error ? e.message : String(e));
    } finally {
      setFetchingModels(false);
    }
  }

  async function handleSaveChannel() {
    if (!draft.name.trim() || !draft.baseUrl.trim()) {
      setChannelError("请填写渠道名称与 Base URL");
      return;
    }
    setChannelSaving(true);
    setChannelError(null);
    try {
      const payload = {
        name: draft.name.trim(),
        protocol: draft.protocol,
        baseUrl: draft.baseUrl.trim(),
        ...(draft.id ? (draft.apiKey.trim() ? { apiKey: draft.apiKey.trim() } : {}) : { apiKey: draft.apiKey.trim() }),
        enabled: draft.enabled,
        models: draft.models,
      };
      const saved = draft.id ? await updateChannel(draft.id, payload) : await createChannel(payload);
      setSelectedChannelId(saved.id);
      setDraft(draftFromChannel(saved));
      const keptModels = new Set(saved.models.map((m) => m.id));
      const keepRef = (ref: ModelSelection | null) =>
        ref && (ref.provider !== saved.id || keptModels.has(ref.model)) ? ref : null;
      setDefaultRef((prev) => keepRef(prev));
      setFallbackRef((prev) => keepRef(prev));
      setTaskRoutes((prev) => {
        const next: Partial<Record<AgentTaskKind, ModelSelection>> = {};
        for (const [k, ref] of Object.entries(prev)) {
          if (ref && (ref.provider !== saved.id || keptModels.has(ref.model))) {
            next[k as AgentTaskKind] = ref;
          }
        }
        return next;
      });
      toastManager.add({ title: `渠道「${saved.name}」已保存`, type: "success" });
    } catch (e) {
      setChannelError(e instanceof Error ? e.message : String(e));
    } finally {
      setChannelSaving(false);
    }
  }

  async function handleDeleteChannel() {
    if (!draft.id) return;
    setChannelDeleting(true);
    setChannelError(null);
    try {
      await deleteChannel(draft.id);
      const rest = (useWorkbenchStore.getState().models?.channels ?? []).filter((c) => c.id !== draft.id);
      if (rest.length > 0) {
        setSelectedChannelId(rest[0]!.id);
        setDraft(draftFromChannel(rest[0]!));
      } else {
        startFromPreset(presets[0]);
      }
      const latest = useWorkbenchStore.getState().models;
      if (latest) {
        setDefaultRef(latest.default ?? null);
        setFallbackRef(latest.fallback ?? null);
        setTaskRoutes(latest.taskRoutes ?? {});
      }
      toastManager.add({ title: "渠道已删除", type: "success" });
    } catch (e) {
      setChannelError(e instanceof Error ? e.message : String(e));
    } finally {
      setChannelDeleting(false);
    }
  }

  async function handleTest(providerId: string, modelId: string) {
    if (!providerId || !modelId) return;
    setTesting(true);
    setTestResult(null);
    try {
      setTestResult(await testModel(providerId, modelId));
    } catch (e) {
      setTestResult({ ok: false, latencyMs: 0, error: e instanceof Error ? e.message : String(e) });
    } finally {
      setTesting(false);
    }
  }

  async function handleSaveRouting() {
    setRoutingSaving(true);
    try {
      await saveModelRouting({
        default: defaultRef,
        fallback: fallbackRef,
        taskRoutes: {
          routing: taskRoutes.routing ?? null,
          material_assign: taskRoutes.material_assign ?? null,
          step_author: taskRoutes.step_author ?? null,
          step_chat: taskRoutes.step_chat ?? null,
        },
      });
      toastManager.add({ title: "模型路由已保存", type: "success" });
    } catch {
      // store error channel surfaces details
    } finally {
      setRoutingSaving(false);
    }
  }

  function updateRefProvider(
    current: ModelSelection | null,
    providerId: string,
    setter: (next: ModelSelection | null) => void,
  ) {
    if (!providerId) {
      setter(null);
      return;
    }
    const list = modelListFor(providers, providerId);
    setter({
      provider: providerId,
      model: list[0]?.id ?? "",
      ...(current?.thinkingLevel ? { thinkingLevel: current.thinkingLevel } : {}),
    });
  }

  return (
    <div className="page settings-page">
      <header className="page-head">
        <div>
          <h1 className="page-title">
            <Settings size={22} strokeWidth={1.7} aria-hidden /> Agent 渠道与模型
          </h1>
        </div>
        <Button
          variant="outline"
          color="neutral"
          size="small"
          leadingIcon={<RefreshCw size={15} />}
          loading={modelsLoading}
          onClick={() => void loadModels(true).catch(() => undefined)}
        >
          刷新目录
        </Button>
      </header>

      {!models && modelsLoading ? (
        <div className="hint">
          <Spinner size={1} /> 正在读取模型目录…
        </div>
      ) : null}

      {loadError ? (
        <p className="settings-error" role="alert">
          {loadError}
        </p>
      ) : null}

      {models?.error ? (
        <p className="settings-error" role="status">
          {models.error}
        </p>
      ) : null}

      <section className="card settings-card">
        <header className="card-head card-head-rule">
          <h2 className="card-title">Agent 渠道</h2>
          <Button
            variant="outline"
            color="neutral"
            size="small"
            leadingIcon={<Plus size={14} />}
            onClick={() => startFromPreset()}
          >
            新建渠道
          </Button>
        </header>

        <div className="channel-workspace">
          <aside className="channel-sidebar">
            <div className="channel-list">
              {channels.map((ch) => (
                <button
                  key={ch.id}
                  type="button"
                  className={`channel-item ${selectedChannelId === ch.id ? "is-active" : ""}`}
                  onClick={() => selectChannel(ch)}
                >
                  <span className="channel-item-head">
                    <span className={`channel-dot ${ch.enabled ? "is-on" : ""}`} />
                    <span className="channel-item-name">{ch.name}</span>
                  </span>
                  <span className="channel-item-meta">
                    {PROTOCOL_LABELS[ch.protocol]} · {ch.models.length} 模型
                  </span>
                </button>
              ))}
            </div>

            {presets.length > 0 ? (
              <div className="channel-presets">
                <div className="channel-presets-label">快速添加预设</div>
                <div className="channel-preset-chips">
                  {presets.map((preset) => (
                    <button
                      key={preset.id}
                      type="button"
                      className="preset-chip"
                      onClick={() => startFromPreset(preset)}
                    >
                      + {preset.name}
                    </button>
                  ))}
                </div>
              </div>
            ) : null}
          </aside>

          <div className="channel-editor">
            <div className="settings-grid">
              <label className="field">
                <span className="field-label">渠道名称</span>
                <input
                  type="text"
                  className="select"
                  value={draft.name}
                  placeholder="例如 DeepSeek / 公司内网网关"
                  onChange={(e) => setDraft((p) => ({ ...p, name: e.target.value }))}
                />
              </label>

              <label className="field">
                <span className="field-label">接口协议</span>
                <select
                  className="select"
                  value={draft.protocol}
                  onChange={(e) => setDraft((p) => ({ ...p, protocol: e.target.value as ChannelProtocol }))}
                >
                  {(Object.keys(PROTOCOL_LABELS) as ChannelProtocol[]).map((proto) => (
                    <option key={proto} value={proto}>
                      {PROTOCOL_LABELS[proto]}
                    </option>
                  ))}
                </select>
              </label>

              <label className="field">
                <span className="field-label">Base URL</span>
                <input
                  type="url"
                  className="select"
                  value={draft.baseUrl}
                  placeholder="https://api.openai.com/v1"
                  onChange={(e) => setDraft((p) => ({ ...p, baseUrl: e.target.value }))}
                />
              </label>

              <label className="field">
                <span className="field-label">
                  API Key {draft.hasApiKey ? `(${draft.apiKeyMasked})` : ""}
                </span>
                <input
                  type="password"
                  className="select"
                  value={draft.apiKey}
                  placeholder={draft.hasApiKey ? "留空保持现有密钥" : "sk-..."}
                  onChange={(e) => setDraft((p) => ({ ...p, apiKey: e.target.value }))}
                />
              </label>
            </div>

            <div className="channel-models-section">
              <div className="channel-models-head">
                <span className="field-label">模型列表（{draft.models.length}）</span>
                <div className="channel-models-actions">
                  <input
                    type="text"
                    className="select channel-model-input"
                    value={newModelId}
                    placeholder="输入模型 ID"
                    aria-label="新增模型 ID"
                    onChange={(e) => setNewModelId(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        addManualModel();
                      }
                    }}
                  />
                  <Button variant="outline" color="neutral" size="small" onClick={addManualModel}>
                    添加
                  </Button>
                  <Button
                    variant="outline"
                    color="neutral"
                    size="small"
                    leadingIcon={<Download size={14} />}
                    loading={fetchingModels}
                    onClick={() => void handleFetchModels()}
                  >
                    拉取 /models
                  </Button>
                </div>
              </div>

              <div className="channel-model-tags">
                {draft.models.map((m) => (
                  <span key={m.id} className="model-chip">
                    <span className="mono">{m.id}</span>
                    <label className="model-chip-reasoning">
                      <input
                        type="checkbox"
                        aria-label={`启用 ${m.id} 的推理`}
                        checked={Boolean(m.reasoning)}
                        onChange={(event) => setDraft((prev) => ({
                          ...prev,
                          models: prev.models.map((model) =>
                            model.id === m.id ? { ...model, reasoning: event.target.checked } : model,
                          ),
                        }))}
                      />
                      <span>推理</span>
                    </label>
                    <button
                      type="button"
                      className="model-chip-remove"
                      aria-label={`移除模型 ${m.id}`}
                      onClick={() => removeModel(m.id)}
                    >
                      <X size={12} />
                    </button>
                  </span>
                ))}
              </div>
            </div>

            {channelError ? (
              <p className="settings-error" role="alert">
                {channelError}
              </p>
            ) : null}

            <div className="settings-actions">
              <label className="channel-toggle">
                <input
                  type="checkbox"
                  checked={draft.enabled}
                  onChange={(e) => setDraft((p) => ({ ...p, enabled: e.target.checked }))}
                />
                <span>启用渠道</span>
              </label>

              <Button
                variant="solid"
                color="accent"
                size="normal"
                loading={channelSaving}
                onClick={() => void handleSaveChannel()}
              >
                {draft.id ? "保存渠道" : "创建渠道"}
              </Button>

              {draft.id && draft.models[0] ? (
                <Button
                  variant="outline"
                  color="neutral"
                  size="normal"
                  leadingIcon={<Zap size={15} />}
                  loading={testing}
                  disabled={isDraftDirty || !draft.enabled}
                  onClick={() => void handleTest(draft.id!, draft.models[0]!.id)}
                >
                  测试连通性
                </Button>
              ) : null}

              {draft.id ? (
                <Button
                  variant="outline"
                  color="danger"
                  size="normal"
                  leadingIcon={<Trash2 size={14} />}
                  loading={channelDeleting}
                  onClick={() => void handleDeleteChannel()}
                >
                  删除
                </Button>
              ) : null}
            </div>
          </div>
        </div>
      </section>

      <section className="card settings-card">
        <header className="card-head card-head-rule">
          <h2 className="card-title">模型路由与回退</h2>
          <Button
            variant="solid"
            color="accent"
            size="small"
            loading={routingSaving}
            onClick={() => void handleSaveRouting()}
          >
            保存路由
          </Button>
        </header>

        <div className="routing-table">
          <div className="routing-row">
            <span className="routing-label">全局默认</span>
            <select
              className="select"
              aria-label="全局默认渠道"
              value={defaultRef?.provider ?? ""}
              onChange={(e) => updateRefProvider(defaultRef, e.target.value, setDefaultRef)}
            >
              <option value="">跟随本机 Pi 默认</option>
              {providers.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.source === "channel" ? "[渠道] " : "[Pi] "}
                  {p.name}
                  {p.configured ? "" : "（未认证）"}
                </option>
              ))}
            </select>
            <select
              className="select"
              aria-label="全局默认模型"
              value={defaultRef?.model ?? ""}
              disabled={!defaultRef?.provider}
              onChange={(e) =>
                setDefaultRef((prev) => (prev ? { ...prev, model: e.target.value } : null))
              }
            >
              {modelListFor(providers, defaultRef?.provider ?? "").map((m) => (
                <option key={m.id} value={m.id}>
                  {m.name}
                </option>
              ))}
            </select>
            <select
              className="select"
              aria-label="全局默认推理等级"
              value={defaultRef?.thinkingLevel ?? ""}
              disabled={!defaultRef?.provider}
              onChange={(e) =>
                setDefaultRef((prev) =>
                  prev
                    ? {
                        ...prev,
                        thinkingLevel: (e.target.value || undefined) as ThinkingLevel | undefined,
                      }
                    : null,
                )
              }
            >
              {THINKING_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  推理: {opt.label}
                </option>
              ))}
            </select>
            <Button
              variant="outline"
              color="neutral"
              size="small"
              leadingIcon={<Zap size={14} />}
              loading={testing}
              disabled={!defaultRef?.provider || !defaultRef?.model}
              onClick={() => defaultRef && void handleTest(defaultRef.provider, defaultRef.model)}
            >
              测试
            </Button>
          </div>

          <div className="routing-row">
            <span className="routing-label">备用回退</span>
            <select
              className="select"
              aria-label="备用回退渠道"
              value={fallbackRef?.provider ?? ""}
              onChange={(e) => updateRefProvider(fallbackRef, e.target.value, setFallbackRef)}
            >
              <option value="">不启用回退</option>
              {providers.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.source === "channel" ? "[渠道] " : "[Pi] "}
                  {p.name}
                  {p.configured ? "" : "（未认证）"}
                </option>
              ))}
            </select>
            <select
              className="select"
              aria-label="备用回退模型"
              value={fallbackRef?.model ?? ""}
              disabled={!fallbackRef?.provider}
              onChange={(e) =>
                setFallbackRef((prev) => (prev ? { ...prev, model: e.target.value } : null))
              }
            >
              {modelListFor(providers, fallbackRef?.provider ?? "").map((m) => (
                <option key={m.id} value={m.id}>
                  {m.name}
                </option>
              ))}
            </select>
            <span />
            <span />
          </div>

          {TASK_ITEMS.map(({ key, label }) => {
            const current = taskRoutes[key] ?? null;
            return (
              <div key={key} className="routing-row">
                <span className="routing-label">{label}</span>
                <select
                  className="select"
                  aria-label={`${label}渠道`}
                  value={current?.provider ?? ""}
                  onChange={(e) =>
                    updateRefProvider(current, e.target.value, (next) =>
                      setTaskRoutes((prev) => {
                        const copy = { ...prev };
                        if (next) copy[key] = next;
                        else delete copy[key];
                        return copy;
                      }),
                    )
                  }
                >
                  <option value="">跟随全局默认</option>
                  {providers.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.source === "channel" ? "[渠道] " : "[Pi] "}
                      {p.name}
                      {p.configured ? "" : "（未认证）"}
                    </option>
                  ))}
                </select>
                <select
                  className="select"
                  aria-label={`${label}模型`}
                  value={current?.model ?? ""}
                  disabled={!current?.provider}
                  onChange={(e) =>
                    setTaskRoutes((prev) =>
                      prev[key] ? { ...prev, [key]: { ...prev[key]!, model: e.target.value } } : prev,
                    )
                  }
                >
                  {modelListFor(providers, current?.provider ?? "").map((m) => (
                    <option key={m.id} value={m.id}>
                      {m.name}
                    </option>
                  ))}
                </select>
                <select
                  className="select"
                  aria-label={`${label}推理等级`}
                  value={current?.thinkingLevel ?? ""}
                  disabled={!current?.provider}
                  onChange={(e) =>
                    setTaskRoutes((prev) =>
                      prev[key]
                        ? {
                            ...prev,
                            [key]: {
                              ...prev[key]!,
                              thinkingLevel: (e.target.value || undefined) as ThinkingLevel | undefined,
                            },
                          }
                        : prev,
                    )
                  }
                >
                  {THINKING_OPTIONS.map((opt) => (
                    <option key={opt.value} value={opt.value}>
                      推理: {opt.label}
                    </option>
                  ))}
                </select>
                <span />
              </div>
            );
          })}
        </div>

        {testResult ? (
          <div className={`settings-test ${testResult.ok ? "is-ok" : "is-fail"}`} role="status">
            {testResult.ok ? <CheckCircle2 size={15} /> : <TriangleAlert size={15} />}
            <span>
              {testResult.ok
                ? `连接正常（${testResult.latencyMs} ms）${testResult.reply ? `：${testResult.reply}` : ""}`
                : `连接失败（${testResult.latencyMs} ms）：${testResult.error ?? "未知错误"}`}
            </span>
          </div>
        ) : null}
      </section>

      {providers.length > 0 ? (
        <section className="card settings-card">
          <header className="card-head card-head-rule">
            <h2 className="card-title">可用模型目录</h2>
            <span className="hint">
              共 {catalogTotal} 个模型 · {catalog.length} 个提供方
            </span>
          </header>
          <div className="settings-catalog-tools">
            <input
              type="search"
              className="select"
              placeholder="搜索提供方或模型"
              aria-label="搜索提供方或模型"
              value={catalogQuery}
              onChange={(e) => setCatalogQuery(e.target.value)}
            />
          </div>
          <div className="provider-list">
            {catalog.map(({ provider: p, shown }) => (
              <details
                key={p.id}
                className="provider-group"
                open={p.source === "channel" || catalogQuery.trim().length > 0 || p.id === defaultRef?.provider}
              >
                <summary className="provider-summary">
                  <ChevronRight size={14} className="provider-chevron" />
                  <span className="provider-name">{p.name}</span>
                  <span className="mono provider-id">{p.id}</span>
                  <span className={`pill ${p.source === "channel" ? "pill-accent" : "pill-neutral"}`}>
                    {p.source === "channel" ? "应用渠道" : "本机 Pi"}
                  </span>
                  <span className={`pill ${p.configured ? "pill-success" : "pill-neutral"}`}>
                    {p.configured ? "已认证" : "未认证"}
                  </span>
                  <span className="provider-count">{shown.length} 个模型</span>
                </summary>
                <div className="provider-models">
                  {shown.map((m) => {
                    const isDefault = defaultRef?.provider === p.id && defaultRef?.model === m.id;
                    return (
                      <button
                        key={m.id}
                        type="button"
                        className={`provider-model ${isDefault ? "is-selected" : ""}`}
                        onClick={() => {
                          setDefaultRef((prev) =>
                            prev?.provider === p.id && prev?.model === m.id
                              ? prev
                              : {
                                  provider: p.id,
                                  model: m.id,
                                  ...(prev?.thinkingLevel ? { thinkingLevel: prev.thinkingLevel } : {}),
                                },
                          );
                          setTestResult(null);
                        }}
                      >
                        <span className="provider-model-name">{m.name}</span>
                        <span className="mono provider-model-id">{m.id}</span>
                        {isDefault ? <span className="pill pill-accent">默认</span> : null}
                      </button>
                    );
                  })}
                </div>
              </details>
            ))}
          </div>
        </section>
      ) : null}
    </div>
  );
}
