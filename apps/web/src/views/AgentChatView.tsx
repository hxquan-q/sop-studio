import { useEffect, useMemo, useRef, useState, type DragEvent, type KeyboardEvent, type ReactNode } from "react";
import {
  Check,
  ChevronLeft,
  ChevronRight,
  LoaderCircle,
  Paperclip,
  Send,
  X,
} from "lucide-react";
import { useStickToBottomContext } from "use-stick-to-bottom";
import type { AgentProposal, IngestUpload, JobDetail, StoredOperationState } from "../lib/api";
import type { AgentRunPart, AgentRunTurn } from "../lib/agentRun";
import { agentWelcomeText } from "../lib/agentWelcome";
import { isExplicitCommand, parseCommand } from "../lib/agentCommands";
import { detectComposerTrigger, type ComposerTrigger } from "../lib/composerTrigger";
import { deriveStageSuggestions, type StageSuggestion } from "../lib/agentSuggestions";
import { classifySlot } from "../lib/agentFileSlots";
import { hasInstructionStepMarkers, splitInstructionSteps } from "../lib/instructionSteps";
import {
  currentStage,
  deriveStages,
  hasReleasedPackage,
  mergeAcceptedAssignments,
  STAGE_LABEL,
  STAGE_ORDER,
  STAGE_OWNER,
  type StageId,
  type StageStatus,
} from "../lib/agentPipeline";
import { buildTimeline, canReleaseAtStage, type TimelineItem } from "../lib/agentTimeline";
import type { FileKey } from "../components/ingestForm";
import {
  type AgentFileAttachment,
  AssignCard,
  ImportCard,
  ReleaseCard,
  ReviewBoard,
  ReviewCard,
} from "../components/agentCards";
import { StarMark, opName } from "../components/opStatus";
import {
  Artifact,
  ArtifactContent,
  ArtifactHeader,
  ArtifactTitle,
} from "../components/ai-elements/artifact";
import {
  ChainOfThought,
  ChainOfThoughtContent,
  ChainOfThoughtHeader,
  ChainOfThoughtStep,
} from "../components/ai-elements/chain-of-thought";
import {
  Conversation,
  ConversationContent,
  ConversationScrollButton,
} from "../components/ai-elements/conversation";
import { Message, MessageContent, MessageResponse } from "../components/ai-elements/message";
import { Shimmer } from "../components/ai-elements/shimmer";
import { AgentRunParts } from "../components/agent-run-parts";
import { Confirmation } from "../components/ai-elements/confirmation";
import { StationViewCallouts } from "../components/station-view-callouts";
import { Suggestion, Suggestions } from "../components/ai-elements/suggestion";
import { Task, TaskContent, TaskTrigger } from "../components/ai-elements/task";
import { Tool, ToolContent, ToolHeader, ToolOutput, type ToolState } from "../components/ai-elements/tool";
import { Badge } from "../components/ui/shadcn/badge";
import { Button } from "../components/ui/shadcn/button";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandItem,
  CommandList,
} from "../components/ui/shadcn/command";
import {
  Popover,
  PopoverAnchor,
  PopoverContent,
} from "../components/ui/shadcn/popover";
import { ScrollArea } from "../components/ui/shadcn/scroll-area";
import {
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
} from "../components/ui/shadcn/tabs";
import { useAgentPipelineStore } from "../store/agentPipeline";
import { useWorkbenchStore } from "../store/workbench";

const STAGE_STATE_LABEL: Record<StageStatus["state"], string> = {
  pending: "待开始",
  running: "进行中",
  awaiting_human: "待人工",
  done: "完成",
  failed: "失败",
};

const STAGE_SHORT_LABEL: Record<StageId, string> = {
  import: "导入",
  agent_parse: "解析",
  agent_assign: "匹配",
  human_confirm: "确认",
  agent_generate: "生成",
  human_review: "验收",
  release: "放行",
};

const COMMAND_OPTIONS = [
  "全部采纳",
  "全部拒绝",
  "确认",
  "签署",
  "采纳",
  "修订",
  "放行",
  "新建会话",
];

let attachmentSequence = 0;

function baseName(file: File): string {
  return file.name.replace(/\.[^.]+$/, "");
}

function signed(operation: StoredOperationState): boolean {
  return Boolean(operation.signoff?.process_engineer && operation.signoff.quality_engineer);
}

function operationNeedsAction(operation: StoredOperationState): boolean {
  return operation.generation?.state === "failed" || !signed(operation) || !operation.scorecard.allPassed;
}

function firstOperationNeedingAction(job: JobDetail | null): StoredOperationState | undefined {
  return job?.operations.find(operationNeedsAction) ?? job?.operations[0];
}

function distinctPartCount(job: JobDetail | null): number {
  return new Set(job?.operations.flatMap((operation) => operation.slice.active_parts.map((part) => part.part_code)) ?? []).size;
}

function generationLabel(operation: StoredOperationState): string {
  switch (operation.generation?.state) {
    case "queued": return "排队中";
    case "running": return "生成中";
    case "done": return "完成";
    case "failed": return "失败";
    case "skipped": return "已跳过";
    default: return "待生成";
  }
}

function StageStepper({
  active,
  statuses,
}: {
  active: StageId;
  statuses: Record<StageId, StageStatus>;
}) {
  return (
    <ol className="agent-stage-stepper" aria-label="SOP 流程">
      {STAGE_ORDER.map((stage, index) => {
        const status = statuses[stage];
        return (
          <li
            className="agent-stage"
            data-current={stage === active || undefined}
            data-state={status.state}
            aria-current={stage === active ? "step" : undefined}
            aria-label={`${STAGE_LABEL[stage]}：${STAGE_STATE_LABEL[status.state]}`}
            key={stage}
          >
            <span className="agent-stage-icon" aria-hidden="true">
              {status.state === "done" ? <Check size={13} aria-hidden="true" /> :
                status.state === "failed" ? <X size={13} aria-hidden="true" /> :
                  status.state === "running" ? <LoaderCircle size={13} aria-hidden="true" /> : index + 1}
            </span>
            <span className="agent-stage-name">{STAGE_SHORT_LABEL[stage]}</span>
            {stage === active ? (
              <span className="agent-stage-owner">{STAGE_OWNER[stage] === "agent" ? "Agent" : "人工"}</span>
            ) : null}
            {index < STAGE_ORDER.length - 1 ? <span className="agent-stage-connector" aria-hidden="true" /> : null}
          </li>
        );
      })}
    </ol>
  );
}

function ScrollToLatest({ jobId }: { jobId: string | null }) {
  const { scrollToBottom } = useStickToBottomContext();
  useEffect(() => {
    if (!jobId) return;
    const frame = requestAnimationFrame(() => scrollToBottom());
    return () => cancelAnimationFrame(frame);
  }, [jobId, scrollToBottom]);
  return null;
}

function InstructionText({ text }: { text: string }) {
  const steps = splitInstructionSteps(text);
  const lines = text.trim().split(/\r?\n/u).map((line) => line.trim()).filter(Boolean);
  if (hasInstructionStepMarkers(text) || lines.length > 1) {
    const items = hasInstructionStepMarkers(text) ? steps : lines;
    return (
      <ol className="agent-instructions-list">
        {items.map((step, index) => <li key={`${index}-${step}`}>{step}</li>)}
      </ol>
    );
  }
  return <MessageResponse>{text || "暂无作业指导内容。"}</MessageResponse>;
}

