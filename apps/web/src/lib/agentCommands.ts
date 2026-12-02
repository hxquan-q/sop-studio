import type { StageId } from "./agentPipeline";

export interface AgentCommandContext {
  stage: StageId;
  generationFailed?: boolean;
  hasReleasedPackage?: boolean;
  defaultJobId: string;
  signerReady: boolean;
  reviewOperations: Array<{ opCode: string; signed: boolean }>;
}

export type AgentCommand =
  | { type: "accept_all" }
  | { type: "reject_all" }
  | { type: "confirm"; jobId: string }
  | { type: "sign"; opCode: string }
  | { type: "adopt"; opCode: string }
  | { type: "release" }
  | { type: "download" }
  | { type: "new" }
  | { type: "revise"; opCode: string; text: string }
  | { type: "reply"; text: string };

const OP_CODE = "([A-Za-z]{1,4}\\d+[A-Za-z0-9.-]*)";

function waitingFor({ stage, generationFailed }: AgentCommandContext): string {
  switch (stage) {
    case "import":
      return "我正在等待 STP、BOM 和工艺路线文件。";
    case "agent_parse":
      return "我正在解析 BOM、工艺路线和 3D 模型。";
    case "agent_assign":
      return "我正在等待 Agent 完成物料匹配。";
    case "human_confirm":
      return "我正在等待你确认物料分配并生成工序。";
    case "agent_generate":
      return generationFailed
        ? "有工序生成失败，请在「逐工序生成」卡片中查看原因或重新生成。"
        : "Agent 正在逐工序生成作业内容。";
    case "human_review":
      return "我正在等待你逐工序验收；可发送“修订 OPxx 内容”或“签署 OPxx”。";
    case "release":
      return "我正在等待放行导出或下载 XLSX。";
  }
}

function isAssignmentStage(stage: StageId) {
  return stage === "human_confirm";
}

function canReviewOperations({ stage, generationFailed }: AgentCommandContext) {
  return stage === "human_review" || (stage === "agent_generate" && generationFailed === true);
}

function reply(text: string): AgentCommand {
  return { type: "reply", text };
}

function resolveOperation(opCode: string, ctx: AgentCommandContext): string | null {
  return ctx.reviewOperations.find((operation) => operation.opCode.toLowerCase() === opCode.toLowerCase())?.opCode ?? null;
}

export function parseCommand(text: string, ctx: AgentCommandContext): AgentCommand {
  const input = text.trim();

  if (/^(?:\/?新建(?:会话)?|\/?new)$/i.test(input)) return { type: "new" };
  if (/^(?:\/?全部采纳|\/?accept\s+all)$/i.test(input)) {
    return isAssignmentStage(ctx.stage) ? { type: "accept_all" } : reply(waitingFor(ctx));
  }
  if (/^(?:\/?全部拒绝|\/?reject\s+all)$/i.test(input)) {
    return isAssignmentStage(ctx.stage) ? { type: "reject_all" } : reply(waitingFor(ctx));
  }

  const confirmMatch = /^(?:\/?确认|\/?confirm)(?:\s+(.+))?$/i.exec(input);
  if (confirmMatch) {
    if (!isAssignmentStage(ctx.stage)) return reply(waitingFor(ctx));
    const jobId = confirmMatch[1]?.trim() || ctx.defaultJobId.trim();
    return jobId ? { type: "confirm", jobId } : reply("请填写作业号后再确认。");
  }

  const signMatch = new RegExp(`^(?:\\/?签署|\\/?sign)\\s+${OP_CODE}$`, "i").exec(input);
  if (signMatch) {
    if (!canReviewOperations(ctx)) return reply(waitingFor(ctx));
    const opCode = resolveOperation(signMatch[1]!, ctx);
    if (!opCode) return reply(`未找到工序 ${signMatch[1]}`);
    if (!ctx.signerReady) return reply("请先填写 PE 和 QE 签署人");
    return { type: "sign", opCode };
  }

  const adoptMatch = new RegExp(`^(?:\\/?采纳|\\/?adopt)\\s+${OP_CODE}$`, "i").exec(input);
  if (adoptMatch) {
    if (!canReviewOperations(ctx)) return reply(waitingFor(ctx));
    const opCode = resolveOperation(adoptMatch[1]!, ctx);
    return opCode ? { type: "adopt", opCode } : reply(`未找到工序 ${adoptMatch[1]}`);
  }

  if (/^(?:\/?放行|\/?release)$/i.test(input)) {
    return ctx.stage === "release" ? { type: "release" } : reply(waitingFor(ctx));
  }

  if (/^(?:\/?下载(?:\s+XLSX)?|\/?download(?:\s+XLSX)?)$/i.test(input)) {
    return ctx.stage === "release" || ctx.hasReleasedPackage ? { type: "download" } : reply(waitingFor(ctx));
  }

  const explicitRevision = new RegExp(`^(?:\\/?修订|\\/?revise)\\s+${OP_CODE}\\s+(.+)$`, "i").exec(input);
  if (explicitRevision) {
    if (!canReviewOperations(ctx)) return reply(waitingFor(ctx));
    const opCode = resolveOperation(explicitRevision[1]!, ctx);
    const revision = explicitRevision[2];
    if (!opCode) return reply(`未找到工序 ${explicitRevision[1]}`);
    if (!revision) return reply(waitingFor(ctx));
    return {
      type: "revise",
      opCode,
      text: revision.trim(),
    };
  }

  return reply(waitingFor(ctx));
}

const COMMAND_ARGUMENT = "[\\p{L}\\d][\\p{L}\\d._-]*";
const EXPLICIT_COMMAND = new RegExp(
  `^\\/?(?:新建(?:会话)?|new|全部采纳|accept\\s+all|全部拒绝|reject\\s+all|确认(?:\\s+${COMMAND_ARGUMENT})?|confirm(?:\\s+${COMMAND_ARGUMENT})?|签署\\s+${OP_CODE}|sign\\s+${OP_CODE}|采纳\\s+${OP_CODE}|adopt\\s+${OP_CODE}|修订\\s+${OP_CODE}\\s+.+|revise\\s+${OP_CODE}\\s+.+|放行|release|下载(?:\\s+XLSX)?|download(?:\\s+XLSX)?)$`,
  "iu",
);

export function isExplicitCommand(text: string): boolean {
  return EXPLICIT_COMMAND.test(text.trim());
}
