import { useState } from "react";
import { useNavigate } from "react-router-dom";
import type { CreateJobRequest, OperationSlice } from "../lib/api";
import { useWorkbenchStore } from "../store/workbench";

const SAMPLE_OPERATION: OperationSlice = {
  op_code: "A10",
  sheet_name: "底壳装配",
  is_critical_star: false,
  channel: "cad_3d",
  jig_codes: [],
  active_parts: [
    {
      part_code: "P-1001",
      bom_name: "底壳",
      step_product_name: null,
      material_tier: "exact",
      bom_qty: 1,
      unit: "件",
      occurrences: ["Housing:1"],
      synthesized_anchors_mm: [[0, 0, 0]],
    },
  ],
  historical_occurrences: [],
  authorized_constraints: [],
  allowed_warnings: [],
  ambiguity_flag: false,
  quality_flags: [],
  slice_sha256: "",
};

export function IngestView() {
  const navigate = useNavigate();
  const createJob = useWorkbenchStore((s) => s.createJob);
  const loading = useWorkbenchStore((s) => s.loading);
  const error = useWorkbenchStore((s) => s.error);

  const [jobId, setJobId] = useState("JOB-001");
  const [productCode, setProductCode] = useState("XCP-RD-RF-25-01");
  const [bomVersion, setBomVersion] = useState("V1.07");
  const [ecnCode, setEcnCode] = useState("");
  const [operationsText, setOperationsText] = useState(JSON.stringify([SAMPLE_OPERATION], null, 2));
  const [parseError, setParseError] = useState<string | null>(null);

  async function submit(event: React.FormEvent) {
    event.preventDefault();
    setParseError(null);
    let operations: OperationSlice[];
    try {
      const parsed: unknown = JSON.parse(operationsText);
      if (!Array.isArray(parsed) || parsed.length === 0) {
        setParseError("operations 必须是非空的 JSON 数组");
        return;
      }
      operations = parsed as OperationSlice[];
    } catch (e) {
      setParseError(e instanceof Error ? e.message : String(e));
      return;
    }
    const request: CreateJobRequest = {
      job_id: jobId.trim(),
      product_code: productCode.trim(),
      bom_version: bomVersion.trim(),
      operations,
    };
    if (ecnCode.trim()) request.ecn_code = ecnCode.trim();
    try {
      const created = await createJob(request);
      navigate(`/studio/${encodeURIComponent(operations[0]!.op_code)}`, { state: { jobId: created } });
    } catch {
      // the store surfaced the failure on its error channel
    }
  }

  return (
    <section>
      <h2>导入作业</h2>
      <form className="form-grid" onSubmit={submit}>
        <label>
          作业号
          <input value={jobId} onChange={(e) => setJobId(e.target.value)} required />
        </label>
        <label>
          产品编码
          <input value={productCode} onChange={(e) => setProductCode(e.target.value)} required />
        </label>
        <label>
          BOM 版本
          <input value={bomVersion} onChange={(e) => setBomVersion(e.target.value)} required />
        </label>
        <label>
          ECN 编码（可选）
          <input value={ecnCode} onChange={(e) => setEcnCode(e.target.value)} />
        </label>
        <label className="form-wide">
          工步切片（OperationSlice JSON 数组）
          <textarea
            rows={16}
            value={operationsText}
            onChange={(e) => setOperationsText(e.target.value)}
            spellCheck={false}
          />
        </label>
        <div className="form-wide form-actions">
          <button type="submit" disabled={loading}>
            {loading ? "创建中…" : "创建作业"}
          </button>
          {parseError ? <span className="app-error">{parseError}</span> : null}
          {error ? <span className="app-error">{error}</span> : null}
        </div>
      </form>
    </section>
  );
}
