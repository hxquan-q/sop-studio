import {
  Activity, ArrowUpRight, Check, ChevronRight, CircleAlert, CircleCheck, CircleMinus, Copy, FileSpreadsheet, FileText, GitMerge, Hourglass, Image,
  ListChecks, LoaderCircle, MessageCircleQuestion, OctagonX, PenLine, ShieldAlert, Square, Undo2, Unplug, Users,
} from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type MouseEvent, type RefObject } from "react";
import { Markdown } from "@/components/markdown";
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter,
  AlertDialogHeader, AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Attachment, AttachmentContent, AttachmentDescription, AttachmentMedia, AttachmentTitle } from "@/components/ui/attachment";
import { Badge } from "@/components/ui/badge";
import { Bubble, BubbleContent } from "@/components/ui/bubble";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Input } from "@/components/ui/input";
import { Message, MessageContent, MessageFooter, MessageHeader } from "@/components/ui/message";
import { Separator } from "@/components/ui/separator";
import { MessageScrollerItem, useMessageScroller } from "@/components/ui/message-scroller";
import { Progress } from "@/components/ui/progress";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { Trace, TraceDescription, TraceIcon, TraceLine, TraceTitle } from "@/components/ui/trace";
import { WorkbenchStatus } from "@/components/workbench";
import { cn } from "@/lib/utils";
import { BrandMark } from "../shell/BrandMark";
import { ApiError } from "../lib/api";
import { answerQuestion, approvePlan, cancelImport, cancelRender, engineerName, rememberEngineer, resumeTurn, revertTurn, stopSubAgent } from "../lib/chat";
import { formatBytes, panelPositionLabel, sourceKindLabels } from "../lib/labels";
import { projectRouteHref, routeHref, selectedProjectId, type Route } from "../lib/route";
import { mappedCell } from "../lib/worksheetCell";
import type { Actor } from "../model/Actor";
import type { AnswerChoice } from "../model/AnswerChoice";
import type { CadSelectionQuestion } from "../model/CadSelectionQuestion";
import type { Turn } from "../model/Turn";
import type { UserMessage } from "../model/UserMessage";
import { CadCandidatePreviewDialog } from "../pages/operation/CadCandidatePreviewDialog";
import { measuredProgress, partialFigures, renderEvidence, renderJobEvidence, toolState, type ToolPhase } from "./executionStatus";
import { focusLabel, formatDuration, modeLabels, pageOperation, relativeTime, subAgentName, type Workspace } from "./labels";
import { ArtifactCard, ArtifactLink, describeArtifact, type WorkbookLanding } from "./ArtifactCard";
import { changedPages, questionCanBeAnswered, thoughtSeconds, type AgentView, type Block, type Replay, type ToolCall, type TurnView } from "./replay";
import { ToolTrace } from "./ToolTrace";
import { PanelPreview, panelArtifacts } from "./PanelPreview";
import { ArtifactList, type OpenImage } from "./StudioFiles";
import { SentReferences, type SentReferenceVisit } from "./SentReferences";
import { sentReferenceEvidence } from "./sentReferenceEvidence";
import { controlPending, useControlRequest } from "./useControlRequest";
import { blockAnchorId, blockedCadQuestionDestination, handoffWorkbook, turnGroups, userMessageId, type TranscriptDestination } from "./turnNavigation";

/** 对话记录里各张卡片要用到的上下文和操作。 */
export type ThreadContext = {
  onOpenImage?: OpenImage;
  ws?: Workspace;
  cid?: string;
  conversationProject?: string;
  conversationLoaded?: boolean;
  activeProjectId?: string;
  state: Replay;
  feedAvailable: boolean;
  turns: Turn[];
  currentPage?: string;
  onOpenChangePage?: (anchor: HTMLAnchorElement) => void;
  /** 跑一个操作，失败时在输入框上方提示。 */
  run: (action: () => Promise<unknown>) => Promise<boolean>;
  canRecover: boolean;
  stopping: boolean;
  onStop: () => void;
  restoreRequest: (message: UserMessage) => void;
  onReviseDraft?: (revision: number) => void;
  editPlan: () => void;
  onNavigate: (route: Route, projectId?: string, workbook?: WorkbookLanding) => void;
  onNavigateReference?: (request: SentReferenceVisit) => void;
  unavailableQuestion?: (questionId: string) => boolean;
  hasCadConflict?: (questionId: string) => boolean;
  onCadConflict?: (questionId: string) => void;
  onLocateQuestion?: (target: TranscriptDestination, projectId?: string) => void;
  cadReplyPending?: (questionId: string) => boolean;
  onCadReplyPending?: (questionId: string, pending: boolean) => void;
};

export function Thread({ ctx }: { ctx: ThreadContext }) {
  const current = ctx.state.items.findLast((item) => item.kind === "turn");
  return (
    <>
      {ctx.state.items.map((item) => item.kind === "turn"
        ? <TurnItems key={item.turn.id} turn={item.turn} ctx={ctx} current={item === current} />
        : (
          <MessageScrollerItem key={item.block.key} messageId={item.block.key}>
            <Message>
              <MessageContent><BlockView block={item.block} ctx={ctx} live={false} last={false} /></MessageContent>
            </Message>
          </MessageScrollerItem>
        ))}
    </>
  );
}