function ParseTool({
  ingest,
  ingestId,
  uploading,
  job,
  pipelineError,
}: {
  ingest: ReturnType<typeof useAgentPipelineStore.getState>["ingest"];
  ingestId: string | null;
  uploading: boolean;
  job: JobDetail | null;
  pipelineError: string | null;
}) {
  const parseRunning =
    uploading ||
    (ingestId !== null && ingest === null) ||
    ingest?.stages.bom.state === "running" ||
    ingest?.stages.routing.state === "running" ||
    ingest?.stages.model.state === "running";
  const errors = [
    ingest?.stages.bom.state === "error" ? ingest.stages.bom.error ?? "BOM 解析失败" : null,
    ingest?.stages.routing.state === "error" ? ingest.stages.routing.error ?? "工艺路线解析失败" : null,
    ingest?.stages.model.state === "error" ? ingest.stages.model.error ?? "3D 模型解析失败" : null,
    pipelineError,
  ].filter((error): error is string => Boolean(error));
  const state: ToolState = parseRunning ? "running" : errors.length > 0 ? "failed" : ingest || job ? "done" : "pending";
  const modelState = ingest
    ? ingest.stages.model.state === "done" ? "完成" : ingest.stages.model.state === "error" ? "失败" : ingest.stages.model.state === "running" ? "处理中" : "待解析"
    : job ? job.has_backdrop ? "已就绪" : "无模型预览" : "待解析";
  const bomCount = ingest?.bom_rows.length ?? distinctPartCount(job);
  const routingCount = ingest?.routing_steps.length ?? job?.operations.length ?? 0;

  return (
    <Tool state={state} defaultOpen>
      <ToolHeader title="解析 STP / BOM / 工艺路线" state={state} />
      <ToolContent>
        <ToolOutput>
          <div className="agent-parse-row"><span>BOM 行</span><strong>{ingest ? `${bomCount} 行` : job ? `${bomCount} 种物料` : "等待解析"}</strong></div>
          <div className="agent-parse-row"><span>路由工序</span><strong>{routingCount} 道</strong></div>
          <div className="agent-parse-row"><span>3D 模型</span><strong>{modelState}</strong></div>
          {errors.length > 0 ? (
            <ul className="agent-parse-errors" role="alert">
              {errors.map((error) => <li key={error}>{error}</li>)}
            </ul>
          ) : null}
        </ToolOutput>
      </ToolContent>
    </Tool>
  );
}

function proposalApprovalPart(
  proposal: AgentProposal,
  renderStatus?: "rendering" | "failed",
  error?: string,
): Extract<AgentRunPart, { kind: "approval" }> {
  return {
    kind: "approval",
    id: proposal.id,
    action: proposal.action,
    op_code: proposal.op_code,
    summary: proposal.summary,
    payload: proposal.payload,
    state: proposal.state,
    render_status: renderStatus,
    error,
  };
}

function highlightRenderStateForJob(job: JobDetail | null) {
  const renderState = new Map<string, { renderStatus: "rendering" | "failed"; error?: string }>();
  if (!job) return renderState;
  for (const proposal of job.agent_proposals ?? []) {
    if (proposal.action !== "highlight_parts" || proposal.state !== "accepted") continue;
    const operation = job.operations.find((item) => item.slice.op_code === proposal.op_code);
    const currentParts = operation?.highlight_parts ?? [];
    const proposalParts = proposal.payload.parts;
    if (!currentParts.length || !Array.isArray(proposalParts)) continue;
    const proposalPartCodes = proposalParts.flatMap((part) =>
      typeof part === "object" && part !== null && "part_code" in part && typeof part.part_code === "string"
        ? [part.part_code]
        : [],
    );
    const currentPartCodes = new Set(currentParts.map((part) => part.part_code));
    if (
      proposalPartCodes.length !== proposalParts.length ||
      currentPartCodes.size !== currentParts.length ||
      proposalPartCodes.length !== currentParts.length ||
      !proposalPartCodes.every((partCode) => currentPartCodes.has(partCode))
    ) continue;
    const status = job.view_render_status?.[proposal.op_code];
    if (status?.status === "rendering") renderState.set(proposal.id, { renderStatus: "rendering" });
    if (status?.status === "failed") {
      renderState.set(proposal.id, { renderStatus: "failed", error: status.error });
    }
  }
  return renderState;
}

function agentTurnWithHighlightRenderState(
  turn: AgentRunTurn,
  renderState: ReturnType<typeof highlightRenderStateForJob>,
): AgentRunTurn {
  return {
    ...turn,
    parts: turn.parts.map((part) => {
      if (part.kind !== "approval" || part.action !== "highlight_parts" || part.state !== "accepted") return part;
      const status = renderState.get(part.id);
      return { ...part, render_status: status?.renderStatus, error: status?.error };
    }),
  };
}

