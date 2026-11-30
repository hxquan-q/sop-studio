import {
  Badge,
  Chat,
  Chip,
  IconButton,
  Message,
  PromptInput,
  Reasoning,
  Select,
  Spinner,
} from "@raystack/apsara";
import { Bot, Check, ChevronLeft, ChevronRight, Paperclip, Send, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type DragEvent, type ReactNode } from "react";
import type { IngestUpload } from "../lib/api";
import { parseCommand } from "../lib/agentCommands";
import { currentStage, deriveStages, STAGE_LABEL, STAGE_ORDER, STAGE_OWNER, type StageId, type StageStatus } from "../lib/agentPipeline";
import { buildTimeline, type TimelineItem } from "../lib/agentTimeline";
import { FILE_SLOTS, type FileKey } from "../components/ingestForm";
import {
  type AgentFileAttachment,
  AssignCard,
  ImportCard,
  ReleaseCard,
  ReviewCard,
  ReviewSigners,
} from "../components/agentCards";
import { useAgentPipelineStore } from "../store/agentPipeline";
import { useWorkbenchStore } from "../store/workbench";
import { AnimatedCircularProgressBar } from "../components/ui/animated-circular-progress-bar";
import { AnimatedList } from "../components/ui/animated-list";
import { AnimatedShinyText } from "../components/ui/animated-shiny-text";
import { BlurFade } from "../components/ui/blur-fade";
import { BorderBeam } from "../components/ui/border-beam";
import { DotPattern } from "../components/ui/dot-pattern";
import { NumberTicker } from "../components/ui/number-ticker";
import ShinyText from "../components/ui/shiny-text";
import { ShimmerButton } from "../components/ui/shimmer-button";
import SpotlightCard from "../components/ui/spotlight-card";

const STAGE_STATE_LABEL: Record<StageStatus["state"], string> = {
  pending: "待开始",
  running: "进行中",
  awaiting_human: "待人工",
  done: "完成",
  failed: "失败",
};

let attachmentSequence = 0;

function classifySlot(file: File, existing: AgentFileAttachment[]): FileKey {
  const lowerName = file.name.toLocaleLowerCase();
  if (/\.(?:stp|step)$/i.test(lowerName)) return "stp";
  if (/(?:bom|物料|明细)/i.test(file.name)) return "bom";
  if (/(?:工艺|路线|routing|process)/i.test(file.name)) return "routing";
  return FILE_SLOTS.find((slot) => !existing.some((attachment) => attachment.slot === slot.key))?.key ?? "stp";
}

function baseName(file: File): string {
  return file.name.replace(/\.[^.]+$/, "");
}

