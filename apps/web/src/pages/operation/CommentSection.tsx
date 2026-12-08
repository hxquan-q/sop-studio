import { Button } from "@raystack/apsara";
import { MessageSquare } from "lucide-react";
import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { actorName } from "../../chat/Thread";
import { Section } from "../../components/Section";
import { errorText } from "../../lib/api";
import { announceWrites, engineerName, rememberEngineer } from "../../lib/chat";
import { addComment, replyComment, settleComment } from "../../lib/comments";
import { formatDateTime, refLabel } from "../../lib/labels";
import { routeHref } from "../../lib/route";
import type { Comment } from "../../model/Comment";
import type { CommentTarget } from "../../model/CommentTarget";
import type { FieldRef } from "../../model/FieldRef";
import type { Page } from "../../model/Page";
import "./comments.css";

/** 未解决的评论数；给了 `pageIds` 时只数这些页上的。 */
export function openCount(comments: readonly Comment[], pageIds?: readonly string[]) {
  return comments.filter((comment) => comment.state === "open" && (!pageIds || pageIds.includes(comment.pageId))).length;
}

export function CommentCount({ count }: { count: number }) {
  if (count === 0) return null;
  return <span className="op-comment-count"><MessageSquare size={12} aria-label="未解决评论" />{count}</span>;
}

/** 评论框里还没提交的文字和署名。侧栏和窄屏弹出层共用一份，切换时不丢。 */
export function useCommentDraft() {
  const [by, setBy] = useState(engineerName);
  const [text, setText] = useState("");
  const [replies, setReplies] = useState<Record<string, string>>({});
  return {
    by,
    setBy,
    text,
    setText,
    reply: (commentId: string) => replies[commentId] ?? "",
    setReply: (commentId: string, value: string) => setReplies((all) => ({ ...all, [commentId]: value })),
  };
}

type CommentDraft = ReturnType<typeof useCommentDraft>;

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

/** 预览里点中的配图若是按图位出的图（`Panel_{页}_{图位}`），对应到那个图位。 */
function panelSlot(selected: FieldRef | null, pageId: string, slots: readonly string[]) {
  if (selected?.kind !== "panel") return undefined;
  const prefix = `Panel_${pageId}_`;
  if (!selected.id.startsWith(prefix)) return undefined;
  const slot = Number(selected.id.slice(prefix.length));
  return Number.isInteger(slot) && slot >= 0 && slot < slots.length ? slot : undefined;
}

/** 编审页：本页的评论和钉新评论。 */
export function CommentSection({ projectId, pageId, comments, slots, selected, draft }: {
  projectId: string;
  pageId: string;
  comments: Comment[];
  slots: string[];
  selected: FieldRef | null;
  draft: CommentDraft;
}) {
  return (
    <Section title="评论" count={openCount(comments)}>
      <div className="op-proposals">
        {comments.map((comment) => (
          <CommentCard key={comment.id} projectId={projectId} comment={comment} draft={draft} />
        ))}
      </div>
      <NewCommentForm projectId={projectId} pageId={pageId} slots={slots} selected={selected} draft={draft} />
      <SignerField draft={draft} />
    </Section>
  );
}

/** 签审页：整个项目未解决的评论；所在页已不存在的评论在别处打不开，已解决的也列出。 */
export function ProjectComments({ projectId, comments, pages }: { projectId: string; comments: Comment[]; pages: Page[] }) {
  const draft = useCommentDraft();
  const shown = comments.filter((comment) => comment.state === "open" || !pages.some((page) => page.id === comment.pageId));
  if (shown.length === 0) return null;
  return (
    <Section title="评论" count={openCount(comments)}>
      <div className="op-proposals">
        {shown.map((comment) => {
          const page = pages.find((item) => item.id === comment.pageId);
          const where = page
            ? <a href={routeHref({ page: "operation", operationId: page.operationId, pageId: page.id })}>{page.sheetName}</a>
            : <>{comment.pageId}<span className="op-comment-gone">页已删除</span></>;
          return <CommentCard key={comment.id} projectId={projectId} comment={comment} draft={draft} where={where} />;
        })}
      </div>
      <SignerField draft={draft} />
    </Section>
  );
}

function SignerField({ draft }: { draft: CommentDraft }) {
  return (
    <div className="flow-fields op-comment-by">
      <label>署名<input value={draft.by} onChange={(event) => draft.setBy(event.target.value)} autoComplete="name" /></label>
    </div>
  );
}

/** 提交时记下署名，成功后通知各处重读；失败时把原因留在表单里。 */
function useSubmit(by: string) {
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
      announceWrites([]);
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

function CommentCard({ projectId, comment, draft, where }: {
  projectId: string;
  comment: Comment;
  draft: CommentDraft;
  where?: ReactNode;
}) {
  const { submitting, error, submit } = useSubmit(draft.by);
  const open = comment.state === "open";
  const text = draft.reply(comment.id);

  async function reply(event: FormEvent) {
    event.preventDefault();
    const body = text.trim();
    if (await submit((name) => replyComment(projectId, comment.id, { text: body, by: name }))) {
      draft.setReply(comment.id, "");
    }
  }

  return <article className="agent-proposal op-comment" data-state={comment.state}>
    <p className="agent-target">
      {where && <>{where} · </>}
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
      {open && <label>回复
        <textarea rows={2} value={text} onChange={(event) => draft.setReply(comment.id, event.target.value)} required />
      </label>}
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

function NewCommentForm({ projectId, pageId, slots, selected, draft }: {
  projectId: string;
  pageId: string;
  slots: string[];
  selected: FieldRef | null;
  draft: CommentDraft;
}) {
  const picked = panelSlot(selected, pageId, slots);
  const field = picked === undefined ? selected : null;
  const preferred = picked !== undefined ? `slot:${picked}` : field ? "field" : "page";
  const [where, setWhere] = useState(preferred);
  const { submitting, error, submit } = useSubmit(draft.by);
  useEffect(() => setWhere(preferred), [selected, preferred]);

  function target(): CommentTarget {
    if (where === "field" && field) return { kind: "field", field };
    if (where.startsWith("slot:")) return { kind: "slot", slot: Number(where.slice(5)) };
    return { kind: "page" };
  }

  async function pin(event: FormEvent) {
    event.preventDefault();
    const comment = { pageId, target: target(), text: draft.text.trim() };
    if (await submit((name) => addComment(projectId, { ...comment, by: name }))) draft.setText("");
  }

  return <form className="flow-fields op-comment-new" onSubmit={(event) => void pin(event)}>
    <label>位置<select value={where} onChange={(event) => setWhere(event.target.value)}>
      <option value="page">整页</option>
      {field && <option value="field">{refLabel(field)}</option>}
      {slots.map((range, slot) => <option key={range} value={`slot:${slot}`}>图位 {slot + 1} · {range}</option>)}
    </select></label>
    <label>评论<textarea rows={3} value={draft.text} onChange={(event) => draft.setText(event.target.value)} required /></label>
    {error && <p className="flow-error" role="alert">{error}</p>}
    <div className="flow-actions">
      <Button type="submit" size="small" disabled={submitting}>钉评论</Button>
    </div>
  </form>;
}
