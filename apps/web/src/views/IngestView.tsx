import { Button, Input, TextArea } from "@raystack/apsara";
import { Check, ChevronRight, File, FileText, Info, Search } from "lucide-react";
import { useRef, useState, type DragEvent, type FormEvent } from "react";
import { useNavigate } from "react-router-dom";
import { CHANNEL_LABEL } from "../components/opStatus";
import type { CreateJobRequest, OperationSlice, RenderChannel } from "../lib/api";
import { useWorkbenchStore } from "../store/workbench";

const RECENT_KEY = "sop-studio.recent-jobs";
const RECENT_LIMIT = 5;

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

function parseOperations(text: string): OperationSlice[] {
  const parsed: unknown = JSON.parse(text);
  if (!Array.isArray(parsed) || parsed.length === 0) {
    throw new Error("工步切片必须是非空的 JSON 数组");
  }
  return parsed as OperationSlice[];
}

type Parsed = { ok: true; operations: OperationSlice[] } | { ok: false; error: string };

function tryParse(text: string): Parsed | null {
  if (!text.trim()) return null;
  try {
    return { ok: true, operations: parseOperations(text) };
  } catch (e) {
    return { ok: false, error: e instanceof Error ? e.message : String(e) };
  }
}

function channelSummary(operations: OperationSlice[]): string[] {
  const counts = new Map<RenderChannel, number>();
  operations.forEach((op) => counts.set(op.channel, (counts.get(op.channel) ?? 0) + 1));
  return Array.from(counts, ([channel, n]) => `${CHANNEL_LABEL[channel] ?? channel} ${n}`);
}

function studioPathFor(opCode: string | undefined): string {
  return opCode ? `/studio/${encodeURIComponent(opCode)}` : "/studio";
}

