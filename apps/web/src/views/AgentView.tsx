import { Badge, Button, Chip, EmptyState, Input, List, Select, Spinner, Table, TextArea } from "@raystack/apsara";
import { Bot, Check, Circle, CircleCheck, Download, FileCheck2, RefreshCw, Send, X } from "lucide-react";
import { useEffect, useState, type FormEvent } from "react";
import { Link } from "react-router-dom";
import { GatePills, generationNote } from "../components/chat";
import { FILE_SLOTS, Field, FileSlot, type FileKey } from "../components/ingestForm";
import { opName, StarMark } from "../components/opStatus";
import type { JobDetail, StoredOperationState } from "../lib/api";
import {
  currentStage,
  deriveStages,
  STAGE_LABEL,
  STAGE_ORDER,
  STAGE_OWNER,
  type StageId,
  type StageStatus,
} from "../lib/agentPipeline";
import { translateBlocker } from "../lib/messages";
import { useAgentPipelineStore } from "../store/agentPipeline";
import { useWorkbenchStore } from "../store/workbench";

const STAGE_STATUS_LABEL: Record<StageStatus["state"], string> = {
  pending: "待开始",
  running: "进行中",
  awaiting_human: "待人工",
  done: "完成",
  failed: "失败",
};

const STAGE_STATUS_VARIANT: Record<StageStatus["state"], "neutral" | "accent" | "warning" | "success" | "danger"> = {
  pending: "neutral",
  running: "accent",
  awaiting_human: "warning",
  done: "success",
  failed: "danger",
};

function StageStatusBadge({ status }: { status: StageStatus }) {
  return (
    <Badge
      size="small"
      variant={STAGE_STATUS_VARIANT[status.state]}
      icon={
        status.state === "running" ? (
          <Spinner size={1} aria-label="进行中" />
        ) : (
          <Circle size={8} fill="currentColor" aria-hidden />
        )
      }
    >
      {STAGE_STATUS_LABEL[status.state]}
    </Badge>
  );
}

function OwnerChip({ stage }: { stage: StageId }) {
  const isAgent = STAGE_OWNER[stage] === "agent";
  return (
    <Chip size="small" variant="filled" color={isAgent ? "accent" : "neutral"}>
      {isAgent ? "Agent" : "人工"}
    </Chip>
  );
}

function StageRail({ active, statuses }: { active: StageId; statuses: Record<StageId, StageStatus> }) {
  return (
    <List className="agent-stage-list" aria-label="SOP pipeline stages">
      {STAGE_ORDER.map((stage) => (
        <List.Item
          key={stage}
          className="agent-stage-item"
          data-current={stage === active || undefined}
          aria-current={stage === active ? "step" : undefined}
        >
          <List.Label className="agent-stage-label">{STAGE_LABEL[stage]}</List.Label>
          <OwnerChip stage={stage} />
          <StageStatusBadge status={statuses[stage]} />
        </List.Item>
      ))}
    </List>
  );
}

function IngestSummary() {
  const ingest = useAgentPipelineStore((state) => state.ingest);
  if (!ingest) return <EmptyState icon={<Bot size={22} />} heading="等待导入解析" />;

  return (
    <div className="agent-summary-data">
      <span>{ingest.product_code}</span>
      <span>BOM {ingest.bom_version}</span>
      <span>{ingest.bom_rows.length} 行 BOM</span>
      <span>{ingest.routing_steps.length} 道工序</span>
    </div>
  );
}

function CompletedSummary({ stage, status }: { stage: StageId; status: StageStatus }) {
  const ingest = useAgentPipelineStore((state) => state.ingest);
  const job = useWorkbenchStore((state) => state.job);

  return (
    <details className="agent-completed-summary">
      <summary>
        <span>{STAGE_LABEL[stage]}</span>
        <StageStatusBadge status={status} />
      </summary>
      <div className="agent-summary-content">
        {stage === "import" || stage === "agent_parse" ? (
          ingest ? (
            <div className="agent-summary-data">
              <span>{ingest.product_code}</span>
              <span>BOM {ingest.bom_version}</span>
              <span>{ingest.bom_rows.length} 行 BOM</span>
              <span>{ingest.routing_steps.length} 道工序</span>
            </div>
          ) : (
            <span>{job?.job_id}</span>
          )
        ) : stage === "agent_assign" ? (
          <span>{ingest?.bom_rows.length ?? 0} 行 BOM</span>
        ) : stage === "human_confirm" ? (
          <span>{job?.job_id}</span>
        ) : stage === "agent_generate" || stage === "human_review" ? (
          <span>{job?.operations.length ?? 0} 道工序</span>
        ) : (
          <span>{job?.job_id}</span>
        )}
      </div>
    </details>
  );
}

