import { Button } from "@raystack/apsara";
import { useEffect, useState, type FormEvent } from "react";
import { actorName } from "../../chat/Thread";
import { Section } from "../../components/Section";
import { errorText } from "../../lib/api";
import { engineerName, onWrites, rememberEngineer } from "../../lib/chat";
import { addComment, listComments, replyComment, settleComment } from "../../lib/comments";
import { formatDateTime, refLabel } from "../../lib/labels";
import type { Comment } from "../../model/Comment";
import type { CommentTarget } from "../../model/CommentTarget";
import type { FieldRef } from "../../model/FieldRef";
import "./comments.css";

/** 本页的评论；对话面板宣布写入时重读，Agent 的回复随工具结果到达。 */
export function usePageComments(projectId: string | undefined, pageId: string) {
  const [loaded, setLoaded] = useState<{ pageId: string; comments: Comment[]; error: string }>();
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    if (!projectId) return;
    const controller = new AbortController();
    listComments(projectId, pageId, controller.signal).then(
      (comments) => {
        if (!controller.signal.aborted) setLoaded({ pageId, comments, error: "" });
      },
      (failure: unknown) => {
        if (!controller.signal.aborted) setLoaded({ pageId, comments: [], error: errorText(failure) });
      },
    );
    return () => controller.abort();
  }, [projectId, pageId, attempt]);
  useEffect(() => {
    if (!projectId) return;
    return onWrites((pageIds) => {
      if (pageIds.length === 0 || pageIds.includes(pageId)) setAttempt((value) => value + 1);
    });
  }, [projectId, pageId]);
  const current = loaded?.pageId === pageId ? loaded : undefined;
  const comments = current?.comments ?? [];
  return {
    comments,
    open: comments.filter((comment) => comment.state === "open").length,
    error: current?.error ?? "",
    reload: () => setAttempt((value) => value + 1),
  };
}

type PageComments = ReturnType<typeof usePageComments>;

function targetLabel(target: CommentTarget) {
  switch (target.kind) {
    case "page":
      return "整页";
    case "field":
      return refLabel(target.field);
    case "slot":
      return `图位 ${target.slot + 1}`;
  }
}

export function CommentSection({ projectId, pageId, slots, selected, comments }: {
  projectId: string;
  pageId: string;
  slots: string[];
  selected: FieldRef | null;
  comments: PageComments;
}) {
  const [by, setBy] = useState(engineerName);
  return (
    <Section title="评论" count={comments.open}>
      {comments.error && <p className="flow-error" role="alert">{comments.error}</p>}
      <div className="op-proposals">
        {comments.comments.map((comment) => (
          <CommentCard key={comment.id} projectId={projectId} comment={comment} by={by} changed={comments.reload} />
        ))}
      </div>
      <NewCommentForm projectId={projectId} pageId={pageId} slots={slots} selected={selected} by={by}
        changed={comments.reload} />
      <div className="flow-fields op-comment-by">
        <label>署名<input value={by} onChange={(event) => setBy(event.target.value)} autoComplete="name" /></label>
      </div>
    </Section>
  );
}

/** 提交时记下署名，失败时把原因留在表单里。 */
function useSubmit(by: string, changed: () => void) {
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState("");
  async function submit(action: (name: string) => Promise<unknown>) {
    const name = by.trim();
    if (!name) {
      setError("请写下署名");
      return false;
    }
    setSubmitting(true);
    setError("");
    try {
      await action(name);
      rememberEngineer(name);
      changed();
      return true;
    } catch (failure) {
      setError(errorText(failure));
      return false;
    } finally {
      setSubmitting(false);
    }
  }
  return { submitting, error, submit };
}

function CommentCard({ projectId, comment, by, changed }: {
  projectId: string;
  comment: Comment;
  by: string;
  changed: () => void;
}) {
  const [text, setText] = useState("");
  const { submitting, error, submit } = useSubmit(by, changed);
  const open = comment.state === "open";

  async function reply(event: FormEvent) {
    event.preventDefault();
    if (await submit((name) => replyComment(projectId, comment.id, { text: text.trim(), by: name }))) setText("");
  }

  return <article className="agent-proposal op-comment" data-state={comment.state}>
    <p className="agent-target">
      {targetLabel(comment.target)}
      <span className="op-comment-state">{open ? "未解决" : "已解决"}</span>
    </p>
    <ol className="op-comment-thread">
      {comment.thread.map((entry, index) => (
        <li key={index}>
          <p className="agent-meta">{actorName(entry.actor)} · {formatDateTime(entry.at)}</p>
          {entry.body.kind === "note" ? <>
            <p>{entry.body.text}</p>
            {entry.body.pages.length > 0 && <p className="agent-meta">{entry.body.pages.join("、")}</p>}
          </> : <p className="agent-meta">{entry.body.kind === "resolved" ? "已解决" : "重新打开"}</p>}
        </li>
      ))}
    </ol>
    <form className="flow-fields agent-decision" onSubmit={(event) => void reply(event)}>
      {open && <label>回复<textarea rows={2} value={text} onChange={(event) => setText(event.target.value)} required /></label>}
      {error && <p className="flow-error" role="alert">{error}</p>}
      <div className="flow-actions">
        {open && <Button type="submit" size="small" variant="outline" disabled={submitting}>回复</Button>}
        <Button type="button" size="small" variant={open ? undefined : "outline"} disabled={submitting}
          onClick={() => void submit((name) => settleComment(projectId, comment.id, open ? "resolve" : "reopen", { by: name }))}>
          {open ? "解决" : "重新打开"}
        </Button>
      </div>
    </form>
  </article>;
}

function NewCommentForm({ projectId, pageId, slots, selected, by, changed }: {
  projectId: string;
  pageId: string;
  slots: string[];
  selected: FieldRef | null;
  by: string;
  changed: () => void;
}) {
  const [where, setWhere] = useState(selected ? "field" : "page");
  const [text, setText] = useState("");
  const { submitting, error, submit } = useSubmit(by, changed);
  useEffect(() => setWhere(selected ? "field" : "page"), [selected]);

  function target(): CommentTarget {
    if (where === "field" && selected) return { kind: "field", field: selected };
    if (where.startsWith("slot:")) return { kind: "slot", slot: Number(where.slice(5)) };
    return { kind: "page" };
  }

  async function pin(event: FormEvent) {
    event.preventDefault();
    const comment = { pageId, target: target(), text: text.trim() };
    if (await submit((name) => addComment(projectId, { ...comment, by: name }))) setText("");
  }

  return <form className="flow-fields op-comment-new" onSubmit={(event) => void pin(event)}>
    <label>位置<select value={where} onChange={(event) => setWhere(event.target.value)}>
      <option value="page">整页</option>
      {selected && <option value="field">{refLabel(selected)}</option>}
      {slots.map((range, slot) => <option key={range} value={`slot:${slot}`}>图位 {slot + 1} · {range}</option>)}
    </select></label>
    <label>评论<textarea rows={3} value={text} onChange={(event) => setText(event.target.value)} required /></label>
    {error &&<p className="flow-error" role="alert">{error}</p>}
    <div className="flow-actions">
      <Button type="submit" size="small" disabled={submitting}>钉评论</Button>
    </div>
  </form>;
}