function TurnItems({ turn, ctx, current }: { turn: TurnView; ctx: ThreadContext; current: boolean }) {
  const live = ctx.feedAvailable && ctx.state.running?.id === turn.id && !ctx.state.stalled;
  const groups = turnGroups(turn);
  const handoff = current ? handoffWorkbook(turn, ctx) : undefined;
  const revision = handoff?.artifact.kind === "workbook" ? handoff.artifact.workbook.revision : undefined;
  const recoverTool = turn.outcome?.kind === "completed" && ctx.canRecover && turn.message.text.trim() && turn.parts.some((block) =>
    block.kind === "tools" && block.calls.some((call) => !settledCall(call) ||
      renderEvidence(call, ctx.state.jobs, ctx.feedAvailable)?.needsReview));
  const tail = groups.length - 1;
  const firstAgent = groups.findIndex((group) => group.kind === "agent");

  return (
    <div data-slot="turn-item" className="contents">
      <UserItem id={userMessageId(turn.id)} message={turn.message} ctx={ctx} />
      {groups.map((group, i) => {
        if (group.kind === "steer") return <UserItem key={group.key} id={group.key} message={group.message} ctx={ctx} />;
        if (group.kind === "compacted") {
          return (
            <MessageScrollerItem key={group.key} messageId={group.key}>
              <div className="flex min-w-0 items-center gap-2 text-xs text-muted-foreground">
                <Separator className="min-w-0 flex-1" /><span>上下文已整理</span><Separator className="min-w-0 flex-1" />
              </div>
            </MessageScrollerItem>
          );
        }
        const isTail = i === tail;
        return (
          <MessageScrollerItem key={group.key} messageId={group.key}>
            <Message className={isTail ? "group/turn" : undefined}>
              <MessageContent className="gap-2.5 @min-[32rem]/agent:gap-3">
                {i === firstAgent && <MessageHeader className="min-w-0 flex-wrap gap-2 px-0 text-xs font-normal">
                  <BrandMark className="size-6 rounded-md [&_svg]:size-3.5" />
                  <span className="text-[13px] font-semibold tracking-[-0.01em] text-foreground">SOP Agent</span>
                  <span className="rounded-full bg-muted px-2 py-0.5 text-[11px] text-muted-foreground">{modeLabels[turn.mode]}</span>
                </MessageHeader>}
                <TurnBlocks blocks={handoff ? group.blocks.filter((block) => block !== handoff) : group.blocks}
                  ctx={ctx} live={live} isTail={isTail} turn={turn} />
                {isTail && live && !ctx.stopping && !turn.executionObserved && group.blocks.length === 0 && <Trace>
                  <TraceLine>
                    <TraceIcon><LoaderCircle className="text-primary motion-safe:animate-spin" /></TraceIcon>
                    <TraceTitle>已接收，等待执行</TraceTitle>
                  </TraceLine>
                </Trace>}
                {isTail && turn.outcome && turn.writes.length > 0 && <Changes turn={turn} ctx={ctx} />}
                {isTail && turn.outcome && turn.outcome.kind !== "completed" && <TurnRecovery turn={turn} ctx={ctx} />}
                {isTail && recoverTool && <div role="group" aria-label="未完成的工具操作" className="flex min-w-0 flex-wrap items-center justify-between gap-2 rounded-md border bg-muted/30 px-2.5 py-2">
                  <span className="text-xs text-muted-foreground">有工具未完成或结果未确认</span>
                  <Button type="button" size="xs" variant="outline" onClick={() => ctx.restoreRequest(turn.message)}>编辑此轮请求</Button>
                </div>}
                {isTail && handoff && ctx.ws && (
                  <section aria-label="本轮产物" id={blockAnchorId(turn.id, handoff.key)} tabIndex={-1}
                    className="min-w-0 rounded-lg focus-visible:ring-2 focus-visible:ring-ring">
                    <ArtifactCard artifact={handoff.artifact} ws={ctx.ws} onNavigate={ctx.onNavigate} primaryDownload />
                  </section>
                )}
                {isTail && turn.outcome && <MessageFooter className="flex-wrap gap-1.5 px-0 text-xs font-normal tabular-nums wrap-anywhere">
                  <span className="inline-flex opacity-0 transition-opacity group-hover/turn:opacity-100 focus-within:opacity-100 motion-reduce:transition-none">
                    <CopyReply text={replyText(turn)} />
                  </span>
                  <span>{turnFooter(turn)}</span>
                  {turn.finishedAt && <span title={turn.finishedAt}>{relativeTime(turn.finishedAt)}</span>}
                  {revision && ctx.onReviseDraft && (
                    <Button type="button" size="xs" variant="ghost" className="ml-auto text-primary"
                      onClick={() => ctx.onReviseDraft?.(revision)}>
                      <PenLine data-icon="inline-start" />{`对照 R${revision} 继续修改`}
                    </Button>
                  )}
                </MessageFooter>}
              </MessageContent>
            </Message>
          </MessageScrollerItem>
        );
      })}
    </div>
  );
}

function turnFooter(turn: TurnView) {
  const parts = [turn.model.model];
  const elapsed = turn.finishedAt && Date.parse(turn.finishedAt) - Date.parse(turn.startedAt);
  if (typeof elapsed === "number" && elapsed >= 0) {
    parts.push(`用时 ${formatDuration(elapsed)}`);
    const chars = replyText(turn).replace(/\s+/g, "").length;
    if (chars > 0) {
      const seconds = Math.max(1, elapsed / 1000);
      parts.push(`约 ${Math.max(1, Math.round(chars / seconds))} 字/秒`);
    }
  }
  const pages = changedPages(turn.writes).length;
  if (pages) parts.push(`改了 ${pages} 页`);
  return parts.join(" · ");
}

/** 本轮主 Agent 的公开回复，插话前后的各段按先后接起来。 */
function replyText(turn: TurnView) {
  return turn.parts.flatMap((part) => part.kind === "reply" && part.text.trim() ? [part.text.trim()] : []).join("\n\n");
}

function CopyReply({ text }: { text: string }) {
  const [result, setResult] = useState<"copied" | "failed">();
  useEffect(() => {
    if (result !== "copied") return;
    const timer = setTimeout(() => setResult(undefined), 2000);
    return () => clearTimeout(timer);
  }, [result]);
  if (!text) return null;
  const label = result === "copied" ? "已复制回复" : result === "failed" ? "复制失败" : "复制回复";
  return (
    <>
      <span aria-live="polite" aria-atomic="true"
        className={result === "failed" ? "order-last basis-full text-destructive" : "sr-only"}>
        {result === "failed" ? "无法自动复制，请选中回复文字手动复制。" : result === "copied" ? label : ""}
      </span>
      <Tooltip>
        <TooltipTrigger asChild>
          <Button type="button" size="icon-xs" variant="ghost" aria-label={label}
            className={cn("-ml-1 text-muted-foreground", result === "failed" && "text-destructive hover:text-destructive")}
            onClick={async () => {
              try {
                await navigator.clipboard.writeText(text);
                setResult("copied");
              } catch {
                setResult("failed");
              }
            }}>
            {result === "copied" ? <Check /> : result === "failed" ? <CircleAlert /> : <Copy />}
          </Button>
        </TooltipTrigger>
        <TooltipContent>{label}</TooltipContent>
      </Tooltip>
    </>
  );
}

function useNow(ticking: boolean) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!ticking) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [ticking]);
  return now;
}

function ThoughtTrace({ block, live, last }: {
  block: Extract<Block, { kind: "thought" }>; live: boolean; last: boolean;
}) {
  const secs = thoughtSeconds(block);
  const processing = live && last && secs === undefined;
  const now = useNow(processing);
  const started = Date.parse(block.startedAt);
  const liveSecs = processing && Number.isFinite(started) ? Math.max(0, Math.floor((now - started) / 1000)) : undefined;
  const shown = secs ?? liveSecs;
  return (
    <Trace>
      <TraceLine role={processing ? "status" : undefined}>
        <TraceIcon>{processing
          ? <LoaderCircle className="text-primary motion-safe:animate-spin" /> : <Activity />}</TraceIcon>
        <TraceTitle className={processing ? "tool-call-shimmer-text" : undefined}>{processing ? "模型处理中" : "模型处理"}</TraceTitle>
        {shown !== undefined && <TraceDescription>{`${shown} 秒`}</TraceDescription>}
      </TraceLine>
    </Trace>
  );
}

