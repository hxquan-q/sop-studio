import { Button, Chat, IconButton, Input, Message, Reasoning } from "@raystack/apsara";
import {
  ChevronRight, CircleCheck, CircleMinus, FileSpreadsheet, FileText, GitMerge, Hourglass, Image, ListChecks,
  LoaderCircle, MessageCircleQuestion, OctagonX, PenLine, RotateCcw, ShieldAlert, Square, Undo2, Unplug, Users, Wrench,
  type LucideIcon,
} from "lucide-react";
import { useState } from "react";
import { answerQuestion, approvePlan, cancelImport, cancelRender, engineerName, rememberEngineer, resumeTurn, revertTurn, stopSubAgent, stopTurn } from "../lib/chat";
import { formatBytes, sourceKindLabels } from "../lib/labels";
import { navigate, routeHref } from "../lib/route";
import type { Actor } from "../model/Actor";
import type { AnswerChoice } from "../model/AnswerChoice";
import type { Turn } from "../model/Turn";
import type { UserMessage } from "../model/UserMessage";
import { focusLabel, formatDuration, pageOperation, subAgentName, type Workspace } from "./labels";
import { Prose } from "./prose";
import { changedPages, thoughtSeconds, type Block, type Part, type Replay, type ToolCall, type TurnView } from "./replay";

/** 对话记录里各张卡片要用到的上下文和操作。 */
export type ThreadContext = {
  ws?: Workspace;
  cid?: string;
  state: Replay;
  turns: Turn[];
  /** 编审页当前打开的工序，改动卡片里对应的那行高亮。 */
  currentOperation?: string;
  /** 跑一个操作，失败时在输入框上方提示。 */
  run: (action: () => Promise<unknown>) => Promise<boolean>;
  resend: (message: UserMessage) => void;
  editPlan: () => void;
};

const icon = (C: LucideIcon, size = 14, className?: string) => <C size={size} strokeWidth={2} className={className} />;

