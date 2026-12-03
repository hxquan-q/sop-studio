import { Badge, Button, Spinner } from "@raystack/apsara";
import { ArrowRight, Bot } from "lucide-react";
import { useCallback, useEffect, useState, type FormEvent } from "react";
import { SourceList } from "../../components/SourceList";
import { ask, cancelTurn, decideProposal, getTurn, listProposals, listTurns } from "../../lib/agent";
import { errorText } from "../../lib/api";
import { formatDateTime, refLabel } from "../../lib/labels";
import type { AgentTurn } from "../../model/AgentTurn";
import type { Proposal } from "../../model/Proposal";
import type { RecipeUpdate } from "../../model/RecipeUpdate";

type AgentPanelProps = {
  projectId: string;
  pageId: string;
  /** 采纳建议后重新读取项目（页面已被改写）。 */
  refresh: () => void;
  /** 把配方草案填进编辑器；没有编制权限或页面锁定时为空。 */
  openDraft?: (draft: RecipeUpdate, problem?: string) => void;
};

/** 回复末尾的 JSON 块已按结构显示，正文只留说明。 */
function replyText(reply: string) {
  const text = reply.trim();
  if (!text.endsWith("```")) return text;
  const open = text.lastIndexOf("```", text.length - 4);
  return open < 0 ? text : text.slice(0, open).trim();
}

type Decision = "accept" | "reject";

function ProposalCard({ projectId, proposal, decided }: {
  projectId: string;
  proposal: Proposal;
  decided: (decision: Decision) => void;
}) {
  const [by, setBy] = useState("");
  const [reason, setReason] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState("");
  const { state } = proposal;

  async function decide(decision: Decision) {
    if (!by.trim()) {
      setError("请写下处理人姓名");
      return;
    }
    setSubmitting(true);
    setError("");
    try {
      await decideProposal(projectId, proposal.id, decision, { by: by.trim(), reason: reason.trim() || undefined });
      decided(decision);
    } catch (failure) {
      setError(errorText(failure));
      setSubmitting(false);
    }
  }

  return <div className="agent-proposal">
    <p className="agent-target">{refLabel(proposal.target)}</p>
    <div className="agent-change">
      <span className="agent-before">{proposal.before || "（空）"}</span>
      <ArrowRight size={14} aria-label="改为" />
      <span className="agent-after">{proposal.after}</span>
    </div>
    <p>{proposal.rationale}</p>
    <SourceList sources={proposal.sources} />
    <p className="agent-meta">{proposal.author} · {formatDateTime(proposal.createdAt)}</p>
    {state.kind === "open" ? <div className="flow-fields agent-decision">
      <label>处理人<input value={by} onChange={(event) => setBy(event.target.value)} autoComplete="name" /></label>
      <label>理由（可选）<input value={reason} onChange={(event) => setReason(event.target.value)} /></label>
      {error && <p className="flow-error" role="alert">{error}</p>}
      <div className="flow-actions">
        <Button type="button" size="small" onClick={() => void decide("accept")} disabled={submitting}>采纳</Button>
        <Button type="button" size="small" variant="outline" onClick={() => void decide("reject")} disabled={submitting}>拒绝</Button>
      </div>
    </div> : <p className="agent-meta">
      {state.kind === "accepted" ? "已采纳" : "已拒绝"} · {state.by} · {formatDateTime(state.at)}
      {state.kind === "rejected" && state.reason && `：${state.reason}`}
    </p>}
  </div>;
}

function TurnResult({ turn, proposal, projectId, decided, openDraft }: {
  turn: AgentTurn;
  proposal?: Proposal;
  projectId: string;
  decided: (decision: Decision) => void;
  openDraft?: AgentPanelProps["openDraft"];
}) {
  const { status } = turn;
  switch (status.kind) {
    case "running":
      return <p className="flow-status" role="status"><Spinner size={2} />正在查阅本页资料并作答</p>;
    case "proposal":
      return proposal
        ? <ProposalCard projectId={projectId} proposal={proposal} decided={decided} />
        : <p className="sop-none">建议 {status.proposalId} 已不在本项目</p>;
    case "recipeDraft":
      return <div className="agent-draft">
        <p>配方草案：{status.draft.steps.length} 步、{status.draft.materials.length} 行物料、{status.draft.parameters.length} 条参数</p>
        {status.problem && <p className="flow-error">保存核对未过：{status.problem}</p>}
        <Button type="button" size="small" variant="outline" disabled={!openDraft}
          onClick={() => openDraft?.(status.draft, status.problem)}>在编辑器中核对草案</Button>
      </div>;
    case "declined":
      return <p className="agent-note">未给出修改：{status.reason}</p>;
    case "failed":
      return <p className="flow-error">{status.message}</p>;
    case "cancelled":
      return <p className="agent-note">已取消</p>;
  }
}