/** 折叠后保留最后一个公开工具标题；不从调用参数或输出推断工作结果。 */
function ProcessDigest({ blocks, phase, ctx, live }: { blocks: Block[]; phase: ToolPhase; ctx: ThreadContext; live: boolean }) {
  const now = useNow(live);
  const calls = blocks.flatMap((block) => block.kind === "tools" ? block.calls : []);
  const spans = blocks.flatMap((block) => block.kind === "thought" ? [[block.startedAt, block.endedAt]]
    : block.kind === "tools" ? block.calls.map((call) => [call.startedAt, call.finishedAt]) : []);
  const starts = spans.map(([at]) => Date.parse(at ?? "")).filter(Number.isFinite);
  const ends = spans.map(([, at]) => Date.parse(at ?? "")).filter(Number.isFinite);
  const start = starts.length ? Math.min(...starts) : undefined;
  const end = live ? now : ends.length ? Math.max(...ends) : undefined;
  const elapsed = start !== undefined && end !== undefined && end >= start ? end - start : undefined;
  let failed = 0;
  let blocked = 0;
  let returned = 0;
  for (const call of calls) {
    const state = toolState(call, phase);
    if (state === "failed" || renderEvidence(call, ctx.state.jobs, ctx.feedAvailable)?.kind === "failed") failed += 1;
    else if (state === "blocked") blocked += 1;
    else if (state === "returned") returned += 1;
  }
  const current = live ? calls.findLast((call) => !call.outcome)?.title : calls.at(-1)?.title;
  return (
    <>
      {current && <span className={cn("min-w-0 max-w-full flex-1 truncate text-foreground", !live && "group-open/process:hidden", live && "tool-call-shimmer-text")}
        title={current}>{current}</span>}
      {calls.length > 0 && <span className="shrink-0 tabular-nums group-open/process:hidden">工具 {calls.length} 次</span>}
      {/* summary 是可聚焦控件，每秒改名会让读屏反复朗读；运行状态由标题栏的状态播报。 */}
      {elapsed !== undefined && <span aria-hidden={live || undefined} className="shrink-0 tabular-nums">{formatDuration(elapsed)}</span>}
      {failed > 0 && <WorkbenchStatus tone="danger">{`失败 ${failed}`}</WorkbenchStatus>}
      {blocked > 0 && <WorkbenchStatus tone="warning">{`待处理 ${blocked}`}</WorkbenchStatus>}
      {returned > 0 && <WorkbenchStatus tone="neutral">{`已退回 ${returned}`}</WorkbenchStatus>}
    </>
  );
}

/** 正常返回，或被 Studio 连同原因退回给 Agent：都不需要工程师接手。 */
function settledCall(call: ToolCall) {
  const state = toolState(call, "settled");
  return state === "done" || state === "returned";
}

function UserItem({ id, message, ctx }: { id: string; message: UserMessage; ctx: ThreadContext }) {
  const { scrollToMessage } = useMessageScroller();
  const references = sentReferenceEvidence(message.mentions ?? [], { workspace: ctx.ws, owner: ctx.conversationProject, activeProjectId: ctx.activeProjectId,
    conversationLoaded: Boolean(ctx.conversationLoaded && ctx.cid) });
  const editable = ctx.canRecover && Boolean(message.text.trim());
  return (
    <MessageScrollerItem messageId={id} id={id} tabIndex={-1} className="group/user rounded-md focus-visible:ring-2 focus-visible:ring-ring">
      <Message align="end">
        <MessageContent className="items-end">
          {message.focus && (
            <MessageHeader className="gap-1 px-0 font-normal">
              <FileText className="size-3" />{focusLabel(ctx.ws, message.focus)}
            </MessageHeader>
          )}
          {message.attachments.map((file) => (
            <Attachment key={file.id} size="xs">
              <AttachmentMedia><FileSpreadsheet /></AttachmentMedia>
              <AttachmentContent>
                <AttachmentTitle>{file.name}</AttachmentTitle>
                <AttachmentDescription>{formatBytes(file.bytes)}</AttachmentDescription>
              </AttachmentContent>
            </Attachment>
          ))}
          {message.text.trim() && <Bubble variant="muted" align="end" className="max-w-[94%] @min-[32rem]/agent:max-w-[84%]">
            <BubbleContent className="rounded-xl rounded-br-sm border border-border/60 bg-secondary/90 px-3 py-2 text-[13px]/5 whitespace-pre-wrap text-foreground shadow-none wrap-anywhere dark:bg-secondary">{message.text}</BubbleContent>
          </Bubble>}
          {message.text.trim() && (
            <div className="-mt-0.5 flex items-center gap-0.5 opacity-0 transition-opacity group-hover/user:opacity-100 focus-within:opacity-100 motion-reduce:transition-none">
              <CopyMessage text={message.text} />
              {editable && (
                <Button type="button" size="icon-xs" variant="ghost" aria-label="填入输入框" title="填入输入框"
                  className="text-muted-foreground" onClick={() => ctx.restoreRequest(message)}>
                  <PenLine />
                </Button>
              )}
            </div>
          )}
          <SentReferences entries={references} navigate={ctx.onNavigateReference ?? (({ destination }) => ctx.onNavigate(destination))}
            onInspect={() => scrollToMessage(id, { align: "nearest", behavior: "instant" })} />
        </MessageContent>
      </Message>
    </MessageScrollerItem>
  );
}

function CopyMessage({ text }: { text: string }) {
  const [result, setResult] = useState<"copied" | "failed">();
  useEffect(() => {
    if (result !== "copied") return;
    const timer = setTimeout(() => setResult(undefined), 2000);
    return () => clearTimeout(timer);
  }, [result]);
  return (
    <>
      <span aria-live="polite" aria-atomic="true"
        className={result === "failed" ? "order-last basis-full text-destructive" : "sr-only"}>
        {result === "failed" ? "无法自动复制，请选中消息文字手动复制。" : result === "copied" ? "已复制消息" : ""}
      </span>
      <Button type="button" size="icon-xs" variant="ghost" aria-label="复制消息" title="复制消息"
        className={cn("text-muted-foreground", result === "failed" && "text-destructive hover:text-destructive")}
        onClick={async () => {
          try {
            await navigator.clipboard.writeText(text);
            setResult("copied");
          } catch {
            setResult("failed");
          }
        }}>
        {result === "copied" ? <Check /> : result === "failed" ? <CircleAlert /> : <Copy />}
      </Button>
    </>
  );
}

function locateCadQuestion(ctx: ThreadContext, call: ToolCall) {
  if (!ctx.onLocateQuestion || !blockedCadQuestionDestination(ctx, call)) return undefined;
  return () => {
    const destination = blockedCadQuestionDestination(ctx, call);
    if (destination) ctx.onLocateQuestion?.(destination, call.cadQuestion?.projectId);
  };
}

function isProcess(block: Block) {
  return block.kind === "thought" || block.kind === "permissionDenied" || block.kind === "tools" || block.kind === "job" || block.kind === "agents";
}