function StageProgress({ active, statuses, job, ingest, attachments, open, onToggle }: {
  active: StageId;
  statuses: Record<StageId, StageStatus>;
  job: ReturnType<typeof useWorkbenchStore.getState>["job"];
  ingest: ReturnType<typeof useAgentPipelineStore.getState>["ingest"];
  attachments: AgentFileAttachment[];
  open: boolean;
  onToggle: () => void;
}) {
  const operations = job?.operations ?? [];
  const generated = operations.filter((operation) => operation.generation?.state === "done").length;
  const signed = operations.filter((operation) => operation.signoff?.process_engineer && operation.signoff.quality_engineer).length;
  const running = STAGE_ORDER.some((stage) => statuses[stage].state === "running");
  return (
    <aside className={`agent-chat-workspace${open ? "" : " is-collapsed"}`} aria-label="工作区">
      <div className="agent-chat-workspace-head">
        {open ? <strong>工作区</strong> : null}
        <IconButton size={2} aria-label={open ? "收起工作区" : "展开工作区"} onClick={onToggle}>
          {open ? <ChevronRight size={15} /> : <ChevronLeft size={15} />}
        </IconButton>
      </div>
      {open ? <div className="agent-chat-workspace-body">
        <div className="agent-chat-stage-progress" aria-label="SOP 流程">
          {STAGE_ORDER.map((stage, index) => {
            const isAgent = STAGE_OWNER[stage] === "agent";
            const status = statuses[stage];
            return (
              <div className="agent-chat-stage" data-current={stage === active || undefined} data-state={status.state} aria-current={stage === active ? "step" : undefined} key={stage}>
                <div className="agent-chat-stage-rail">
                  <span className="agent-chat-stage-dot" aria-label={STAGE_STATE_LABEL[status.state]} role="img">
                    {status.state === "done" ? <Check size={13} aria-hidden="true" /> :
                      status.state === "failed" ? <X size={13} aria-hidden="true" /> :
                        status.state === "running" ? <Spinner size={1} aria-label="进行中" /> : index + 1}
                  </span>
                  {index < STAGE_ORDER.length - 1 ? <span className="agent-chat-stage-connector" aria-hidden="true" /> : null}
                </div>
                <div className="agent-chat-stage-details">
                  <span className="agent-chat-stage-label">{STAGE_LABEL[stage]}</span>
                  <Chip size="small" variant="filled" color={isAgent ? "accent" : "neutral"}>{isAgent ? "Agent" : "人工"}</Chip>
                </div>
              </div>
            );
          })}
        </div>
        <div className="agent-chat-metrics">
          <div><span>BOM 行</span><NumberTicker className="agent-chat-metric-value" value={ingest?.bom_rows.length ?? 0} /></div>
          <div><span>路由工序</span><NumberTicker className="agent-chat-metric-value" value={ingest?.routing_steps.length ?? operations.length} /></div>
          <div><span>操作数</span><NumberTicker className="agent-chat-metric-value" value={operations.length} /></div>
          <div><span>签署</span><NumberTicker className="agent-chat-metric-value" value={signed} /></div>
          <div><span>阻塞</span><NumberTicker className="agent-chat-metric-value" value={job?.blockers.length ?? 0} /></div>
        </div>
        {running ? <p className="agent-chat-working"><AnimatedShinyText>Agent 思考中…</AnimatedShinyText></p> : null}
        <div className="agent-chat-rings">
          <div><AnimatedCircularProgressBar className="size-14 agent-chat-progress-ring" ariaLabel="生成进度" gaugePrimaryColor="var(--sop-accent)" gaugeSecondaryColor="var(--sop-line)" value={generated} max={operations.length} /><span>生成 {generated}/{operations.length}</span></div>
          <div><AnimatedCircularProgressBar className="size-14 agent-chat-progress-ring" ariaLabel="签署进度" gaugePrimaryColor="var(--sop-accent)" gaugeSecondaryColor="var(--sop-line)" value={signed} max={operations.length} /><span>签署 {signed}/{operations.length}</span></div>
        </div>
        <div className="agent-chat-workspace-files"><strong>文件与槽位</strong>{FILE_SLOTS.map((slot) => {
          const attachment = attachments.find((file) => file.slot === slot.key);
          return <div key={slot.key}><span>{slot.label}</span><span className="agent-chat-workspace-file-name">{attachment?.file.name ?? (ingest ? "已摄取" : "待添加")}</span></div>;
        })}</div>
      </div> : null}
    </aside>
  );
}

function StageReasoning({ item, ingestId, ingest, uploading }: {
  item: TimelineItem;
  ingestId: string | null;
  ingest: ReturnType<typeof useAgentPipelineStore.getState>["ingest"];
  uploading: boolean;
}) {
  const parse = item.kind === "parse";
  const title = parse ? "Agent 解析" : "Agent 正在处理";
  const active = parse
      ? uploading || (ingestId !== null && ingest === null) ||
      ingest?.stages.bom.state === "running" ||
      ingest?.stages.routing.state === "running" ||
      ingest?.stages.model.state === "running"
    : false;

  return (
    <div className="agent-chat-card agent-chat-reasoning">
      <Reasoning streaming={active}>
        <Reasoning.Trigger>{active ? "正在解析" : title}</Reasoning.Trigger>
        <Reasoning.Content>
          <AnimatedList className="agent-chat-step-list" delay={120}>
          <Reasoning.Step label="BOM 行">
            {ingest ? `${ingest.bom_rows.length} 行` : "等待解析"}
            {ingest?.stages.bom.state === "error" ? ` · ${ingest.stages.bom.error ?? "解析失败"}` : ""}
          </Reasoning.Step>
          <Reasoning.Step label="工艺路线">
            {ingest ? `${ingest.routing_steps.length} 道工序` : "等待解析"}
            {ingest?.stages.routing.state === "error" ? ` · ${ingest.stages.routing.error ?? "解析失败"}` : ""}
          </Reasoning.Step>
          <Reasoning.Step label="3D 模型">
            {ingest?.stages.model.state === "done"
              ? "完成"
              : ingest?.stages.model.state === "error"
                ? ingest.stages.model.error ?? "解析失败"
                : ingest?.stages.model.state === "running" ? "正在解析" : "等待解析"}
          </Reasoning.Step>
          </AnimatedList>
        </Reasoning.Content>
      </Reasoning>
    </div>
  );
}