function ParsePanel() {
  const ingest = useAgentPipelineStore((state) => state.ingest);
  const error = useAgentPipelineStore((state) => state.error);
  const labels = [
    { key: "bom", label: "BOM 解析" },
    { key: "routing", label: "工艺路线解析" },
    { key: "model", label: "3D 模型" },
  ] as const;

  return (
    <section className="card agent-card">
      <header className="card-head card-head-rule">
        <h2 className="card-title">Agent 解析</h2>
        {ingest ? <span className="text-muted mono">{ingest.ingest_id}</span> : null}
      </header>
      {error ? <div className="status-panel status-danger agent-message" role="status">{error}</div> : null}
      {ingest ? (
        <>
          <div className="agent-stage-pills">
            {labels.map(({ key, label }) => {
              const stage = ingest.stages[key];
              return (
                <div className="agent-parse-pill" key={key}>
                  <span>{label}</span>
                  <Badge
                    size="small"
                    variant={stage.state === "done" ? "success" : stage.state === "error" ? "danger" : "accent"}
                    icon={stage.state === "running" ? <Spinner size={1} aria-label="进行中" /> : undefined}
                  >
                    {stage.state === "done" ? "完成" : stage.state === "error" ? "失败" : "进行中"}
                  </Badge>
                  {stage.state === "error" && stage.error ? <span className="agent-stage-error">{stage.error}</span> : null}
                </div>
              );
            })}
          </div>
          <div className="agent-parse-counts">
            <div><span className="text-muted">BOM</span><strong>{ingest.bom_rows.length}</strong></div>
            <div><span className="text-muted">工序</span><strong>{ingest.routing_steps.length}</strong></div>
          </div>
        </>
      ) : (
        <EmptyState icon={<Spinner size={3} aria-label="解析中" />} heading="正在等待解析结果" />
      )}
    </section>
  );
}

function AssignmentDecisionButtons({
  code,
  decision,
  opCode,
  operationCodes,
}: {
  code: string;
  decision: "pending" | "accepted" | "rejected";
  opCode: string;
  operationCodes: string[];
}) {
  const decide = useAgentPipelineStore((state) => state.decide);
  const reassign = useAgentPipelineStore((state) => state.reassign);
  return (
    <div className="agent-decision-buttons">
      <Select value={opCode} onValueChange={(value) => reassign(code, value)}>
        <Select.Trigger size="small" aria-label={`${code} 指派工序`}>
          <Select.Value />
        </Select.Trigger>
        <Select.Content>
          {operationCodes.map((operationCode) => (
            <Select.Item key={operationCode} value={operationCode}>{operationCode}</Select.Item>
          ))}
        </Select.Content>
      </Select>
      <Button
        size="small"
        variant={decision === "accepted" ? "solid" : "outline"}
        color={decision === "accepted" ? "success" : "neutral"}
        leadingIcon={<Check size={14} />}
        aria-pressed={decision === "accepted"}
        onClick={() => decide(code, "accepted")}
      >
        采纳
      </Button>
      <Button
        size="small"
        variant={decision === "rejected" ? "solid" : "outline"}
        color={decision === "rejected" ? "danger" : "neutral"}
        leadingIcon={<X size={14} />}
        aria-pressed={decision === "rejected"}
        onClick={() => decide(code, "rejected")}
      >
        驳回
      </Button>
    </div>
  );
}

