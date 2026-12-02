import { ArrowDown, Check, ChevronDown, FileText, ListChecks, Move, SendHorizontal } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { adopt, chat, errorText, getPage, StudioApiError, type ChatReply, type PageDetail, type Product, type Proposal, type Source } from "./api";

interface Turn {
  question: string;
  answer: ChatReply;
  adoptedRevision?: number;
}

type Action = { kind: "chat"; question: string } | { kind: "adopt"; proposalId: string } | { kind: "reload" };

interface Problem {
  message: string;
  needsReload: boolean;
}

const ACTION_ERRORS = { chat: "查询失败", adopt: "采纳失败", reload: "重新载入失败" };

function SourceLine({ source }: { source: Source }) {
  return (
    <div className="next-source">
      <FileText size={14} aria-hidden="true" />
      <p>出处：{source.workbook} <span>· {source.sheet}</span></p>
    </div>
  );
}

function Evidence({ page }: { page: PageDetail }) {
  const sections = [
    { label: "作业步骤", items: page.steps },
    { label: "工艺参数", items: page.params },
    { label: "自检", items: page.self_checks },
    { label: "互检", items: page.mutual_checks },
  ];
  return (
    <details className="next-evidence">
      <summary><FileText size={16} aria-hidden="true" />查看工序原件证据<ChevronDown size={15} aria-hidden="true" /></summary>
      <div className="next-evidence-body">
        <SourceLine source={page.source} />
        {sections.map(({ label, items }) => (
          <div key={label}>
            <h3>{label}</h3>
            {items.length ? <ul>{items.map((item, index) => <li key={index}>{item}</li>)}</ul> : <p>原件未列出</p>}
          </div>
        ))}
      </div>
    </details>
  );
}

interface ProposalProps {
  proposal: Proposal;
  adoptedRevision?: number;
  revision: number;
  pending: Action | null;
  needsReload: boolean;
  onAdopt: () => void;
}

function ProposalDiff({ proposal, adoptedRevision, revision, pending, needsReload, onAdopt }: ProposalProps) {
  const adopting = pending?.kind === "adopt" && pending.proposalId === proposal.id;
  return (
    <section className="next-proposal" aria-label="标注重排差异">
      <div className="next-proposal-heading"><h3>标注重排差异</h3><span>第 {proposal.panel + 1} 张图</span></div>
      <p>{proposal.description}</p>
      <dl className="next-diff">
        <div className="next-diff-before"><dt>现有</dt><dd>{proposal.from}</dd></div>
        <ArrowDown size={14} aria-hidden="true" />
        <div className="next-diff-after"><dt>拟调整</dt><dd>{proposal.to}</dd></div>
      </dl>
      {adoptedRevision !== undefined ? (
        <p className="next-adoption-status" role="status"><Check size={16} aria-hidden="true" />已采纳至草稿 R{adoptedRevision}</p>
      ) : proposal.revision !== revision ? (
        <p className="next-stale">此提案基于草稿 R{proposal.revision}，当前显示 R{revision}，不可采纳。</p>
      ) : (
        <button className="next-button next-button-primary" type="button" disabled={pending !== null || needsReload} onClick={onAdopt}>
          {adopting ? "正在采纳…" : "采纳重排"}
        </button>
      )}
    </section>
  );
}

