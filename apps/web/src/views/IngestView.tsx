import { Button, Checkbox, Input, Spinner, Table } from "@raystack/apsara";
import { Box, ChevronRight, FileSpreadsheet, ListOrdered, RotateCcw, Search, Sparkles, X } from "lucide-react";
import { useEffect, useRef, useState, type DragEvent, type FormEvent, type ReactNode } from "react";
import { useNavigate } from "react-router-dom";
import type { BomRow, IngestDetail, IngestStageName, RoutingStep } from "../lib/api";
import { translateError } from "../lib/messages";
import { useWorkbenchStore } from "../store/workbench";

const RECENT_KEY = "sop-studio.recent-jobs";
const RECENT_LIMIT = 5;
const POLL_MS = 2000;
const QTY_EPSILON = 1e-5;

interface RecentJob {
  job_id: string;
  op_code: string | null;
  opened_at: string;
}

function readRecent(): RecentJob[] {
  const raw = localStorage.getItem(RECENT_KEY);
  if (!raw) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed) ? (parsed as RecentJob[]) : [];
  } catch {
    return [];
  }
}

function rememberJob(jobId: string, opCode: string | undefined): RecentJob[] {
  const entry: RecentJob = {
    job_id: jobId,
    op_code: opCode ?? null,
    opened_at: new Date().toLocaleDateString("sv-SE"),
  };
  const next = [entry, ...readRecent().filter((r) => r.job_id !== jobId)].slice(0, RECENT_LIMIT);
  localStorage.setItem(RECENT_KEY, JSON.stringify(next));
  return next;
}

function studioPathFor(opCode: string | undefined): string {
  return opCode ? `/studio/${encodeURIComponent(opCode)}` : "/studio";
}

type FileKey = "stp" | "routing" | "bom";

interface FileSlotSpec {
  key: FileKey;
  label: string;
  /** Browser-enforced extensions for the hidden file input; intentionally not rendered as helper text. */
  accept: string;
  icon: ReactNode;
}

const FILE_SLOTS: FileSlotSpec[] = [
  { key: "stp", label: "3D 模型", accept: ".stp,.step", icon: <Box size={22} strokeWidth={1.5} /> },
  {
    key: "routing",
    label: "工艺路线",
    accept: ".xlsx,.xlsm,.xls,.csv,.tsv,.txt,.md",
    icon: <ListOrdered size={22} strokeWidth={1.5} />,
  },
  { key: "bom", label: "生产 BOM", accept: ".xls", icon: <FileSpreadsheet size={22} strokeWidth={1.5} /> },
];

const STAGES: Array<{ key: IngestStageName; label: string; running: string }> = [
  { key: "bom", label: "BOM 解析", running: "解析中" },
  { key: "routing", label: "工艺路线解析", running: "智能体解析中，约 1–2 分钟" },
  { key: "model", label: "3D 模型与底图", running: "求值与渲染中，大文件约 5–10 分钟" },
];

function Field({ label, required, children }: { label: string; required?: boolean; children: ReactNode }) {
  return (
    <label className="field">
      <span className="field-label">
        {label}
        {required ? <span className="field-required" aria-hidden> *</span> : null}
      </span>
      {children}
    </label>
  );
}

function FileSlot({
  slot,
  file,
  disabled,
  onPick,
}: {
  slot: (typeof FILE_SLOTS)[number];
  file: File | null;
  disabled: boolean;
  onPick: (file: File) => void;
}) {
  const inputRef = useRef<HTMLInputElement | null>(null);
  const [dragging, setDragging] = useState(false);

  function onDrop(e: DragEvent<HTMLButtonElement>) {
    e.preventDefault();
    setDragging(false);
    const dropped = e.dataTransfer.files[0];
    if (dropped && !disabled) onPick(dropped);
  }

  return (
    <>
      <button
        type="button"
        className="file-slot"
        data-dragging={dragging || undefined}
        data-filled={file ? true : undefined}
        disabled={disabled}
        onClick={() => inputRef.current?.click()}
        onDragOver={(e) => {
          e.preventDefault();
          setDragging(true);
        }}
        onDragLeave={() => setDragging(false)}
        onDrop={onDrop}
      >
        <span className="file-slot-icon" aria-hidden>
          {slot.icon}
        </span>
        <span className="file-slot-text">
          <span className="file-slot-label">{slot.label}</span>
          <span className="file-slot-name">{file ? file.name : "拖入或点击选择"}</span>
        </span>
      </button>
      <input
        ref={inputRef}
        type="file"
        accept={slot.accept}
        hidden
        onChange={(e) => {
          const picked = e.target.files?.[0];
          if (picked) onPick(picked);
          e.target.value = "";
        }}
      />
    </>
  );
}