function AssignmentPanel({ active }: { active: StageId }) {
  const ingest = useAgentPipelineStore((state) => state.ingest);
  const suggestions = useAgentPipelineStore((state) => state.suggestions);
  const suggesting = useAgentPipelineStore((state) => state.suggesting);
  const suggestError = useAgentPipelineStore((state) => state.suggestError);
  const confirming = useAgentPipelineStore((state) => state.confirming);
  const error = useAgentPipelineStore((state) => state.error);
  const suggest = useAgentPipelineStore((state) => state.suggest);
  const decideAll = useAgentPipelineStore((state) => state.decideAll);
  const confirm = useAgentPipelineStore((state) => state.confirm);
  const [jobId, setJobId] = useState("");

  useEffect(() => {
    if (ingest) setJobId(`${ingest.product_code}-${ingest.bom_version}`);
  }, [ingest?.ingest_id, ingest?.product_code, ingest?.bom_version]);

  const hasPending = suggestions?.some((suggestion) => suggestion.decision === "pending") ?? false;
  const modelState = ingest?.stages.model.state;
  const canConfirm =
    active === "human_confirm" &&
    suggestions !== null &&
    !hasPending &&
    Boolean(jobId.trim()) &&
    modelState !== "running";

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!canConfirm) return;
    try {
      await confirm(jobId.trim());
    } catch {
    }
  }

  return (
    <section className="card agent-card">
      <header className="card-head card-head-rule">
        <h2 className="card-title">{active === "agent_assign" ? "Agent 物料匹配" : "人工确认工艺"}</h2>
        <div className="agent-assignment-status">
          {modelState ? (
            <Badge
              size="small"
              variant={modelState === "done" ? "success" : modelState === "error" ? "danger" : "accent"}
              icon={modelState === "running" ? <Spinner size={1} aria-label="进行中" /> : undefined}
            >
              3D 模型 {modelState === "done" ? "完成" : modelState === "error" ? "失败" : "处理中"}
            </Badge>
          ) : null}
          {suggestions ? <span className="text-muted">{suggestions.length} 项建议</span> : null}
        </div>
      </header>
      {suggestError ? (
        <div className="status-panel status-danger agent-message" role="status">
          <span>{suggestError}</span>
          {active === "agent_assign" ? (
            <Button
              size="small"
              variant="outline"
              color="neutral"
              leadingIcon={<RefreshCw size={14} />}
              loading={suggesting}
              onClick={() => void suggest().catch(() => {})}
            >
              重试
            </Button>
          ) : null}
        </div>
      ) : null}
      {error ? <div className="status-panel status-danger agent-message" role="status">{error}</div> : null}
      {suggestions === null ? (
        <EmptyState
          icon={suggesting ? <Spinner size={3} aria-label="物料匹配中" /> : <Bot size={22} />}
          heading={suggesting ? "Agent 正在匹配物料" : "等待物料建议"}
        />
      ) : suggestions.length === 0 ? (
        <EmptyState icon={<CircleCheck size={22} />} heading="没有待确认的物料建议" />
      ) : (
        <>
          {active === "human_confirm" ? (
            <div className="agent-table-actions">
              <Button size="small" variant="outline" color="success" onClick={() => decideAll("accepted")}>
                全部采纳
              </Button>
              <Button size="small" variant="outline" color="danger" onClick={() => decideAll("rejected")}>
                全部驳回
              </Button>
            </div>
          ) : null}
          <div className="agent-table-scroll">
            <Table className="agent-table" aria-label="物料建议">
              <Table.Header>
                <Table.Row>
                  <Table.Head>物料编码</Table.Head>
                  <Table.Head>名称</Table.Head>
                  <Table.Head>数量</Table.Head>
                  <Table.Head>工序</Table.Head>
                  <Table.Head>原因</Table.Head>
                  <Table.Head>决策</Table.Head>
                </Table.Row>
              </Table.Header>
              <Table.Body>
                {suggestions.map((suggestion) => (
                  <Table.Row key={suggestion.code}>
                    <Table.Cell><span className="mono">{suggestion.code}</span></Table.Cell>
                    <Table.Cell>{suggestion.name}</Table.Cell>
                    <Table.Cell>{suggestion.qty}</Table.Cell>
                    <Table.Cell><span className="mono">{suggestion.op_code}</span></Table.Cell>
                    <Table.Cell>{suggestion.reason}</Table.Cell>
                    <Table.Cell>
                      <AssignmentDecisionButtons
                        code={suggestion.code}
                        decision={suggestion.decision}
                        opCode={suggestion.op_code}
                        operationCodes={ingest?.routing_steps.map((step) => step.op_code) ?? []}
                      />
                    </Table.Cell>
                  </Table.Row>
                ))}
              </Table.Body>
            </Table>
          </div>
        </>
      )}
      {active === "human_confirm" ? (
        <form className="agent-confirm-form" onSubmit={(event) => void submit(event)}>
          <Field label="作业号" required>
            <Input size="small" value={jobId} onChange={(event) => setJobId(event.target.value)} />
          </Field>
          <Button type="submit" loading={confirming} disabled={!canConfirm} trailingIcon={<FileCheck2 size={15} />}>
            确认并生成
          </Button>
        </form>
      ) : null}
    </section>
  );
}

