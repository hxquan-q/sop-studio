import { Button, Callout, Input, Table, TextArea, toastManager, Tooltip } from "@raystack/apsara";
import { ChevronDown, ChevronRight, CircleCheck, CircleX, Download, Flag, Layers, Lock, PenLine, Search, Star } from "lucide-react";
import { Fragment, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useNavigate } from "react-router-dom";
import { Segmented } from "../components/Segmented";
import { NoJob, opCodeLabel, opName, opStatus, StarMark, StarTag, StatusText, type OpStatus } from "../components/opStatus";
import type { GateVerdict, GuardrailScorecard, StoredOperationState } from "../lib/api";
import { translateBlocker, translateReason } from "../lib/messages";
import { useWorkbenchStore } from "../store/workbench";

type GateKey = keyof GuardrailScorecard["gates"];
type RowFilter = "all" | "blocked" | "await_signoff";

const GATES: Array<{ key: GateKey; label: string }> = [
  { key: "G1", label: "物料与数量" },
  { key: "G2", label: "受控工艺词典" },
  { key: "G3", label: "B-Rep 锚点可见" },
  { key: "G4", label: "零交叉与清晰度" },
];

const COLUMN_COUNT = 3 + GATES.length + 1;

function GateCell({ gate, verdict }: { gate: { key: GateKey; label: string }; verdict: GateVerdict }) {
  const label = `${gate.key} ${gate.label}${verdict.passed ? "通过" : "未通过"}`;
  const icon = verdict.passed ? (
    <CircleCheck className="gate-icon gate-pass" size={20} strokeWidth={1.6} aria-label={label} />
  ) : (
    <CircleX className="gate-icon gate-fail" size={20} strokeWidth={1.6} aria-label={label} />
  );
  if (verdict.reasons.length === 0) return icon;
  return (
    <Tooltip>
      <Tooltip.Trigger className="gate-trigger">{icon}</Tooltip.Trigger>
      <Tooltip.Content>{uniqueReasons(verdict).join("；")}</Tooltip.Content>
    </Tooltip>
  );
}

function uniqueReasons(verdict: GateVerdict): string[] {
  return Array.from(new Set(verdict.reasons.map(translateReason)));
}

function StatCard({ value, label, icon, tone }: { value: number; label: string; icon: ReactNode; tone: string }) {
  return (
    <div className={`card stat-card stat-${tone}`}>
      <div className="stat-value">{value}</div>
      <div className="stat-label">{label}</div>
      <span className="stat-icon" aria-hidden>
        {icon}
      </span>
    </div>
  );
}

function SignoffForm({ op }: { op: StoredOperationState }) {
  const signoff = useWorkbenchStore((s) => s.signoff);
  const [pe, setPe] = useState(op.signoff?.process_engineer ?? "");
  const [qe, setQe] = useState(op.signoff?.quality_engineer ?? "");
  const [clearReason, setClearReason] = useState("");
  const [busy, setBusy] = useState(false);
  const ready = pe.trim() !== "" && qe.trim() !== "";

  async function submit(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    try {
      await signoff(op.slice.op_code, pe.trim(), qe.trim(), true, clearReason.trim() || undefined);
    } catch {
      // the store surfaced the failure on its error channel
    } finally {
      setBusy(false);
    }
  }

  return (
    <form className="signoff-form" onSubmit={(e) => void submit(e)}>
      <label className="signoff-row">
        <span className="signoff-role">PE</span>
        <span className="signoff-title">工艺工程师</span>
        <Input size="small" placeholder="请输入姓名" value={pe} onChange={(e) => setPe(e.target.value)} />
      </label>
      <label className="signoff-row">
        <span className="signoff-role">QE</span>
        <span className="signoff-title">质量工程师</span>
        <Input size="small" placeholder="请输入姓名" value={qe} onChange={(e) => setQe(e.target.value)} />
      </label>
      {(op.slice.ambiguity_flag || op.slice.quality_flags.length > 0) && (
        <label className="signoff-row">
          <span className="signoff-role">原因</span>
          <span className="signoff-title">清除质量标记</span>
          <Input size="small" placeholder="必填：说明处理依据" value={clearReason} onChange={(e) => setClearReason(e.target.value)} />
        </label>
      )}
      <Button
        type="submit"
        variant="outline"
        color="neutral"
        size="small"
        leadingIcon={<PenLine size={14} />}
        loading={busy}
        disabled={!ready}
      >
        {op.signoff ? "重新签字" : "双人签字"}
      </Button>
      {op.signoff ? (
        <p className="hint">
          已签：工艺 {op.signoff.process_engineer ?? "—"} / 质量 {op.signoff.quality_engineer ?? "—"} ·{" "}
          <span className="mono">{op.signoff.signed_at}</span>
        </p>
      ) : null}
    </form>
  );
}