function StagePill({ stage, detail }: { stage: (typeof STAGES)[number]; detail: IngestDetail }) {
  const st = detail.stages[stage.key];
  return (
    <div className="stage-row">
      <span className="stage-label">{stage.label}</span>
      {st.state === "running" ? (
        <span className="pill pill-warning">
          <Spinner size={1} /> {stage.running}
        </span>
      ) : st.state === "done" ? (
        <span className="pill pill-success">
          <span className="pill-dot" /> 完成
        </span>
      ) : (
        <span className="pill pill-danger">
          <span className="pill-dot" /> 失败
        </span>
      )}
      {st.state === "error" && st.error ? <pre className="stage-error mono">{st.error}</pre> : null}
    </div>
  );
}

interface MaterialAudit {
  unreferenced: BomRow[];
  unknown: Array<{ code: string; ops: string[] }>;
  rebalanced: Array<{ code: string; name: string; bom: number; stated: string }>;
}

/// Mirrors sop_cli compile: routing quantities are kept only when every reference states one and they sum to the BOM.
function auditMaterials(bomRows: BomRow[], steps: RoutingStep[]): MaterialAudit {
  const bom = new Map<string, { row: BomRow; qty: number }>();
  for (const row of bomRows) {
    const code = row.part_code.trim();
    const prev = bom.get(code);
    bom.set(code, { row, qty: (prev?.qty ?? 0) + row.qty });
  }
  const refs = new Map<string, Array<{ op: string; qty: number | null }>>();
  for (const step of steps) {
    for (const m of step.materials) {
      const code = m.code.trim();
      refs.set(code, [...(refs.get(code) ?? []), { op: step.op_code, qty: m.qty }]);
    }
  }
  const unreferenced = [...bom.entries()].filter(([code]) => !refs.has(code)).map(([, v]) => ({ ...v.row, qty: v.qty }));
  const unknown: MaterialAudit["unknown"] = [];
  const rebalanced: MaterialAudit["rebalanced"] = [];
  for (const [code, entries] of refs) {
    const inBom = bom.get(code);
    if (!inBom) {
      unknown.push({ code, ops: [...new Set(entries.map((e) => e.op))] });
      continue;
    }
    const stated = entries.map((e) => e.qty);
    const sum = stated.reduce<number>((acc, q) => acc + (q ?? 0), 0);
    if (stated.some((q) => q === null) || Math.abs(sum - inBom.qty) > QTY_EPSILON) {
      rebalanced.push({
        code,
        name: inBom.row.bom_name,
        bom: inBom.qty,
        stated: stated.map((q) => (q === null ? "?" : String(q))).join(" + "),
      });
    }
  }
  return { unreferenced, unknown, rebalanced };
}

function duplicateCodes(steps: RoutingStep[]): Set<string> {
  const seen = new Set<string>();
  const dup = new Set<string>();
  for (const s of steps) {
    const code = s.op_code.trim();
    if (seen.has(code)) dup.add(code);
    seen.add(code);
  }
  return dup;
}

function confirmBlocker(detail: IngestDetail, dup: Set<string>, emptyCode: boolean): string {
  if (detail.stages.bom.state !== "done") return "BOM 解析未完成";
  if (detail.stages.model.state === "running") return "等待 3D 模型完成";
  if (dup.size > 0) return `工序号重复：${[...dup].join("、")}`;
  if (emptyCode) return "存在空工序号";
  return "";
}