export function OperationAssistant({ product, page, onPageChange }: {
  product: Product;
  page: PageDetail;
  onPageChange: (page: PageDetail, panel?: number) => void;
}) {
  const [input, setInput] = useState("");
  const [turns, setTurns] = useState<Turn[]>([]);
  const [pending, setPending] = useState<Action | null>(null);
  const [problem, setProblem] = useState<Problem>();
  const inFlight = useRef<AbortController | null>(null);
  const conversation = useRef<HTMLDivElement>(null);
  const asking = pending?.kind === "chat";
  const needsReload = problem?.needsReload ?? false;
  const locked = needsReload || pending !== null;

  useEffect(() => () => inFlight.current?.abort(), []);

  useEffect(() => {
    const log = conversation.current;
    if (log) log.scrollTop = log.scrollHeight;
  }, [turns.length, asking]);

  async function run<T>(action: Action, request: (signal: AbortSignal) => Promise<T>, commit: (value: T) => void) {
    if (inFlight.current) return;
    const controller = new AbortController();
    inFlight.current = controller;
    setPending(action);
    if (action.kind !== "reload") setProblem(undefined);
    try {
      const value = await request(controller.signal);
      if (!controller.signal.aborted) {
        if (action.kind === "reload") setProblem(undefined);
        commit(value);
      }
    } catch (error) {
      if (!controller.signal.aborted) {
        setProblem({
          message: `${ACTION_ERRORS[action.kind]}：${errorText(error)}`,
          needsReload: action.kind === "reload" || (error instanceof StudioApiError && error.status === 409),
        });
      }
    } finally {
      if (!controller.signal.aborted) {
        inFlight.current = null;
        setPending(null);
      }
    }
  }

  function ask(text: string, fromInput = false) {
    const question = text.trim();
    if (!question || locked) return;
    void run(
      { kind: "chat", question },
      (signal) => chat(product.id, page.id, question, page.revision, signal),
      (answer) => {
        setTurns((current) => [...current, { question, answer }]);
        if (answer.proposal && answer.proposal.revision !== page.revision) {
          setProblem({ message: "草稿版本与提案不一致，请重新载入工序。", needsReload: true });
        }
        if (fromInput) setInput((current) => current.trim() === question ? "" : current);
      },
    );
  }

  function adoptProposal(proposal: Proposal) {
    if (locked || proposal.revision !== page.revision) return;
    void run(
      { kind: "adopt", proposalId: proposal.id },
      (signal) => adopt(product.id, page.id, proposal.id, page.revision, signal),
      (updated) => {
        onPageChange(updated, proposal.panel);
        setTurns((current) => current.map((turn) => turn.answer.proposal?.id === proposal.id
          ? { ...turn, adoptedRevision: updated.revision }
          : turn));
      },
    );
  }

  function reloadPage() {
    void run({ kind: "reload" }, (signal) => getPage(product.id, page.id, signal), onPageChange);
  }

  return (
    <>
      <div className="next-assistant-context">
        <strong>{product.name} / {page.id}</strong>
        <p>只查询本工序的原件证据，或提出标注重排。</p>
      </div>

      <div className="next-conversation" ref={conversation}>
        <Evidence page={page} />
        {turns.length === 0 && !asking && <p className="next-first-question">可以问作业步骤、工艺参数、自检或互检。</p>}
        <div className="next-turns" role="log" aria-label="工序对话">
          {turns.map((turn, index) => (
            <article className="next-turn" key={index}>
              <p className="next-question"><span className="next-visually-hidden">你： </span>{turn.question}</p>
              <div className="next-answer">
                <p><span className="next-visually-hidden">助手： </span>{turn.answer.reply}</p>
                <SourceLine source={turn.answer.source} />
                {turn.answer.proposal && (
                  <ProposalDiff
                    proposal={turn.answer.proposal}
                    adoptedRevision={turn.adoptedRevision}
                    revision={page.revision}
                    pending={pending}
                    needsReload={needsReload}
                    onAdopt={() => turn.answer.proposal && adoptProposal(turn.answer.proposal)}
                  />
                )}
              </div>
            </article>
          ))}
          {asking && (
            <div className="next-turn">
              <p className="next-question"><span className="next-visually-hidden">你： </span>{pending.question}</p>
              <p className="next-answer" role="status">正在查询工序证据…</p>
            </div>
          )}
        </div>
      </div>

      <form className="next-composer" onSubmit={(event) => {
        event.preventDefault();
        ask(input, true);
      }}>
        {problem && (
          <div className="next-recovery">
            <p className="next-request-error" role="alert">{problem.message}</p>
            {needsReload && (
              <button className="next-button" type="button" disabled={pending !== null} onClick={reloadPage}>
                {pending?.kind === "reload" ? "正在重新载入…" : "重新载入工序"}
              </button>
            )}
          </div>
        )}
        <div className="next-quick-asks" role="group" aria-label="快捷提问">
          <button className="next-button" type="button" disabled={locked} onClick={() => ask("核对当前工序")}>
            <ListChecks size={15} aria-hidden="true" />核对当前工序
          </button>
          <button className="next-button" type="button" disabled={locked} onClick={() => ask("重排当前工序标注")}>
            <Move size={15} aria-hidden="true" />重排当前工序标注
          </button>
        </div>
        <div className="next-message-field">
          <textarea
            aria-label="向当前工序提问"
            placeholder="例如：这道工序的自检要求是什么？"
            rows={2}
            value={input}
            onChange={(event) => setInput(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
                event.preventDefault();
                ask(input, true);
              }
            }}
          />
          <button className="next-button next-button-primary" type="submit" aria-label="发送问题" disabled={locked || !input.trim()}>
            <SendHorizontal size={17} aria-hidden="true" />
          </button>
        </div>
      </form>
    </>
  );
}