export function Thread({ ctx }: { ctx: ThreadContext }) {
  return (
    <>
      {ctx.state.items.map((item) => item.kind === "turn"
        ? <TurnItems key={item.turn.id} turn={item.turn} ctx={ctx} />
        : (
          <Chat.Item key={item.block.key}>
            <Message align="start">
              <Message.Content><BlockView block={item.block} ctx={ctx} live={false} last={false} /></Message.Content>
            </Message>
          </Chat.Item>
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
      <UserItem message={turn.message} ws={ctx.ws} />
      {groups.map((group, i) => {
        if (group.kind === "steer") return <UserItem key={group.key} message={group.message} ws={ctx.ws} />;
        if (group.kind === "compacted") return <Chat.Separator key={group.key}>上下文已整理</Chat.Separator>;
        const isTail = i === tail;
        return (
          <Chat.Item key={group.key}>
            <Message align="start">
              <Message.Content>
                {group.blocks.map((block, j) => (
                  <BlockView key={block.key} block={block} ctx={ctx} live={live} last={isTail && j === group.blocks.length - 1}
                    turn={turn} />
                ))}
                {isTail && live && group.blocks.length === 0 && (
                  <span className="chat-pending">{icon(LoaderCircle, 14, "chat-spin")}正在处理</span>
                )}
                {isTail && !live && turn.writes.length > 0 && <Changes turn={turn} ctx={ctx} />}
              </Message.Content>
              {isTail && !live && <Message.Footer>{turnFooter(turn)}</Message.Footer>}
            </Message>
          </Chat.Item>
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

function UserItem({ message, ws }: { message: UserMessage; ws?: Workspace }) {
  return (
    <Chat.Item>
      <Message align="end">
        {message.focus && (
          <Message.Header><span className="chat-context">{icon(FileText, 12)}{focusLabel(ws, message.focus)}</span></Message.Header>
        )}
        <Message.Content>
          {message.attachments.map((file) => (
            <div className="chat-file" key={file.id}>
              <span className="chat-file-icon">{icon(FileSpreadsheet, 16)}</span>
              <span className="chat-file-text"><b>{file.name}</b><span>{formatBytes(file.bytes)}</span></span>
            </div>
          ))}
          <Message.Bubble variant="outline"><span className="chat-user-text">{message.text}</span></Message.Bubble>
        </Message.Content>
      </Message>
    </Chat.Item>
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
      const thinking = live && secs === undefined;
      return (
        <Reasoning streaming={thinking} duration={secs}>
          <Reasoning.Trigger>{thinking ? "思考中…" : secs === undefined ? "思考过程" : `思考了 ${secs} 秒`}</Reasoning.Trigger>
          <Reasoning.Content><div className="chat-thought">{block.text}</div></Reasoning.Content>
        </Reasoning>
      );
    }
    case "reply":
      return <Message.Bubble variant="ghost"><Prose text={block.text} caret={live && last} /></Message.Bubble>;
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

type ToolState = "done" | "running" | "blocked" | "failed";

function toolState(call: ToolCall, live: boolean): ToolState {
  if (!call.outcome) return live ? "running" : "done";
  return call.outcome.kind === "ok" ? "done" : call.outcome.kind;
}

/** 连续的工具调用归成一组；被挡下的单独成卡，写明原因。 */
function Tools({ calls, live }: { calls: ToolCall[]; live: boolean }) {
  const segments: ({ kind: "run"; calls: ToolCall[] } | { kind: "blocked"; call: ToolCall })[] = [];
  for (const call of calls) {
    const last = segments.at(-1);
    if (call.outcome?.kind === "blocked") segments.push({ kind: "blocked", call });
    else if (last?.kind === "run") last.calls.push(call);
    else segments.push({ kind: "run", calls: [call] });
  }
  return (
    <>
      {segments.map((segment) => {
        if (segment.kind === "blocked") return <Tool key={segment.call.callId} call={segment.call} live={live} />;
        const [first] = segment.calls;
        if (!first) return null;
        if (segment.calls.length === 1) return <Tool key={first.callId} call={first} live={live} />;
        const running = segment.calls.findLast((c) => toolState(c, live) === "running");
        return (
          <details className="chat-tool-group" key={first.callId} open={running ? true : undefined}>
            <summary className="chat-tool-row">
              {running ? icon(LoaderCircle, 14, "chat-tool-icon chat-spin") : icon(Wrench, 14, "chat-tool-icon")}
              <span className="chat-tool-name">{running?.title ?? `${first.title} 等`}</span>
              <span className="chat-tool-meta">{`${segment.calls.length} 个工具`}</span>
              {icon(ChevronRight, 14, "chat-chev")}
            </summary>
            <div className="chat-tool-list">
              {segment.calls.map((call) => <Tool key={call.callId} call={call} live={live} />)}
            </div>
          </details>
        );
      })}
    </>
  );
}

function Tool({ call, live }: { call: ToolCall; live: boolean }) {
  const state = toolState(call, live);
  const C = state === "blocked" ? ShieldAlert : state === "running" ? LoaderCircle : state === "failed" ? OctagonX
    : TOOL_ICONS[call.tool] ?? Wrench;
  const meta = state === "failed" ? "失败" : !call.outcome && !live ? "没有结果" : undefined;
  return (
    <div className="chat-tool" data-state={state}>
      <details>
        <summary className="chat-tool-row">
          {icon(C, 14, "chat-tool-icon")}
          <span className="chat-tool-name">{call.title}</span>
          {meta && <span className="chat-tool-meta">{meta}</span>}
          {icon(ChevronRight, 14, "chat-chev")}
        </summary>
        <dl className="chat-tool-body">
          <div><dt>参数</dt><dd><pre>{call.input}</pre></dd></div>
          {call.output ? <div><dt>返回</dt><dd><pre>{call.output}</pre></dd></div> : null}
        </dl>
      </details>
      {call.outcome?.kind === "blocked" && <p className="chat-tool-reason">{call.outcome.reason}</p>}
      {call.outcome?.kind === "failed" && <p className="chat-tool-reason">{call.outcome.message}</p>}
    </div>
  );
}

// 子 Agent

function Agents({ ids, ctx }: { ids: string[]; ctx: ThreadContext }) {
  return (
    <div className="chat-agents" role="list" aria-label="子 Agent">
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
          <div className="chat-agent" data-state={info.state.kind} role="listitem" key={id}>
            <details>
              <summary>
                {icon(C, 14, running ? "chat-agent-icon chat-spin" : "chat-agent-icon")}
                <span className="chat-agent-name">{name}</span>
                <span className="chat-agent-sub">{sub}</span>
              </summary>
              <div className="chat-agent-body">
                <p className="chat-agent-brief">{info.brief}</p>
                {blocks.map((block, i) => (
                  <BlockView key={block.key} block={block} ctx={ctx} live={running} last={i === blocks.length - 1} />
                ))}
                {info.state.kind === "completed" && !hasReply && info.state.summary && <Prose text={info.state.summary} />}
              </div>
            </details>
            <div className="chat-agent-action">
              {running && ctx.cid && (
                <IconButton size={2} aria-label={`停止${name}`} onClick={() => {
                  const cid = ctx.cid;
                  if (cid) void ctx.run(() => stopSubAgent(cid, id));
                }}>{icon(Square, 13)}</IconButton>
              )}
              {operationId && (
                <Button size="small" variant="ghost" color="neutral" onClick={() => navigate({ page: "operation", operationId })}>
                  看差异
                </Button>
              )}
            </div>
          </div>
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
  const canCancel = job.state.kind === "running" && (jobId.startsWith("render-") || jobId.startsWith("import-")) && !cancelled;
  const status = cancelled ? "已取消"
    : job.state.kind === "completed" ? "完成" : job.state.kind === "cancelled" ? "已取消"
    : job.state.kind === "failed" ? job.state.message : `${job.done}/${job.total}`;
  return (
    <div className="chat-job" data-state={cancelled ? "cancelled" : job.state.kind}>
      {job.state.kind === "running" && !cancelled ? icon(LoaderCircle, 14, "chat-tool-icon chat-spin")
        : job.state.kind === "completed" ? icon(CircleCheck, 14, "chat-tool-icon") : icon(Image, 14, "chat-tool-icon")}
      <span className="chat-job-name">{job.title}</span>
      <span className="chat-bar" role="progressbar" aria-valuenow={job.done} aria-valuemin={0} aria-valuemax={job.total}
        aria-label={job.title}><span style={{ width: `${percent}%` }} /></span>
      <span className="chat-job-count">{status}</span>
      {canCancel && (
        <IconButton size={2} aria-label={`取消${job.title}`} disabled={busy} onClick={async () => {
          if (busy) return;
          setBusy(true);
          try {
            const ok = await ctx.run(() => jobId.startsWith("render-") ? cancelRender(jobId) : cancelImport(jobId));
            if (ok) setCancelled(true);
          } finally {
            setBusy(false);
          }
        }}>{icon(Square, 12)}</IconButton>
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
    <div className="chat-ask" role="group" aria-label={ask.prompt} data-answered={done || undefined}>
      <p className="chat-ask-q">{icon(MessageCircleQuestion, 15)}{ask.prompt}</p>
      <div className="chat-ask-options">
        {ask.options.map((option, i) => (
          <button type="button" className="chat-ask-option" key={i} aria-pressed={chosen === i} disabled={done || busy}
            onClick={() => { setPicked(i); setOther(""); }}>
            <b>{option.label}</b>
            {option.sources.length > 0 && (
              <span className="chat-source">
                {option.sources.map((s, j) => <span key={j}>{sourceKindLabels[s.kind]} <code>{s.reference}</code></span>)}
              </span>
            )}
          </button>
        ))}
        {answer?.kind === "other"
          ? <p className="chat-ask-answer">{`你的答复：${answer.text}`}</p>
          : !done && (
            <input className="chat-ask-other" placeholder="其他…" aria-label="其他答案" value={other} disabled={busy}
              onChange={(e) => { setOther(e.target.value); setPicked(undefined); }}
              onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) submit(); }} />
          )}
      </div>
      {done ? (
        answer.kind === "skipped" && <p className="chat-ask-answer">已跳过</p>
      ) : (
        <div className="chat-ask-actions">
          <Button size="small" disabled={busy || (picked === undefined && !other.trim())} onClick={submit}>回答</Button>
          <Button size="small" variant="ghost" color="neutral" disabled={busy} onClick={() => void reply({ kind: "skipped" })}>
            先跳过
          </Button>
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
    <div className="chat-plan">
      <ol>{titles.map((title, i) => <li key={i}>{title}</li>)}</ol>
      {open ? (
        <div className="chat-plan-actions">
          <Button size="small" disabled={busy || Boolean(ctx.state.running)} onClick={async () => {
            const cid = ctx.cid;
            if (!cid || busy) return;
            setBusy(true);
            try {
              await ctx.run(() => approvePlan(cid));
            } finally {
              setBusy(false);
            }
          }}>开始执行</Button>
          <Button size="small" variant="outline" color="neutral" disabled={busy} onClick={ctx.editPlan}>修改计划</Button>
        </div>
      ) : (
        <p className="chat-plan-note">{block.approved ? "已确认，开始执行" : "已有新计划"}</p>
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
    <div className="chat-stall" role="status">
      {icon(Hourglass, 15, "chat-stall-icon")}
      <p>{block.open ? text : `${text}已处理。`}</p>
      {block.open && cid && (
        <div className="chat-stall-actions">
          <Button size="small" variant="outline" color="neutral" onClick={() => void ctx.run(() => resumeTurn(cid))}>继续</Button>
          <Button size="small" variant="ghost" color="neutral" onClick={() => void ctx.run(() => stopTurn(cid))}>停止</Button>
        </div>
      )}
    </div>
  );
}

function ErrorCard({ block, ctx, turn }: { block: Extract<Block, { kind: "error" }>; ctx: ThreadContext; turn?: TurnView }) {
  return (
    <div className="chat-error" role="alert">
      {icon(Unplug, 15, "chat-error-icon")}
      <div className="chat-error-text">
        <p>{block.provider ? `${block.provider} 出错` : "出错了"}</p>
        <code>{block.message}</code>
      </div>
      <div className="chat-error-actions">
        {turn && !ctx.state.running && (
          <Button size="small" variant="outline" color="neutral" leadingIcon={icon(RotateCcw)}
            onClick={() => ctx.resend(turn.message)}>重试</Button>
        )}
        <Button size="small" variant="ghost" color="neutral" onClick={() => navigate({ page: "settings" })}>去设置</Button>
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
  const seq = ctx.turns.find((t) => t.id === turn.id)?.seq;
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
    <div className="chat-changes">
      <div className="chat-changes-head">
        <span>{turn.reverted ? `已撤回 ${turn.reverted} 格` : `改了 ${rows.length} 页 · ${cells} 格`}</span>
        {!turn.reverted && !confirming && (
          <Button size="small" variant="ghost" color="neutral" leadingIcon={icon(Undo2)} onClick={() => setConfirming(true)}>
            撤回本轮
          </Button>
        )}
      </div>
      <ul>
        {rows.map((row) => {
          const op = pageOperation(ctx.ws, row.pageId);
          const current = op.operationId !== undefined && op.operationId === ctx.currentOperation;
          return (
            <li key={row.pageId}>
              <a href={op.operationId ? routeHref({ page: "operation", operationId: op.operationId }) : undefined}
                className={current ? "is-current" : undefined} aria-current={current ? "page" : undefined}>
                <code>{op.code}</code>
                <span className="chat-changes-name">{op.name}</span>
                <span className="chat-changes-n">{`${row.cells} 格`}</span>
                {icon(ChevronRight, 14, "chat-chev")}
              </a>
            </li>
          );
        })}
        {turn.conflicts.map((conflict, i) => {
          const op = pageOperation(ctx.ws, conflict.pageId);
          return (
            <li className="is-conflict" key={`conflict-${i}`}>
              <span className="chat-changes-conflict">
                {icon(GitMerge)}
                <code>{op.code}</code>
                <span className="chat-changes-name">{`${actorName(conflict.by)}先改了这页，没有覆盖`}</span>
                {op.operationId && (
                  <Button size="small" variant="outline" color="neutral" onClick={() => {
                    if (op.operationId) navigate({ page: "operation", operationId: op.operationId });
                  }}>看两边</Button>
                )}
              </span>
            </li>
          );
        })}
      </ul>
      {confirming && (
        <div className="chat-confirm" role="alertdialog" aria-label="撤回本轮">
          <p>{`撤回${seq ? `第 ${seq} 轮` : "本轮"}的 ${cells} 格改动？已确认的草稿不受影响。`}</p>
          {!engineerName() && (
            <Input size="small" placeholder="署名" aria-label="署名" value={name} onChange={(e) => setName(e.target.value)} />
          )}
          <div className="chat-confirm-actions">
            <Button size="small" color="danger" disabled={busy || !name.trim()} onClick={() => void revert()}>撤回</Button>
            <Button size="small" variant="ghost" color="neutral" disabled={busy} onClick={() => setConfirming(false)}>取消</Button>
          </div>
        </div>
      )}
    </div>
  );
}