function TurnBlocks({ blocks, ctx, live, isTail, turn }: {
  blocks: Block[]; ctx: ThreadContext; live: boolean; isTail: boolean; turn: TurnView;
}) {
  const groups: { key: string; kind: "process" | "outputs" | "other"; blocks: Block[] }[] = [];
  for (const block of blocks) {
    const kind = isProcess(block) ? "process" : block.kind === "artifact" ? "outputs" : "other";
    const previous = groups.at(-1);
    if (kind !== "other" && previous?.kind === kind) previous.blocks.push(block);
    else groups.push({ key: block.key, kind, blocks: [block] });
  }

  const phase: ToolPhase = live ? "live" : ctx.state.running?.id !== turn.id ? "settled" : ctx.feedAvailable ? "paused" : "unsynced";
  function renderBlock(block: Block) {
    const last = isTail && blocks.at(-1) === block;
    const anchor = blockAnchorId(turn.id, block.key);
    if (block.kind === "ask") return <BlockView key={block.key} block={block} ctx={ctx} live={live} last={last} turn={turn} />;
    if (block.kind === "tools") return <ToolTrace key={block.key} calls={block.calls} phase={phase} jobs={ctx.state.jobs} connected={ctx.feedAvailable}
      anchor={anchor} questionAction={(call) => locateCadQuestion(ctx, call)} />;
    return (
      <div key={block.key} id={anchor} tabIndex={-1} className="min-w-0 rounded-md focus-visible:ring-2 focus-visible:ring-ring">
        <BlockView block={block} ctx={ctx} live={live} last={last} turn={turn} />
      </div>
    );
  }

  return groups.map((group, index) => {
    if (group.kind === "process") {
      const settled = turn.outcome?.kind === "completed" && group.blocks.every((block) =>
        block.kind === "thought" || (block.kind === "tools" && block.calls.every(settledCall)));
      const running = live && isTail && index === groups.length - 1;
      return (
        <details key={group.key} aria-label="执行记录" open={!settled}
          className="group/process min-w-0 rounded-lg border border-border bg-card">
          <summary className="flex min-h-9 min-w-0 cursor-pointer list-none items-center gap-2 rounded-lg px-3 py-2 text-xs text-muted-foreground outline-none hover:bg-muted/50 focus-visible:ring-2 focus-visible:ring-ring [&::-webkit-details-marker]:hidden">
            {running
              ? <LoaderCircle aria-hidden="true" className="size-3.5 shrink-0 text-primary motion-safe:animate-spin" />
              : <Activity aria-hidden="true" className="size-3.5 shrink-0" />}
            <span className="shrink-0 font-medium text-foreground">执行记录</span>
            <span className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2.5 gap-y-1">
              <ProcessDigest blocks={group.blocks} phase={phase} ctx={ctx} live={running} />
            </span>
            <ChevronRight aria-hidden="true" className="ml-auto size-3.5 shrink-0 transition-transform group-open/process:rotate-90" />
          </summary>
          <div className="mx-2.5 mb-2 flex min-w-0 flex-col gap-1.5 border-l pl-2.5">{group.blocks.map(renderBlock)}</div>
        </details>
      );
    }
    if (group.kind === "outputs") {
      if (!ctx.cid || !ctx.ws || ctx.conversationProject !== ctx.ws.projectId) return null;
      return (
        <section key={group.key} aria-label="本轮产物" className="flex min-w-0 flex-col gap-2">
          <div className="flex items-center gap-1.5 text-xs font-semibold text-muted-foreground">
            <FileSpreadsheet aria-hidden="true" className="size-3.5" />本轮产物
          </div>
          {group.blocks.map(renderBlock)}
        </section>
      );
    }
    const [block] = group.blocks;
    return block && renderBlock(block);
  });
}

function BlockView({ block, ctx, live, last, turn, toolPhase }: {
  block: Block;
  ctx: ThreadContext;
  /** 这段所属的一轮或子 Agent 还在跑。 */
  live: boolean;
  /** 是本轮最后一段，写着的回复带光标。 */
  last: boolean;
  turn?: TurnView;
  toolPhase?: ToolPhase;
}) {
  switch (block.kind) {
    case "thought":
      return <ThoughtTrace block={block} live={live} last={last} />;
    case "permissionDenied":
      return <Trace><TraceLine>
        <TraceIcon><ShieldAlert className="text-warning" /></TraceIcon>
        <TraceTitle className="whitespace-normal wrap-anywhere">权限请求已被 Studio 拒绝</TraceTitle>
      </TraceLine></Trace>;
    case "files":
      return ctx.cid === block.conversationId && ctx.conversationProject === ctx.ws?.projectId && ctx.ws
        ? <ArtifactList files={block.files.filter((file) => file.projectId === ctx.ws?.projectId)} onOpen={ctx.onOpenImage} /> : null;
    case "artifact":
      return ctx.cid && ctx.cid === block.conversationId && ctx.conversationProject === ctx.ws?.projectId && ctx.ws
        ? <ArtifactCard artifact={block.artifact} ws={ctx.ws} onNavigate={ctx.onNavigate} /> : null;
    case "reply":
      return <Markdown streaming={live && last}>{block.text}</Markdown>;
    case "tools":
      return <ToolTrace calls={block.calls} phase={toolPhase ?? (live ? "live" : "settled")} jobs={ctx.state.jobs}
        connected={ctx.feedAvailable} questionAction={(call) => locateCadQuestion(ctx, call)} />;
    case "agents":
      return <Agents ids={block.ids} ctx={ctx} />;
    case "job":
      return <Job jobKey={block.jobKey} ctx={ctx} />;
    case "ask":
      return <Ask questionId={block.questionId} ctx={ctx} />;
    case "plan":
      return <Plan block={block} ctx={ctx} />;
    case "stall":
      return <Stall block={block} ctx={ctx} />;
    case "error":
      return turn?.outcome?.kind === "failed" ? null : <ErrorNotice provider={Boolean(block.provider)} ctx={ctx} />;
  }
}

// 子 Agent

const AGENT_TONES = {
  running: "text-primary",
  completed: "text-success",
  stopped: "text-muted-foreground",
  failed: "text-destructive",
} as const;

function Agents({ ids, ctx }: { ids: string[]; ctx: ThreadContext }) {
  const views = ids.flatMap((id) => {
    const view = ctx.state.agents[id];
    return view ? [{ id, view }] : [];
  });
  const completed = views.filter(({ view }) => view.info.state.kind === "completed").length;
  return (
    <div className="flex flex-col gap-2" role="list" aria-label="子 Agent">
      {views.length >= 2 && (
        <div className="flex items-center gap-2 px-1 text-xs text-muted-foreground">
          <Users aria-hidden="true" className="size-3.5" />
          <span className="min-w-0 truncate">{`并行协同 · ${completed}/${views.length} 完成`}</span>
        </div>
      )}
      {views.map(({ id, view }) => <AgentCard key={id} id={id} view={view} ctx={ctx} />)}
    </div>
  );
}