export function AssignmentTask({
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
  const suggestions = useAgentPipelineStore((state) => state.suggestions);
  const ingest = useAgentPipelineStore((state) => state.ingest);
  const job = useWorkbenchStore((state) => state.job);
  const suggesting = useAgentPipelineStore((state) => state.suggesting);
  const highlightProgress = useAgentPipelineStore((state) => state.highlightSuggestionsProgress[job?.job_id ?? ""]);
  const pending = suggestions?.filter((suggestion) => suggestion.decision === "pending").length ?? 0;
  const accepted = suggestions?.filter((suggestion) => suggestion.decision === "accepted").length ?? 0;
  const highlightLoading = useAgentPipelineStore((state) => state.highlightSuggestionsLoading[job?.job_id ?? ""] ?? false);
  const highlightError = useAgentPipelineStore((state) => state.highlightSuggestionsError[job?.job_id ?? ""]);
  const [selectedHighlightOps, setSelectedHighlightOps] = useState<string[]>([]);
  const highlightProposals = job?.agent_proposals?.filter(
    (proposal) => proposal.action === "highlight_parts",
  ) ?? [];
  const highlightRenderState = highlightRenderStateForJob(job);
  const highlightOperations = job
    ? job.operations
      .filter((operation) => operation.slice.active_parts.length === 0)
      .map((operation) => ({ op_code: operation.slice.op_code, op_name: operation.op_name ?? operation.slice.sheet_name }))
    : ingest
      ? mergeAcceptedAssignments(ingest.routing_steps, suggestions ?? [])
        .filter((step) => step.materials.length === 0)
        .map((step) => ({ op_code: step.op_code, op_name: step.op_name }))
      : [];

  useEffect(() => {
    setSelectedHighlightOps([]);
  }, [jobId, ingest?.ingest_id]);

  return (
    <Task defaultOpen>
      <TaskTrigger>
        <span>物料分配</span>
        <span className="agent-task-summary">
          {suggestions === null ? suggesting ? "正在生成建议" : "等待建议" : `${suggestions.length} 项建议 · 已采纳 ${accepted} · 待处理 ${pending}`}
        </span>
      </TaskTrigger>
      <TaskContent>
        <AssignCard
          jobId={jobId}
          isConfirmStage={isConfirmStage}
          onJobIdChange={onJobIdChange}
          onConfirm={onConfirm}
        />
        {(isConfirmStage || job) ? (
          <section className="agent-chat-card agent-highlight-suggestions">
            <div className="agent-chat-card-head">
              <h2>无物料工位高亮建议</h2>
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={!job || highlightLoading || selectedHighlightOps.length === 0}
                onClick={() => {
                  if (job) void useAgentPipelineStore.getState()
                    .suggestHighlights(job.job_id, selectedHighlightOps)
                    .catch(() => {});
                }}
              >
                {highlightLoading
                  ? highlightProgress?.state === "running"
                    ? `正在生成 ${highlightProgress.op_code}（${highlightProgress.index}/${highlightProgress.total}）`
                    : "正在生成建议"
                  : highlightError ? "重试" : "生成高亮建议"}
              </Button>
            </div>
            <div className="agent-highlight-op-list">
              {highlightOperations.map((operation) => (
                <label className="agent-highlight-op-option" key={operation.op_code}>
                  <input
                    type="checkbox"
                    checked={selectedHighlightOps.includes(operation.op_code)}
                    disabled={highlightLoading}
                    onChange={(event) => setSelectedHighlightOps((current) =>
                      event.target.checked
                        ? [...current, operation.op_code]
                        : current.filter((code) => code !== operation.op_code),
                    )}
                  />
                  <span><strong>{operation.op_code}</strong> {operation.op_name}</span>
                </label>
              ))}
            </div>
            {highlightOperations.length === 0 ? <p className="agent-empty-note">暂无无物料工序。</p> : null}
            {!job ? <p className="agent-empty-note">先完成物料确认，再为勾选的工序生成建议；不影响物料确认。</p> : null}
            {highlightError ? <p className="agent-chat-card-error" role="alert">{highlightError}</p> : null}
            {highlightProposals.map((proposal) => (
              <Confirmation
                key={proposal.id}
                part={proposalApprovalPart(
                  proposal,
                  highlightRenderState.get(proposal.id)?.renderStatus,
                  highlightRenderState.get(proposal.id)?.error,
                )}
                onAccept={() => useAgentPipelineStore.getState().acceptAgentProposal(job!.job_id, proposal.id)
                  .catch((error) => useAgentPipelineStore.getState().reply(error instanceof Error ? error.message : String(error)))}
                onReject={() => useAgentPipelineStore.getState().rejectAgentProposal(job!.job_id, proposal.id)
                  .catch((error) => useAgentPipelineStore.getState().reply(error instanceof Error ? error.message : String(error)))}
              />
            ))}
            {job && highlightProposals.length === 0 && !highlightLoading && !highlightError ? (
              <p className="agent-empty-note">暂无待审批的高亮建议。</p>
            ) : null}
          </section>
        ) : null}
      </TaskContent>
    </Task>
  );
}

function GenerationBatch({
  job,
  drafts,
  generationStreaming,
  selectedOpCode,
  onSelect,
  onRegenerate,
}: {
  job: JobDetail;
  drafts: Record<string, string>;
  generationStreaming: boolean;
  selectedOpCode: string | null;
  onSelect: (opCode: string) => void;
  onRegenerate: () => void;
}) {
  const done = job.operations.filter((operation) => operation.generation?.state === "done").length;
  const allDone = job.operations.length > 0 && done === job.operations.length;
  const operations = [...job.operations].sort(
    (left, right) =>
      Number(left.generation?.state === "done") - Number(right.generation?.state === "done"),
  );
  return (
    <ChainOfThought defaultOpen={!allDone}>
      <ChainOfThoughtHeader>逐工序生成 · {done}/{job.operations.length} 完成</ChainOfThoughtHeader>
      <ChainOfThoughtContent>
        {operations.map((operation) => {
          const opCode = operation.slice.op_code;
          const state = operation.generation?.state;
          const running = state === "queued" || state === "running" || (generationStreaming && Boolean(drafts[opCode]));
          return (
            <ChainOfThoughtStep
              key={opCode}
              status={running ? "active" : state === "done" ? "complete" : "pending"}
              label={
                <button
                  className="agent-op-select"
                  type="button"
                  aria-pressed={selectedOpCode === opCode}
                  onClick={() => onSelect(opCode)}
                >
                  <span className="mono">{opCode}</span>
                  {operation.slice.is_critical_star ? <StarMark /> : null}
                  <span>{operation.op_name ?? opName(operation.slice)}</span>
                  <Badge variant={state === "done" ? "secondary" : state === "failed" ? "destructive" : "outline"}>
                    {generationLabel(operation)}
                  </Badge>
                </button>
              }
            >
              {running ? (
                <Shimmer className="agent-running-label">{drafts[opCode] ? "Agent 正在生成作业内容…" : "排队等待生成…"}</Shimmer>
              ) : state === "failed" ? (
                <div className="agent-generation-error" role="alert">
                  <p>{operation.generation?.error ?? "生成失败"}</p>
                  <Button type="button" size="sm" variant="outline" onClick={onRegenerate}>重新生成</Button>
                </div>
              ) : null}
            </ChainOfThoughtStep>
          );
        })}
      </ChainOfThoughtContent>
    </ChainOfThought>
  );
}

function OperationTable({
  job,
  ingest: activeIngest,
  onSelect,
}: {
  job: JobDetail | null;
  ingest: ReturnType<typeof useAgentPipelineStore.getState>["ingest"];
  onSelect: (opCode: string) => void;
}) {
  if (!job) {
    const steps = activeIngest?.routing_steps ?? [];
    return steps.length === 0 ? <p className="agent-empty-note">等待工艺路线解析。</p> : (
      <div className="agent-artifact-table-wrap">
        <table className="agent-artifact-table">
          <thead><tr><th>工序</th><th>名称</th><th>工艺用量</th></tr></thead>
          <tbody>{steps.map((step) => (
            <tr key={step.op_code}>
              <td className="mono">{step.op_code}</td>
              <td>{step.op_name}</td>
              <td>{step.materials.length}</td>
            </tr>
          ))}</tbody>
        </table>
      </div>
    );
  }

  return (
    <div className="agent-artifact-table-wrap">
      <table className="agent-artifact-table">
        <thead><tr><th>工序</th><th>生成</th><th>门禁</th><th>签署</th></tr></thead>
        <tbody>
          {job.operations.map((operation) => {
            const opCode = operation.slice.op_code;
            const passedGates = Object.values(operation.scorecard.gates).filter((gate) => gate.passed).length;
            return (
              <tr key={opCode}>
                <td>
                  <button className="agent-op-row-button" type="button" onClick={() => onSelect(opCode)}>
                    <span className="mono">{opCode}</span>
                    {operation.slice.is_critical_star ? <StarMark /> : null}
                    <span>{operation.op_name ?? opName(operation.slice)}</span>
                  </button>
                </td>
                <td>{generationLabel(operation)}</td>
                <td>{passedGates}/4</td>
                <td>{signed(operation) ? "已签署" : "待签署"}</td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

function materialRows(job: JobDetail | null) {
  const rows = new Map<string, { code: string; name: string; qty: number; unit: string; opCodes: string[] }>();
  for (const operation of job?.operations ?? []) {
    for (const part of operation.slice.active_parts) {
      const row = rows.get(part.part_code) ?? {
        code: part.part_code,
        name: part.bom_name || part.step_product_name || part.part_code,
        qty: 0,
        unit: part.unit,
        opCodes: [],
      };
      row.qty += part.station_qty ?? part.bom_qty;
      row.opCodes.push(operation.slice.op_code);
      rows.set(part.part_code, row);
    }
  }
  return [...rows.values()];
}

function ComposerOptions({
  trigger,
  operations,
  selectedIndex,
  onChoose,
}: {
  trigger: ComposerTrigger | null;
  operations: StoredOperationState[];
  selectedIndex: number;
  onChoose: (option: { label: string; insert: string }) => void;
}) {
  if (!trigger) return null;
  const options = trigger.kind === "command"
    ? COMMAND_OPTIONS
      .filter((label) => label.toLocaleLowerCase().includes(trigger.query.toLocaleLowerCase()))
      .map((label) => ({
        label,
        insert: `/${label}${["确认", "签署", "采纳", "修订"].includes(label) ? " " : ""}`,
      }))
    : operations
      .filter((operation) => {
        const query = trigger.query.toLocaleLowerCase();
        return `${operation.slice.op_code} ${operation.op_name ?? opName(operation.slice)}`.toLocaleLowerCase().includes(query);
      })
      .map((operation) => ({
        label: `${operation.slice.op_code}${operation.slice.is_critical_star ? " ★" : ""} · ${operation.op_name ?? opName(operation.slice)} · ${generationLabel(operation)} · ${signed(operation) ? "已签署" : "待签署"}`,
        insert: `@${operation.slice.op_code} `,
      }));
  if (options.length === 0) return null;
  return (
    <Command shouldFilter={false} value={String(selectedIndex)}>
      <CommandList>
        <CommandGroup>
          {options.map((option, index) => (
            <CommandItem
              key={`${option.insert}-${index}`}
              value={String(index)}
              data-selected={selectedIndex === index || undefined}
              onSelect={() => onChoose(option)}
            >
              {option.label}
            </CommandItem>
          ))}
        </CommandGroup>
        <CommandEmpty>没有匹配项</CommandEmpty>
      </CommandList>
    </Command>
  );
}

export function AgentChatView() {
  const pipeline = useAgentPipelineStore();
  const workbench = useWorkbenchStore();
  const fileInput = useRef<HTMLInputElement | null>(null);
  const composerRef = useRef<HTMLTextAreaElement | null>(null);
  const previousJobId = useRef(workbench.jobId);
  const [attachments, setAttachments] = useState<AgentFileAttachment[]>([]);
  const [productCode, setProductCode] = useState("");
  const [bomVersion, setBomVersion] = useState("");
  const [confirmJobId, setConfirmJobId] = useState("");
  const [composerValue, setComposerValue] = useState("");
  const [caretPosition, setCaretPosition] = useState(0);
  const [selectedIndex, setSelectedIndex] = useState(0);
  const [dragging, setDragging] = useState(false);
  const [sending, setSending] = useState(false);
  const [sessionsOpen, setSessionsOpen] = useState(true);
  const [artifactOpen, setArtifactOpen] = useState(false);
  const [artifactTab, setArtifactTab] = useState("station");
  const [selectedOpCode, setSelectedOpCode] = useState<string | null>(null);
  const [stationView, setStationView] = useState<{
    jobId: string;
    opCode: string;
    url: string | null;
    loading: boolean;
    error: string | null;
  } | null>(null);

  const job = workbench.job;
  const agentTurns = job ? pipeline.agentTurnsByJob[job.job_id] ?? [] : [];
  const highlightRenderState = highlightRenderStateForJob(job);
  const selectedHighlightProgress = job ? pipeline.highlightSuggestionsProgress[job.job_id] : undefined;
  const activeIngest = Boolean(pipeline.ingestId || pipeline.ingest || pipeline.uploading);
  useEffect(() => {
    setArtifactOpen(Boolean(job || activeIngest));
  }, [job?.job_id, activeIngest]);

  useEffect(() => {
    if (job?.agent_chat) pipeline.hydrateAgentTurns(job.job_id, job.agent_chat);
  }, [job?.job_id, job?.agent_chat, pipeline.hydrateAgentTurns]);

  const stages = deriveStages({
    ingestId: pipeline.ingestId,
    ingest: pipeline.ingest,
    uploading: pipeline.uploading,
    suggesting: pipeline.suggesting,
    suggestError: pipeline.suggestError,
    suggestions: pipeline.suggestions,
    confirming: pipeline.confirming,
    job,
    generationStreaming: workbench.generationStreaming,
    lastRelease: workbench.lastRelease,
  });
  const activeStage = currentStage(stages);
  const items = useMemo(() => buildTimeline({
    ingestId: pipeline.ingestId,
    ingest: pipeline.ingest,
    uploading: pipeline.uploading,
    suggesting: pipeline.suggesting,
    suggestError: pipeline.suggestError,
    suggestions: pipeline.suggestions,
    confirming: pipeline.confirming,
    job,
    generationStreaming: workbench.generationStreaming,
    lastRelease: workbench.lastRelease,
    transcript: pipeline.transcript,
    agentTurns,
    drafts: workbench.generationDrafts,
    chatStream: workbench.chatStream,
  }), [
    pipeline.ingestId,
    pipeline.ingest,
    pipeline.uploading,
    pipeline.suggesting,
    pipeline.suggestError,
    pipeline.suggestions,
    pipeline.confirming,
    pipeline.transcript,
    agentTurns,
    workbench.generationStreaming,
    workbench.generationDrafts,
    workbench.chatStream,
    workbench.lastRelease,
    job,
  ]);
  const transcriptById = useMemo(() => new Map(pipeline.transcript.map((entry) => [entry.id, entry])), [pipeline.transcript]);
  const composerTrigger = useMemo(
    () => detectComposerTrigger(composerValue, caretPosition),
    [composerValue, caretPosition],
  );
  const stageSuggestions = deriveStageSuggestions({
    stage: activeStage === "agent_generate" && stages.agent_generate.state === "failed"
      ? "human_review"
      : activeStage,
    defaultJobId: confirmJobId.trim(),
    operations: job?.operations ?? [],
    selectedOpCode,
  });
  const selectedOperation = job?.operations.find((operation) => operation.slice.op_code === selectedOpCode) ?? null;

  useEffect(() => {
    void workbench.refreshJobs();
  }, [workbench.refreshJobs]);

  useEffect(() => {
    if (workbench.jobId && workbench.jobId !== previousJobId.current) void workbench.refreshJobs();
    previousJobId.current = workbench.jobId;
  }, [workbench.jobId, workbench.refreshJobs]);

  useEffect(() => {
    if (pipeline.ingest) {
      setConfirmJobId(`${pipeline.ingest.product_code}-${pipeline.ingest.bom_version}`);
    } else if (!pipeline.ingestId) {
      setConfirmJobId("");
    }
  }, [pipeline.ingest?.ingest_id, pipeline.ingest?.product_code, pipeline.ingest?.bom_version, pipeline.ingestId]);

  useEffect(() => {
    if (workbench.lastRelease) void workbench.refreshJobs();
  }, [workbench.lastRelease, workbench.refreshJobs]);

  useEffect(() => {
    if (!job) {
      setSelectedOpCode(null);
      return;
    }
    if (!selectedOpCode || !job.operations.some((operation) => operation.slice.op_code === selectedOpCode)) {
      setSelectedOpCode(firstOperationNeedingAction(job)?.slice.op_code ?? null);
    }
  }, [job?.job_id, job?.operations, selectedOpCode]);

  useEffect(() => {
    if (composerTrigger) setSelectedIndex(0);
  }, [composerTrigger?.kind, composerTrigger?.query, composerTrigger?.start]);

  useEffect(() => {
    if (!workbench.api || !job || !selectedOperation) {
      setStationView(null);
      return;
    }
    let cancelled = false;
    let objectUrl: string | null = null;
    const jobId = job.job_id;
    const opCode = selectedOperation.slice.op_code;
    setStationView({ jobId, opCode, url: null, loading: true, error: null });
    void workbench.api.fetchBlob(
      `/api/v1/jobs/${encodeURIComponent(jobId)}/operations/${encodeURIComponent(opCode)}/view`,
    ).then((blob) => {
      if (cancelled) return;
      objectUrl = URL.createObjectURL(blob);
      setStationView({ jobId, opCode, url: objectUrl, loading: false, error: null });
    }).catch((error: unknown) => {
      if (cancelled) return;
      setStationView({
        jobId,
        opCode,
        url: null,
        loading: false,
        error: error instanceof Error ? error.message : String(error),
      });
    });
    return () => {
      cancelled = true;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [workbench.api, job?.job_id, selectedOperation?.slice.op_code, selectedOperation?.highlight_parts]);

  function addFiles(files: File[]) {
    const modelFile = [...files].reverse().find((file) => /\.(?:stp|step)$/i.test(file.name));
    if (modelFile) setProductCode(baseName(modelFile));
    setAttachments((previous) => {
      let next = [...previous];
      for (const file of files) {
        const slot = classifySlot(file.name, next.map((attachment) => attachment.slot));
        next = next.filter((attachment) => attachment.slot !== slot);
        next.push({ id: `file-${Date.now()}-${++attachmentSequence}`, file, slot });
      }
      return next;
    });
  }

  function setAttachmentSlot(id: string, slot: FileKey) {
    setAttachments((previous) => {
      const target = previous.find((attachment) => attachment.id === id);
      if (!target) return previous;
      return [
        ...previous.filter((attachment) => attachment.id !== id && attachment.slot !== slot),
        { ...target, slot },
      ];
    });
  }

  function currentUpload(): IngestUpload | null {
    const bySlot = new Map(attachments.map((attachment) => [attachment.slot, attachment.file]));
    const stp = bySlot.get("stp");
    const routing = bySlot.get("routing");
    const bom = bySlot.get("bom");
    if (!stp || !routing || !bom || !productCode.trim() || !bomVersion.trim()) return null;
    return { product_code: productCode.trim(), bom_version: bomVersion.trim(), stp, routing, bom };
  }

  async function startImport() {
    const upload = currentUpload();
    if (!upload || !useWorkbenchStore.getState().api) return false;
    try {
      await useAgentPipelineStore.getState().start(upload);
      useAgentPipelineStore.getState().reply("已开始导入解析。");
      return true;
    } catch (error) {
      useAgentPipelineStore.getState().reply(error instanceof Error ? error.message : String(error));
      return false;
    }
  }

  async function recordSign(opCode: string, clearReason?: string) {
    const state = useAgentPipelineStore.getState();
    state.say(`签署 ${opCode}`, "sign");
    try {
      await state.approve(opCode, clearReason);
      useAgentPipelineStore.getState().reply(`已签署 ${opCode}。`, "sign");
    } catch (error) {
      useAgentPipelineStore.getState().reply(error instanceof Error ? error.message : String(error));
    }
  }

  async function downloadReleasedPackage() {
    const state = useWorkbenchStore.getState();
    const release = state.lastRelease;
    if (!state.api || release?.status !== "released") {
      useAgentPipelineStore.getState().reply("当前没有可下载的放行文件。");
      return;
    }
    const packageJobId = release.package.job_id || state.jobId;
    if (!packageJobId) return;
    const path = release.package.download_url ?? `/jobs/${encodeURIComponent(packageJobId)}/download`;
    try {
      const url = URL.createObjectURL(await state.api.fetchBlob(path));
      const link = document.createElement("a");
      link.href = url;
      link.download = release.package.xlsx_filename;
      link.click();
      window.setTimeout(() => URL.revokeObjectURL(url), 0);
      useAgentPipelineStore.getState().reply(`已开始下载 ${release.package.xlsx_filename}。`);
    } catch (error) {
      useAgentPipelineStore.getState().reply(error instanceof Error ? error.message : String(error));
    }
  }

  async function submitCommand(text: string) {
    const value = text.trim();
    if (!value) return;
    const pipelineState = useAgentPipelineStore.getState();
    const currentWorkbench = useWorkbenchStore.getState();
    const currentStages = deriveStages({
      ingestId: pipelineState.ingestId,
      ingest: pipelineState.ingest,
      uploading: pipelineState.uploading,
      suggesting: pipelineState.suggesting,
      suggestError: pipelineState.suggestError,
      suggestions: pipelineState.suggestions,
      confirming: pipelineState.confirming,
      job: currentWorkbench.job,
      generationStreaming: currentWorkbench.generationStreaming,
      lastRelease: currentWorkbench.lastRelease,
    });
    const stage = currentStage(currentStages);
    const command = parseCommand(value, {
      stage,
      generationFailed: currentStages.agent_generate.state === "failed",
      hasReleasedPackage: hasReleasedPackage(currentWorkbench),
      defaultJobId: confirmJobId.trim(),
      signerReady: Boolean(pipelineState.signer.pe.trim() && pipelineState.signer.qe.trim()),
      reviewOperations: currentWorkbench.job?.operations.map((operation) => ({
        opCode: operation.slice.op_code,
        signed: signed(operation),
      })) ?? [],
    });

    if (command.type === "new") {
      pipelineState.reset();
      setAttachments([]);
      setProductCode("");
      setBomVersion("");
      setConfirmJobId("");
      setSelectedOpCode(null);
      pipelineState.say(value);
      pipelineState.reply("已新建会话，请附上 STP、BOM 和工艺路线文件。");
      return;
    }

    if (command.type === "reply" && currentWorkbench.job && !isExplicitCommand(value)) {
      const mentionedCode = value.match(/@([^\s]+)/u)?.[1]?.replace(/[.,，。；;!?！？]+$/u, "");
      const opCode = currentWorkbench.job.operations.find(
        (operation) => operation.slice.op_code === mentionedCode,
      )?.slice.op_code;
      try {
        await pipelineState.runAgent(currentWorkbench.job.job_id, value, opCode);
      } catch (error) {
        pipelineState.reply(error instanceof Error ? error.message : String(error));
      }
      return;
    }

    if (command.type === "reply" && isExplicitCommand(value)) {
      pipelineState.say(value);
      pipelineState.reply(command.text);
      return;
    }

    pipelineState.say(value, command.type === "sign" ? "sign" : undefined);
    if (!currentWorkbench.job && !pipelineState.ingestId && !pipelineState.ingest && currentUpload()) {
      await startImport();
      return;
    }

    try {
      if (command.type === "download" || value === "下载 XLSX") {
        await downloadReleasedPackage();
        return;
      }
      switch (command.type) {
        case "accept_all": {
          const count = pipelineState.suggestions?.length ?? 0;
          pipelineState.decideAll("accepted");
          pipelineState.reply(`已全部采纳 ${count} 条匹配。`);
          return;
        }
        case "reject_all": {
          const count = pipelineState.suggestions?.length ?? 0;
          pipelineState.decideAll("rejected");
          pipelineState.reply(`已全部拒绝 ${count} 条匹配。`);
          return;
        }
        case "confirm":
          await pipelineState.confirm(command.jobId);
          pipelineState.reply(`已确认作业 ${command.jobId}，Agent 开始逐工序生成。`);
          return;
        case "sign":
          await pipelineState.approve(command.opCode);
          pipelineState.reply(`已签署 ${command.opCode}。`, "sign");
          return;
        case "adopt":
          await pipelineState.adopt(command.opCode);
          pipelineState.reply(`已采纳 ${command.opCode} 的修改稿。`);
          return;
        case "release": {
          const outcome = await pipelineState.release();
          pipelineState.reply(
            outcome.status === "released"
              ? `已放行并生成 ${outcome.package.xlsx_filename}。`
              : `放行未通过：${outcome.blockers.join("；")}`,
          );
          return;
        }
        case "revise":
          await pipelineState.revise(command.opCode, command.text);
          pipelineState.reply(`已向 ${command.opCode} 的 Agent 发送修订意见。`);
          return;
        case "reply":
          pipelineState.reply(command.text);
          return;
      }
    } catch (error) {
      pipelineState.reply(error instanceof Error ? error.message : String(error));
    }
  }

  function selectOperation(opCode: string) {
    setSelectedOpCode(opCode);
    setArtifactTab("station");
  }

  function fillComposer(text: string) {
    setComposerValue(text);
    const caret = text.length;
    setCaretPosition(caret);
    window.setTimeout(() => {
      composerRef.current?.focus();
      composerRef.current?.setSelectionRange(caret, caret);
    }, 0);
  }

  function applySuggestion(suggestion: StageSuggestion) {
    if (suggestion.action === "fill") {
      fillComposer(`/${suggestion.text} `);
      return;
    }
    setSending(true);
    void submitCommand(suggestion.text).finally(() => setSending(false));
  }

  function sendComposer() {
    if (pipeline.activeAgentRunId) {
      pipeline.stopAgentRun();
      return;
    }
    if (!composerValue.trim() || sending) return;
    const text = composerValue;
    setComposerValue("");
    setCaretPosition(0);
    setSending(true);
    void submitCommand(text).finally(() => setSending(false));
  }

  function autocompleteOptions() {
    if (!composerTrigger) return [];
    if (composerTrigger.kind === "command") {
      return COMMAND_OPTIONS
        .filter((label) => label.toLocaleLowerCase().includes(composerTrigger.query.toLocaleLowerCase()))
        .map((label) => ({
          label,
          insert: `/${label}${["确认", "签署", "采纳", "修订"].includes(label) ? " " : ""}`,
        }));
    }
    return (job?.operations ?? [])
      .filter((operation) => {
        const query = composerTrigger.query.toLocaleLowerCase();
        return `${operation.slice.op_code} ${operation.op_name ?? opName(operation.slice)}`.toLocaleLowerCase().includes(query);
      })
      .map((operation) => ({
        label: `${operation.slice.op_code}${operation.slice.is_critical_star ? " ★" : ""} · ${operation.op_name ?? opName(operation.slice)} · ${generationLabel(operation)} · ${signed(operation) ? "已签署" : "待签署"}`,
        insert: `@${operation.slice.op_code} `,
      }));
  }

  function chooseAutocomplete(option: { label: string; insert: string }) {
    if (!composerTrigger) return;
    const caret = composerRef.current?.selectionStart ?? caretPosition;
    const nextValue =
      composerValue.slice(0, composerTrigger.start) +
      option.insert +
      composerValue.slice(caret);
    const nextCaret = composerTrigger.start + option.insert.length;
    setComposerValue(nextValue);
    setCaretPosition(nextCaret);
    setSelectedIndex(0);
    window.setTimeout(() => {
      composerRef.current?.focus();
      composerRef.current?.setSelectionRange(nextCaret, nextCaret);
    }, 0);
  }

  function onComposerKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    const options = autocompleteOptions();
    if (composerTrigger && options.length > 0) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        const direction = event.key === "ArrowDown" ? 1 : -1;
        setSelectedIndex((index) => (index + direction + options.length) % options.length);
        return;
      }
      if ((event.key === "Enter" && !event.shiftKey) || event.key === "Tab") {
        event.preventDefault();
        chooseAutocomplete(options[selectedIndex] ?? options[0]!);
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        setCaretPosition(0);
        return;
      }
    }
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      sendComposer();
    }
  }

  function renderTimelineItem(item: TimelineItem) {
    const entry = transcriptById.get(item.id);
    let body: ReactNode = null;

    if (item.kind === "welcome") {
      body = (
        <MessageResponse>
          {agentWelcomeText(
            job,
            Boolean(pipeline.ingestId || pipeline.ingest || pipeline.uploading),
            workbench.lastRelease?.status === "released" &&
              workbench.lastRelease.package.job_id === job?.job_id,
          )}
        </MessageResponse>
      );
    } else if (item.kind === "text" && entry) {
      body = item.role === "agent"
        ? <MessageResponse>{entry.text}</MessageResponse>
        : <p className="agent-user-text">{entry.text}</p>;
    } else if (item.kind === "agent_run" && item.agentTurn) {
      body = (
        <AgentRunParts
          turn={agentTurnWithHighlightRenderState(item.agentTurn, highlightRenderState)}
          onSelectOperation={selectOperation}
          onAcceptProposal={(proposalId) => {
            if (!job) return;
            return useAgentPipelineStore.getState().acceptAgentProposal(job.job_id, proposalId)
              .catch((error) => useAgentPipelineStore.getState().reply(error instanceof Error ? error.message : String(error)));
          }}
          onRejectProposal={(proposalId) => {
            if (!job) return;
            return useAgentPipelineStore.getState().rejectAgentProposal(job.job_id, proposalId)
              .catch((error) => useAgentPipelineStore.getState().reply(error instanceof Error ? error.message : String(error)));
          }}
        />
      );
    } else if (item.kind === "sign_summary") {
      const codes = item.signOps ?? [];
      body = (
        <div className="agent-sign-summary">
          <MessageResponse>{`已签署 ${codes.length} 道工序：${codes.join("、")}`}</MessageResponse>
          <details>
            <summary>查看已签署工序</summary>
            <ul>{codes.map((code) => <li className="mono" key={code}>{code}</li>)}</ul>
          </details>
        </div>
      );
    } else if (item.kind === "parse") {
      body = (
        <ParseTool
          ingest={pipeline.ingest}
          ingestId={pipeline.ingestId}
          uploading={pipeline.uploading}
          job={job}
          pipelineError={pipeline.error}
        />
      );
    } else if (item.kind === "assign_card") {
      body = (
        <AssignmentTask
          jobId={confirmJobId}
          isConfirmStage={activeStage === "human_confirm"}
          onJobIdChange={setConfirmJobId}
          onConfirm={(nextJobId) => void submitCommand(`确认 ${nextJobId}`)}
        />
      );
    } else if (item.kind === "generate_batch" && job) {
      body = (
        <GenerationBatch
          key={job.job_id}
          job={job}
          drafts={workbench.generationDrafts}
          generationStreaming={workbench.generationStreaming}
          selectedOpCode={selectedOpCode}
          onSelect={selectOperation}
          onRegenerate={() => void useWorkbenchStore.getState().generate().catch(() => {})}
        />
      );
    } else if (item.kind === "review_board" && job) {
      body = (
        <ReviewBoard
          operations={job.operations}
          onSign={(opCode) => void recordSign(opCode)}
          onView={selectOperation}
        />
      );
    } else if (item.kind === "release_card") {
      body = <ReleaseCard job={job} canRelease={canReleaseAtStage(activeStage)} isHumanReview={activeStage === "human_review"} />;
    } else if (item.kind === "import_card") {
      body = (
        <ImportCard
          attachments={attachments}
          productCode={productCode}
          bomVersion={bomVersion}
          uploading={pipeline.uploading}
          error={pipeline.error}
          onProductCodeChange={setProductCode}
          onBomVersionChange={setBomVersion}
          onStart={() => {
            useAgentPipelineStore.getState().say("开始导入");
            void startImport();
          }}
          onFiles={addFiles}
          onSlotChange={setAttachmentSlot}
          onRemove={(id) => setAttachments((previous) => previous.filter((attachment) => attachment.id !== id))}
        />
      );
    }

    const role = item.role === "user" ? "user" : "assistant";
    return (
      <Message
        key={item.id}
        from={role}
        className="agent-thread-message"
        data-kind={item.kind}
        data-role={item.role}
      >
        <MessageContent>
          <div className="agent-message-meta">
            <strong>{item.role === "user" ? "你" : "Agent"}</strong>
            {item.at ? <time dateTime={item.at}>{new Date(item.at).toLocaleTimeString()}</time> : null}
          </div>
          {body}
        </MessageContent>
      </Message>
    );
  }

  const materialData = materialRows(job);
  const currentView = stationView?.jobId === job?.job_id && stationView?.opCode === selectedOperation?.slice.op_code
    ? stationView
    : null;
  const autocomplete = autocompleteOptions();

  return (
    <div
      className={`agent-workspace${sessionsOpen ? "" : " sessions-collapsed"}${artifactOpen ? "" : " artifact-collapsed"}${dragging ? " is-dragging" : ""}`}
      data-ai-workspace
      onDragOver={(event: DragEvent<HTMLDivElement>) => {
        event.preventDefault();
        setDragging(true);
      }}
      onDragLeave={(event: DragEvent<HTMLDivElement>) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setDragging(false);
      }}
      onDrop={(event: DragEvent<HTMLDivElement>) => {
        event.preventDefault();
        setDragging(false);
        if ((event.target as Element).closest("[data-agent-file-upload]")) return;
        addFiles(Array.from(event.dataTransfer.files));
      }}
    >
      <aside className={`agent-sessions${sessionsOpen ? "" : " is-collapsed"}`} aria-label="作业会话">
        <div className="agent-sessions-head">
          {sessionsOpen ? <strong>Agent 会话</strong> : null}
          <Button
            type="button"
            size="icon-sm"
            variant="ghost"
            aria-label={sessionsOpen ? "收起会话" : "展开会话"}
            onClick={() => setSessionsOpen((open) => !open)}
          >
            {sessionsOpen ? <ChevronLeft size={15} aria-hidden="true" /> : <ChevronRight size={15} aria-hidden="true" />}
          </Button>
          {sessionsOpen ? (
            <Button
              type="button"
              size="sm"
              variant="outline"
              onClick={() => {
                useAgentPipelineStore.getState().reset();
                setAttachments([]);
                setProductCode("");
                setBomVersion("");
                setConfirmJobId("");
                setSelectedOpCode(null);
              }}
            >
              新建会话
            </Button>
          ) : null}
        </div>
        {sessionsOpen ? (
          <ScrollArea className="agent-session-list">
            {pipeline.ingestId || pipeline.uploading ? (
              <div className="agent-job-item is-active" aria-current="page">
                <Badge variant="outline">{pipeline.uploading ? "上传中" : "进行中"}</Badge>
                <span>{(pipeline.ingest?.product_code ?? productCode) || "新会话"}</span>
                {pipeline.ingest ? <span className="agent-job-meta">BOM {pipeline.ingest.bom_version}</span> : null}
              </div>
            ) : null}
            {workbench.jobs.length === 0 && !pipeline.ingestId && !pipeline.uploading ? (
              <p className="agent-empty-note">暂无作业</p>
            ) : null}
            {workbench.jobs.map((item) => (
              <button
                className="agent-job-item"
                data-active={item.job_id === workbench.jobId || undefined}
                type="button"
                key={item.job_id}
                aria-current={item.job_id === workbench.jobId ? "page" : undefined}
                onClick={() => {
                  setAttachments([]);
                  setProductCode("");
                  setBomVersion("");
                  if (item.job_id === workbench.jobId) return;
                  useAgentPipelineStore.getState().reset();
                  setSelectedOpCode(null);
                  void useWorkbenchStore.getState().loadJob(item.job_id);
                }}
              >
                <span className="agent-job-id">{item.job_id}</span>
                <span className="agent-job-meta">
                  <span>BOM {item.bom_version}</span>
                  <span className="agent-job-status">
                    <span
                      className="agent-job-status-dot"
                      data-blocked={item.blocker_count > 0 || undefined}
                      aria-label={item.blocker_count > 0 ? "有阻塞项" : "无阻塞项"}
                      role="img"
                    />
                    {item.blocker_count > 0 ? <Badge variant="destructive">{item.blocker_count}</Badge> : null}
                  </span>
                </span>
              </button>
            ))}
          </ScrollArea>
        ) : null}
      </aside>

      <main className="agent-conversation-column">
        <header className="agent-conversation-header">
          <StageStepper active={activeStage} statuses={stages} />
        </header>
        <Conversation className="agent-conversation">
          <ScrollToLatest jobId={job?.job_id ?? null} />
          <ConversationContent className="agent-conversation-content" aria-label="Agent 对话">
            {items.map(renderTimelineItem)}
          </ConversationContent>
          <ConversationScrollButton />
        </Conversation>
        <div className="agent-composer-area">
          {stageSuggestions.length > 0 ? (
            <Suggestions className="agent-suggestions">
              {stageSuggestions.map((suggestion) => (
                <Suggestion key={suggestion.text} suggestion={suggestion.text} onClick={() => applySuggestion(suggestion)} />
              ))}
            </Suggestions>
          ) : null}
          <Popover open={Boolean(composerTrigger && autocomplete.length > 0)} onOpenChange={(open) => {
            if (!open) setCaretPosition(-1);
          }}>
            <PopoverAnchor asChild>
              <form
                className="agent-composer"
                onSubmit={(event) => {
                  event.preventDefault();
                  sendComposer();
                }}
              >
                <textarea
                  ref={composerRef}
                  className="agent-composer-textarea"
                  value={composerValue}
                  placeholder="输入指令或消息…"
                  aria-label="发送给 Agent"
                  disabled={sending}
                  onChange={(event) => {
                    setComposerValue(event.target.value);
                    setCaretPosition(event.target.selectionStart);
                  }}
                  onClick={(event) => setCaretPosition(event.currentTarget.selectionStart)}
                  onKeyUp={(event) => setCaretPosition(event.currentTarget.selectionStart)}
                  onKeyDown={onComposerKeyDown}
                />
                <div className="agent-composer-actions">
                  <Button type="button" size="icon" variant="ghost" aria-label="添加文件" onClick={() => fileInput.current?.click()}>
                    <Paperclip size={16} aria-hidden="true" />
                    {attachments.length > 0 ? <span className="agent-attachment-count">{attachments.length}</span> : null}
                  </Button>
                  <input
                    ref={fileInput}
                    className="agent-hidden-file"
                    type="file"
                    multiple
                    accept=".stp,.step,.xls,.xlsx,.xlsm,.csv,.tsv,.txt,.md"
                    aria-label="选择附件"
                    onChange={(event) => {
                      addFiles(Array.from(event.target.files ?? []));
                      event.target.value = "";
                    }}
                  />
                  <Button
                    type="submit"
                    aria-label={pipeline.activeAgentRunId ? "停止" : "发送"}
                    disabled={pipeline.activeAgentRunId ? false : sending || !composerValue.trim()}
                  >
                    {pipeline.activeAgentRunId ? <X size={14} aria-hidden="true" /> : <Send size={14} aria-hidden="true" />}
                    {pipeline.activeAgentRunId ? "停止" : "发送"}
                  </Button>
                </div>
              </form>
            </PopoverAnchor>
            <PopoverContent
              className="agent-autocomplete"
              side="top"
              align="start"
              onOpenAutoFocus={(event) => event.preventDefault()}
            >
              <ComposerOptions
                trigger={composerTrigger}
                operations={job?.operations ?? []}
                selectedIndex={selectedIndex}
                onChoose={chooseAutocomplete}
              />
            </PopoverContent>
          </Popover>
        </div>
      </main>

      <aside className={`agent-artifact${artifactOpen ? "" : " is-collapsed"}`} aria-label="工位与工序详情">
        <Artifact className="agent-artifact-frame">
          <ArtifactHeader className="agent-artifact-header">
            {artifactOpen ? (
              <>
                <div className="agent-artifact-heading">
                  <ArtifactTitle>工位与工序</ArtifactTitle>
                  <span className="agent-artifact-subtitle">
                    {selectedOperation ? `${selectedOperation.slice.op_code} · ${selectedOperation.op_name ?? opName(selectedOperation.slice)}` : "工作区"}
                  </span>
                </div>
                <Button type="button" size="icon-sm" variant="ghost" aria-label="收起工位面板" onClick={() => setArtifactOpen(false)}>
                  <ChevronRight size={15} aria-hidden="true" />
                </Button>
              </>
            ) : (
              <Button type="button" size="icon-sm" variant="ghost" aria-label="展开工位面板" onClick={() => setArtifactOpen(true)}>
                <ChevronLeft size={15} aria-hidden="true" />
              </Button>
            )}
          </ArtifactHeader>
          {artifactOpen ? (
            <ArtifactContent className="agent-artifact-content">
              {job || activeIngest ? (
                <Tabs value={artifactTab} onValueChange={setArtifactTab} className="agent-artifact-tabs">
                  <TabsList className="agent-artifact-tab-list">
                    <TabsTrigger value="station">工位</TabsTrigger>
                    <TabsTrigger value="operations">工序</TabsTrigger>
                    <TabsTrigger value="materials">物料</TabsTrigger>
                    <TabsTrigger value="release">放行</TabsTrigger>
                  </TabsList>
                  <TabsContent value="station" className="agent-artifact-tab-content">
                    {selectedOperation && job ? (
                      <div className="agent-station-detail">
                        <div className="agent-station-view" aria-busy={currentView?.loading || undefined}>
                          {currentView?.loading ? <div className="agent-station-skeleton"><span /><span /><span /></div> :
                            currentView?.url ? (
                              <StationViewCallouts
                                src={currentView.url}
                                alt={`${selectedOperation.slice.op_code} 工位视图`}
                                callouts={selectedOperation.candidate.callouts}
                              />
                            ) :
                              <p role={currentView?.error ? "alert" : undefined}>{currentView?.error ? `工位视图加载失败：${currentView.error}` : "暂无工位视图"}</p>}
                        </div>
                        {selectedOperation.slice.active_parts.length === 0 ? (
                          <section className="agent-station-section">
                            <h3>无物料工位高亮建议</h3>
                            <Button
                              type="button"
                              size="sm"
                              variant="outline"
                              disabled={pipeline.highlightSuggestionsLoading[job.job_id] ?? false}
                              onClick={() => void useAgentPipelineStore.getState()
                                .suggestHighlights(job.job_id, [selectedOperation.slice.op_code])
                                .catch(() => {})}
                            >
                              {pipeline.highlightSuggestionsLoading[job.job_id]
                                ? selectedHighlightProgress?.state === "running"
                                  ? `正在生成建议（${selectedHighlightProgress.index}/${selectedHighlightProgress.total}）`
                                  : "正在生成建议"
                                : "建议高亮零件"}
                            </Button>
                            {pipeline.highlightSuggestionsError[job.job_id] ? (
                              <p className="agent-chat-card-error" role="alert">{pipeline.highlightSuggestionsError[job.job_id]}</p>
                            ) : null}
                            {job.agent_proposals?.filter((proposal) =>
                              proposal.action === "highlight_parts" &&
                              proposal.op_code === selectedOperation.slice.op_code,
                            ).map((proposal) => (
                              <Confirmation
                                key={proposal.id}
                                part={proposalApprovalPart(
                                  proposal,
                                  highlightRenderState.get(proposal.id)?.renderStatus,
                                  highlightRenderState.get(proposal.id)?.error,
                                )}
                                onAccept={() => useAgentPipelineStore.getState().acceptAgentProposal(job.job_id, proposal.id)
                                  .catch((error) => useAgentPipelineStore.getState().reply(error instanceof Error ? error.message : String(error)))}
                                onReject={() => useAgentPipelineStore.getState().rejectAgentProposal(job.job_id, proposal.id)
                                  .catch((error) => useAgentPipelineStore.getState().reply(error instanceof Error ? error.message : String(error)))}
                              />
                            ))}
                          </section>
                        ) : null}
                        <section className="agent-station-section">
                          <h3>作业指导</h3>
                          {workbench.generationDrafts[selectedOperation.slice.op_code] ? (
                            <InstructionText text={workbench.generationDrafts[selectedOperation.slice.op_code]!} />
                          ) : (
                            <InstructionText text={selectedOperation.candidate.instructions_text} />
                          )}
                        </section>
                        <section className="agent-station-section">
                          <h3>物料</h3>
                          {selectedOperation.slice.active_parts.length === 0 ? <p className="agent-empty-note">未分配物料。</p> : (
                            <div className="agent-artifact-table-wrap">
                              <table className="agent-artifact-table">
                                <thead><tr><th>编码</th><th>名称</th><th>工艺用量</th></tr></thead>
                                <tbody>{selectedOperation.slice.active_parts.map((part) => (
                                  <tr key={part.part_code}>
                                    <td className="mono">{part.part_code}</td>
                                    <td>{part.bom_name || part.step_product_name || "—"}</td>
                                    <td>{part.station_qty ?? part.bom_qty} {part.unit}</td>
                                  </tr>
                                ))}</tbody>
                              </table>
                            </div>
                          )}
                        </section>
                        <section className="agent-station-section">
                          <h3>工艺要求</h3>
                          <dl className="agent-routing-details">
                            <div><dt>标准</dt><dd>{selectedOperation.routing?.std || "—"}</dd></div>
                            <div><dt>工具</dt><dd>{selectedOperation.routing?.tools.map((tool) => `${tool.name}${tool.qty ? ` ×${tool.qty}` : ""}`).join("、") || "—"}</dd></div>
                            <div><dt>参数</dt><dd>{selectedOperation.routing?.params.join("；") || "—"}</dd></div>
                            <div><dt>互检</dt><dd>{selectedOperation.routing?.mutual_checks.join("；") || "—"}</dd></div>
                            <div><dt>自检</dt><dd>{selectedOperation.routing?.self_checks.join("；") || "—"}</dd></div>
                            <div><dt>备注</dt><dd>{selectedOperation.routing?.notes.join("；") || "—"}</dd></div>
                          </dl>
                        </section>
                        <section className="agent-station-section">
                          <h3>门禁与签署</h3>
                          <div className="agent-gates">
                            {(Object.entries(selectedOperation.scorecard.gates) as Array<[string, { passed: boolean; reasons: string[] }]>).map(([gate, verdict]) => (
                              <Badge key={gate} variant={verdict.passed ? "secondary" : "destructive"}>{gate} {verdict.passed ? "通过" : "未通过"}</Badge>
                            ))}
                          </div>
                          {selectedOperation.generation?.state !== "failed" ? (
                            <ReviewCard operation={selectedOperation} onSign={(reason) => recordSign(selectedOperation.slice.op_code, reason)} />
                          ) : (
                            <p className="agent-empty-note">生成失败，签署操作已隐藏。</p>
                          )}
                        </section>
                      </div>
                    ) : <p className="agent-empty-note">选择工序后查看工位详情。</p>}
                  </TabsContent>
                  <TabsContent value="operations" className="agent-artifact-tab-content">
                    <OperationTable job={job} ingest={pipeline.ingest} onSelect={selectOperation} />
                  </TabsContent>
                  <TabsContent value="materials" className="agent-artifact-tab-content">
                    {!job && pipeline.ingest ? (
                      <div className="agent-artifact-table-wrap">
                        <table className="agent-artifact-table">
                          <thead><tr><th>编码</th><th>名称</th><th>BOM 用量</th></tr></thead>
                          <tbody>{pipeline.ingest.bom_rows.map((row, index) => (
                            <tr key={`${row.part_code}-${index}`}>
                              <td className="mono">{row.part_code}</td>
                              <td>{row.bom_name}</td>
                              <td>{row.qty} {row.unit}</td>
                            </tr>
                          ))}</tbody>
                        </table>
                      </div>
                    ) : materialData.length === 0 ? <p className="agent-empty-note">暂无物料。</p> : (
                      <div className="agent-artifact-table-wrap">
                        <table className="agent-artifact-table">
                          <thead><tr><th>编码</th><th>名称</th><th>工艺用量</th><th>工序</th></tr></thead>
                          <tbody>{materialData.map((row) => (
                            <tr key={row.code}>
                              <td className="mono">{row.code}</td>
                              <td>{row.name}</td>
                              <td>{row.qty} {row.unit}</td>
                              <td>{row.opCodes.join("、")}</td>
                            </tr>
                          ))}</tbody>
                        </table>
                      </div>
                    )}
                  </TabsContent>
                  <TabsContent value="release" className="agent-artifact-tab-content">
                    <ReleaseCard job={job} canRelease={canReleaseAtStage(activeStage)} isHumanReview={activeStage === "human_review"} />
                  </TabsContent>
                </Tabs>
              ) : null}
            </ArtifactContent>
          ) : null}
        </Artifact>
      </aside>
    </div>
  );
}
