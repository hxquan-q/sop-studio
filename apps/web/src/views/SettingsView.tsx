import { Button, Callout, Spinner, toastManager } from "@raystack/apsara";
import { CheckCircle2, ChevronRight, RefreshCw, Settings, TriangleAlert, Zap } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import type { ModelTestResult } from "../lib/api";
import { useWorkbenchStore } from "../store/workbench";

export function SettingsView() {
  const api = useWorkbenchStore((s) => s.api);
  const models = useWorkbenchStore((s) => s.models);
  const modelsLoading = useWorkbenchStore((s) => s.modelsLoading);
  const loadModels = useWorkbenchStore((s) => s.loadModels);
  const saveDefaultModel = useWorkbenchStore((s) => s.saveDefaultModel);
  const testModel = useWorkbenchStore((s) => s.testModel);

  const [provider, setProvider] = useState("");
  const [model, setModel] = useState("");
  const [modelQuery, setModelQuery] = useState("");
  const [catalogQuery, setCatalogQuery] = useState("");
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<ModelTestResult | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  useEffect(() => {
    if (!api || models) return;
    void loadModels()
      .then(() => setLoadError(null))
      .catch((e: unknown) => setLoadError(e instanceof Error ? e.message : String(e)));
  }, [api, models, loadModels]);

  useEffect(() => {
    if (!models || provider) return;
    const preferred =
      models.default?.provider ??
      models.providers.find((p) => p.configured)?.id ??
      models.providers[0]?.id ??
      "";
    setProvider(preferred);
  }, [models, provider]);

  const providerEntry = models?.providers.find((p) => p.id === provider);
  const selectedModel =
    providerEntry?.models.find((m) => m.id === model)?.id ?? providerEntry?.models[0]?.id ?? "";
  const saved = models?.default;
  const isSaved = saved?.provider === provider && saved?.model === selectedModel;

  const providerModels = providerEntry?.models ?? [];
  const normalizedQuery = modelQuery.trim().toLowerCase();
  const matchedModels = normalizedQuery
    ? providerModels.filter(
        (m) =>
          m.name.toLowerCase().includes(normalizedQuery) ||
          m.id.toLowerCase().includes(normalizedQuery),
      )
    : providerModels;
  const selectedEntry = providerModels.find((m) => m.id === selectedModel);
  const visibleModels =
    selectedEntry && !matchedModels.some((m) => m.id === selectedEntry.id)
      ? [selectedEntry, ...matchedModels]
      : matchedModels;

  const catalog = useMemo(() => {
    const q = catalogQuery.trim().toLowerCase();
    return (
      models?.providers
        .map((p) => {
          const providerHit =
            q.length > 0 && (p.name.toLowerCase().includes(q) || p.id.toLowerCase().includes(q));
          const shown = q && !providerHit ? p.models.filter((m) => m.name.toLowerCase().includes(q) || m.id.toLowerCase().includes(q)) : p.models;
          return { provider: p, shown };
        })
        .filter((group) => group.shown.length > 0) ?? []
    );
  }, [models, catalogQuery]);
  const catalogTotal = catalog.reduce((n, group) => n + group.shown.length, 0);

  async function save() {
    if (!provider || !selectedModel) return;
    setSaving(true);
    try {
      await saveDefaultModel(provider, selectedModel);
      toastManager.add({ title: "默认模型已保存", type: "success" });
    } catch {
      // the store surfaced the failure on its error channel
    } finally {
      setSaving(false);
    }
  }

  async function probe() {
    if (!provider || !selectedModel) return;
    setTesting(true);
    setTestResult(null);
    try {
      setTestResult(await testModel(provider, selectedModel));
    } catch {
      // the store surfaced the failure on its error channel
    } finally {
      setTesting(false);
    }
  }

  return (
    <div className="page settings-page">
      <header className="page-head">
        <div>
          <h1 className="page-title">
            <Settings size={22} strokeWidth={1.7} aria-hidden /> 设置
          </h1>
          <p className="page-subtitle">应用级配置，只影响 SOP Studio 的智能体调用。</p>
        </div>
      </header>

      <section className="card settings-card">
        <header className="card-head card-head-rule">
          <h2 className="card-title">默认模型</h2>
          <Button
            variant="outline"
            color="neutral"
            size="small"
            leadingIcon={<RefreshCw size={15} />}
            loading={modelsLoading}
            onClick={() => void loadModels(true).catch(() => undefined)}
          >
            重新读取
          </Button>
        </header>

        <p className="settings-note">
          模型来自本机 Pi 已安装的提供方与认证。这里的选择写入 SOP Studio 自己的设置文件，
          不修改 <code>~/.pi/agent/settings.json</code>。未选择时跟随 Pi 全局默认模型。
        </p>

        {models?.error ? (
          <Callout type="alert" className="settings-callout">
            Pi 模型目录提示：{models.error}
          </Callout>
        ) : null}

        {!models && modelsLoading ? (
          <p className="hint">
            <Spinner size={1} /> 正在读取本机模型…
          </p>
        ) : null}

        {!models && !modelsLoading && loadError ? (
          <Callout type="alert" className="settings-callout">
            读取本机模型失败：{loadError}
          </Callout>
        ) : null}

        {models && models.providers.length === 0 ? (
          <Callout type="alert" className="settings-callout">
            没有读到可用模型。请确认本机 Pi 已安装模型提供方并完成认证。
          </Callout>
        ) : null}

        {models && models.providers.length > 0 ? (
          <>
            <div className="settings-grid">
              <label className="field">
                <span className="field-label">提供方</span>
                <select
                  className="select"
                  value={provider}
                  onChange={(e) => {
                    setProvider(e.target.value);
                    setModel("");
                    setModelQuery("");
                    setTestResult(null);
                  }}
                >
                  {models.providers.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                      {p.configured ? "" : "（未配置认证）"}
                    </option>
                  ))}
                </select>
              </label>

              <div className="field">
                <span className="field-label">模型</span>
                <input
                  type="search"
                  className="select"
                  placeholder="搜索模型名称或 ID"
                  aria-label="搜索模型名称或 ID"
                  value={modelQuery}
                  onChange={(e) => setModelQuery(e.target.value)}
                />
                <select
                  className="select"
                  value={selectedModel}
                  aria-label="模型"
                  onChange={(e) => {
                    setModel(e.target.value);
                    setTestResult(null);
                  }}
                >
                  {visibleModels.length === 0 ? (
                    <option value="">没有匹配的模型</option>
                  ) : null}
                  {visibleModels.map((m) => (
                    <option key={m.id} value={m.id}>
                      {m.name}
                    </option>
                  ))}
                </select>
                <span className="field-note">
                  {normalizedQuery
                    ? `匹配 ${matchedModels.length} / ${providerModels.length} 个模型`
                    : `共 ${providerModels.length} 个模型`}
                </span>
              </div>
            </div>

            <div className="settings-meta">
              {providerEntry?.configured ? (
                <span className="pill pill-success">
                  <CheckCircle2 size={13} /> 已配置认证
                </span>
              ) : (
                <span className="pill pill-warning">
                  <TriangleAlert size={13} /> 该提供方未配置认证，保存后会回退到 Pi 全局默认模型
                </span>
              )}
              <span className="settings-meta-item">
                {providerEntry?.models.length ?? 0} 个模型
                {providerEntry?.baseUrl ? ` · ${providerEntry.baseUrl}` : ""}
              </span>
              {selectedModel ? (
                <span className="settings-meta-item">
                  上下文窗口{" "}
                  {providerEntry?.models.find((m) => m.id === selectedModel)?.contextWindow?.toLocaleString() ??
                    "未提供"}
                </span>
              ) : null}
            </div>

            <div className="settings-actions">
              <Button color="accent" loading={saving} disabled={!selectedModel || isSaved} onClick={() => void save()}>
                {isSaved ? "已是默认模型" : "保存为默认模型"}
              </Button>
              <Button
                variant="outline"
                color="neutral"
                leadingIcon={<Zap size={16} />}
                loading={testing}
                disabled={!selectedModel}
                onClick={() => void probe()}
              >
                测试连接
              </Button>
              <span className="hint">
                {saved
                  ? `当前应用默认：${saved.provider} / ${saved.model}`
                  : "当前未设置应用默认，跟随 Pi 全局默认模型"}
              </span>
            </div>

            {testResult ? (
              <div className={`model-test ${testResult.ok ? "is-ok" : "is-error"}`} role="status">
                <strong>{testResult.ok ? "连接正常" : "连接失败"}</strong>
                <span>{testResult.latencyMs} ms</span>
                <span>{testResult.ok ? `回复：${testResult.reply || "（空）"}` : testResult.error}</span>
              </div>
            ) : null}
          </>
        ) : null}
      </section>

      {models && models.providers.length > 0 ? (
        <section className="card settings-card">
          <header className="card-head card-head-rule">
            <h2 className="card-title">本机模型目录</h2>
            <span className="hint">
              {catalogQuery.trim()
                ? `匹配 ${catalogTotal} 个模型 · ${catalog.length} 个提供方`
                : `共 ${models.providers.reduce((n, p) => n + p.models.length, 0)} 个模型 · ${models.providers.length} 个提供方`}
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
          {catalog.length === 0 ? (
            <p className="table-empty">没有匹配的提供方或模型</p>
          ) : (
            <div className="provider-list">
              {catalog.map(({ provider: p, shown }) => (
                <details
                  key={p.id}
                  className="provider-item"
                  open={catalogQuery.trim().length > 0 ? true : undefined}
                >
                  <summary className="provider-head">
                    <ChevronRight className="provider-caret" size={15} aria-hidden />
                    <span className="provider-name">{p.name}</span>
                    <span className="provider-id">{p.id}</span>
                    <span className={`pill pill-sm ${p.configured ? "pill-success" : "pill-neutral"}`}>
                      {p.configured ? "已认证" : "未认证"}
                    </span>
                    <span className="provider-count">{shown.length} 个模型</span>
                  </summary>
                  <div className="provider-models">
                    {shown.map((m) => (
                      <span key={m.id} className="provider-model" title={m.id}>
                        {m.name}
                      </span>
                    ))}
                  </div>
                </details>
              ))}
            </div>
          )}
        </section>
      ) : null}
    </div>
  );
}
