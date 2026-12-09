import {
  Activity, ChevronRight, CircleCheck, CircleMinus, FileSpreadsheet, FileText, GitMerge, Hourglass, Image, ListChecks,
  LoaderCircle, MessageCircleQuestion, OctagonX, PenLine, RotateCcw, ShieldAlert, Square, Undo2, Unplug, Users, Wrench,
  type LucideIcon,
} from "lucide-react";
import { useId, useState, type MouseEvent } from "react";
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
import { MessageScrollerItem } from "@/components/ui/message-scroller";
import { Progress } from "@/components/ui/progress";
import { Spinner } from "@/components/ui/spinner";
import {
  Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceDescription, TraceIcon, TraceLine, TraceTitle,
} from "@/components/ui/trace";
import { cn } from "@/lib/utils";
import { answerQuestion, approvePlan, cancelImport, cancelRender, engineerName, rememberEngineer, resumeTurn, revertTurn, stopSubAgent } from "../lib/chat";
import { formatBytes, sourceKindLabels } from "../lib/labels";
import { navigate, routeHref, type Route } from "../lib/route";
import type { Actor } from "../model/Actor";
import type { Revision } from "../model/Revision";
import type { AnswerChoice } from "../model/AnswerChoice";
import type { Turn } from "../model/Turn";
import type { UserMessage } from "../model/UserMessage";
import { focusLabel, formatDuration, pageOperation, subAgentName, type Workspace } from "./labels";
import { changedPages, thoughtSeconds, type Block, type Part, type Replay, type ToolCall, type TurnView } from "./replay";
import { ToolBatch } from "./ToolBatch";
import { PanelPreview, panelArtifacts } from "./PanelPreview";
import { WorkbookArtifacts } from "./WorkbookArtifacts";

/** 对话记录里各张卡片要用到的上下文和操作。 */
export type ThreadContext = {
  ws?: Workspace;
  cid?: string;
  conversationProject?: string;
  revisions?: readonly Revision[];
  state: Replay;
  turns: Turn[];
  /** 编审页当前打开的工序，改动卡片里对应的那行高亮。 */
  currentOperation?: string;
  currentPage?: string;
  onOpenChangePage?: (anchor: HTMLAnchorElement) => void;
  /** 跑一个操作，失败时在输入框上方提示。 */
  run: (action: () => Promise<unknown>) => Promise<boolean>;
  resend: (message: UserMessage) => void;
  editPlan: () => void;
  /** 停止进行中的一轮；已发出停止、这一轮还没结束时为 `stopping`。 */
  stop: () => void;
  stopping: boolean;
};