function generationVariant(op: StoredOperationState): "neutral" | "accent" | "success" | "warning" | "danger" {
  switch (op.generation?.state) {
    case "queued":
    case "running":
      return "accent";
    case "done":
      return "success";
    case "skipped":
      return "neutral";
    case "failed":
      return "danger";
    default:
      return "warning";
  }
}

function generationLabel(op: StoredOperationState): string {
  return generationNote(op) ?? "待生成";
}

function GenerationPanel({ job }: { job: JobDetail | null }) {
  const generationDrafts = useWorkbenchStore((state) => state.generationDrafts);
  const generationStreaming = useWorkbenchStore((state) => state.generationStreaming);
  if (!job) {
    return (
      <section className="card agent-card">
        <header className="card-head card-head-rule"><h2 className="card-title">Agent 逐工序生成</h2></header>
        <EmptyState icon={<Spinner size={3} aria-label="生成中" />} heading="等待生成任务" />
      </section>
    );
  }

  return (
    <section className="card agent-card">
      <header className="card-head card-head-rule">
        <h2 className="card-title">Agent 逐工序生成</h2>
        {generationStreaming ? <Spinner size={2} aria-label="生成中" /> : null}
      </header>
      <div className="agent-table-scroll">
        <Table className="agent-table" aria-label="工序生成进度">
          <Table.Header>
            <Table.Row>
              <Table.Head>工序</Table.Head>
              <Table.Head>状态</Table.Head>
              <Table.Head>作业内容</Table.Head>
            </Table.Row>
          </Table.Header>
          <Table.Body>
            {job.operations.map((op) => (
              <Table.Row key={op.slice.op_code}>
                <Table.Cell>
                  <span className="mono">{op.slice.op_code}</span>
                  <span className="agent-op-name">{op.op_name ?? opName(op.slice)}</span>
                </Table.Cell>
                <Table.Cell><Badge size="small" variant={generationVariant(op)}>{generationLabel(op)}</Badge></Table.Cell>
                <Table.Cell>
                  <pre className="agent-draft">{generationDrafts[op.slice.op_code] ?? op.candidate.instructions_text}</pre>
                </Table.Cell>
              </Table.Row>
            ))}
          </Table.Body>
        </Table>
      </div>
    </section>
  );
}