function AgentCard({ id, view, ctx }: { id: string; view: AgentView; ctx: ThreadContext }) {
  const { info, blocks } = view;
  const name = subAgentName(ctx.ws, info);
  const running = ctx.feedAvailable && info.state.kind === "running";
  const now = useNow(running);
  const fallbackStart = useRef(Date.now());
  const stamps = blocks.flatMap((block) => {
    if (block.kind === "thought") return [block.startedAt, block.endedAt].filter((value): value is string => Boolean(value));
    if (block.kind === "tools") return block.calls.flatMap((call) => [call.startedAt, call.finishedAt].filter((value): value is string => Boolean(value)));
    return [];
  }).map((value) => Date.parse(value)).filter(Number.isFinite);
  const started = stamps.length ? Math.min(...stamps) : fallbackStart.current;
  const ended = running ? now : stamps.length ? Math.max(...stamps) : started;
  const elapsed = ended >= started ? ended - started : undefined;
  const lastTool = blocks.findLast((b) => b.kind === "tools");
  const sub = info.state.kind === "running"
    ? (lastTool?.kind === "tools" ? lastTool.calls.at(-1)?.title : undefined) ?? "进行中"
    : info.state.kind === "completed"
      ? info.scope.kind === "review" ? "复核完毕" : `改了 ${info.state.pages.length} 页 · ${info.state.cells} 格`
      : info.state.kind === "stopped" ? "已停止" : "执行失败";
  const firstPage = info.state.kind === "completed" ? info.state.pages[0] : undefined;
  const operationId = firstPage === undefined ? undefined : pageOperation(ctx.ws, firstPage).operationId;
  const C = info.state.kind === "completed" ? CircleCheck : info.state.kind === "stopped" ? CircleMinus : OctagonX;
  const hasReply = blocks.some((b) => b.kind === "reply");
  const role = info.scope.kind === "review" ? "复核" : "起草";
  return (
    <Collapsible role="listitem" data-state-kind={info.state.kind}
      className="group/agent rounded-lg border border-border/70 bg-card/70 text-sm">
      <div className="flex items-center gap-2 px-3 py-2">
        <CollapsibleTrigger className="flex min-w-0 flex-1 items-center gap-2 rounded-md text-left outline-none focus-visible:ring-3 focus-visible:ring-ring/50">
          <ChevronRight className="size-4 shrink-0 text-muted-foreground transition-transform group-data-[state=open]/agent:rotate-90" />
          {running
            ? <span aria-hidden="true" className="relative flex size-2.5 shrink-0 items-center justify-center">
                <span className="absolute inline-flex size-full rounded-full bg-primary opacity-60 motion-safe:animate-ping" />
                <span className="relative inline-flex size-2 rounded-full bg-primary" />
              </span>
            : <C className={cn("size-4 shrink-0", AGENT_TONES[info.state.kind])} />}
          <span className="shrink-0 rounded-full bg-muted px-1.5 py-0.5 text-[10px] font-medium text-muted-foreground">{role}</span>
          <span className="min-w-0 text-xs font-medium wrap-anywhere">{name}</span>
          <span className={cn("min-w-0 truncate text-xs text-muted-foreground", info.state.kind === "failed" && "text-destructive")}>
            {sub}
          </span>
          {elapsed !== undefined && <span className="ml-auto shrink-0 text-[11px] text-muted-foreground tabular-nums">{formatDuration(elapsed)}</span>}
        </CollapsibleTrigger>
        {running && ctx.cid && (
          <Button size="icon-xs" variant="ghost" aria-label={`停止${name}`} onClick={() => {
            const cid = ctx.cid;
            if (cid) void ctx.run(() => stopSubAgent(cid, id));
          }}><Square /></Button>
        )}
        {operationId && (
          <Button size="xs" variant="ghost"
            onClick={() => ctx.onNavigate({ page: "operation", operationId, pageId: firstPage })}>看差异</Button>
        )}
      </div>
      <CollapsibleContent>
        <div className="flex flex-col gap-3 border-t border-border/60 px-3 py-3">
          <p className="text-xs whitespace-pre-wrap text-muted-foreground">{info.brief}</p>
          {blocks.map((block, i) => (
            <BlockView key={block.key} block={block} ctx={ctx} live={running} last={i === blocks.length - 1}
              toolPhase={info.state.kind === "running" && !ctx.feedAvailable ? "unsynced" : undefined} />
          ))}
          {info.state.kind === "completed" && !hasReply && info.state.summary && <Markdown>{info.state.summary}</Markdown>}
        </div>
      </CollapsibleContent>
    </Collapsible>
  );
}

// 长任务

function Job({ jobKey, ctx }: { jobKey: string; ctx: ThreadContext }) {
  const job = ctx.state.jobs[jobKey];
  const group = useRef<HTMLDivElement>(null);
  const cancelFocused = useRef(false);
  const { phase, request } = useControlRequest(job?.state.kind === "running" ? jobKey : undefined);
  const running = ctx.feedAvailable && job?.state.kind === "running"
    && job.conversationId === ctx.cid && job.turnId === ctx.state.running?.id;
  const pending = controlPending(phase);
  useLayoutEffect(() => {
    if (!job || job.state.kind === "running" || !cancelFocused.current) return;
    cancelFocused.current = false;
    if (document.activeElement === document.body) group.current?.focus();
  }, [job?.state.kind]);

  if (!job) return null;
  const progress = measuredProgress(job);
  const jobId = job.id;
  const render = jobId.startsWith("render-");
  const renderProgress = render && running ? renderJobEvidence(job, ctx.feedAvailable) : undefined;
  const canCancel = running && (render || jobId.startsWith("import-"));
  const partial = partialFigures(job);
  const flag = partial ? <WorkbenchStatus tone="warning">{partial}</WorkbenchStatus>
    : job.state.kind === "completed" ? <WorkbenchStatus tone="success">已完成</WorkbenchStatus>
    : job.state.kind === "cancelled" ? <WorkbenchStatus>已取消</WorkbenchStatus>
    : job.state.kind === "failed" ? <WorkbenchStatus tone="danger">执行失败</WorkbenchStatus>
    : !running ? <WorkbenchStatus>状态未同步</WorkbenchStatus>
    : phase === "accepted" ? <WorkbenchStatus tone="info">等待取消</WorkbenchStatus>
    : phase === "requesting" ? <WorkbenchStatus tone="info">正在请求取消</WorkbenchStatus>
    : <WorkbenchStatus tone="info">{renderProgress?.label ?? "正在执行"}</WorkbenchStatus>;
  return (
    <div ref={group} tabIndex={-1} role="group" aria-label={job.title}
      className="flex min-w-0 flex-col gap-1.5 rounded-md border bg-card px-2.5 py-2 text-sm focus:ring-2 focus:ring-ring">
      <div className="flex min-w-0 flex-wrap items-center gap-2">
        {renderProgress?.kind === "pending" ? <Hourglass className="size-4 shrink-0 text-primary" aria-hidden="true" />
          : running ? <LoaderCircle className="size-4 shrink-0 text-primary motion-safe:animate-spin" aria-hidden="true" />
          : <Image className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />}
        <span className="min-w-0 flex-1 text-xs font-medium wrap-anywhere">{job.title}</span>
        <span role="status">{flag}</span>
        {canCancel && (
          <Button size="icon-xs" variant="ghost" aria-label={`取消${job.title}`} aria-disabled={pending || ctx.stopping}
            onFocus={() => { cancelFocused.current = true; }}
            onBlur={(event) => { if (event.relatedTarget) cancelFocused.current = false; }}
            onClick={() => { if (!ctx.stopping) void request(() => render ? cancelRender(jobId) : cancelImport(jobId)); }}>
            <Square />
          </Button>
        )}
      </div>
      {running && progress && <div className="flex items-center gap-2 pl-6">
        <Progress value={progress.percent} aria-label={job.title} className="min-w-0 flex-1" />
        <span className="text-xs text-muted-foreground tabular-nums">{progress.done} / {progress.total}</span>
      </div>}
      {phase === "rejected" && <p className="pl-6 text-xs text-destructive wrap-anywhere" role="alert">未收到取消请求确认。请核对作业状态后再试。</p>}
      {job.state.kind === "failed" && <p className="pl-6 text-xs text-destructive wrap-anywhere">
        {jobId.startsWith("render-plan-") ? "图片没有保存。请核对 BOM 复核结论和选件后重新出图。"
          : render ? "未确认出图结果。请先核对工序页，再决定是否重试。" : "无法确认作业结果。请先核对资料。"}
      </p>}
    </div>
  );
}

// 提问

