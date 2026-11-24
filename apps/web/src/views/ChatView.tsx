import { IconButton, Spinner } from "@raystack/apsara";
import { MessageSquare, SendHorizontal } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useNavigate, useParams } from "react-router-dom";
import { AUTHOR_LABEL, ChatBubble, generationNote, GatePills, StreamingBubble } from "../components/chat";
import { isGenerating, NoJob, opCodeLabel, opName, StarMark, StatusDot } from "../components/opStatus";
import { useWorkbenchStore } from "../store/workbench";

export function ChatView() {
  const params = useParams();
  const navigate = useNavigate();
  const job = useWorkbenchStore((s) => s.job);
  const sendChat = useWorkbenchStore((s) => s.sendChatStream);
  const chatStream = useWorkbenchStore((s) => s.chatStream);

  const operations = job?.operations ?? [];
  const requested = params.opCode;
  const active =
    requested && operations.some((o) => o.slice.op_code === requested)
      ? requested
      : (operations.find((o) => o.chat.length > 0)?.slice.op_code ?? operations[0]?.slice.op_code);
  const operation = operations.find((o) => o.slice.op_code === active);
  const streamText = chatStream && chatStream.opCode === active ? chatStream.text : "";
  const busy = chatStream !== null;

  const [draft, setDraft] = useState("");
  const [pending, setPending] = useState<{ opCode: string; text: string } | null>(null);
  const logRef = useRef<HTMLOListElement | null>(null);
  const activeRef = useRef(active);
  activeRef.current = active;
  const messageCount = operation?.chat.length ?? 0;

  useEffect(() => {
    const log = logRef.current;
    if (log) log.scrollTop = log.scrollHeight;
  }, [messageCount, pending, streamText]);

  useEffect(() => {
    setDraft("");
  }, [active]);

  if (!job) return <NoJob />;

  if (!active || !operation) {
    return (
      <div className="page">
        <p className="hint">该作业没有工步切片。</p>
      </div>
    );
  }

  const note = generationNote(operation);
  const generating = isGenerating(operation);
  const go = (code: string) => navigate(`/chat/${encodeURIComponent(code)}`);

  async function send() {
    const message = draft.trim();
    if (!message || busy || !active) return;
    const opCode = active;
    setPending({ opCode, text: message });
    setDraft("");
    try {
      await sendChat(opCode, message);
    } catch {
      if (activeRef.current === opCode) setDraft(message);
    } finally {
      setPending(null);
    }
  }

  return (
    <div className="page chat-page">
      <nav className="card chat-sessions" aria-label="工步会话">
        <header className="card-head card-head-rule">
          <h2 className="card-title">
            <MessageSquare size={17} strokeWidth={1.7} aria-hidden /> 工步会话
          </h2>
          <span className="hint">{operations.length} 道</span>
        </header>
        <ol className="chat-session-list">
          {operations.map((op) => {
            const code = op.slice.op_code;
            return (
              <li key={code}>
                <button
                  type="button"
                  className="chat-session-item"
                  aria-current={code === active ? "page" : undefined}
                  onClick={() => go(code)}
                >
                  <StatusDot op={op} />
                  <span className="chat-session-text">
                    <span className="chat-session-code">
                      {opCodeLabel(code)}
                      {op.slice.is_critical_star ? <StarMark /> : null}
                    </span>
                    <span className="chat-session-name">{opName(op.slice)}</span>
                  </span>
                  <span className="chat-session-count" aria-label={`${op.chat.length} 条消息`}>
                    {op.chat.length}
                  </span>
                </button>
              </li>
            );
          })}
        </ol>
      </nav>

      <section className="card chat-thread-card" aria-label="对话记录">
        <header className="chat-thread-head">
          <div className="chat-thread-title">
            <h1 className="page-title">
              {opCodeLabel(active)} {opName(operation.slice)}
            </h1>
            <div className="studio-tags">
              <span className="chip chip-channel">{AUTHOR_LABEL[operation.author]}</span>
              <span className="chip">{job.job_id}</span>
            </div>
          </div>
          <div className="chat-thread-gates">
            <span className="hint">当前工步门禁</span>
            <GatePills scorecard={operation.scorecard} />
          </div>
        </header>

        {note ? (
          <p className={`chat-note${generating ? " is-busy" : ""}`} role="status">
            {generating ? <Spinner size={1} /> : null}
            {note}
          </p>
        ) : null}

        <ol
          ref={logRef}
          className="chat-log chat-thread-log"
          role="log"
          aria-live="polite"
          aria-label="对话记录"
          aria-busy={busy}
        >
          {messageCount === 0 && !pending ? (
            <li className="chat-empty hint">
              针对本工步提问或提出修改，例如“补一条焊点目检”。助手只看本工步的物料、工装和工艺路线；给出修改稿时会先过 G1–G4
              校验，由你决定是否写入。
            </li>
          ) : null}
          {operation.chat.map((m) => (
            <ChatBubble
              key={`${m.at}_${m.role}`}
              message={m}
              opCode={active}
              currentText={operation.candidate.instructions_text}
            />
          ))}
          {pending?.opCode === active ? (
            <li className="chat-msg chat-msg-user">
              <p className="chat-text">{pending.text}</p>
            </li>
          ) : null}
          {streamText ? (
            <StreamingBubble text={streamText} />
          ) : pending?.opCode === active ? (
            <li className="chat-msg chat-msg-assistant chat-thinking">
              <Spinner size={1} />
              正在思考…
            </li>
          ) : null}
        </ol>

        <form
          className="chat-input"
          onSubmit={(e) => {
            e.preventDefault();
            void send();
          }}
        >
          <textarea
            className="chat-textarea"
            rows={3}
            placeholder="输入消息，Enter 发送，Shift+Enter 换行"
            value={draft}
            disabled={busy}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                void send();
              }
            }}
          />
          <IconButton type="submit" size={3} aria-label="发送" disabled={!draft.trim() || busy}>
            <SendHorizontal size={17} />
          </IconButton>
        </form>
      </section>
    </div>
  );
}