function ReviewOperationActions({ operation, signerReady }: { operation: StoredOperationState; signerReady: boolean }) {
  const approve = useAgentPipelineStore((state) => state.approve);
  const revise = useAgentPipelineStore((state) => state.revise);
  const adopt = useAgentPipelineStore((state) => state.adopt);
  const [clearReason, setClearReason] = useState("");
  const [feedback, setFeedback] = useState("");
  const [busyAction, setBusyAction] = useState<"approve" | "revise" | "adopt" | null>(null);
  const latestProposalMessage = operation.chat
    .filter((message) => message.role === "assistant" && message.proposal !== undefined)
    .at(-1);
  const latestProposal = latestProposalMessage?.proposal;
  const hasProposal = latestProposal !== undefined && latestProposal !== operation.candidate.instructions_text;

  async function run(action: "approve" | "revise" | "adopt") {
    setBusyAction(action);
    try {
      if (action === "approve") {
        await approve(operation.slice.op_code, clearReason);
      } else if (action === "revise") {
        const text = feedback.trim();
        if (!text) return;
        await revise(operation.slice.op_code, text);
        setFeedback("");
      } else {
        await adopt(operation.slice.op_code);
      }
    } catch {
    } finally {
      setBusyAction(null);
    }
  }

  return (
    <div className="agent-op-actions">
      {operation.slice.quality_flags.length > 0 ? (
        <Field label="清除原因">
          <Input
            size="small"
            value={clearReason}
            onChange={(event) => setClearReason(event.target.value)}
          />
        </Field>
      ) : null}
      <Button
        size="small"
        variant="outline"
        color="neutral"
        leadingIcon={<Check size={14} />}
        loading={busyAction === "approve"}
        disabled={!signerReady}
        onClick={() => void run("approve")}
      >
        {operation.signoff ? "重新签署" : "签署"}
      </Button>
      {hasProposal ? (
        <>
          <TextArea
            className="agent-proposal-preview"
            size="small"
            value={latestProposal}
            readOnly
            aria-label={`${operation.slice.op_code} 修改稿预览`}
          />
          {latestProposalMessage?.proposal_scorecard ? (
            <GatePills scorecard={latestProposalMessage.proposal_scorecard} />
          ) : null}
          <Button
            size="small"
            variant="outline"
            color="accent"
            loading={busyAction === "adopt"}
            onClick={() => void run("adopt")}
          >
            采纳修改稿
          </Button>
        </>
      ) : null}
      <div className="agent-revise">
        <TextArea
          size="small"
          value={feedback}
          aria-label={`${operation.slice.op_code} 修订意见`}
          onChange={(event) => setFeedback(event.target.value)}
        />
        <Button
          size="small"
          variant="outline"
          color="neutral"
          leadingIcon={<Send size={14} />}
          loading={busyAction === "revise"}
          disabled={!feedback.trim()}
          onClick={() => void run("revise")}
        >
          修订
        </Button>
      </div>
      <Link className="link-button" to={`/studio/${encodeURIComponent(operation.slice.op_code)}`}>
        工作台
      </Link>
    </div>
  );
}

function ReviewPanel({ job }: { job: JobDetail | null }) {
  const signer = useAgentPipelineStore((state) => state.signer);
  const setSigner = useAgentPipelineStore((state) => state.setSigner);
  const signerReady = Boolean(signer.pe.trim() && signer.qe.trim());
  if (!job) {
    return (
      <section className="card agent-card">
        <header className="card-head card-head-rule"><h2 className="card-title">人工逐工序验收</h2></header>
        <EmptyState icon={<FileCheck2 size={22} />} heading="等待待验收作业" />
      </section>
    );
  }

  return (
    <>
      <section className="card agent-card">
        <header className="card-head card-head-rule">
          <h2 className="card-title">人工逐工序验收</h2>
          <span className="text-muted">{job.operations.length} 道工序</span>
        </header>
        <div className="agent-signer-fields">
          <Field label="PE 工艺工程师" required>
            <Input
              size="small"
              value={signer.pe}
              onChange={(event) => setSigner(event.target.value, signer.qe)}
            />
          </Field>
          <Field label="QE 质量工程师" required>
            <Input
              size="small"
              value={signer.qe}
              onChange={(event) => setSigner(signer.pe, event.target.value)}
            />
          </Field>
        </div>
        {job.blockers.length > 0 ? (
          <div className="status-panel status-warning agent-blockers">
            <strong>放行阻塞项</strong>
            <ul>
              {job.blockers.map((blocker) => <li key={blocker}>{translateBlocker(blocker)}</li>)}
            </ul>
          </div>
        ) : null}
      </section>
      <section className="card agent-card">
        {job.operations.length === 0 ? (
          <EmptyState icon={<FileCheck2 size={22} />} heading="没有待验收工序" />
        ) : (
          <div className="agent-table-scroll">
            <Table className="agent-table agent-review-table" aria-label="工序验收">
              <Table.Header>
                <Table.Row>
                  <Table.Head>工序</Table.Head>
                  <Table.Head>生成状态</Table.Head>
                  <Table.Head>门禁</Table.Head>
                  <Table.Head>质量标记</Table.Head>
                  <Table.Head>签署人</Table.Head>
                  <Table.Head>验收</Table.Head>
                </Table.Row>
              </Table.Header>
              <Table.Body>
                {job.operations.map((operation) => (
                  <Table.Row key={operation.slice.op_code}>
                    <Table.Cell>
                      <div className="agent-op-code">
                        <span className="mono">{operation.slice.op_code}</span>
                        {operation.slice.is_critical_star ? <StarMark /> : null}
                      </div>
                      <span className="agent-op-name">{operation.op_name ?? opName(operation.slice)}</span>
                    </Table.Cell>
                    <Table.Cell>
                      <Badge size="small" variant={generationVariant(operation)}>
                        {generationLabel(operation)}
                      </Badge>
                    </Table.Cell>
                    <Table.Cell><GatePills scorecard={operation.scorecard} /></Table.Cell>
                    <Table.Cell>
                      <div className="agent-flags">
                        {operation.slice.ambiguity_flag ? <Badge size="small" variant="warning">歧义</Badge> : null}
                        {operation.slice.quality_flags.map((flag) => (
                          <Badge key={flag} size="small" variant="warning">{flag}</Badge>
                        ))}
                        {operation.slice.quality_flags.length === 0 && !operation.slice.ambiguity_flag ? "—" : null}
                      </div>
                    </Table.Cell>
                    <Table.Cell>
                      <span>PE {operation.signoff?.process_engineer ?? "—"}</span>
                      <span>QE {operation.signoff?.quality_engineer ?? "—"}</span>
                    </Table.Cell>
                    <Table.Cell>
                      <ReviewOperationActions operation={operation} signerReady={signerReady} />
                    </Table.Cell>
                  </Table.Row>
                ))}
              </Table.Body>
            </Table>
          </div>
        )}
      </section>
    </>
  );
}