function Ask({ questionId, ctx }: { questionId: string; ctx: ThreadContext }) {
  const ask = ctx.state.asks[questionId];
  const [picked, setPicked] = useState<number>();
  const [other, setOther] = useState("");
  const [cadRejected, setCadRejected] = useState(false);
  const card = useRef<HTMLDivElement>(null);
  const keepFocus = useRef(false);
  const cid = ctx.cid;
  const replyKey = cid && ask?.turnId && questionCanBeAnswered(ctx.state, questionId, ctx.turns)
    ? JSON.stringify([cid, ask.turnId, questionId]) : undefined;
  const { phase, request } = useControlRequest(replyKey);
  const pending = controlPending(phase);
  const typed = Boolean(ask?.cadSelection);
  const trackReply = ctx.onCadReplyPending;
  useLayoutEffect(() => {
    if (!typed || !pending) return;
    trackReply?.(questionId, true);
    return () => trackReply?.(questionId, false);
  }, [trackReply, typed, pending, questionId]);
  useLayoutEffect(() => {
    if (cadRejected && keepFocus.current) {
      keepFocus.current = false;
      card.current?.focus({ preventScroll: true });
    }
  }, [cadRejected]);
  if (!ask) return null;
  const cad = ask.cadSelection;
  const localCad = cad && ctx.conversationLoaded && cad.projectId === ctx.conversationProject
    && cad.projectId === ctx.activeProjectId && (selectedProjectId() ?? cad.projectId) === cad.projectId;
  const ws = localCad && ctx.ws?.projectId === cad.projectId && ctx.ws.project.id === cad.projectId ? ctx.ws : undefined;
  const sheet = cad && ws?.pages.find((page) => page.id === cad.pageId && page.operationId === cad.operationId);
  const operation = cad && ws?.project.route.find((entry) => entry.id === cad.operationId);
  const answer = ask.answer;
  const done = answer !== undefined;
  const rejected = (cadRejected || ctx.hasCadConflict?.(questionId)) && localCad && !done;
  const waiting = Boolean(replyKey) && ctx.conversationLoaded !== false && ctx.feedAvailable && !ctx.stopping
    && (!cad || (localCad && !rejected));
  const chosen = answer?.kind === "choice" ? answer.index : !done && (!cad || waiting) ? picked : undefined;

  const reply = (choice: AnswerChoice) => {
    if (!cid || !waiting || pending) return;
    if (cad && (selectedProjectId() ?? cad.projectId) !== cad.projectId) return;
    void request(async () => {
      try {
        await answerQuestion(cid, questionId, choice);
      } catch (error) {
        if (cad && error instanceof ApiError && error.status === 409) {
          keepFocus.current = card.current?.contains(document.activeElement) === true;
          setCadRejected(true);
          ctx.onCadConflict?.(questionId);
        }
        throw error;
      }
    });
  };
  const submit = () => {
    if (other.trim()) void reply({ kind: "other", text: other.trim() });
    else if (picked !== undefined) void reply({ kind: "choice", index: picked });
  };

  return (
    <div ref={card} role="group" aria-label={ask.prompt} id={`ask-${questionId}`} tabIndex={-1}
      className={cn("@container/ask flex min-w-0 flex-col gap-2.5 rounded-lg border bg-card p-3 text-sm focus:ring-2 focus:ring-ring @min-[32rem]/agent:p-4",
        waiting ? "border-warning/40" : "bg-canvas/50")}>
      <div className="flex flex-wrap items-center gap-1.5">
        <MessageCircleQuestion className={cn("size-4 shrink-0", waiting ? "text-warning" : "text-muted-foreground")} aria-hidden="true" />
        <span role="status">
          <WorkbenchStatus tone={waiting ? pending ? "info" : "warning" : "neutral"}>{
            done ? "已记录答复" : ask.superseded ? "选件问题已替代" : rejected ? "选件未确认" : !ctx.feedAvailable ? "状态未同步"
              : waiting ? phase === "accepted" ? "答复已受理，等待记录" : phase === "requesting" ? "正在提交答复" : "等你回答"
              : "提问已结束"
          }</WorkbenchStatus>
        </span>
      </div>
      <p className="text-sm/6 font-semibold wrap-anywhere @min-[28rem]/ask:text-base/6">{ask.prompt}</p>
      {cad && sheet && operation && <div className="flex min-w-0 flex-wrap items-center justify-between gap-1.5 border-y py-1.5">
        <div className="min-w-0 flex flex-wrap items-baseline gap-x-2 gap-y-0.5 text-xs">
          <code className="font-mono wrap-anywhere">{operation.code}</code>
          <span className="wrap-anywhere">{operation.name}</span>
          <span className="text-muted-foreground wrap-anywhere">{sheet.sheetName}</span>
        </div>
        <div className="flex min-w-0 flex-wrap items-center gap-1.5">
          {waiting && !pending && cid && <CadPreviewAction key={JSON.stringify([cid, questionId, cad])} card={card}
            conversationId={cid} questionId={questionId} selection={cad} />}
          <CadPageLink projectId={cad.projectId} operationId={operation.id} pageId={sheet.id}
            label={[operation.code, operation.name, sheet.sheetName].filter(Boolean).join(" · ")} ctx={ctx} />
        </div>
      </div>}
      {rejected && !ask.superseded && <p role="alert" className="text-xs text-destructive wrap-anywhere">
        此选件无法继续提交。请核对当前工序和后续提问。
      </p>}
      <div className={cn("grid min-w-0 grid-cols-1 gap-1.5", ask.options.length > 1 && "@min-[28rem]/ask:grid-cols-2")}>
        {ask.options.map((option, i) => (
          <button type="button" key={i} aria-pressed={chosen === i} disabled={!waiting || pending}
            onClick={() => { setPicked(i); setOther(""); }}
            className="relative flex min-h-10 min-w-0 flex-col items-start justify-center gap-0.5 rounded-lg border bg-background py-2 pr-3 pl-9 text-left transition-colors outline-none hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50 disabled:cursor-default disabled:hover:bg-background aria-pressed:border-primary aria-pressed:bg-primary-soft aria-pressed:text-primary">
            <span aria-hidden="true" className={cn("absolute top-3 left-3 size-3.5 rounded-full border",
              chosen === i ? "border-4 border-primary bg-background" : "border-input")} />
            {cad?.occurrences[i] ? <span className="min-w-0 wrap-anywhere">
              <span className="font-medium">STEP 实例</span>{" "}
              <code className="font-mono text-xs">{cad.occurrences[i]}</code>
            </span> : <span className="font-medium wrap-anywhere">{option.label}</span>}
            {option.sources.length > 0 && (
              <span className="flex min-w-0 max-w-full flex-wrap gap-x-3 text-xs text-muted-foreground wrap-anywhere">
                {option.sources.map((s, j) => (
                  <span key={j}>{sourceKindLabels[s.kind]} <code className="font-mono">{s.reference}</code></span>
                ))}
              </span>
            )}
          </button>
        ))}
        {answer?.kind === "other"
          ? <p className="col-span-full text-muted-foreground wrap-anywhere">{`你的答复：${answer.text}`}</p>
          : waiting && (
            <Input placeholder="其他…" aria-label="其他答案" value={other} readOnly={pending} className="col-span-full bg-background"
              onChange={(e) => { setOther(e.target.value); setPicked(undefined); }}
              onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) submit(); }} />
          )}
      </div>
      {done ? (
        answer.kind === "skipped" && <p className="text-muted-foreground">已跳过</p>
      ) : waiting && (
        <div className="flex flex-wrap gap-2">
          {phase === "rejected" && <p role="alert" className="w-full text-xs text-destructive">未收到答复确认，请核对记录后重试。</p>}
          <Button size="sm" aria-disabled={pending || (picked === undefined && !other.trim())}
            className="aria-disabled:opacity-50" onClick={submit}>回答</Button>
          <Button size="sm" variant="ghost" aria-disabled={pending}
            className="aria-disabled:opacity-50" onClick={() => reply({ kind: "skipped" })}>先跳过</Button>
        </div>
      )}
    </div>
  );
}