function RoutingReview({
  ingestId,
  detail,
  steps,
  setSteps,
  onConfirmed,
}: {
  ingestId: string;
  detail: IngestDetail;
  steps: RoutingStep[];
  setSteps: (next: RoutingStep[]) => void;
  onConfirmed: (jobId: string, firstOp: string | undefined) => void;
}) {
  const confirmIngest = useWorkbenchStore((s) => s.confirmIngest);
  const jobs = useWorkbenchStore((s) => s.jobs);
  const refreshJobs = useWorkbenchStore((s) => s.refreshJobs);
  const api = useWorkbenchStore((s) => s.api);
  const [jobId, setJobId] = useState(`${detail.product_code}-${detail.bom_version}`);
  const [ecnBaseline, setEcnBaseline] = useState("");
  const [ecnCode, setEcnCode] = useState("");
  const [confirmError, setConfirmError] = useState("");
  const [confirming, setConfirming] = useState(false);
  const [suggesting, setSuggesting] = useState(false);
  const [suggestError, setSuggestError] = useState("");
  const [suggested, setSuggested] = useState<Array<{ code: string; name: string; op_code: string; reason: string }>>(
    [],
  );
  const latestSteps = useRef(steps);
  latestSteps.current = steps;
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const audit = auditMaterials(detail.bom_rows, steps);
  const dup = duplicateCodes(steps);
  const blocker = confirmBlocker(detail, dup, steps.some((s) => !s.op_code.trim()));
  const canConfirm = !blocker && Boolean(jobId.trim());
  const opCodesValid = dup.size === 0 && steps.every((s) => s.op_code.trim());
  const shownSuggested = suggested.filter((s) =>
    steps.some((st) => st.op_code.trim() === s.op_code && st.materials.some((m) => m.code.trim() === s.code.trim())),
  );

  const patchStep = (idx: number, patch: Partial<RoutingStep>) =>
    setSteps(steps.map((s, i) => (i === idx ? { ...s, ...patch } : s)));

  function assign(row: BomRow, idx: number) {
    const step = steps[idx];
    if (!step) return;
    patchStep(idx, { materials: [...step.materials, { code: row.part_code, name: row.bom_name, qty: row.qty }] });
  }

  async function suggestAssignments() {
    if (!api) return;
    const requested = steps;
    setSuggesting(true);
    setSuggestError("");
    try {
      const { assignments } = await api.suggestMaterialOps(ingestId, requested);
      // Re-upload unmounts this view and edits replace `steps`; a late reply must not overwrite either.
      if (!mounted.current) return;
      if (latestSteps.current !== requested) {
        setSuggestError("等待期间工艺路线已改动，请重新分配");
        return;
      }
      const rows = new Map(audit.unreferenced.map((r) => [r.part_code.trim(), r]));
      const added = new Map<string, RoutingStep["materials"]>();
      const applied: typeof suggested = [];
      for (const a of assignments) {
        const row = rows.get(a.code);
        if (!row) continue;
        added.set(a.op_code, [...(added.get(a.op_code) ?? []), { code: row.part_code, name: row.bom_name, qty: row.qty }]);
        applied.push({ code: row.part_code, name: row.bom_name, op_code: a.op_code, reason: a.reason });
      }
      if (applied.length === 0) {
        setSuggestError("未得到可用建议，请手动指派");
        return;
      }
      setSteps(requested.map((s) => ({ ...s, materials: [...s.materials, ...(added.get(s.op_code.trim()) ?? [])] })));
      setSuggested((prev) => [...prev.filter((p) => !applied.some((a) => a.code === p.code)), ...applied]);
    } catch (err) {
      if (!mounted.current) return;
      setSuggestError(translateError(err instanceof Error ? err.message : String(err)));
    } finally {
      if (mounted.current) setSuggesting(false);
    }
  }

  async function confirm(e: FormEvent) {
    e.preventDefault();
    if (!canConfirm) return;
    const id = jobId.trim();
    const cleaned = steps.map((s) => ({ ...s, op_code: s.op_code.trim(), op_name: s.op_name.trim() }));
    setConfirming(true);
    setConfirmError("");
    try {
      if (ecnBaseline) {
        if (!api) throw new Error("运行时连接未就绪");
        await api.applyEcn(ecnBaseline, {
          ingest_id: ingestId,
          new_job_id: id,
          ecn_code: ecnCode.trim() || undefined,
          routing_steps: cleaned,
        });
        useWorkbenchStore.setState({ jobId: id, lastRelease: null });
        await useWorkbenchStore.getState().loadJob(id);
      } else {
        await confirmIngest(ingestId, id, cleaned);
      }
    } catch (err) {
      setConfirmError(translateError(err instanceof Error ? err.message : String(err)));
      return;
    } finally {
      setConfirming(false);
    }
    onConfirmed(id, cleaned[0]?.op_code);
  }

  return (
    <section className="card ingest-review">
      <header className="card-head card-head-rule">
        <h2 className="card-title">核对工艺路线</h2>
        <span className="text-muted">
          {steps.length} 道工序 · BOM {detail.bom_rows.length} 行
        </span>
      </header>

      <div className="audit-notes">
        {audit.unreferenced.length > 0 ? (
          <section className="status-panel status-danger" role="alert">
            <div>
              <strong>{audit.unreferenced.length} 项 BOM 物料未被工艺路线引用</strong>
              ，需指派到工序，否则 BOM 守恒校验不通过。
              <div className="audit-actions">
                <Button
                  size="small"
                  variant="outline"
                  color="neutral"
                  loading={suggesting}
                  disabled={!api || !opCodesValid || suggesting}
                  leadingIcon={<Sparkles size={14} />}
                  onClick={() => void suggestAssignments()}
                >
                  按工序智能分配
                </Button>
                {suggestError ? <span className="audit-error">{suggestError}</span> : null}
              </div>
              <ul className="routing-audit-list">
                {audit.unreferenced.map((row) => (
                  <li key={row.part_code}>
                    <span className="mono">{row.part_code}</span>
                    <span className="audit-name">{row.bom_name}</span>
                    <span className="mono">
                      ×{row.qty} {row.unit}
                    </span>
                    <select
                      className="native-select"
                      value=""
                      aria-label={`把 ${row.part_code} 指派到工序`}
                      onChange={(e) => assign(row, Number(e.target.value))}
                    >
                      <option value="">指派到工序…</option>
                      {steps.map((s, idx) => (
                        <option key={idx} value={idx}>
                          {s.op_code} {s.op_name}
                        </option>
                      ))}
                    </select>
                  </li>
                ))}
              </ul>
            </div>
          </section>
        ) : null}
        {shownSuggested.length > 0 ? (
          <section className="status-panel status-success">
            <div>
              <strong>已按工序分配 {shownSuggested.length} 项物料</strong>，请逐项核对；不合适的在下表物料列移除后重新指派。
              <ul className="routing-audit-list">
                {shownSuggested.map((s) => (
                  <li key={s.code}>
                    <span className="mono">{s.code}</span>
                    <span className="audit-name">{s.name}</span>
                    <span className="mono">→ {s.op_code}</span>
                    <span className="audit-name">{s.reason}</span>
                  </li>
                ))}
              </ul>
            </div>
          </section>
        ) : null}
        {audit.rebalanced.length > 0 ? (
          <section className="status-panel status-warning">
            <div>
              <strong>{audit.rebalanced.length} 项物料数量与 BOM 不一致</strong>，确认时按 BOM 数量在引用工序间均分。
              <ul className="routing-audit-list">
                {audit.rebalanced.map((r) => (
                  <li key={r.code}>
                    <span className="mono">{r.code}</span>
                    <span className="audit-name">{r.name}</span>
                    <span className="mono">
                      工艺路线 {r.stated} ≠ BOM {r.bom}
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          </section>
        ) : null}
        {audit.unknown.length > 0 ? (
          <section className="status-panel">
            <div>
              <strong>{audit.unknown.length} 个编码不在 BOM 中</strong>，编译时忽略，可在下表中移除。
              <ul className="routing-audit-list">
                {audit.unknown.map((u) => (
                  <li key={u.code}>
                    <span className="mono">{u.code}</span>
                    <span className="audit-name">{u.ops.join("、")}</span>
                  </li>
                ))}
              </ul>
            </div>
          </section>
        ) : null}
      </div>

      <div className="table-card routing-table">
        <Table>
          <Table.Header>
            <Table.Row>
              <Table.Head className="col-op-code">工序号</Table.Head>
              <Table.Head className="col-op-name">工序名称</Table.Head>
              <Table.Head className="col-key">关键 ★</Table.Head>
              <Table.Head className="col-materials">物料</Table.Head>
              <Table.Head className="col-steps">作业步骤</Table.Head>
            </Table.Row>
          </Table.Header>
          <Table.Body>
            {steps.map((step, idx) => (
              <Table.Row key={idx}>
                <Table.Cell className="col-op-code">
                  <Input
                    size="small"
                    value={step.op_code}
                    aria-label="工序号"
                    aria-invalid={dup.has(step.op_code.trim()) || !step.op_code.trim() || undefined}
                    onChange={(e) => patchStep(idx, { op_code: e.target.value })}
                  />
                </Table.Cell>
                <Table.Cell className="col-op-name">
                  <Input
                    size="small"
                    value={step.op_name}
                    aria-label="工序名称"
                    onChange={(e) => patchStep(idx, { op_name: e.target.value })}
                  />
                </Table.Cell>
                <Table.Cell className="col-key">
                  <Checkbox
                    checked={step.is_key}
                    aria-label="关键工序"
                    onCheckedChange={(checked) => patchStep(idx, { is_key: checked })}
                  />
                </Table.Cell>
                <Table.Cell className="col-materials">
                  <span className="material-chips">
                    {step.materials.map((m, mIdx) => (
                      <span key={`${m.code}-${mIdx}`} className="chip chip-mono material-chip">
                        {m.code}×{m.qty ?? "?"}
                        <button
                          type="button"
                          className="chip-remove"
                          aria-label={`移除 ${m.code}`}
                          onClick={() => patchStep(idx, { materials: step.materials.filter((_, k) => k !== mIdx) })}
                        >
                          <X size={12} />
                        </button>
                      </span>
                    ))}
                  </span>
                </Table.Cell>
                <Table.Cell className="col-steps">
                  {step.steps.length === 0 ? (
                    "—"
                  ) : (
                    <ol className="routing-step-lines" tabIndex={0}>
                      {step.steps.map((line, stepIdx) => (
                        <li key={stepIdx}>{line}</li>
                      ))}
                    </ol>
                  )}
                </Table.Cell>
              </Table.Row>
            ))}
          </Table.Body>
        </Table>
      </div>

      <form className="card-foot card-foot-rule confirm-row" onSubmit={(e) => void confirm(e)}>
        <Field label="ECN 基线作业">
          <select className="native-select" value={ecnBaseline} onChange={(e) => setEcnBaseline(e.target.value)}>
            <option value="">新建完整作业</option>
            {jobs.map((j) => (
              <option key={j.job_id} value={j.job_id}>
                {j.job_id}（{j.operation_count} 工序）
              </option>
            ))}
          </select>
        </Field>
        {ecnBaseline ? (
          <Field label="ECN 编号">
            <Input value={ecnCode} onChange={(e) => setEcnCode(e.target.value)} placeholder="例如 ECN-2026-001" />
          </Field>
        ) : null}
        <Field label="作业号" required>
          <Input value={jobId} onChange={(e) => setJobId(e.target.value)} placeholder="请输入作业号" />
        </Field>
        <span className="confirm-hint">
          {confirmError || blocker || (detail.stages.model.state === "error" ? "3D 模型失败，将不带底图生成" : "")}
        </span>
        <Button type="submit" disabled={!canConfirm} loading={confirming}>
          {ecnBaseline ? "应用 ECN 重建" : "生成 SOP 作业"}
        </Button>
      </form>
    </section>
  );
}

export function IngestView() {
  const navigate = useNavigate();
  const loadJob = useWorkbenchStore((s) => s.loadJob);
  const jobs = useWorkbenchStore((s) => s.jobs);
  const refreshJobs = useWorkbenchStore((s) => s.refreshJobs);
  const api = useWorkbenchStore((s) => s.api);

  const [productCode, setProductCode] = useState("");
  const [bomVersion, setBomVersion] = useState("");
  const [files, setFiles] = useState<Record<FileKey, File | null>>({ stp: null, routing: null, bom: null });
  const [uploading, setUploading] = useState(false);
  const [uploadError, setUploadError] = useState<string | null>(null);
  const [ingestId, setIngestId] = useState<string | null>(null);
  const [detail, setDetail] = useState<IngestDetail | null>(null);
  const [steps, setSteps] = useState<RoutingStep[] | null>(null);

  const [openId, setOpenId] = useState("");
  const [opening, setOpening] = useState(false);
  const [recent, setRecent] = useState<RecentJob[]>(readRecent);

  const anyRunning = detail === null || STAGES.some((s) => detail.stages[s.key].state === "running");

  useEffect(() => {
    void refreshJobs();
  }, [refreshJobs]);

  useEffect(() => {
    if (!api || !ingestId || !anyRunning) return;
    let cancelled = false;
    const tick = async () => {
      try {
        const next = await api.getIngest(ingestId);
        if (!cancelled) setDetail(next);
      } catch (e) {
        if (!cancelled) setUploadError(e instanceof Error ? e.message : String(e));
      }
    };
    void tick();
    const timer = window.setInterval(() => void tick(), POLL_MS);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [api, ingestId, anyRunning]);

  useEffect(() => {
    if (steps === null && detail?.stages.routing.state === "done") {
      setSteps(detail.routing_steps);
    }
  }, [detail, steps]);

  const canUpload =
    api !== null &&
    !ingestId &&
    Boolean(productCode.trim() && bomVersion.trim() && files.stp && files.routing && files.bom);

  async function upload(e: FormEvent) {
    e.preventDefault();
    if (!canUpload || !api || !files.stp || !files.routing || !files.bom) return;
    setUploading(true);
    setUploadError(null);
    try {
      const res = await api.startIngest({
        product_code: productCode.trim(),
        bom_version: bomVersion.trim(),
        stp: files.stp,
        routing: files.routing,
        bom: files.bom,
      });
      setIngestId(res.ingest_id);
    } catch (err) {
      setUploadError(translateError(err instanceof Error ? err.message : String(err)));
    } finally {
      setUploading(false);
    }
  }

  function reset() {
    setIngestId(null);
    setDetail(null);
    setSteps(null);
    setUploadError(null);
  }

  function onConfirmed(jobId: string, firstOp: string | undefined) {
    navigate(studioPathFor(firstOp));
    setRecent(rememberJob(jobId, firstOp));
  }

  async function open(value: string) {
    const id = value.trim();
    if (!id) return;
    setOpening(true);
    try {
      await loadJob(id);
    } finally {
      setOpening(false);
    }
    const { job: loaded, error } = useWorkbenchStore.getState();
    if (error || loaded?.job_id !== id) return;
    const first = loaded.operations[0]?.slice.op_code;
    navigate(studioPathFor(first));
    setRecent(rememberJob(id, first));
  }

  return (
    <div className="page">
      <header className="page-head">
        <h1 className="page-title">导入作业</h1>
      </header>

      <div className="ingest-grid">
        <form className="card ingest-create" onSubmit={(e) => void upload(e)}>
          <header className="card-head card-head-rule">
            <h2 className="card-title">新建作业</h2>
            {ingestId ? (
              <Button type="button" variant="text" size="small" leadingIcon={<RotateCcw size={14} />} onClick={reset}>
                重新上传
              </Button>
            ) : null}
          </header>
          <div className="form-grid">
            <Field label="产品编码" required>
              <Input
                placeholder="例如 ZX-1149"
                value={productCode}
                disabled={Boolean(ingestId)}
                onChange={(e) => setProductCode(e.target.value)}
              />
            </Field>
            <Field label="BOM 版本" required>
              <Input
                placeholder="例如 V1.01"
                value={bomVersion}
                disabled={Boolean(ingestId)}
                onChange={(e) => setBomVersion(e.target.value)}
              />
            </Field>
          </div>

          <div className="file-slots">
            {FILE_SLOTS.map((slot) => (
              <FileSlot
                key={slot.key}
                slot={slot}
                file={files[slot.key]}
                disabled={Boolean(ingestId)}
                onPick={(file) => setFiles((prev) => ({ ...prev, [slot.key]: file }))}
              />
            ))}
          </div>

          {detail ? (
            <div className="stage-list" role="status">
              {STAGES.map((stage) => (
                <StagePill key={stage.key} stage={stage} detail={detail} />
              ))}
            </div>
          ) : null}

          {uploadError ? (
            <div className="status-panel status-danger upload-error" role="alert">
              {uploadError}
            </div>
          ) : null}

          {ingestId ? null : (
            <footer className="card-foot card-foot-rule">
              <Button type="submit" size="normal" disabled={!canUpload} loading={uploading}>
                上传并解析
              </Button>
            </footer>
          )}
        </form>

        <section className="card ingest-open">
          <header className="card-head card-head-rule">
            <h2 className="card-title">打开已有作业</h2>
          </header>
          <form
            className="open-row"
            onSubmit={(e) => {
              e.preventDefault();
              void open(openId);
            }}
          >
            <Input
              leadingIcon={<Search size={16} />}
              placeholder="输入作业号，例如 ZX-1149-V1.01"
              value={openId}
              disabled={!api}
              onChange={(e) => setOpenId(e.target.value)}
            />
            <Button type="submit" disabled={!api || !openId.trim()} loading={opening}>
              打开
            </Button>
          </form>

          <div className="recent">
            <h3 className="section-title">服务器作业</h3>
            {jobs.length === 0 ? (
              <p className="hint">服务器上还没有作业。</p>
            ) : (
              <ul className="recent-list">
                {jobs.slice(0, 8).map((j) => (
                  <li key={j.job_id}>
                    <button type="button" className="recent-item" disabled={!api} onClick={() => void open(j.job_id)}>
                      <span className="recent-text">
                        <span className="recent-id">{j.job_id}</span>
                        <span className="recent-op">
                          {j.operation_count} 工序{j.blocker_count ? ` · ${j.blocker_count} 项待处理` : " · 可导出"}
                          {j.ecn_code ? ` · ${j.ecn_code}` : ""}
                        </span>
                      </span>
                      <span className="recent-date">{j.updated_at.slice(0, 10)}</span>
                      <ChevronRight size={18} strokeWidth={1.6} aria-hidden />
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>

          <div className="recent">
            <h3 className="section-title">最近打开</h3>
            {recent.length === 0 ? (
              <p className="hint">还没有打开过作业。</p>
            ) : (
              <ul className="recent-list">
                {recent.map((r) => (
                  <li key={r.job_id}>
                    <button type="button" className="recent-item" disabled={!api} onClick={() => void open(r.job_id)}>
                      <span className="recent-text">
                        <span className="recent-id">{r.job_id}</span>
                        {r.op_code ? <span className="recent-op">{r.op_code}</span> : null}
                      </span>
                      <span className="recent-date">{r.opened_at}</span>
                      <ChevronRight size={18} strokeWidth={1.6} aria-hidden />
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </section>

        {ingestId && detail && steps ? (
          <RoutingReview
            ingestId={ingestId}
            detail={detail}
            steps={steps}
            setSteps={setSteps}
            onConfirmed={onConfirmed}
          />
        ) : null}
      </div>
    </div>
  );
}
