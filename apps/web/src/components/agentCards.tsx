import { Badge, Button, EmptyState, IconButton, Input, Select, Spinner, Table, TextArea } from "@raystack/apsara";
import { Bot, Check, CircleCheck, Download, Eye, FileCheck2, RefreshCw, Send, X } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router-dom";
import { GatePills, generationNote } from "./chat";
import { FILE_SLOTS, Field, type FileKey } from "./ingestForm";
import { opName, StarMark } from "./opStatus";
import type { JobDetail, StoredOperationState } from "../lib/api";
import { translateBlocker } from "../lib/messages";
import { useAgentPipelineStore } from "../store/agentPipeline";
import { useWorkbenchStore } from "../store/workbench";
import { FileUpload } from "./ui/file-upload";
import { NumberTicker } from "./ui/number-ticker";
import { ShimmerButton } from "./ui/shimmer-button";
import { Button as ShadcnButton } from "./ui/shadcn/button";

export interface AgentFileAttachment {
  id: string;
  file: File;
  slot: FileKey;
}

function generationVariant(operation: StoredOperationState): "neutral" | "accent" | "success" | "warning" | "danger" {
  switch (operation.generation?.state) {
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

function generationLabel(operation: StoredOperationState): string {
  return generationNote(operation) ?? "待生成";
}

export function ImportCard({
  attachments,
  productCode,
  bomVersion,
  uploading,
  error,
  onProductCodeChange,
  onBomVersionChange,
  onStart,
  onFiles,
  onSlotChange,
  onRemove,
}: {
  attachments: AgentFileAttachment[];
  productCode: string;
  bomVersion: string;
  uploading: boolean;
  error: string | null;
  onProductCodeChange: (value: string) => void;
  onBomVersionChange: (value: string) => void;
  onStart: () => void;
  onFiles: (files: File[]) => void;
  onSlotChange: (id: string, slot: FileKey) => void;
  onRemove: (id: string) => void;
}) {
  const filesBySlot = new Map(attachments.map((attachment) => [attachment.slot, attachment.file]));
  const canStart =
    Boolean(productCode.trim()) &&
    Boolean(bomVersion.trim()) &&
    FILE_SLOTS.every((slot) => filesBySlot.has(slot.key));

  return (
    <section className="agent-chat-card">
      <div className="agent-chat-card-head">
        <h2>准备导入</h2>
      </div>
      <FileUpload
        className="agent-chat-import-upload-zone"
        compact
        files={attachments.map((attachment) => attachment.file)}
        onChange={onFiles}
      >
        <span>拖放 STP、工艺路线与 BOM 文件，或点击选择</span>
      </FileUpload>
      <div className="agent-chat-import-fields">
        <Field label="产品编码" required>
          <Input
            size="small"
            value={productCode}
            disabled={uploading}
            onChange={(event) => onProductCodeChange(event.target.value)}
          />
        </Field>
        <Field label="BOM 版本" required>
          <Input
            size="small"
            value={bomVersion}
            disabled={uploading}
            onChange={(event) => onBomVersionChange(event.target.value)}
          />
        </Field>
      </div>
      <div className="agent-chat-import-slots">
        {FILE_SLOTS.map((slot) => {
          const attachment = attachments.find((file) => file.slot === slot.key);
          return (
            <div className="agent-chat-import-slot" key={slot.key}>
              <span className="agent-chat-import-slot-label">{slot.label}</span>
              {attachment ? (
                <>
                  <span className="agent-chat-file-name">{attachment.file.name}</span>
                  <Select value={attachment.slot} onValueChange={(value) => onSlotChange(attachment.id, value as FileKey)}>
                    <Select.Trigger size="small" aria-label={`${attachment.file.name} 所在槽位`}>
                      <Select.Value />
                    </Select.Trigger>
                    <Select.Content>
                      {FILE_SLOTS.map((option) => (
                        <Select.Item key={option.key} value={option.key}>{option.label}</Select.Item>
                      ))}
                    </Select.Content>
                  </Select>
                  <IconButton size={2} aria-label={`移除 ${attachment.file.name}`} onClick={() => onRemove(attachment.id)}>
                    <X size={14} aria-hidden="true" />
                  </IconButton>
                </>
              ) : (
                <span className="text-muted">待添加</span>
              )}
            </div>
          );
        })}
      </div>
      {error ? <p className="agent-chat-card-error" role="status">{error}</p> : null}
      <div className="agent-chat-card-actions">
        <ShimmerButton type="button" disabled={!canStart || uploading} onClick={onStart}>
          {uploading ? <Spinner size={1} aria-label="正在导入" /> : null}开始
        </ShimmerButton>
      </div>
    </section>
  );
}

function AssignmentDecisions({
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
    <div className="agent-chat-decision">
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

export function AssignCard({
  jobId,
  isConfirmStage,
  onJobIdChange,
  onConfirm,
}: {
  jobId: string;
  isConfirmStage: boolean;
  onJobIdChange: (value: string) => void;
  onConfirm: (jobId: string) => void;
}) {
  const ingest = useAgentPipelineStore((state) => state.ingest);
  const suggestions = useAgentPipelineStore((state) => state.suggestions);
  const suggesting = useAgentPipelineStore((state) => state.suggesting);
  const suggestError = useAgentPipelineStore((state) => state.suggestError);
  const confirming = useAgentPipelineStore((state) => state.confirming);
  const error = useAgentPipelineStore((state) => state.error);
  const suggest = useAgentPipelineStore((state) => state.suggest);
  const decideAll = useAgentPipelineStore((state) => state.decideAll);
  const modelState = ingest?.stages.model.state;
  const hasPending = suggestions?.some((suggestion) => suggestion.decision === "pending") ?? false;
  const canConfirm =
    isConfirmStage &&
    suggestions !== null &&
    !hasPending &&
    Boolean(jobId.trim()) &&
    modelState !== "running" &&
    !confirming;

  return (
    <section className="agent-chat-card">
      <div className="agent-chat-card-head">
        <h2>物料分配与确认</h2>
        <div className="agent-chat-card-badges">
          {modelState ? (
            <Badge
              size="small"
              variant={modelState === "done" ? "success" : modelState === "error" ? "danger" : "accent"}
              icon={modelState === "running" ? <Spinner size={1} aria-label="进行中" /> : undefined}
            >
              3D 模型 {modelState === "done" ? "完成" : modelState === "error" ? "失败" : "处理中"}
            </Badge>
          ) : null}
          {suggestions ? <Badge size="small" variant="neutral"><NumberTicker value={suggestions.length} /> 项建议</Badge> : null}
        </div>
      </div>
      {suggestError ? (
        <div className="agent-chat-card-error" role="status">
          <span>{suggestError}</span>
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
        </div>
      ) : null}
      {error ? <p className="agent-chat-card-error" role="status">{error}</p> : null}
      {suggestions === null ? (
        <EmptyState
          icon={suggesting ? <Spinner size={3} aria-label="物料匹配中" /> : <Bot size={22} />}
          heading={suggesting ? "Agent 正在匹配物料" : "等待物料建议"}
        />
      ) : suggestions.length === 0 ? (
        <EmptyState icon={<CircleCheck size={22} />} heading="没有待确认的物料建议" />
      ) : (
        <>
          <div className="agent-chat-card-actions agent-chat-bulk-actions">
            <Button size="small" variant="outline" color="success" onClick={() => decideAll("accepted")}>
              全部采纳
            </Button>
            <Button size="small" variant="outline" color="danger" onClick={() => decideAll("rejected")}>
              全部拒绝
            </Button>
          </div>
          <div className="agent-chat-table-scroll">
            <Table className="agent-chat-table" aria-label="物料建议">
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
                      <AssignmentDecisions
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
      <form
        className="agent-chat-confirm"
        onSubmit={(event) => {
          event.preventDefault();
          if (canConfirm) onConfirm(jobId.trim());
        }}
      >
        <Field label="作业号" required>
          <Input size="small" value={jobId} onChange={(event) => onJobIdChange(event.target.value)} />
        </Field>
        <ShimmerButton type="submit" disabled={!canConfirm || confirming}>
          {confirming ? <Spinner size={1} aria-label="确认中" /> : <FileCheck2 size={15} />}确认并生成
        </ShimmerButton>
      </form>
    </section>
  );
}

export function ReviewSigners({
  signedCount,
  operationCount,
  signedCriticalCount,
  criticalCount,
}: {
  signedCount: number;
  operationCount: number;
  signedCriticalCount: number;
  criticalCount: number;
}) {
  const signer = useAgentPipelineStore((state) => state.signer);
  const setSigner = useAgentPipelineStore((state) => state.setSigner);
  const progress = operationCount === 0 ? 0 : (signedCount / operationCount) * 100;
  return (
    <section className="agent-chat-card agent-chat-signers">
      <div className="agent-chat-signers-header">
        <h2>签署身份</h2>
        <p className="agent-chat-review-progress">
          已签署 {signedCount}/{operationCount}（★ {signedCriticalCount}/{criticalCount}）
        </p>
      </div>
      <div
        className="agent-chat-review-progress-track"
        role="progressbar"
        aria-label="签署进度"
        aria-valuemin={0}
        aria-valuemax={operationCount || 1}
        aria-valuenow={signedCount}
      >
        <span style={{ width: `${progress}%` }} />
      </div>
      <div className="agent-chat-signer-fields">
        <label className="agent-chat-signer-row">
          <span>PE 工艺工程师</span>
          <Input
            size="small"
            value={signer.pe}
            onChange={(event) => setSigner(event.target.value, signer.qe)}
          />
        </label>
        <label className="agent-chat-signer-row">
          <span>QE 质量工程师</span>
          <Input
            size="small"
            value={signer.qe}
            onChange={(event) => setSigner(signer.pe, event.target.value)}
          />
        </label>
      </div>
    </section>
  );
}

export function ReviewBoard({
  operations,
  onSign,
  onView,
}: {
  operations: StoredOperationState[];
  onSign: (opCode: string) => void;
  onView: (opCode: string) => void;
}) {
  const signer = useAgentPipelineStore((state) => state.signer);
  const signed = (operation: StoredOperationState) =>
    Boolean(operation.signoff?.process_engineer && operation.signoff.quality_engineer);
  const signedCount = operations.filter(signed).length;
  const critical = operations.filter((operation) => operation.slice.is_critical_star);
  const signedCriticalCount = critical.filter(signed).length;
  const needsAction = operations
    .filter((operation) => !signed(operation))
    .sort((left, right) => Number(right.slice.is_critical_star) - Number(left.slice.is_critical_star));
  const signerReady = Boolean(signer.pe.trim() && signer.qe.trim());

  return (
    <section className="agent-chat-card agent-chat-review-board">
      <ReviewSigners
        signedCount={signedCount}
        operationCount={operations.length}
        signedCriticalCount={signedCriticalCount}
        criticalCount={critical.length}
      />
      {needsAction.length === 0 ? (
        <p className="agent-chat-card-note">所有工序均已签署。</p>
      ) : (
        <ul className="agent-chat-review-board-list">
          {needsAction.map((operation) => {
            const failed = operation.generation?.state === "failed";
            return (
              <li key={operation.slice.op_code}>
                <div className="agent-chat-review-board-op">
                  <span className="mono">{operation.slice.op_code}</span>
                  {operation.slice.is_critical_star ? <StarMark /> : null}
                  <span>{operation.op_name ?? opName(operation.slice)}</span>
                  {failed ? <span className="text-muted">生成失败</span> : null}
                </div>
                <div className="agent-chat-review-board-actions">
                  {!failed ? (
                    <ShadcnButton
                      type="button"
                      size="sm"
                      variant="outline"
                      disabled={!signerReady}
                      onClick={() => onSign(operation.slice.op_code)}
                    >
                      签署
                    </ShadcnButton>
                  ) : null}
                  <ShadcnButton
                    type="button"
                    size="sm"
                    variant="ghost"
                    onClick={() => onView(operation.slice.op_code)}
                  >
                    <Eye size={14} aria-hidden="true" />
                    查看
                  </ShadcnButton>
                </div>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

export function ReviewCard({
  operation,
  onSign,
}: {
  operation: StoredOperationState;
  onSign?: (clearReason?: string) => void | Promise<void>;
}) {
  const signer = useAgentPipelineStore((state) => state.signer);
  const approve = useAgentPipelineStore((state) => state.approve);
  const revise = useAgentPipelineStore((state) => state.revise);
  const adopt = useAgentPipelineStore((state) => state.adopt);
  const chatStream = useWorkbenchStore((state) => state.chatStream);
  const generate = useWorkbenchStore((state) => state.generate);
  const [clearReason, setClearReason] = useState("");
  const [feedback, setFeedback] = useState("");
  const [busyAction, setBusyAction] = useState<"approve" | "revise" | "adopt" | "generate" | null>(null);
  const generationFailed = operation.generation?.state === "failed";
  const latestProposalMessage = operation.chat
    .filter((message) => message.role === "assistant" && message.proposal !== undefined)
    .at(-1);
  const latestAssistantText = operation.chat
    .filter((message) => message.role === "assistant")
    .at(-1)?.text;
  const latestProposal = latestProposalMessage?.proposal;
  const hasProposal = latestProposal !== undefined && latestProposal !== operation.candidate.instructions_text;
  const streamText = chatStream?.opCode === operation.slice.op_code ? chatStream.text : latestAssistantText;
  const signerReady = Boolean(signer.pe.trim() && signer.qe.trim());

  async function regenerate() {
    setBusyAction("generate");
    try {
      await generate();
    } catch {
    } finally {
      setBusyAction(null);
    }
  }

  async function run(action: "approve" | "revise" | "adopt") {
    setBusyAction(action);
    try {
      if (action === "approve") {
        if (onSign) await onSign();
        else await approve(operation.slice.op_code, clearReason);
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
    <section className="agent-chat-card agent-chat-review-card">
      <div className="agent-chat-card-head">
        <div className="agent-chat-op-heading">
          <strong className="mono">{operation.slice.op_code}</strong>
          {operation.slice.is_critical_star ? <StarMark /> : null}
          <span>{operation.op_name ?? opName(operation.slice)}</span>
        </div>
        <Badge size="small" variant={generationVariant(operation)}>{generationLabel(operation)}</Badge>
      </div>
      <div className="agent-chat-review-meta">
        {!generationFailed ? (
          <div className="agent-chat-review-section">
            <span className="agent-chat-section-label">门禁</span>
            <GatePills scorecard={operation.scorecard} />
          </div>
        ) : null}
        <div className="agent-chat-review-section">
          <span className="agent-chat-section-label">质量标记</span>
          <div className="agent-chat-flags">
            {operation.slice.ambiguity_flag ? <Badge size="small" variant="warning">歧义</Badge> : null}
            {operation.slice.quality_flags.map((flag) => (
              <Badge key={flag} size="small" variant="warning">{flag}</Badge>
            ))}
            {operation.slice.quality_flags.length === 0 && !operation.slice.ambiguity_flag ? "—" : null}
          </div>
        </div>
        <div className="agent-chat-signoff-list">
          <span>PE 工艺工程师：{operation.signoff?.process_engineer ?? "—"}</span>
          <span>QE 质量工程师：{operation.signoff?.quality_engineer ?? "—"}</span>
        </div>
      </div>
      {generationFailed ? (
        <div className="agent-chat-review-actions" role="alert">
          <p className="agent-chat-card-error">
            生成失败：{operation.generation?.error ?? "未知错误"}
          </p>
          <Button
            size="small"
            variant="outline"
            color="neutral"
            leadingIcon={<RefreshCw size={14} />}
            loading={busyAction === "generate"}
            onClick={() => void regenerate()}
          >
            重新生成
          </Button>
        </div>
      ) : null}
      {hasProposal && !generationFailed ? (
        <div className="agent-chat-proposal">
          <TextArea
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
        </div>
      ) : null}
      {streamText ? <div className="agent-chat-stream" role="status">{streamText}</div> : null}
      <div className="agent-chat-review-actions">
        {!generationFailed && operation.slice.quality_flags.length > 0 ? (
          <Field label="清除原因">
            <Input
              size="small"
              value={clearReason}
              onChange={(event) => setClearReason(event.target.value)}
            />
          </Field>
        ) : null}
        {!generationFailed ? (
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
        ) : null}
        <div className="agent-chat-revise">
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
    </section>
  );
}

export function ReleaseCard({
  job,
  canRelease,
  isHumanReview,
}: {
  job: JobDetail | null;
  canRelease: boolean;
  isHumanReview: boolean;
}) {
  const api = useWorkbenchStore((state) => state.api);
  const outcome = useWorkbenchStore((state) => state.lastRelease);
  const release = useAgentPipelineStore((state) => state.release);
  const [busy, setBusy] = useState(false);
  const [downloadError, setDownloadError] = useState("");
  const qtyDiscrepancies = job?.qty_discrepancies ?? [];
  const unsignedCount =
    job?.operations.filter(
      (operation) => !operation.signoff?.process_engineer || !operation.signoff.quality_engineer,
    ).length ?? 0;
  const releasedOutcome =
    outcome?.status === "released" &&
    (!outcome.package.job_id || outcome.package.job_id === job?.job_id)
      ? outcome
      : null;
  const blockers =
    outcome?.status === "blocked"
      ? outcome.blockers
      : releasedOutcome && canRelease
        ? []
        : job?.blockers ?? [];

  async function runRelease() {
    setBusy(true);
    setDownloadError("");
    try {
      await release();
    } catch (error) {
      setDownloadError(error instanceof Error ? error.message : String(error));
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
    <section className="agent-chat-card">
      <div className="agent-chat-card-head">
        <h2>人工放行</h2>
        {job ? <span className="mono text-muted">{job.job_id}</span> : null}
      </div>
      {blockers.length > 0 ? (
        <div className="agent-chat-blockers">
          <div>
            <strong>{outcome?.status === "blocked" ? "放行未通过" : "放行阻塞项"}</strong>
            <Badge size="small" variant="danger"><NumberTicker value={blockers.length} /></Badge>
          </div>
          <ul>{blockers.map((blocker) => <li key={blocker}>{translateBlocker(blocker)}</li>)}</ul>
        </div>
      ) : null}
      {qtyDiscrepancies.length > 0 ? (
        <details className="agent-chat-qty-discrepancies">
          <summary>工艺用量与 BOM 不一致（{qtyDiscrepancies.length} 项）</summary>
          <ul>
            {qtyDiscrepancies.map((item) => (
              <li key={item.part_code}>
                {item.part_code} · BOM {item.bom_qty} · 工艺用量 {item.allocated_qty} · 工序 {item.op_codes.join("、")}
              </li>
            ))}
          </ul>
        </details>
      ) : null}
      {isHumanReview && job && job.blockers.length === 0 && unsignedCount > 0 ? (
        <p className="agent-chat-card-note">还有 {unsignedCount} 道工序未签署</p>
      ) : null}
      {downloadError ? <p className="agent-chat-card-error" role="status">{downloadError}</p> : null}
      <div className="agent-chat-card-actions">
        {releasedOutcome ? (
          <>
            <Badge variant="success" icon={<CircleCheck size={14} />}>{canRelease ? "已放行" : "上次已放行"}</Badge>
            <Button
              variant="outline"
              leadingIcon={<Download size={15} />}
              onClick={() => void download()}
            >
              下载 XLSX
            </Button>
          </>
        ) : (
          <ShimmerButton disabled={!canRelease || !job || busy} onClick={() => void runRelease()}>
            {busy ? <Spinner size={1} aria-label="放行中" /> : <FileCheck2 size={15} />}放行导出
          </ShimmerButton>
        )}
      </div>
    </section>
  );
}