function ReleasePanel({ job }: { job: JobDetail | null }) {
  const api = useWorkbenchStore((state) => state.api);
  const outcome = useWorkbenchStore((state) => state.lastRelease);
  const release = useAgentPipelineStore((state) => state.release);
  const [busy, setBusy] = useState(false);
  const [downloadError, setDownloadError] = useState("");
  const releasedOutcome =
    outcome?.status === "released" &&
    (!outcome.package.job_id || outcome.package.job_id === job?.job_id)
      ? outcome
      : null;

  async function runRelease() {
    setBusy(true);
    setDownloadError("");
    try {
      await release();
    } catch {
    } finally {
      setBusy(false);
    }
  }

  async function download() {
    if (!api || !releasedOutcome) return;
    const path = releasedOutcome.package.download_url ?? `/jobs/${encodeURIComponent(releasedOutcome.package.job_id)}/download`;
    try {
      const href = URL.createObjectURL(await api.fetchBlob(path));
      const link = document.createElement("a");
      link.href = href;
      link.download = releasedOutcome.package.xlsx_filename;
      link.click();
      window.setTimeout(() => URL.revokeObjectURL(href), 0);
    } catch (error) {
      setDownloadError(error instanceof Error ? error.message : String(error));
    }
  }

  return (
    <section className="card agent-card">
      <header className="card-head card-head-rule">
        <h2 className="card-title">人工放行</h2>
        {job ? <span className="text-muted mono">{job.job_id}</span> : null}
      </header>
      {job?.blockers.length ? (
        <div className="status-panel status-warning agent-blockers">
          <strong>放行阻塞项</strong>
          <ul>{job.blockers.map((blocker) => <li key={blocker}>{translateBlocker(blocker)}</li>)}</ul>
        </div>
      ) : null}
      {outcome?.status === "blocked" ? (
        <div className="status-panel status-danger agent-blockers">
          <strong>放行未通过</strong>
          <ul>{outcome.blockers.map((blocker) => <li key={blocker}>{translateBlocker(blocker)}</li>)}</ul>
        </div>
      ) : null}
      {downloadError ? <div className="status-panel status-danger agent-message" role="status">{downloadError}</div> : null}
      <div className="agent-release-actions">
        {releasedOutcome ? (
          <>
            <Badge variant="success" icon={<CircleCheck size={14} />}>已放行</Badge>
            <Button
              variant="outline"
              leadingIcon={<Download size={15} />}
              onClick={() => void download()}
            >
              下载 XLSX
            </Button>
          </>
        ) : (
          <Button
            loading={busy}
            disabled={!job || busy}
            trailingIcon={<FileCheck2 size={15} />}
            onClick={() => void runRelease()}
          >
            放行导出
          </Button>
        )}
      </div>
    </section>
  );
}