function TranscriptMessage({ item, entry }: {
  item: TimelineItem;
  entry: { text: string; at: string } | undefined;
}) {
  if (item.kind === "welcome") {
    return (
      <Message.Bubble variant="ghost">
        我在等 STP、BOM 和工艺路线文件。附上文件后即可开始。
      </Message.Bubble>
    );
  }
  if (item.kind !== "text" || !entry) return null;
  return (
    <Message.Bubble variant={item.role === "agent" ? "ghost" : "solid"} color={item.role === "user" ? "accent" : "neutral"}>
      {entry.text}
    </Message.Bubble>
  );
}

function AgentCardContent({
  item,
  isFirstReview,
  attachments,
  productCode,
  bomVersion,
  uploading,
  pipelineError,
  onProductCodeChange,
  onBomVersionChange,
  onStart,
  onFiles,
  jobId,
  onJobIdChange,
  isConfirmStage,
  onConfirm,
  job,
}: {
  item: TimelineItem;
  isFirstReview: boolean;
  attachments: AgentFileAttachment[];
  productCode: string;
  bomVersion: string;
  uploading: boolean;
  pipelineError: string | null;
  onProductCodeChange: (value: string) => void;
  onBomVersionChange: (value: string) => void;
  onStart: () => void;
  onFiles: (files: File[]) => void;
  jobId: string;
  onJobIdChange: (value: string) => void;
  isConfirmStage: boolean;
  onConfirm: (jobId: string) => void;
  job: ReturnType<typeof useWorkbenchStore.getState>["job"];
}) {
  if (item.kind === "import_card") {
    return (
      <ImportCard
        attachments={attachments}
        productCode={productCode}
        bomVersion={bomVersion}
        uploading={uploading}
        error={pipelineError}
        onProductCodeChange={onProductCodeChange}
        onBomVersionChange={onBomVersionChange}
        onStart={onStart}
        onFiles={onFiles}
      />
    );
  }
  if (item.kind === "assign_card") {
    return (
      <AssignCard
        jobId={jobId}
        isConfirmStage={isConfirmStage}
        onJobIdChange={onJobIdChange}
        onConfirm={onConfirm}
      />
    );
  }
  if (item.kind === "review_card") {
    const opCode = item.id.slice("review:".length);
    const operation = job?.operations.find((entry) => entry.slice.op_code === opCode);
    if (!operation) return null;
    return (
      <>
        {isFirstReview ? <ReviewSigners /> : null}
        <SpotlightCard className="agent-chat-review-spotlight">
          <ReviewCard operation={operation} />
        </SpotlightCard>
      </>
    );
  }
  if (item.kind === "release_card") return <ReleaseCard job={job} />;
  return null;
}