export function Thread({ ctx }: { ctx: ThreadContext }) {
  return (
    <>
      {ctx.state.items.map((item) => item.kind === "turn"
        ? <TurnItems key={item.turn.id} turn={item.turn} ctx={ctx} />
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

type Group = { kind: "agent"; key: string; blocks: Block[] } | Extract<Part, { kind: "steer" | "compacted" }>;

function TurnItems({ turn, ctx }: { turn: TurnView; ctx: ThreadContext }) {
  const live = !turn.outcome;
  const groups: Group[] = [];
  for (const part of turn.parts) {
    const last = groups.at(-1);
    if (part.kind === "steer" || part.kind === "compacted") groups.push(part);
    else if (last?.kind === "agent") last.blocks.push(part);
    else groups.push({ kind: "agent", key: part.key, blocks: [part] });
  }
  if (groups.at(-1)?.kind !== "agent") groups.push({ kind: "agent", key: `${turn.id}-tail`, blocks: [] });
  const tail = groups.length - 1;

  return (
    <>
      <UserItem id={`${turn.id}-user`} message={turn.message} ws={ctx.ws} />
      {groups.map((group, i) => {
        if (group.kind === "steer") return <UserItem key={group.key} id={group.key} message={group.message} ws={ctx.ws} />;
        if (group.kind === "compacted") {
          return (
            <MessageScrollerItem key={group.key} messageId={group.key}>
              <div role="separator"
                className="flex items-center gap-3 text-xs text-muted-foreground before:h-px before:flex-1 before:bg-border after:h-px after:flex-1 after:bg-border">
                上下文已整理
              </div>
            </MessageScrollerItem>
          );
        }
        const isTail = i === tail;
        return (
          <MessageScrollerItem key={group.key} messageId={group.key}>
            <Message>
              <MessageContent className="gap-3">
                {group.blocks.map((block, j) => (
                  <BlockView key={block.key} block={block} ctx={ctx} live={live} last={isTail && j === group.blocks.length - 1}
                    turn={turn} />
                ))}
                {isTail && live && group.blocks.length === 0 && (
                  <TraceLine status="running">
                    <TraceIcon><LoaderCircle className="animate-spin" /></TraceIcon>
                    <TraceTitle>正在处理</TraceTitle>
                  </TraceLine>
                )}
                {isTail && turn.workbooks.length > 0 && <WorkbookArtifacts ctx={ctx} turn={turn} />}
                {isTail && !live && turn.writes.length > 0 && <Changes turn={turn} ctx={ctx} />}
                {isTail && !live && <MessageFooter className="px-0 font-normal">{turnFooter(turn)}</MessageFooter>}
              </MessageContent>
            </Message>
          </MessageScrollerItem>
        );
      })}
    </>
  );
}

function turnFooter(turn: TurnView) {
  const parts = [turn.model.model];
  if (turn.finishedAt) parts.push(`用时 ${formatDuration(Date.parse(turn.finishedAt) - Date.parse(turn.startedAt))}`);
  const pages = changedPages(turn.writes).length;
  if (pages) parts.push(`改了 ${pages} 页`);
  if (turn.outcome?.kind === "stopped") parts.push("已停止");
  if (turn.outcome?.kind === "failed") parts.push("出错");
  return parts.join(" · ");
}

function UserItem({ id, message, ws }: { id: string; message: UserMessage; ws?: Workspace }) {
  return (
    <MessageScrollerItem messageId={id} scrollAnchor>
      <Message align="end">
        <MessageContent className="items-end">
          {message.focus && (
            <MessageHeader className="gap-1 px-0 font-normal">
              <FileText className="size-3" />{focusLabel(ws, message.focus)}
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
          <Bubble variant="muted" align="end">
            <BubbleContent className="whitespace-pre-wrap">{message.text}</BubbleContent>
          </Bubble>
        </MessageContent>
      </Message>
    </MessageScrollerItem>
  );
}

function BlockView({ block, ctx, live, last, turn }: {
  block: Block;
  ctx: ThreadContext;
  /** 这段所属的一轮或子 Agent 还在跑。 */
  live: boolean;
  /** 是本轮最后一段，写着的回复带光标。 */
  last: boolean;
  turn?: TurnView;
}) {
  switch (block.kind) {
    case "thought": {
      const secs = thoughtSeconds(block);
      const processing = live && secs === undefined;
      return (
        <Trace>
          <TraceLine role={processing ? "status" : undefined} status={processing ? "running" : undefined}>
            <TraceIcon>{processing ? <LoaderCircle className="motion-safe:animate-spin" /> : <Activity />}</TraceIcon>
            <TraceTitle>{processing ? "模型处理中" : "模型处理"}</TraceTitle>
            {secs !== undefined && <TraceDescription>{`${secs} 秒`}</TraceDescription>}
          </TraceLine>
        </Trace>
      );
    }
    case "reply":
      return <Markdown streaming={live && last}>{block.text}</Markdown>;
    case "tools":
      return <Tools calls={block.calls} live={live} />;
    case "agents":
      return <Agents ids={block.ids} ctx={ctx} />;
    case "job":
      return <Job jobId={block.jobId} ctx={ctx} />;
    case "ask":
      return <Ask questionId={block.questionId} ctx={ctx} />;
    case "plan":
      return <Plan block={block} ctx={ctx} />;
    case "stall":
      return <Stall block={block} ctx={ctx} />;
    case "error":
      return <ErrorCard block={block} ctx={ctx} turn={turn} />;
  }
}

// 工具

const TOOL_ICONS: Record<string, LucideIcon> = {
  write_page: PenLine,
  render: Image,
  render_status: Image,
  view_image: Image,
  dispatch: Users,
  ask: MessageCircleQuestion,
  tasks: ListChecks,
  add_task: ListChecks,
  start_task: ListChecks,
  submit_task: ListChecks,
  cancel_task: ListChecks,
  propose_plan: ListChecks,
  bom: FileSpreadsheet,
  generate: FileText,
};

type ToolState = "done" | "running" | "blocked" | "failed" | "interrupted";

const toolStatus: Record<ToolState, { label: string; className: string }> = {
  running: { label: "调用中", className: "text-primary" },
  done: { label: "调用成功", className: "text-muted-foreground" },
  blocked: { label: "已阻止", className: "text-warning" },
  failed: { label: "失败", className: "text-destructive" },
  interrupted: { label: "未完成", className: "text-muted-foreground" },
};

function toolState(call: ToolCall, live: boolean): ToolState {
  // 所属的一轮已经停止或出错，工具却没回结果：没做完，不算完成。
  if (!call.outcome) return live ? "running" : "interrupted";
  return call.outcome.kind === "ok" ? "done" : call.outcome.kind;
}

/** 连续的工具调用归成一组；被挡下的单独成行，写明原因。 */
function Tools({ calls, live }: { calls: ToolCall[]; live: boolean }) {
  const segments: ({ kind: "run"; calls: ToolCall[] } | { kind: "blocked"; call: ToolCall })[] = [];
  for (const call of calls) {
    const last = segments.at(-1);
    if (call.outcome?.kind === "blocked") segments.push({ kind: "blocked", call });
    else if (last?.kind === "run") last.calls.push(call);
    else segments.push({ kind: "run", calls: [call] });
  }
  return (
    <Trace className="gap-1">
      {segments.map((segment) => {
        if (segment.kind === "blocked") return <Tool key={segment.call.callId} call={segment.call} live={live} />;
        const [first] = segment.calls;
        if (!first) return null;
        if (segment.calls.length === 1) return <Tool key={first.callId} call={first} live={live} />;
        return (
          <ToolBatch key={first.callId} title={first.title} states={segment.calls.map((call) => toolState(call, live))}>
            <Trace className="gap-1">{segment.calls.map((call) => <Tool key={call.callId} call={call} live={live} />)}</Trace>
          </ToolBatch>
        );
      })}
    </Trace>
  );
}

function Tool({ call, live }: { call: ToolCall; live: boolean }) {
  const state = toolState(call, live);
  const C = state === "blocked" ? ShieldAlert : state === "running" ? LoaderCircle : state === "failed" ? OctagonX
    : state === "interrupted" ? CircleMinus : TOOL_ICONS[call.tool] ?? Wrench;
  const meta = toolStatus[state];
  const reason = call.outcome?.kind === "blocked" ? call.outcome.reason : call.outcome?.kind === "failed" ? call.outcome.message : "";
  const reasonId = useId();
  return (
    <TraceCollapsible data-state-kind={state} className="border-b border-border/70">
      <TraceCollapsibleTrigger className="w-full gap-2 px-2 py-2" aria-describedby={reason ? reasonId : undefined}>
        <TraceLine status={state === "running" ? "running" : state === "failed" ? "error" : undefined}
          className={cn("w-full gap-2", state === "blocked" && "text-warning")}>
          <TraceIcon><C className={cn(state === "running" && "motion-safe:animate-spin")} /></TraceIcon>
          <TraceTitle className="flex-1">{call.title}</TraceTitle>
          <TraceDescription className={cn("text-xs whitespace-nowrap", meta.className)}>{meta.label}</TraceDescription>
        </TraceLine>
      </TraceCollapsibleTrigger>
      {reason && (
        <p id={reasonId} className={cn("min-w-0 wrap-anywhere pb-2 pl-8 pr-2 text-xs", state === "blocked" ? "text-warning" : "text-destructive")}>{reason}</p>
      )}
      <TraceCollapsibleContent>
        <dl className="flex flex-col gap-2 text-xs">
          <div className="flex flex-col gap-1">
            <dt className="text-muted-foreground">参数</dt>
            <dd><Pre>{call.input}</Pre></dd>
          </div>
          {call.output ? (
            <div className="flex flex-col gap-1">
              <dt className="text-muted-foreground">返回</dt>
              <dd><Pre>{call.output}</Pre></dd>
            </div>
          ) : null}
        </dl>
      </TraceCollapsibleContent>
    </TraceCollapsible>
  );
}

function Pre({ children }: { children: string }) {
  return (
    <pre className="max-h-60 overflow-auto rounded-md bg-muted px-2.5 py-2 font-mono text-[11px] leading-4 whitespace-pre-wrap text-foreground">
      {children}
    </pre>
  );
}

// 子 Agent

const AGENT_TONES = {
  running: "text-primary",
  completed: "text-success",
  stopped: "text-muted-foreground",
  failed: "text-destructive",
} as const;

function Agents({ ids, ctx }: { ids: string[]; ctx: ThreadContext }) {
  return (
    <div className="flex flex-col gap-2" role="list" aria-label="子 Agent">
      {ids.map((id) => {
        const view = ctx.state.agents[id];
        if (!view) return null;
        const { info, blocks } = view;
        const name = subAgentName(ctx.ws, info);
        const running = info.state.kind === "running";
        const lastTool = blocks.findLast((b) => b.kind === "tools");
        const sub = info.state.kind === "running"
          ? (lastTool?.kind === "tools" ? lastTool.calls.at(-1)?.title : undefined) ?? "进行中"
          : info.state.kind === "completed"
            ? info.scope.kind === "review" ? "复核完毕" : `改了 ${info.state.pages.length} 页 · ${info.state.cells} 格`
            : info.state.kind === "stopped" ? "已停止" : info.state.message;
        const firstPage = info.state.kind === "completed" ? info.state.pages[0] : undefined;
        const operationId = firstPage === undefined ? undefined : pageOperation(ctx.ws, firstPage).operationId;
        const C = info.state.kind === "running" ? LoaderCircle : info.state.kind === "completed" ? CircleCheck
          : info.state.kind === "stopped" ? CircleMinus : OctagonX;
        const hasReply = blocks.some((b) => b.kind === "reply");
        return (
          <Collapsible key={id} role="listitem" data-state-kind={info.state.kind}
            className="group/agent rounded-lg border bg-card text-sm">
            <div className="flex items-center gap-2 px-3 py-2">
              <CollapsibleTrigger className="flex min-w-0 flex-1 items-center gap-2 rounded-md text-left outline-none focus-visible:ring-3 focus-visible:ring-ring/50">
                <ChevronRight className="size-4 shrink-0 text-muted-foreground transition-transform group-data-[state=open]/agent:rotate-90" />
                <C className={cn("size-4 shrink-0", AGENT_TONES[info.state.kind], running && "animate-spin")} />
                <span className="shrink-0 font-medium">{name}</span>
                <span className={cn("min-w-0 truncate text-xs text-muted-foreground", info.state.kind === "failed" && "text-destructive")}>
                  {sub}
                </span>
              </CollapsibleTrigger>
              {running && ctx.cid && (
                <Button size="icon-xs" variant="ghost" aria-label={`停止${name}`} onClick={() => {
                  const cid = ctx.cid;
                  if (cid) void ctx.run(() => stopSubAgent(cid, id));
                }}><Square /></Button>
              )}
              {operationId && (
                <Button size="xs" variant="ghost" onClick={() => navigate({ page: "operation", operationId })}>看差异</Button>
              )}
            </div>
            <CollapsibleContent>
              <div className="flex flex-col gap-3 border-t px-3 py-3">
                <p className="text-xs whitespace-pre-wrap text-muted-foreground">{info.brief}</p>
                {blocks.map((block, i) => (
                  <BlockView key={block.key} block={block} ctx={ctx} live={running} last={i === blocks.length - 1} />
                ))}
                {info.state.kind === "completed" && !hasReply && info.state.summary && <Markdown>{info.state.summary}</Markdown>}
              </div>
            </CollapsibleContent>
          </Collapsible>
        );
      })}
    </div>
  );
}

// 长任务

function Job({ jobId, ctx }: { jobId: string; ctx: ThreadContext }) {
  const job = ctx.state.jobs[jobId];
  const [busy, setBusy] = useState(false);
  const [cancelled, setCancelled] = useState(false);
  if (!job) return null;
  const percent = job.total > 0 ? Math.round((job.done / job.total) * 100) : 0;
  const running = job.state.kind === "running" && !cancelled;
  const canCancel = running && (jobId.startsWith("render-") || jobId.startsWith("import-"));
  const status = cancelled ? "已取消"
    : job.state.kind === "completed" ? "完成" : job.state.kind === "cancelled" ? "已取消"
    : job.state.kind === "failed" ? job.state.message : `${job.done}/${job.total}`;
  return (
    <div className="flex items-center gap-3 rounded-lg border bg-card px-3 py-2 text-sm">
      {running ? <LoaderCircle className="size-4 shrink-0 animate-spin text-primary" />
        : job.state.kind === "completed" ? <CircleCheck className="size-4 shrink-0 text-success" />
        : <Image className="size-4 shrink-0 text-muted-foreground" />}
      <span className="shrink-0 font-medium">{job.title}</span>
      <Progress value={percent} aria-label={job.title} className="min-w-16 flex-1" />
      <span className={cn("shrink-0 text-xs text-muted-foreground tabular-nums", job.state.kind === "failed" && "text-destructive")}>
        {status}
      </span>
      {canCancel && (
        <Button size="icon-xs" variant="ghost" aria-label={`取消${job.title}`} disabled={busy} onClick={async () => {
          if (busy) return;
          setBusy(true);
          try {
            const ok = await ctx.run(() => jobId.startsWith("render-") ? cancelRender(jobId) : cancelImport(jobId));
            if (ok) setCancelled(true);
          } finally {
            setBusy(false);
          }
        }}><Square /></Button>
      )}
    </div>
  );
}

// 提问

function Ask({ questionId, ctx }: { questionId: string; ctx: ThreadContext }) {
  const ask = ctx.state.asks[questionId];
  const [picked, setPicked] = useState<number>();
  const [other, setOther] = useState("");
  const [busy, setBusy] = useState(false);
  if (!ask) return null;
  const answer = ask.answer;
  const done = answer !== undefined;
  const chosen = answer?.kind === "choice" ? answer.index : done ? undefined : picked;

  const reply = async (choice: AnswerChoice) => {
    const cid = ctx.cid;
    if (!cid || busy) return;
    setBusy(true);
    try {
      await ctx.run(() => answerQuestion(cid, questionId, choice));
    } finally {
      setBusy(false);
    }
  };
  const submit = () => {
    if (other.trim()) void reply({ kind: "other", text: other.trim() });
    else if (picked !== undefined) void reply({ kind: "choice", index: picked });
  };

  return (
    <div role="group" aria-label={ask.prompt}
      className={cn("flex flex-col gap-3 rounded-lg border p-3 text-sm",
        done ? "bg-card" : "border-warning/30 bg-warning-soft")}>
      <p className="flex items-start gap-2 font-medium">
        <MessageCircleQuestion className={cn("mt-0.5 size-4 shrink-0", done ? "text-muted-foreground" : "text-warning")} />
        {ask.prompt}
      </p>
      <div className="flex flex-col gap-1.5">
        {ask.options.map((option, i) => (
          <button type="button" key={i} aria-pressed={chosen === i} disabled={done || busy}
            onClick={() => { setPicked(i); setOther(""); }}
            className="flex flex-col items-start gap-0.5 rounded-md border bg-background px-3 py-2 text-left transition-colors outline-none hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50 disabled:cursor-default disabled:hover:bg-background aria-pressed:border-primary aria-pressed:bg-primary-soft aria-pressed:text-primary">
            <span className="font-medium">{option.label}</span>
            {option.sources.length > 0 && (
              <span className="flex flex-wrap gap-x-3 text-xs text-muted-foreground">
                {option.sources.map((s, j) => (
                  <span key={j}>{sourceKindLabels[s.kind]} <code className="font-mono">{s.reference}</code></span>
                ))}
              </span>
            )}
          </button>
        ))}
        {answer?.kind === "other"
          ? <p className="text-muted-foreground">{`你的答复：${answer.text}`}</p>
          : !done && (
            <Input placeholder="其他…" aria-label="其他答案" value={other} disabled={busy} className="bg-background"
              onChange={(e) => { setOther(e.target.value); setPicked(undefined); }}
              onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) submit(); }} />
          )}
      </div>
      {done ? (
        answer.kind === "skipped" && <p className="text-muted-foreground">已跳过</p>
      ) : (
        <div className="flex gap-2">
          <Button size="sm" disabled={busy || (picked === undefined && !other.trim())} onClick={submit}>回答</Button>
          <Button size="sm" variant="ghost" disabled={busy} onClick={() => void reply({ kind: "skipped" })}>先跳过</Button>
        </div>
      )}
    </div>
  );
}

// 计划

function Plan({ block, ctx }: { block: Extract<Block, { kind: "plan" }>; ctx: ThreadContext }) {
  const [busy, setBusy] = useState(false);
  const titles = block.taskIds.map((id) => ctx.state.tasks.find((t) => t.id === id)?.title ?? id);
  const open = !block.approved && !block.superseded;
  return (
    <div className="flex flex-col gap-3 rounded-lg border bg-card p-3 text-sm">
      <p className="flex items-center gap-2 font-medium"><ListChecks className="size-4 text-muted-foreground" />计划</p>
      <ol className="flex list-decimal flex-col gap-1 pl-6 marker:text-muted-foreground">
        {titles.map((title, i) => <li key={i}>{title}</li>)}
      </ol>
      {open ? (
        <div className="flex gap-2">
          <Button size="sm" disabled={busy || Boolean(ctx.state.running)} onClick={async () => {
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
      ) : (
        <p className="text-xs text-muted-foreground">{block.approved ? "已确认，开始执行" : "已有新计划"}</p>
      )}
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
          <Button size="sm" variant="outline" onClick={() => void ctx.run(() => resumeTurn(cid))}>继续</Button>
          <Button size="sm" variant="ghost" disabled={ctx.stopping} onClick={ctx.stop}>
            {ctx.stopping && <Spinner />}{ctx.stopping ? "正在停止" : "停止"}
          </Button>
        </div>
      )}
    </div>
  );
}

function ErrorCard({ block, ctx, turn }: { block: Extract<Block, { kind: "error" }>; ctx: ThreadContext; turn?: TurnView }) {
  return (
    <div role="alert" className="flex flex-wrap items-start gap-2 rounded-lg border border-destructive/20 bg-destructive-soft px-3 py-2 text-sm">
      <Unplug className="mt-0.5 size-4 shrink-0 text-destructive" />
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <p className="font-medium text-destructive">{block.provider ? `${block.provider} 出错` : "出错了"}</p>
        <code className="font-mono text-xs break-all text-foreground">{block.message}</code>
      </div>
      <div className="flex gap-2">
        {turn && !ctx.state.running && (
          <Button size="sm" variant="outline" className="bg-background" onClick={() => ctx.resend(turn.message)}>
            <RotateCcw />重试
          </Button>
        )}
        <Button size="sm" variant="ghost" onClick={() => navigate({ page: "settings" })}>去设置</Button>
      </div>
    </div>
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
  function openChangePage(event: MouseEvent<HTMLAnchorElement>) {
    if (event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey) {
      ctx.onOpenChangePage?.(event.currentTarget);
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
          const sheet = workspace?.pages.find(({ id }) => id === row.pageId)?.sheetName;
          const images = artifacts.filter(({ entry }) => entry.pageId === row.pageId);
          const target = turn.writes.some((write) => write.pageId === row.pageId && write.projectId === workspace?.projectId &&
            write.turnId === turn.id) ? exactPage(row.pageId) : undefined;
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
              {href ? (
                <a href={href} onClick={openChangePage}
                  aria-current={row.pageId === ctx.currentPage ? "page" : undefined}
                  className="group/row flex items-center gap-2 rounded-md px-2 py-1.5 outline-none hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50 aria-[current=page]:bg-primary-soft aria-[current=page]:text-primary">
                  {details}<ChevronRight aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
                </a>
              ) : <div className="flex items-center gap-2 px-2 py-1.5">{details}</div>}
              {images.length > 0 && (
                <div className="flex min-w-0 flex-wrap gap-1.5 px-2 pb-1.5">
                  {images.map((image) => {
                    const { id, projectId, pageId, slot } = image.entry;
                    return image.kind === "current"
                      ? <PanelPreview key={JSON.stringify([projectId, pageId, id, image.entry.image])} entry={image.entry}
                          project={workspace?.project.name} operation={operationLabel} />
                      : <Badge key={JSON.stringify([projectId, pageId, id])} variant="outline" className="text-muted-foreground">
                          图位 {slot} · 历史配图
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
                  <a href={routeHref(destination)} onClick={openChangePage}>看两边</a>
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