function ImportPanel() {
  const api = useWorkbenchStore((state) => state.api);
  const { ingestId, uploading, error, start, reset } = useAgentPipelineStore();
  const [productCode, setProductCode] = useState("");
  const [bomVersion, setBomVersion] = useState("");
  const [files, setFiles] = useState<Record<FileKey, File | null>>({ stp: null, routing: null, bom: null });
  const canStart = Boolean(api && productCode.trim() && bomVersion.trim() && files.stp && files.routing && files.bom);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!canStart || !files.stp || !files.routing || !files.bom) return;
    try {
      await start({
        product_code: productCode.trim(),
        bom_version: bomVersion.trim(),
        stp: files.stp,
        routing: files.routing,
        bom: files.bom,
      });
    } catch {
    }
  }

  return (
    <section className="card agent-card">
      <header className="card-head card-head-rule">
        <h2 className="card-title">导入作业</h2>
        {ingestId ? (
          <Button size="small" variant="text" leadingIcon={<RefreshCw size={14} />} onClick={() => reset()}>
            重新开始
          </Button>
        ) : null}
      </header>
      <form onSubmit={(event) => void submit(event)}>
        <div className="agent-import-fields">
          <Field label="产品编码" required>
            <Input
              size="small"
              value={productCode}
              disabled={Boolean(ingestId || uploading)}
              onChange={(event) => setProductCode(event.target.value)}
            />
          </Field>
          <Field label="BOM 版本" required>
            <Input
              size="small"
              value={bomVersion}
              disabled={Boolean(ingestId || uploading)}
              onChange={(event) => setBomVersion(event.target.value)}
            />
          </Field>
        </div>
        <div className="file-slots agent-file-slots">
          {FILE_SLOTS.map((slot) => (
            <FileSlot
              key={slot.key}
              slot={slot}
              file={files[slot.key]}
              disabled={Boolean(ingestId || uploading)}
              onPick={(file) => setFiles((previous) => ({ ...previous, [slot.key]: file }))}
            />
          ))}
        </div>
        {error ? <div className="status-panel status-danger agent-message" role="status">{error}</div> : null}
        {ingestId ? <IngestSummary /> : null}
        {!ingestId ? (
          <div className="agent-form-actions">
            <Button type="submit" loading={uploading} disabled={!canStart || uploading}>
              开始
            </Button>
          </div>
        ) : null}
      </form>
    </section>
  );
}

export function AgentView() {
  const pipeline = useAgentPipelineStore();
  const job = useWorkbenchStore((state) => state.job);
  const generationStreaming = useWorkbenchStore((state) => state.generationStreaming);
  const lastRelease = useWorkbenchStore((state) => state.lastRelease);
  const statuses = deriveStages({
    ingest: pipeline.ingest,
    uploading: pipeline.uploading,
    suggesting: pipeline.suggesting,
    suggestError: pipeline.suggestError,
    suggestions: pipeline.suggestions,
    confirming: pipeline.confirming,
    job,
    generationStreaming,
    lastRelease,
  });
  const active = currentStage(statuses);

  function renderPanel() {
    switch (active) {
      case "import":
        return <ImportPanel />;
      case "agent_parse":
        return <ParsePanel />;
      case "agent_assign":
      case "human_confirm":
        return <AssignmentPanel active={active} />;
      case "agent_generate":
        return <GenerationPanel job={job} />;
      case "human_review":
        return <ReviewPanel job={job} />;
      case "release":
        return <ReleasePanel job={job} />;
    }
  }

  return (
    <div className="page agent-page">
      <header className="page-head">
        <h1 className="page-title">Agent 驾驶舱</h1>
        {pipeline.ingestId || job ? (
          <Button variant="outline" disabled={pipeline.confirming} onClick={() => pipeline.reset()}>
            新建导入
          </Button>
        ) : null}
      </header>
      <div className="agent-layout">
        <aside className="card agent-rail">
          <List.Header className="agent-rail-heading">SOP Pipeline</List.Header>
          <StageRail active={active} statuses={statuses} />
        </aside>
        <div className="agent-workflow">
          {STAGE_ORDER.filter((stage) => statuses[stage].state === "done" && stage !== active).map((stage) => (
            <CompletedSummary key={stage} stage={stage} status={statuses[stage]} />
          ))}
          <div className="agent-current-stage">
            <div className="agent-current-heading">
              <OwnerChip stage={active} />
              <StageStatusBadge status={statuses[active]} />
            </div>
            {renderPanel()}
          </div>
        </div>
      </div>
    </div>
  );
}
