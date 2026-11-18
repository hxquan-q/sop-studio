import { useState } from "react";
import { useNavigate } from "react-router-dom";
import type { StoredOperationState } from "../lib/api";
import { useWorkbenchStore } from "../store/workbench";

function GateRow({ label, passed, reasons }: { label: string; passed: boolean; reasons: string[] }) {
  return (
    <li>
      <strong className={passed ? "gate-pass" : "app-error"}>{label}</strong>
      {reasons.length > 0 ? <span> · {reasons.join("；")}</span> : null}
    </li>
  );
}

function OperationRow({ op }: { op: StoredOperationState }) {
  const signoff = useWorkbenchStore((s) => s.signoff);
  const navigate = useNavigate();
  const [pe, setPe] = useState(op.signoff?.process_engineer ?? "");
  const [qe, setQe] = useState(op.signoff?.quality_engineer ?? "");

  const gates = op.scorecard.gates;

  return (
    <article className="review-card">
      <header>
        <h3>
          {op.slice.op_code} {op.slice.sheet_name}
          {op.slice.is_critical_star ? " ★" : ""}
        </h3>
        <button type="button" onClick={() => navigate(`/studio/${encodeURIComponent(op.slice.op_code)}`)}>
          打开工步
        </button>
      </header>
      <ul className="gate-list">
        <GateRow label="G1 物料与数量" passed={gates.G1.passed} reasons={gates.G1.reasons} />
        <GateRow label="G2 受控工艺词典" passed={gates.G2.passed} reasons={gates.G2.reasons} />
        <GateRow label="G3 B-Rep 锚点可见" passed={gates.G3.passed} reasons={gates.G3.reasons} />
        <GateRow label="G4 零交叉与清晰度" passed={gates.G4.passed} reasons={gates.G4.reasons} />
      </ul>
      {op.slice.quality_flags.length > 0 ? (
        <p className="app-error">质量标记：{op.slice.quality_flags.join(", ")}</p>
      ) : null}
      {op.signoff ? (
        <p className="app-hint">
          已会签：工艺 {op.signoff.process_engineer ?? "—"} / 质量 {op.signoff.quality_engineer ?? "—"} ·{" "}
          {op.signoff.signed_at}
        </p>
      ) : null}
      {op.slice.is_critical_star ? (
        <form
          className="signoff-form"
          onSubmit={(e) => {
            e.preventDefault();
            void signoff(op.slice.op_code, pe.trim(), qe.trim(), true).catch(() => {
              // the store surfaced the failure on its error channel
            });
          }}
        >
          <label>
            工艺工程师
            <input value={pe} onChange={(e) => setPe(e.target.value)} required />
          </label>
          <label>
            质量工程师
            <input value={qe} onChange={(e) => setQe(e.target.value)} required />
          </label>
          <button type="submit">★ 双人会签</button>
        </form>
      ) : null}
    </article>
  );
}

export function ReviewView() {
  const job = useWorkbenchStore((s) => s.job);
  const release = useWorkbenchStore((s) => s.release);
  const lastRelease = useWorkbenchStore((s) => s.lastRelease);
  const updateInstructions = useWorkbenchStore((s) => s.updateInstructions);
  const [busy, setBusy] = useState(false);

  if (!job) {
    return (
      <section>
        <h2>审核与放行</h2>
        <p className="app-hint">尚未载入作业，请先在「导入」页创建或载入。</p>
      </section>
    );
  }

  async function runRelease() {
    setBusy(true);
    try {
      await release();
    } finally {
      setBusy(false);
    }
  }

  async function retryInstructions(opCode: string, text: string) {
    try {
      await updateInstructions(opCode, text);
    } catch {
      // the store surfaced the failure on its error channel
    }
  }

  return (
    <section>
      <h2>
        审核与放行 · {job.job_id}
      </h2>
      <p className="app-hint">
        {job.product_code} / BOM {job.bom_version} · 放行门禁 {job.blockers.length === 0 ? "已清空" : `待处理 ${job.blockers.length} 项`}
      </p>

      {job.blockers.length > 0 ? (
        <ul className="blocker-list">
          {job.blockers.map((b) => (
            <li key={b} className="app-error">
              {b}
            </li>
          ))}
        </ul>
      ) : null}

      {job.operations.map((op) => (
        <OperationRow key={op.slice.op_code} op={op} />
      ))}

      <div className="release-bar">
        <button type="button" onClick={() => void runRelease()} disabled={busy}>
          {busy ? "导出中…" : "导出 XLSX + PDF"}
        </button>
        {lastRelease?.status === "released" ? (
          <span className="gate-pass">
            已生成 {lastRelease.package.xlsx_filename} / {lastRelease.package.pdf_filename}
          </span>
        ) : null}
        {lastRelease?.status === "blocked" ? (
          <span className="app-error">
            HTTP 409 放行门禁锁定：{lastRelease.blockers.join("；")}
          </span>
        ) : null}
      </div>

      <details>
        <summary>手动修正首条工步说明</summary>
        {job.operations[0] ? (
          <ManualText
            initial={job.operations[0].candidate.instructions_text}
            onSave={(text) => retryInstructions(job.operations[0]!.slice.op_code, text)}
          />
        ) : null}
      </details>
    </section>
  );
}

function ManualText({ initial, onSave }: { initial: string; onSave: (text: string) => Promise<void> }) {
  const [text, setText] = useState(initial);
  return (
    <div className="form-grid">
      <label className="form-wide">
        工步说明
        <textarea rows={6} value={text} onChange={(e) => setText(e.target.value)} />
      </label>
      <div className="form-wide form-actions">
        <button type="button" onClick={() => void onSave(text)}>
          重新校验
        </button>
      </div>
    </div>
  );
}