export function AgentChatView() {
  const pipeline = useAgentPipelineStore();
  const jobs = useWorkbenchStore((state) => state.jobs);
  const job = useWorkbenchStore((state) => state.job);
  const jobId = useWorkbenchStore((state) => state.jobId);
  const refreshJobs = useWorkbenchStore((state) => state.refreshJobs);
  const loadJob = useWorkbenchStore((state) => state.loadJob);
  const generationDrafts = useWorkbenchStore((state) => state.generationDrafts);
  const generationStreaming = useWorkbenchStore((state) => state.generationStreaming);
  const chatStream = useWorkbenchStore((state) => state.chatStream);
  const lastRelease = useWorkbenchStore((state) => state.lastRelease);
  const api = useWorkbenchStore((state) => state.api);
  const fileInput = useRef<HTMLInputElement | null>(null);
  const [attachments, setAttachments] = useState<AgentFileAttachment[]>([]);
  const [productCode, setProductCode] = useState("");
  const [bomVersion, setBomVersion] = useState("");
  const [confirmJobId, setConfirmJobId] = useState("");
  const [dragging, setDragging] = useState(false);
  const [sending, setSending] = useState(false);
  const [sessionsOpen, setSessionsOpen] = useState(true);
  const [workspaceOpen, setWorkspaceOpen] = useState(() => window.innerWidth >= 1440);

  useEffect(() => {
    const syncWorkspace = () => setWorkspaceOpen(window.innerWidth >= 1440);
    window.addEventListener("resize", syncWorkspace);
    return () => window.removeEventListener("resize", syncWorkspace);
  }, []);

  const stages = deriveStages({
    ingestId: pipeline.ingestId,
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
  const activeStage = currentStage(stages);
  const timelineContext = {
    ingestId: pipeline.ingestId,
    ingest: pipeline.ingest,
    uploading: pipeline.uploading,
    suggesting: pipeline.suggesting,
    suggestError: pipeline.suggestError,
    suggestions: pipeline.suggestions,
    confirming: pipeline.confirming,
    job,
    generationStreaming,
    lastRelease,
    transcript: pipeline.transcript,
    drafts: generationDrafts,
    chatStream,
  };
  const items = useMemo(() => buildTimeline(timelineContext), [
    pipeline.ingestId,
    pipeline.ingest,
    pipeline.uploading,
    pipeline.suggesting,
    pipeline.suggestError,
    pipeline.suggestions,
    pipeline.confirming,
    job,
    generationStreaming,
    lastRelease,
    pipeline.transcript,
    generationDrafts,
    chatStream,
  ]);
  const transcriptById = useMemo(() => new Map(pipeline.transcript.map((entry) => [entry.id, entry])), [pipeline.transcript]);
  const firstReviewItem = items.find((item) => item.kind === "review_card");
  const nextUnsignedReviewItem = items.find((item) => {
    if (item.kind !== "review_card") return false;
    const operation = job?.operations.find((entry) => item.id === `review:${entry.slice.op_code}`);
    return !operation?.signoff?.process_engineer || !operation.signoff.quality_engineer;
  });
  const parseRunning = pipeline.uploading || (pipeline.ingestId !== null && pipeline.ingest === null) ||
    pipeline.ingest?.stages.bom.state === "running" ||
    pipeline.ingest?.stages.routing.state === "running" ||
    pipeline.ingest?.stages.model.state === "running";
  const activeGeneration = job?.operations.find((operation) => operation.generation?.state === "running") ??
    job?.operations.find((operation) => operation.generation?.state === "queued");
  const runningItemId = parseRunning
    ? items.find((item) => item.kind === "parse")?.id
    : activeGeneration ? `generate:${activeGeneration.slice.op_code}` : undefined;
  const waitingItemId = !pipeline.ingestId && !pipeline.ingest
    ? items.find((item) => item.kind === "import_card")?.id
    : activeStage === "human_confirm"
      ? items.find((item) => item.kind === "assign_card")?.id
      : activeStage === "human_review"
        ? nextUnsignedReviewItem?.id
        : activeStage === "release"
          ? items.find((item) => item.kind === "release_card")?.id
          : undefined;

  useEffect(() => {
    void refreshJobs();
  }, [refreshJobs]);

  useEffect(() => {
    if (pipeline.ingest) {
      setConfirmJobId(`${pipeline.ingest.product_code}-${pipeline.ingest.bom_version}`);
    } else if (!pipeline.ingestId) {
      setConfirmJobId("");
    }
  }, [pipeline.ingest?.ingest_id, pipeline.ingest?.product_code, pipeline.ingest?.bom_version, pipeline.ingestId]);

  useEffect(() => {
    if (lastRelease) void refreshJobs();
  }, [lastRelease, refreshJobs]);

  function addFiles(files: File[]) {
    const modelFile = [...files].reverse().find((file) => /\.(?:stp|step)$/i.test(file.name));
    if (modelFile) setProductCode(baseName(modelFile));
    setAttachments((previous) => {
      let next = [...previous];
      for (const file of files) {
        const slot = classifySlot(file, next);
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
    return {
      product_code: productCode.trim(),
      bom_version: bomVersion.trim(),
      stp,
      routing,
      bom,
    };
  }

  async function startImport() {
    const upload = currentUpload();
    if (!upload || !api) return false;
    setSending(true);
    try {
      await useAgentPipelineStore.getState().start(upload);
      useAgentPipelineStore.getState().reply("已开始导入解析。");
      return true;
    } catch (error) {
      useAgentPipelineStore.getState().reply(error instanceof Error ? error.message : String(error));
      return false;
    } finally {
      setSending(false);
    }
  }

  async function confirm(jobIdValue: string) {
    useAgentPipelineStore.getState().say(`确认 ${jobIdValue}`);
    try {
      await useAgentPipelineStore.getState().confirm(jobIdValue);
      useAgentPipelineStore.getState().reply(`已确认作业 ${jobIdValue}，Agent 开始逐工序生成。`);
    } catch (error) {
      useAgentPipelineStore.getState().reply(error instanceof Error ? error.message : String(error));
    }
  }

  async function submitCommand(text: string) {
    const value = text.trim();
    const pipelineState = useAgentPipelineStore.getState();
    const workbench = useWorkbenchStore.getState();
    const currentStages = deriveStages({
      ingestId: pipelineState.ingestId,
      ingest: pipelineState.ingest,
      uploading: pipelineState.uploading,
      suggesting: pipelineState.suggesting,
      suggestError: pipelineState.suggestError,
      suggestions: pipelineState.suggestions,
      confirming: pipelineState.confirming,
      job: workbench.job,
      generationStreaming: workbench.generationStreaming,
      lastRelease: workbench.lastRelease,
    });
    const stage = currentStage(currentStages);
    const reviewOperations = items
      .filter((item) => item.kind === "review_card")
      .map((item) => {
        const opCode = item.id.slice("review:".length);
        const operation = workbench.job?.operations.find((candidate) => candidate.slice.op_code === opCode);
        return {
          opCode,
          signed: Boolean(operation?.signoff?.process_engineer && operation.signoff.quality_engineer),
        };
      });
    const command = parseCommand(value, {
      stage,
      defaultJobId:
        pipelineState.ingest
          ? `${pipelineState.ingest.product_code}-${pipelineState.ingest.bom_version}`
          : confirmJobId,
      signerReady: Boolean(pipelineState.signer.pe.trim() && pipelineState.signer.qe.trim()),
      reviewOperations,
    });

    if (command.type === "new") {
      pipelineState.reset();
      setAttachments([]);
      setProductCode("");
      setBomVersion("");
      setConfirmJobId("");
      pipelineState.say(value);
      pipelineState.reply("已新建会话，请附上 STP、BOM 和工艺路线文件。");
      return;
    }

    pipelineState.say(value);
    if (!pipelineState.ingestId && !pipelineState.ingest && currentUpload()) {
      await startImport();
      return;
    }

    try {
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
          pipelineState.reply(`已签署 ${command.opCode}。`);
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

  function renderItem(item: TimelineItem, index: number) {
    const isReview = item.kind === "review_card";
    const isFirstReview = isReview && item.id === firstReviewItem?.id;
    let body: ReactNode;

    if (item.kind === "welcome" || item.kind === "text") {
      body = <TranscriptMessage item={item} entry={transcriptById.get(item.id)} />;
    } else if (item.kind === "parse") {
      body = (
        <StageReasoning
          item={item}
          ingestId={pipeline.ingestId}
          ingest={pipeline.ingest}
          uploading={pipeline.uploading}
        />
      );
    } else if (item.kind === "generate_op") {
      const opCode = item.id.slice("generate:".length);
      const operation = job?.operations.find((entry) => entry.slice.op_code === opCode);
      const generating =
        operation?.generation?.state === "queued" || operation?.generation?.state === "running";
      body = operation ? (
        <div className="agent-chat-card agent-chat-reasoning">
          <div className="agent-chat-card-head">
            <strong className="mono">{opCode}</strong>
            <Badge size="small" variant={operation.generation?.state === "done" ? "success" : "accent"}>
              {operation.generation?.state === "done" ? "完成" : operation.generation?.state ?? "进行中"}
            </Badge>
          </div>
          <Reasoning streaming={Boolean(generating)}>
            <Reasoning.Trigger>{generating ? "Agent 正在生成" : "作业内容"}</Reasoning.Trigger>
            <Reasoning.Content>
              <AnimatedList className="agent-chat-generation-steps" delay={100}>
              <Reasoning.Step label={operation.op_name ?? opCode}>
                {operation.generation?.state === "done" ? "生成完成" : `Agent ${operation.generation?.state ?? "正在准备"}`}
              </Reasoning.Step>
              <Reasoning.Step label="实时草稿">
                <pre className="agent-chat-draft">
                  {generationDrafts[opCode] ?? operation.candidate.instructions_text}
                </pre>
              </Reasoning.Step>
              </AnimatedList>
            </Reasoning.Content>
          </Reasoning>
        </div>
      ) : null;
    } else {
      body = (
        <AgentCardContent
          item={item}
          isFirstReview={isFirstReview}
          attachments={attachments}
          productCode={productCode}
          bomVersion={bomVersion}
          uploading={pipeline.uploading}
          pipelineError={pipeline.error}
          onProductCodeChange={setProductCode}
          onBomVersionChange={setBomVersion}
          onStart={() => {
            useAgentPipelineStore.getState().say("开始导入");
            void startImport();
          }}
          onFiles={addFiles}
          jobId={confirmJobId}
          onJobIdChange={setConfirmJobId}
          isConfirmStage={activeStage === "human_confirm"}
          onConfirm={(newJobId) => void confirm(newJobId)}
          job={job}
        />
      );
    }

    const running = item.id === runningItemId;
    const waiting = item.id === waitingItemId;

    return (
      <Chat.Item
        className="agent-chat-item"
        key={item.id}
        messageId={item.id}
        scrollAnchor={index === items.length - 1}
      >
        <BlurFade className="agent-chat-fade" duration={0.35}>
        <Message
          align={item.role === "user" ? "end" : "start"}
          className="agent-chat-message"
          data-role={item.role}
        >
          <Message.Avatar aria-hidden>
            {item.role === "user" ? "你" : <Bot size={16} />}
          </Message.Avatar>
          <Message.Content>
            <Message.Header>
              <span>{item.role === "user" ? "你" : <ShinyText>Agent</ShinyText>}</span>
              {item.at ? <time dateTime={item.at}>{new Date(item.at).toLocaleTimeString()}</time> : null}
            </Message.Header>
            {running ? <div className="agent-chat-working"><AnimatedShinyText>Agent 思考中…</AnimatedShinyText></div> : null}
            <div className={`agent-chat-card-layer${waiting || running ? " has-beam" : ""}`}>
              {body}
              {waiting || running ? <BorderBeam duration={6} /> : null}
            </div>
          </Message.Content>
        </Message>
        </BlurFade>
      </Chat.Item>
    );
  }

  return (
    <div
      className={`agent-chat-page${dragging ? " is-dragging" : ""}${sessionsOpen ? "" : " sessions-collapsed"}${workspaceOpen ? "" : " workspace-collapsed"}`}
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
      <aside className={`agent-chat-sessions${sessionsOpen ? "" : " is-collapsed"}`} aria-label="作业会话">
        <div className="agent-chat-session-head">
          <strong>Agent 会话</strong>
          <IconButton size={2} aria-label={sessionsOpen ? "收起会话" : "展开会话"} onClick={() => setSessionsOpen(!sessionsOpen)}>
            {sessionsOpen ? <ChevronLeft size={15} /> : <ChevronRight size={15} />}
          </IconButton>
          <button
            className="agent-chat-new-session"
            type="button"
            onClick={() => {
              useAgentPipelineStore.getState().reset();
              setAttachments([]);
              setProductCode("");
              setBomVersion("");
              setConfirmJobId("");
            }}
          >
            新建会话
          </button>
        </div>
        <div className="agent-chat-job-scroll">
          {pipeline.ingestId || pipeline.uploading ? (
            <div className="agent-chat-job-item is-active" aria-current="page">
              <Badge size="small" variant="accent" icon={<Spinner size={1} aria-label="进行中" />}>进行中</Badge>
              <span>{pipeline.ingest?.product_code ?? productCode ?? "新会话"}</span>
              {pipeline.ingest ? <span className="text-muted">BOM {pipeline.ingest.bom_version}</span> : null}
            </div>
          ) : null}
          {jobs.length === 0 && !pipeline.ingestId && !pipeline.uploading ? (
            <p className="agent-chat-empty-jobs">暂无作业</p>
          ) : null}
          {jobs.map((entry) => (
            <button
              className="agent-chat-job-item"
              data-active={entry.job_id === jobId || undefined}
              type="button"
              key={entry.job_id}
              aria-current={entry.job_id === jobId ? "page" : undefined}
              onClick={() => {
                useAgentPipelineStore.getState().reset();
                void loadJob(entry.job_id);
              }}
            >
              <span className="agent-chat-job-status" data-blocked={entry.blocker_count > 0 || undefined} aria-hidden="true" />
              <span className="agent-chat-job-id">{entry.job_id}</span>
              <span className="agent-chat-job-meta">
                <span>BOM {entry.bom_version}</span>
                <Badge size="small" variant={entry.blocker_count > 0 ? "danger" : "success"}>
                  <NumberTicker value={entry.blocker_count} />
                </Badge>
              </span>
            </button>
          ))}
        </div>
      </aside>
      <main className="agent-chat-main">
        <DotPattern />
        <Chat className="agent-chat-thread">
          <Chat.Messages className="agent-chat-messages" aria-label="Agent 对话" autoScroll>
            {items.map(renderItem)}
            <Chat.JumpButton className="agent-chat-jump">跳到最新</Chat.JumpButton>
          </Chat.Messages>
          <Chat.Composer className="agent-chat-composer">
            <PromptInput
              className="agent-chat-prompt"
              status={sending ? "submitted" : "idle"}
              disabled={sending}
              onSubmit={(message, event) => {
                event.currentTarget.reset();
                setSending(true);
                void submitCommand(message.text).finally(() => setSending(false));
              }}
            >
              <PromptInput.Header>
                {attachments.map((attachment) => (
                  <Chat.Attachment
                    className="agent-chat-attachment"
                    key={attachment.id}
                    description={FILE_SLOTS.find((slot) => slot.key === attachment.slot)?.label}
                    onRemove={() => setAttachments((previous) => previous.filter((file) => file.id !== attachment.id))}
                    removeLabel={`移除 ${attachment.file.name}`}
                  >
                    <span className="agent-chat-attachment-name">{attachment.file.name}</span>
                    <Select
                      value={attachment.slot}
                      onValueChange={(value) => setAttachmentSlot(attachment.id, value as FileKey)}
                    >
                      <Select.Trigger size="small" aria-label={`${attachment.file.name} 文件类型`}>
                        <Select.Value />
                      </Select.Trigger>
                      <Select.Content>
                        {FILE_SLOTS.map((slot) => (
                          <Select.Item key={slot.key} value={slot.key}>{slot.label}</Select.Item>
                        ))}
                      </Select.Content>
                    </Select>
                  </Chat.Attachment>
                ))}
              </PromptInput.Header>
              <PromptInput.Textarea
                className="agent-chat-textarea"
                placeholder="输入指令或消息…"
                aria-label="发送给 Agent"
              />
              <PromptInput.Footer className="agent-chat-prompt-footer">
                <IconButton
                  type="button"
                  size={3}
                  aria-label="添加文件"
                  onClick={() => fileInput.current?.click()}
                >
                  <Paperclip size={17} />
                </IconButton>
                <input
                  ref={fileInput}
                  className="agent-chat-hidden-file"
                  type="file"
                  multiple
                  accept=".stp,.step,.xls,.xlsx,.xlsm,.csv,.tsv,.txt,.md"
                  aria-label="选择附件"
                  onChange={(event) => {
                    addFiles(Array.from(event.target.files ?? []));
                    event.target.value = "";
                  }}
                />
                <ShimmerButton type="submit" aria-label="发送" disabled={sending}>
                  <Send size={14} aria-hidden="true" />
                  发送
                </ShimmerButton>
              </PromptInput.Footer>
            </PromptInput>
          </Chat.Composer>
        </Chat>
      </main>
      <StageProgress
        active={activeStage}
        statuses={stages}
        job={job}
        ingest={pipeline.ingest}
        attachments={attachments}
        open={workspaceOpen}
        onToggle={() => setWorkspaceOpen(!workspaceOpen)}
      />
    </div>
  );
}