function InstructionsEditor({ op }: { op: StoredOperationState }) {
  const updateInstructions = useWorkbenchStore((s) => s.updateInstructions);
  const serverText = op.candidate.instructions_text;
  const [text, setText] = useState(serverText);
  const baseRef = useRef(serverText);
  const [busy, setBusy] = useState(false);

  // 轮询带来智能体生成稿时，本地没有未保存修改就跟随服务端，避免旧模板覆盖生成稿。
  useEffect(() => {
    const prev = baseRef.current;
    baseRef.current = serverText;
    setText((cur) => (cur === prev ? serverText : cur));
  }, [serverText]);

  async function save() {
    setBusy(true);
    try {
      await updateInstructions(op.slice.op_code, text);
    } catch {
      // the store surfaced the failure on its error channel
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="instructions-editor">
      <TextArea
        className="instructions-input"
        value={text}
        onChange={(e) => setText(e.target.value)}
        placeholder="写明零件、数量、扭矩与检验要求"
        aria-label={`${op.slice.op_code} 工步说明`}
      />
      <Button size="small" onClick={() => void save()} loading={busy} disabled={text === op.candidate.instructions_text}>
        保存并重新校验
      </Button>
    </div>
  );
}

function OperationDetail({ op }: { op: StoredOperationState }) {
  const failed = GATES.filter((g) => !op.scorecard.gates[g.key].passed);
  const flags = [...(op.slice.ambiguity_flag ? ["歧义标记"] : []), ...op.slice.quality_flags];
  return (
    <div className="op-detail">
      <section className="op-detail-col">
        <h4 className="field-label">门禁原因</h4>
        <div className="detail-box">
          {failed.length === 0 ? (
            "G1–G4 全部通过"
          ) : (
            <ul className="reason-list">
              {failed.flatMap((g) => {
                const reasons = uniqueReasons(op.scorecard.gates[g.key]);
                return (reasons.length > 0 ? reasons : ["未通过"]).map((r) => (
                  <li key={`${g.key}:${r}`}>
                    <strong>{g.key}</strong> {r}
                  </li>
                ));
              })}
            </ul>
          )}
        </div>
        <h4 className="field-label">歧义 / 质量标记</h4>
        <div className="detail-box">
          {flags.length === 0
            ? "无"
            : flags.map((f) => (
                <span key={f} className="pill pill-warning">
                  {f}
                </span>
              ))}
        </div>
      </section>
      <section className="op-detail-col">
        <h4 className="field-label">
          会签{op.slice.is_critical_star ? <span className="field-note">（<StarMark /> 工位双人会签）</span> : null}
        </h4>
        {op.slice.is_critical_star ? <SignoffForm op={op} /> : <p className="hint">非关键工位，无需会签。</p>}
      </section>
      <section className="op-detail-col">
        <h4 className="field-label">工步说明</h4>
        <InstructionsEditor op={op} />
      </section>
    </div>
  );
}

export function ReviewView() {
  const job = useWorkbenchStore((s) => s.job);
  const release = useWorkbenchStore((s) => s.release);
  const lastRelease = useWorkbenchStore((s) => s.lastRelease);
  const api = useWorkbenchStore((s) => s.api);
  const navigate = useNavigate();
  const [busy, setBusy] = useState(false);
  const [downloading, setDownloading] = useState(false);
  const [filter, setFilter] = useState<RowFilter>("all");
  const [query, setQuery] = useState("");
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set());

  if (!job) return <NoJob />;

  async function runRelease() {
    setBusy(true);
    try {
      await release();
    } catch {
      // the store surfaced the failure on its error channel
    } finally {
      setBusy(false);
    }
  }

  function toggle(opCode: string) {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(opCode)) next.delete(opCode);
      else next.add(opCode);
      return next;
    });
  }

  async function download(url: string, filename: string) {
    if (!api) return;
    setDownloading(true);
    try {
      const href = URL.createObjectURL(await api.fetchBlob(url));
      const link = document.createElement("a");
      link.href = href;
      link.download = filename;
      link.click();
      setTimeout(() => URL.revokeObjectURL(href), 0);
    } catch (e) {
      toastManager.add({ title: "下载失败", description: e instanceof Error ? e.message : String(e), type: "error" });
    } finally {
      setDownloading(false);
    }
  }

  const statuses = new Map(job.operations.map((op) => [op.slice.op_code, opStatus(op)]));
  const count = (status: OpStatus) => job.operations.filter((op) => statuses.get(op.slice.op_code) === status).length;
  const blockedOps = job.operations.length - count("passed");
  const flagged = count("flagged");
  const needle = query.trim().toLowerCase();
  const rows = job.operations.filter((op) => {
    const status = statuses.get(op.slice.op_code);
    if (filter === "blocked" && status === "passed") return false;
    if (filter === "await_signoff" && status !== "await_signoff") return false;
    if (needle === "") return true;
    return op.slice.op_code.toLowerCase().includes(needle) || op.slice.sheet_name.toLowerCase().includes(needle);
  });
  const locked = job.blockers.length > 0;

  return (
    <div className="page">
      <header className="page-head">
        <h1 className="page-title">审核放行</h1>
        <p className="page-subtitle">G1–G4 全部通过、标记已消除、★ 工位双人会签后才能导出</p>
      </header>

      <div className="review-summary">
        <StatCard value={job.operations.length} label="道工步" tone="neutral" icon={<Layers size={22} strokeWidth={1.5} />} />
        <StatCard value={count("passed")} label="无阻塞" tone="success" icon={<CircleCheck size={22} strokeWidth={1.5} />} />
        <StatCard value={count("gate_failed")} label="门禁未过" tone="danger" icon={<CircleX size={22} strokeWidth={1.5} />} />
        <StatCard value={count("await_signoff")} label="待会签" tone="star" icon={<Star size={22} fill="currentColor" strokeWidth={0} />} />
        {flagged > 0 ? (
          <StatCard value={flagged} label="待消除标记" tone="warning" icon={<Flag size={22} strokeWidth={1.5} />} />
        ) : null}
        <div className="card export-card" data-locked={locked || undefined}>
          <Button
            className="export-button"
            leadingIcon={locked ? <Lock size={16} /> : <Download size={16} />}
            loading={busy}
            onClick={() => void runRelease()}
          >
            导出 XLSX
          </Button>
          <span className="export-hint">{locked ? `还有 ${job.blockers.length} 项阻塞` : "门禁已清空，可以导出"}</span>
        </div>
      </div>

      {lastRelease?.status === "released" ? (
        <Callout type="success" className="release-result">
          <div className="release-body">
            <span>
              已生成放行包：
              <span className="mono">
                {lastRelease.package.xlsx_filename}
              </span>
              {lastRelease.package.sha256 ? <span className="mono">SHA-256 {lastRelease.package.sha256.slice(0, 12)}…</span> : null}
            </span>
            {lastRelease.package.download_url ? (
              <Button
                size="small"
                variant="outline"
                leadingIcon={<Download size={14} />}
                loading={downloading}
                onClick={() =>
                  lastRelease.package.download_url &&
                  void download(lastRelease.package.download_url, lastRelease.package.xlsx_filename)
                }
              >
                下载 XLSX
              </Button>
            ) : null}
          </div>
        </Callout>
      ) : null}
      {lastRelease?.status === "blocked" ? (
        <Callout type="alert" className="release-result">
          <strong>放行门禁锁定，未导出（HTTP 409）</strong>
          <ul className="blocker-list">
            {lastRelease.blockers.map((b) => (
              <li key={b}>{translateBlocker(b)}</li>
            ))}
          </ul>
        </Callout>
      ) : null}

      <div className="review-toolbar">
        <Segmented<RowFilter>
          label="筛选工步"
          value={filter}
          onChange={setFilter}
          options={[
            { value: "all", label: "全部" },
            { value: "blocked", label: "有阻塞", count: blockedOps },
            { value: "await_signoff", label: "待会签", count: count("await_signoff") },
          ]}
        />
        <Input
          className="review-search"
          leadingIcon={<Search size={16} />}
          placeholder="搜索工步编号 / 名称"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          aria-label="搜索工步"
        />
      </div>

      <div className="card table-card">
        <Table className="review-table">
          <Table.Header>
            <Table.Row>
              <Table.Head className="col-expand" aria-label="展开" />
              <Table.Head>工步</Table.Head>
              {GATES.map((g) => (
                <Table.Head key={g.key} className="col-gate" title={g.label}>
                  {g.key}
                </Table.Head>
              ))}
              <Table.Head className="col-status">状态</Table.Head>
              <Table.Head className="col-action" aria-label="操作" />
            </Table.Row>
          </Table.Header>
          <Table.Body>
            {rows.map((op) => {
              const code = op.slice.op_code;
              const open = expanded.has(code);
              return (
                <Fragment key={code}>
                  <Table.Row data-expanded={open || undefined}>
                    <Table.Cell className="col-expand">
                      <button
                        type="button"
                        className="row-expand"
                        aria-expanded={open}
                        aria-label={`${open ? "收起" : "展开"} ${code}`}
                        onClick={() => toggle(code)}
                      >
                        {open ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
                      </button>
                    </Table.Cell>
                    <Table.Cell>
                      <span className="cell-op">
                        <span className="cell-op-code">{opCodeLabel(code)}</span>
                        {op.slice.is_critical_star ? <StarMark /> : null}
                        <span className="cell-op-name">{opName(op.slice)}</span>
                        {op.slice.is_critical_star ? <StarTag /> : null}
                      </span>
                    </Table.Cell>
                    {GATES.map((g) => (
                      <Table.Cell key={g.key} className="col-gate">
                        <GateCell gate={g} verdict={op.scorecard.gates[g.key]} />
                      </Table.Cell>
                    ))}
                    <Table.Cell className="col-status">
                      <StatusText op={op} />
                    </Table.Cell>
                    <Table.Cell className="col-action">
                      <button
                        type="button"
                        className="link-button"
                        onClick={() => navigate(`/studio/${encodeURIComponent(code)}`)}
                      >
                        打开工步 <ChevronRight size={14} aria-hidden />
                      </button>
                    </Table.Cell>
                  </Table.Row>
                  {open ? (
                    <Table.Row className="detail-row">
                      <Table.Cell colSpan={COLUMN_COUNT}>
                        <OperationDetail op={op} />
                      </Table.Cell>
                    </Table.Row>
                  ) : null}
                </Fragment>
              );
            })}
          </Table.Body>
        </Table>
        {rows.length === 0 ? <p className="table-empty">没有符合条件的工步</p> : null}
      </div>

      <section className="card">
        <header className="card-head card-head-rule">
          <h2 className="card-title">审计追踪</h2>
          <span className="text-muted">{job.audit.length} 条记录</span>
        </header>
        {job.audit.length === 0 ? (
          <p className="hint">还没有审计记录。</p>
        ) : (
          <ul className="audit-list">
            {job.audit.slice(-8).reverse().map((a, idx) => (
              <li key={`${a.at}-${idx}`}>
                <span className="mono">{a.at.slice(0, 19).replace("T", " ")}</span>
                <span className="audit-name">{a.action}{a.op_code ? ` · ${a.op_code}` : ""}</span>
                <span>{a.actor}{a.detail ? `：${a.detail}` : ""}</span>
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}