function CadPreviewAction({ card, conversationId, questionId, selection }: {
  card: RefObject<HTMLDivElement | null>;
  conversationId: string;
  questionId: string;
  selection: CadSelectionQuestion;
}) {
  const previewFocus = useRef<HTMLElement>(null);
  useLayoutEffect(() => () => {
    const previous = previewFocus.current;
    const target = card.current;
    const active = document.activeElement;
    if (!previous || !target || (active !== previous && (active !== document.body || previous.isConnected))) return;
    // SSE can remove the trigger while Radix is closing the portalled dialog.
    requestAnimationFrame(() => {
      if (document.activeElement === document.body && target.isConnected && target.checkVisibility?.() !== false
          && (selectedProjectId() ?? selection.projectId) === selection.projectId) target.focus({ preventScroll: true });
    });
  }, [card, selection.projectId]);

  return <div className="contents" onFocusCapture={(event) => {
    if (event.target instanceof HTMLElement) previewFocus.current = event.target;
  }}>
    <CadCandidatePreviewDialog conversationId={conversationId} questionId={questionId} selection={selection} />
  </div>;
}

function CadPageLink({ ctx, projectId, operationId, pageId, label }: {
  ctx: ThreadContext; projectId: string; operationId: string; pageId: string; label: string;
}) {
  const destination = { page: "operation", operationId, pageId } as const;
  return <Button asChild size="xs" variant="outline" className="bg-background">
    <a href={projectRouteHref(projectId, destination)} aria-label={`查看工序页 ${label}`}
      onClick={(event) => {
        if ((selectedProjectId() ?? projectId) !== projectId) { event.preventDefault(); return; }
        if (event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
        event.preventDefault();
        if (ctx.onNavigateReference) ctx.onNavigateReference({ projectId, destination, origin: event.currentTarget });
        else ctx.onNavigate(destination, projectId);
      }}>
      查看工序页<ArrowUpRight data-icon="inline-end" />
    </a>
  </Button>;
}

// 计划

function Plan({ block, ctx }: { block: Extract<Block, { kind: "plan" }>; ctx: ThreadContext }) {
  const [busy, setBusy] = useState(false);
  const titles = block.taskIds.map((id) => ctx.state.tasks.find((t) => t.id === id)?.title ?? id);
  const open = !block.approved && !block.superseded;
  return (
    <div className="flex flex-col gap-3 rounded-lg border bg-card p-3 text-sm">
      <div className="flex min-w-0 flex-wrap items-center gap-2">
        <p className="flex items-center gap-2 font-medium"><ListChecks className="size-4 text-muted-foreground" aria-hidden="true" />执行计划</p>
        <WorkbenchStatus tone={open ? "warning" : "neutral"}>{open ? "待工程师批准" : block.approved ? "已批准" : "已被替换"}</WorkbenchStatus>
      </div>
      <ol className="flex list-decimal flex-col gap-1 pl-6 marker:text-muted-foreground">
        {titles.map((title, i) => <li key={i} className="wrap-anywhere">{title}</li>)}
      </ol>
      {open ? (
        <div className="flex gap-2">
          <Button size="sm" disabled={busy || !ctx.feedAvailable || Boolean(ctx.state.running)} onClick={async () => {
            const cid = ctx.cid;
            if (!cid || busy) return;
            setBusy(true);
            try {
              await ctx.run(() => approvePlan(cid));
            } finally {
              setBusy(false);
            }
          }}>开始执行</Button>
          <Button size="sm" variant="outline" disabled={busy} onClick={ctx.editPlan}>修改计划</Button>
        </div>
      ) : null}
    </div>
  );
}

// 暂停、出错

function Stall({ block, ctx }: { block: Extract<Block, { kind: "stall" }>; ctx: ThreadContext }) {
  const minutes = Math.max(1, Math.round(block.idleSecs / 60));
  const text = `${minutes} 分钟没有进展${block.repeat ? `，连续 ${block.repeat.count} 次${block.repeat.title}` : ""}。`;
  const cid = ctx.cid;
  return (
    <div role="status"
      className={cn("flex flex-wrap items-center gap-2 rounded-lg border px-3 py-2 text-sm",
        block.open ? "border-warning/30 bg-warning-soft" : "bg-card text-muted-foreground")}>
      <Hourglass className={cn("size-4 shrink-0", block.open && "text-warning")} />
      <p className="min-w-0 flex-1">{block.open ? text : `${text}已处理。`}</p>
      {block.open && cid && (
        <div className="flex gap-2">
          <Button size="sm" variant="outline" disabled={!ctx.feedAvailable || ctx.stopping}
            onClick={() => void ctx.run(() => resumeTurn(cid))}>继续</Button>
          <Button size="sm" variant="ghost" aria-disabled={!ctx.feedAvailable || ctx.stopping}
            onClick={() => { if (ctx.feedAvailable && !ctx.stopping) ctx.onStop(); }}>停止</Button>
        </div>
      )}
    </div>
  );
}

function ErrorNotice({ provider, ctx }: { provider: boolean; ctx: ThreadContext }) {
  return (
    <div role="alert" className="flex min-w-0 flex-wrap items-center justify-between gap-2 rounded-lg border border-destructive/20 bg-destructive-soft px-3 py-2 text-sm">
      <p className="flex min-w-0 items-center gap-1.5 font-medium text-destructive">
        <Unplug className="size-4 shrink-0" aria-hidden="true" />
        {provider ? "模型服务报告错误" : "运行报告错误"}
      </p>
      {provider && <Button size="sm" variant="outline" onClick={() => ctx.onNavigate({ page: "settings" })}>检查模型设置</Button>}
    </div>
  );
}

function TurnRecovery({ turn, ctx }: { turn: TurnView; ctx: ThreadContext }) {
  const failed = turn.outcome?.kind === "failed";
  const providerFailed = failed && turn.parts.some((block) => block.kind === "error" && Boolean(block.provider));
  const { ws } = ctx;
  const verified = ws && ctx.cid && ctx.conversationProject === ws.projectId
    ? turn.parts.flatMap((block) => {
      if (block.kind !== "artifact" || block.conversationId !== ctx.cid
        || (block.artifact.kind === "panel" && block.artifact.write.turnId !== turn.id)) return [];
      const item = describeArtifact(block.artifact, ws);
      return item?.target ? [{ title: item.title, route: item.target, projectId: ws.projectId,
        workbookSha256: item.revisionEvidence?.file.sha256 }] : [];
    }).at(-1)
    : undefined;
  return (
    <section aria-label="本轮结果与恢复" className={cn("grid min-w-0 gap-2 rounded-lg border px-3 py-2.5",
      failed ? "border-destructive/25 bg-destructive-soft/35" : "bg-muted/35")}>
      <div className="flex min-w-0 flex-wrap items-center gap-2">
        {failed ? <OctagonX className="size-4 shrink-0 text-destructive" aria-hidden="true" />
          : <CircleMinus className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />}
        <h3 className={cn("min-w-0 text-sm font-semibold", failed && "text-destructive")}>{failed ? "本轮失败" : "本轮已停止"}</h3>
      </div>
      {(failed || verified) && <p className="text-xs text-muted-foreground wrap-anywhere">
        {verified ? "本轮已产生的可核验产物仍可查看。"
          : providerFailed ? "请检查模型服务设置后再决定是否重新提交。" : "未完成的操作不会自动重试。"}
      </p>}
      {(verified || ctx.canRecover || providerFailed) && <div className="flex flex-wrap items-center gap-1.5">
        {verified && <ArtifactLink size="sm" variant="outline" projectId={verified.projectId} route={verified.route}
          label={`查看本轮产物：${verified.title}`} workbookSha256={verified.workbookSha256} onNavigate={ctx.onNavigate}>查看本轮产物</ArtifactLink>}
        {ctx.canRecover && turn.message.text.trim() && <Button size="sm" variant={verified ? "ghost" : "outline"}
          onClick={() => ctx.restoreRequest(turn.message)}>
          <PenLine data-icon="inline-start" />编辑原请求
        </Button>}
        {providerFailed && <Button size="sm" variant="ghost" onClick={() => ctx.onNavigate({ page: "settings" })}>
          检查模型设置
        </Button>}
      </div>}
    </section>
  );
}

// 本轮改动

export function actorName(actor: Actor) {
  switch (actor.kind) {
    case "engineer":
      return actor.name || "工程师";
    case "agent":
      return "主 Agent";
    case "subAgent":
      return "子 Agent";
    case "studio":
      return "Studio";
  }
}

function Changes({ turn, ctx }: { turn: TurnView; ctx: ThreadContext }) {
  const rows = changedPages(turn.writes);
  const cells = rows.reduce((sum, row) => sum + row.cells, 0);
  const record = ctx.turns.find((t) => t.id === turn.id && t.conversationId === ctx.cid);
  const artifacts = record && !turn.reverted ? panelArtifacts(ctx.ws, ctx.conversationProject, turn.id, turn.writes) : [];
  const seq = record?.seq;
  const workspace = record && ctx.ws?.projectId === ctx.conversationProject && ctx.ws?.project.id === ctx.ws?.projectId ? ctx.ws : undefined;
  function exactPage(pageId: string): Extract<Route, { page: "operation" }> | undefined {
    const page = workspace?.pages.find(({ id }) => id === pageId);
    return page && workspace?.project.route.some(({ id }) => id === page.operationId)
      ? { page: "operation", operationId: page.operationId, pageId } : undefined;
  }
  function openChangePage(event: MouseEvent<HTMLAnchorElement>, target: Route) {
    if (event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey) {
      event.preventDefault();
      ctx.onOpenChangePage?.(event.currentTarget);
      ctx.onNavigate(target);
    }
  }
  const [confirming, setConfirming] = useState(false);
  const [name, setName] = useState(engineerName);
  const [busy, setBusy] = useState(false);

  const revert = async () => {
    const by = name.trim();
    if (!by) return;
    rememberEngineer(by);
    setBusy(true);
    if (await ctx.run(() => revertTurn(turn.id, by))) setConfirming(false);
    setBusy(false);
  };

  return (
    <div className="rounded-lg border bg-card text-sm">
      <div className="flex items-center gap-2 border-b px-3 py-1.5">
        <PenLine className="size-4 text-muted-foreground" />
        <span className="flex-1 font-medium">{turn.reverted ? `已撤回 ${turn.reverted} 格` : `改了 ${rows.length} 页 · ${cells} 格`}</span>
        {!turn.reverted && (
          <Button size="xs" variant="ghost" onClick={() => setConfirming(true)}><Undo2 />撤回本轮</Button>
        )}
      </div>
      <ul className="flex flex-col p-1">
        {rows.map((row) => {
          const op = pageOperation(workspace, row.pageId);
          const operation = workspace?.project.route.find(({ id }) => id === op.operationId);
          const operationLabel = operation && [operation.code, operation.name].filter(Boolean).join(" ");
          const page = workspace?.pages.find(({ id }) => id === row.pageId);
          const sheet = page?.sheetName;
          const layout = workspace?.layouts?.find(({ id }) => id === page?.layoutId);
          const written = turn.writes.filter((write) => write.pageId === row.pageId && write.projectId === workspace?.projectId && write.turnId === turn.id);
          const addresses = turn.reverted ? [] : [...new Set(written.map((write) => mappedCell(write.target, layout)).filter((cell): cell is string => cell !== undefined))];
          const images = artifacts.filter(({ entry }) => entry.pageId === row.pageId);
          const target = written.length ? exactPage(row.pageId) : undefined;
          const href = target && routeHref(target);
          const details = (
            <>
              <code className="font-mono text-xs">{op.code}</code>
              <span className="min-w-0 flex-1">
                {op.name && <span className="block truncate">{op.name}</span>}
                {sheet && <span className="block truncate text-xs text-muted-foreground">{sheet}</span>}
              </span>
              <span className="shrink-0 text-xs text-muted-foreground tabular-nums">{`${row.cells} 格`}</span>
            </>
          );
          return (
            <li key={row.pageId}>
              {target && href ? (
                <a href={href} onClick={(event) => openChangePage(event, target)}
                  aria-current={row.pageId === ctx.currentPage ? "page" : undefined}
                  className="group/row flex items-center gap-2 rounded-md px-2 py-1.5 outline-none hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50 aria-[current=page]:bg-primary-soft aria-[current=page]:text-primary">
                  {details}<ChevronRight aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
                </a>
              ) : <div className="flex items-center gap-2 px-2 py-1.5">{details}</div>}
              {target && workspace && addresses.length > 0 && <div className="flex flex-wrap gap-x-3 px-2 pb-1.5">
                {addresses.map((cell) => {
                  const destination = { ...target, cell };
                  return <a key={cell} href={projectRouteHref(workspace.projectId, destination)}
                    onClick={(event) => openChangePage(event, destination)}
                    className="text-xs font-medium text-primary underline underline-offset-2">{sheet}!{cell}</a>;
                })}
              </div>}
              {images.length > 0 && (
                <div className="flex min-w-0 flex-wrap gap-1.5 px-2 pb-1.5">
                  {images.map((image) => {
                    const { id, projectId, pageId, slot, figurePage } = image.entry;
                    return image.kind === "current"
                      ? <PanelPreview key={JSON.stringify([projectId, pageId, id, image.entry.image])} entry={image.entry}
                          project={workspace?.project.name} operation={operationLabel} />
                      : <Badge key={JSON.stringify([projectId, pageId, id])} variant="outline" className="text-muted-foreground">
                          {panelPositionLabel({ slot, figurePage })} · 历史配图
                        </Badge>;
                  })}
                </div>
              )}
            </li>
          );
        })}
        {turn.conflicts.map((conflict, i) => {
          const op = pageOperation(workspace, conflict.pageId);
          const destination = exactPage(conflict.pageId);
          return (
            <li key={`conflict-${i}`} className="flex items-center gap-2 rounded-md bg-conflict-soft px-2 py-1.5 text-conflict">
              <GitMerge className="size-4 shrink-0" />
              <code className="font-mono text-xs">{op.code}</code>
              <span className="min-w-0 flex-1 truncate">{`${actorName(conflict.by)}先改了这页，没有覆盖`}</span>
              {destination && (
                <Button size="xs" variant="outline" className="bg-background" asChild>
                  <a href={routeHref(destination)} onClick={(event) => openChangePage(event, destination)}>看两边</a>
                </Button>
              )}
            </li>
          );
        })}
      </ul>
      <AlertDialog open={confirming} onOpenChange={(open) => { if (!busy) setConfirming(open); }}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>撤回本轮</AlertDialogTitle>
            <AlertDialogDescription>
              {`撤回${seq ? `第 ${seq} 轮` : "本轮"}的 ${cells} 格改动？已确认的草稿不受影响。`}
            </AlertDialogDescription>
          </AlertDialogHeader>
          {!engineerName() && (
            <Input placeholder="署名" aria-label="署名" value={name} onChange={(e) => setName(e.target.value)} />
          )}
          <AlertDialogFooter>
            <AlertDialogCancel disabled={busy}>取消</AlertDialogCancel>
            <AlertDialogAction variant="destructive" disabled={busy || !name.trim()}
              onClick={(e) => { e.preventDefault(); void revert(); }}>撤回</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
