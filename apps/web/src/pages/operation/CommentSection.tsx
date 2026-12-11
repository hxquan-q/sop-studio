import { MessageSquare } from "lucide-react";
import { useEffect, useId, useState, type FormEvent, type ReactNode } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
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
import { alertClass, selectClass } from "./form";

/** 未解决的评论数；给了 `pageIds` 时只数这些页上的。 */
export function openCount(comments: readonly Comment[], pageIds?: readonly string[]) {
  return comments.filter((comment) => comment.state === "open" && (!pageIds || pageIds.includes(comment.pageId))).length;
}

export function CommentCount({ count }: { count: number }) {
  if (count === 0) return null;
  return (
    <span className="ml-1.5 inline-flex items-center gap-0.5 text-xs text-warning">
      <MessageSquare className="size-3" aria-label="未解决评论" />
      {count}
    </span>
  );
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

/** 预览里点中的配图若是按图位出的图（`Panel_{页}_{图位}`，分格时后接 `_{格}of{格数}`），对应到那个图位。 */
function panelSlot(selected: FieldRef | null, pageId: string, slots: readonly string[]) {
  if (selected?.kind !== "panel") return undefined;
  const prefix = `Panel_${pageId}_`;
  if (!selected.id.startsWith(prefix)) return undefined;
  const slot = Number(selected.id.slice(prefix.length).split("_")[0]);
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
      <div className="flex flex-col gap-2">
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
      <div className="flex flex-col gap-2">
        {shown.map((comment) => {
          const page = pages.find((item) => item.id === comment.pageId);
          const where = page
            ? <a href={routeHref({ page: "operation", operationId: page.operationId, pageId: page.id })} className="text-primary hover:underline">{page.sheetName}</a>
            : <>{comment.pageId}<span className="ml-1.5 text-xs font-medium text-muted-foreground">页已删除</span></>;
          return <CommentCard key={comment.id} projectId={projectId} comment={comment} draft={draft} where={where} />;
        })}
      </div>
      <SignerField draft={draft} />
    </Section>
  );
}

function SignerField({ draft }: { draft: CommentDraft }) {
  const id = useId();
  return (
    <Field className="mt-1">
      <FieldLabel htmlFor={id}>署名</FieldLabel>
      <Input id={id} value={draft.by} onChange={(event) => draft.setBy(event.target.value)} autoComplete="name" />
    </Field>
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
  const id = useId();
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

  return <article className="flex flex-col gap-2 rounded-md bg-muted/50 p-2.5" data-state={comment.state}>
    <p className="font-semibold">
      {where && <>{where} · </>}
      {targetLabel(comment.target)}
      <Badge variant="outline" className={open ? "ml-2 bg-warning-soft text-warning" : "ml-2 bg-muted text-muted-foreground"}>
        {open ? "未解决" : "已解决"}
      </Badge>
    </p>
    <ol className="flex flex-col gap-2 wrap-anywhere">
      {comment.thread.map((entry, index) => (
        <li key={index}>
          <p className="text-xs text-muted-foreground">{actorName(entry.actor)} · {formatDateTime(entry.at)}</p>
          {entry.body.kind === "note" ? <>
            <p>{entry.body.text}</p>
            {entry.body.pages.length > 0 && <p className="text-xs text-muted-foreground">{entry.body.pages.join("、")}</p>}
          </> : <p className="text-xs text-muted-foreground">{entry.body.kind === "resolved" ? "已解决" : "重新打开"}</p>}
        </li>
      ))}
    </ol>
    <form className="mt-1 flex flex-col gap-2.5" onSubmit={(event) => void reply(event)}>
      {open && <Field>
        <FieldLabel htmlFor={id}>回复</FieldLabel>
        <Textarea id={id} rows={2} value={text} onChange={(event) => draft.setReply(comment.id, event.target.value)} required />
      </Field>}
      {error && <p className={alertClass} role="alert">{error}</p>}
      <div className="flex flex-wrap items-center gap-2">
        {open && <Button type="submit" size="sm" variant="outline" disabled={submitting}>回复</Button>}
        <Button type="button" size="sm" variant={open ? "default" : "outline"} disabled={submitting}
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
  const id = useId();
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

  return <form className="mt-1 flex flex-col gap-2.5" onSubmit={(event) => void pin(event)}>
    <Field>
      <FieldLabel htmlFor={`${id}-where`}>位置</FieldLabel>
      <select id={`${id}-where`} className={selectClass} value={where} onChange={(event) => setWhere(event.target.value)}>
        <option value="page">整页</option>
        {field && <option value="field">{refLabel(field)}</option>}
        {slots.map((range, slot) => <option key={range} value={`slot:${slot}`}>图位 {slot + 1} · {range}</option>)}
      </select>
    </Field>
    <Field>
      <FieldLabel htmlFor={`${id}-text`}>评论</FieldLabel>
      <Textarea id={`${id}-text`} rows={3} value={draft.text} onChange={(event) => draft.setText(event.target.value)} required />
    </Field>
    {error && <p className={alertClass} role="alert">{error}</p>}
    <div className="flex flex-wrap items-center gap-2">
      <Button type="submit" size="sm" disabled={submitting}>钉评论</Button>
    </div>
  </form>;
}