export function AgentPanel({ projectId, pageId, refresh, openDraft }: AgentPanelProps) {
  const [turns, setTurns] = useState<AgentTurn[]>([]);
  const [proposals, setProposals] = useState<Proposal[]>([]);
  const [question, setQuestion] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState("");
  const [reloads, setReloads] = useState(0);
  const running = turns.find((turn) => turn.status.kind === "running")?.id;
  const reload = useCallback(() => setReloads((value) => value + 1), []);

  useEffect(() => {
    const controller = new AbortController();
    Promise.all([listTurns(projectId, pageId, controller.signal), listProposals(projectId, controller.signal)])
      .then(([nextTurns, nextProposals]) => {
        setTurns(nextTurns);
        setProposals(nextProposals.filter((item) => item.pageId === pageId));
      })
      .catch((failure: unknown) => {
        if (!controller.signal.aborted) setError(errorText(failure));
      });
    return () => controller.abort();
  }, [projectId, pageId, reloads]);

  useEffect(() => {
    if (!running) return;
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const turn = await getTurn(projectId, running, controller.signal);
        if (controller.signal.aborted) return;
        if (turn.status.kind === "running") timer = setTimeout(poll, 1250);
        else reload();
      } catch (failure) {
        if (!controller.signal.aborted) setError(errorText(failure));
      }
    };
    timer = setTimeout(poll, 1250);
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, [projectId, running, reload]);

  async function submit(event: FormEvent) {
    event.preventDefault();
    setSubmitting(true);
    setError("");
    try {
      const turn = await ask(projectId, { pageId, question });
      setTurns((current) => [...current, turn]);
      setQuestion("");
    } catch (failure) {
      setError(errorText(failure));
      reload();
    } finally {
      setSubmitting(false);
    }
  }

  async function cancel(turnId: string) {
    setError("");
    try {
      await cancelTurn(projectId, turnId);
    } catch (failure) {
      setError(errorText(failure));
      reload();
    }
  }

  const proposalById = new Map(proposals.map((item) => [item.id, item]));
  // 采纳会改写页面，需重读整个项目；拒绝只影响本面板。
  const decided = (decision: Decision) => (decision === "accept" ? refresh() : reload());
  return <section className="agent-panel" aria-label="问 Agent">
    <header className="agent-head">
      <h2><Bot size={16} />问 Agent</h2>
      <Badge variant="neutral" size="micro">只出建议</Badge>
    </header>
    <form className="flow-fields" onSubmit={(event) => void submit(event)}>
      <label>问题
        <textarea rows={3} value={question} onChange={(event) => setQuestion(event.target.value)}
          placeholder="例如：按本页物料和原件，补全装配步骤" disabled={Boolean(running)} />
      </label>
      <div className="flow-actions">
        <Button type="submit" size="small" disabled={submitting || Boolean(running) || !question.trim()}>提问</Button>
        {running && <Button type="button" size="small" variant="outline" onClick={() => void cancel(running)}>取消本轮</Button>}
      </div>
    </form>
    {error && <p className="flow-error" role="alert">{error}</p>}
    {turns.length > 0 && <ol className="agent-turns">
      {[...turns].reverse().map((turn) => {
        const text = replyText(turn.reply);
        return <li key={turn.id} className="agent-turn">
          <p className="agent-question"><code>{turn.id}</code>{turn.question}</p>
          {text && <p className="agent-reply">{text}</p>}
          <TurnResult turn={turn} projectId={projectId} decided={decided} openDraft={openDraft}
            proposal={turn.status.kind === "proposal" ? proposalById.get(turn.status.proposalId) : undefined} />
          {turn.denied.length > 0 && <p className="agent-meta">已拦截工具：{turn.denied.join("、")}</p>}
          <p className="agent-meta">{formatDateTime(turn.createdAt)}</p>
        </li>;
      })}
    </ol>}
  </section>;
}