function Field({ label, required, children }: { label: string; required?: boolean; children: React.ReactNode }) {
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

export function IngestView() {
  const navigate = useNavigate();
  const createJob = useWorkbenchStore((s) => s.createJob);
  const loadJob = useWorkbenchStore((s) => s.loadJob);
  const api = useWorkbenchStore((s) => s.api);
  const fileRef = useRef<HTMLInputElement | null>(null);

  const [jobId, setJobId] = useState("");
  const [productCode, setProductCode] = useState("");
  const [bomVersion, setBomVersion] = useState("");
  const [ecnCode, setEcnCode] = useState("");
  const [sourceName, setSourceName] = useState<string | null>(null);
  const [json, setJson] = useState("");
  const [pasting, setPasting] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [creating, setCreating] = useState(false);

  const [openId, setOpenId] = useState("");
  const [opening, setOpening] = useState(false);
  const [recent, setRecent] = useState<RecentJob[]>(readRecent);

  const parsed = tryParse(json);
  const canCreate =
    api !== null && parsed?.ok === true && Boolean(jobId.trim() && productCode.trim() && bomVersion.trim());

  function readFile(file: File) {
    const reader = new FileReader();
    reader.onload = () => {
      setJson(String(reader.result ?? ""));
      setSourceName(file.name);
      setPasting(false);
    };
    reader.readAsText(file);
  }

  function onDrop(e: DragEvent<HTMLDivElement>) {
    e.preventDefault();
    setDragging(false);
    const file = e.dataTransfer.files[0];
    if (file) readFile(file);
  }

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!canCreate || !parsed?.ok) return;
    const operations = parsed.operations;
    const request: CreateJobRequest = {
      job_id: jobId.trim(),
      product_code: productCode.trim(),
      bom_version: bomVersion.trim(),
      operations,
    };
    const ecn = ecnCode.trim();
    if (ecn) request.ecn_code = ecn;
    setCreating(true);
    let created: string;
    try {
      created = await createJob(request);
    } catch {
      // the store surfaced the failure on its error channel
      return;
    } finally {
      setCreating(false);
    }
    navigate(studioPathFor(operations[0]!.op_code));
    setRecent(rememberJob(created, operations[0]!.op_code));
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
        <p className="page-subtitle">提交编译器产出的工步切片生成新作业，或按作业号打开已有作业</p>
      </header>

      <div className="ingest-grid">
        <form className="card ingest-create" onSubmit={(e) => void submit(e)}>
          <header className="card-head card-head-rule">
            <h2 className="card-title">新建作业</h2>
          </header>
          <div className="form-grid">
            <Field label="作业号" required>
              <Input placeholder="请输入作业号" value={jobId} onChange={(e) => setJobId(e.target.value)} />
            </Field>
            <Field label="产品编码" required>
              <Input placeholder="请输入产品编码" value={productCode} onChange={(e) => setProductCode(e.target.value)} />
            </Field>
            <Field label="BOM 版本" required>
              <Input placeholder="例如 V1.07" value={bomVersion} onChange={(e) => setBomVersion(e.target.value)} />
            </Field>
            <Field label="ECN 编码（可选）">
              <Input placeholder="请输入 ECN 编码" value={ecnCode} onChange={(e) => setEcnCode(e.target.value)} />
            </Field>
          </div>

          <div
            className="dropzone"
            data-dragging={dragging || undefined}
            onDragOver={(e) => {
              e.preventDefault();
              setDragging(true);
            }}
            onDragLeave={() => setDragging(false)}
            onDrop={onDrop}
          >
            <button type="button" className="dropzone-main" onClick={() => fileRef.current?.click()}>
              <File size={40} strokeWidth={1.4} className="dropzone-icon" aria-hidden />
              <span>拖入 OperationSlice JSON 文件，或点击选择</span>
            </button>
            <button type="button" className="link-button" onClick={() => setPasting((v) => !v)}>
              {pasting ? "收起粘贴框" : "粘贴 JSON"}
            </button>
            <input
              ref={fileRef}
              type="file"
              accept=".json,application/json"
              hidden
              onChange={(e) => {
                const file = e.target.files?.[0];
                if (file) readFile(file);
                e.target.value = "";
              }}
            />
          </div>

          {pasting ? (
            <TextArea
              className="json-input mono"
              placeholder="粘贴 OperationSlice JSON 数组"
              value={json}
              spellCheck={false}
              onChange={(e) => {
                setJson(e.target.value);
                setSourceName(null);
              }}
            />
          ) : null}

          {parsed ? (
            <div className={`parse-bar ${parsed.ok ? "is-ok" : "is-error"}`} role="status">
              <FileText size={18} strokeWidth={1.5} aria-hidden />
              <span>{sourceName ?? "粘贴内容"}</span>
              {parsed.ok ? (
                <>
                  <span className="sep">·</span>
                  <span>{parsed.operations.length} 道工步</span>
                  {channelSummary(parsed.operations).map((item) => (
                    <span key={item} className="parse-bar-item">
                      <span className="sep">·</span>
                      {item}
                    </span>
                  ))}
                  <span className="sep">·</span>
                  <span className="parse-ok">
                    校验通过 <Check size={15} aria-hidden />
                  </span>
                </>
              ) : (
                <>
                  <span className="sep">·</span>
                  <span className="parse-error">JSON 无法解析：{parsed.error}</span>
                </>
              )}
            </div>
          ) : null}

          <footer className="card-foot card-foot-rule">
            <Button type="submit" size="normal" disabled={!canCreate} loading={creating}>
              创建作业
            </Button>
          </footer>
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
              placeholder="输入作业号，例如 ZX-1149KM-REAL"
              value={openId}
              disabled={!api}
              onChange={(e) => setOpenId(e.target.value)}
            />
            <Button type="submit" disabled={!api || !openId.trim()} loading={opening}>
              打开
            </Button>
          </form>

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
          <p className="hint hint-icon">
            <Info size={16} strokeWidth={1.6} aria-hidden />
            编排服务重启后需重新导入
          </p>
        </section>
      </div>
    </div>
  );
}
