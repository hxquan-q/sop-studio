import { ArrowRight } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { Section } from "../../components/Section";
import { SourceList } from "../../components/SourceList";
import { errorText } from "../../lib/api";
import { formatDateTime, refLabel } from "../../lib/labels";
import { decideProposal, listProposals } from "../../lib/proposals";
import type { Proposal } from "../../model/Proposal";
import { alertClass } from "./form";
import type { DraftSource } from "./usePageDrafts";

type Decision = "accept" | "reject";

type ProposalRead = { projectId: string; attempt: number; list: Proposal[]; error: string };

/** 建议清单按项目读取；工程师的精确回执不用等下一次读取成功才能显示。 */
export function usePageProposals(source: DraftSource | undefined, pageId: string) {
  const projectId = source?.projectId;
  const [result, setResult] = useState<ProposalRead>();
  const [attempt, setAttempt] = useState(0);
  const readVersion = useRef(0);
  const [manualRead, setManualRead] = useState<{ projectId: string; pageId: string; attempt: number }>();
  const current = result?.projectId === projectId ? result : undefined;
  useEffect(() => {
    setResult((previous) => previous?.projectId === projectId ? previous : undefined);
    if (!projectId) return;
    const controller = new AbortController();
    const stillCurrent = () => !controller.signal.aborted && readVersion.current === attempt;
    listProposals(projectId, controller.signal).then(
      (list) => {
        if (stillCurrent()) setResult({ projectId, attempt, list, error: "" });
      },
      (failure: unknown) => {
        if (!stillCurrent()) return;
        setResult((previous) => ({
          projectId, attempt,
          list: previous?.projectId === projectId ? previous.list : [],
          error: errorText(failure),
        }));
      },
    );
    return () => controller.abort();
  }, [projectId, attempt]);

  const readAgain = () => {
    const next = ++readVersion.current;
    setAttempt(next);
    return next;
  };
  const retry = () => {
    if (projectId) setManualRead({ projectId, pageId, attempt: readAgain() });
  };
  const decided = (receipt: Proposal) => {
    setResult((previous) => {
      if (!previous || previous.projectId !== receipt.projectId) return previous;
      return { ...previous, list: previous.list.map((item) =>
        item.id === receipt.id && item.pageId === receipt.pageId ? receipt : item) };
    });
    if (receipt.state.kind === "accepted") source?.refresh();
    readAgain();
  };
  const proposals = (current?.list ?? []).filter((item) => item.projectId === projectId && item.pageId === pageId);
  const loading = Boolean(projectId && current?.attempt !== attempt);
  const showEmpty = Boolean(current && !loading && !current.error && proposals.length === 0
    && manualRead?.projectId === projectId && manualRead?.pageId === pageId && manualRead.attempt === current.attempt);
  return { proposals, error: current?.error ?? "", loading, showEmpty, retry, decided };
}

export function ProposalSection({ projectId, proposals, error, loading, showEmpty, retry, decided }: {
  projectId: string;
  proposals: Proposal[];
  error: string;
  loading: boolean;
  showEmpty: boolean;
  retry: () => void;
  decided: (receipt: Proposal) => void;
}) {
  const empty = useRef<HTMLParagraphElement>(null);
  const returnFocus = useRef(false);
  useLayoutEffect(() => {
    if (loading) return;
    if (showEmpty && returnFocus.current && document.activeElement === document.body) {
      empty.current?.focus({ preventScroll: true });
    }
    returnFocus.current = false;
  }, [loading, showEmpty]);

  return (
    <Section title="修改建议" count={proposals.length || undefined}>
      {loading && <p className="inline-flex items-center gap-1.5 text-xs text-muted-foreground" role="status">
        <Spinner aria-hidden="true" />正在读取修改建议
      </p>}
      {error && <div className="flex flex-wrap items-center gap-2">
        {!loading && <p className={alertClass} role="alert">{error}</p>}
        <Button type="button" size="sm" variant="outline" aria-disabled={loading} className="aria-disabled:opacity-50"
          onClick={(event) => {
            if (loading) return;
            returnFocus.current = document.activeElement === event.currentTarget;
            retry();
          }}>重试读取建议</Button>
      </div>}
      {showEmpty && <p ref={empty} role="status" tabIndex={-1}
        className="rounded-sm text-sm text-muted-foreground focus-visible:outline-2 focus-visible:outline-ring">
        本页没有修改建议
      </p>}
      <div className="flex flex-col gap-2">
        {proposals.map((proposal) => (
          <ProposalCard key={JSON.stringify([projectId, proposal.pageId, proposal.id])}
            projectId={projectId} proposal={proposal} decided={decided} />
        ))}
      </div>
    </Section>
  );
}

function ProposalCard({ projectId, proposal, decided }: {
  projectId: string;
  proposal: Proposal;
  decided: (receipt: Proposal) => void;
}) {
  const id = useId();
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
      const receipt = await decideProposal(projectId, proposal.id, decision, { by: by.trim(), reason: reason.trim() || undefined });
      if (receipt.projectId !== projectId || receipt.pageId !== proposal.pageId || receipt.id !== proposal.id
          || receipt.state.kind !== (decision === "accept" ? "accepted" : "rejected")) {
        throw new Error("建议处理回执不匹配，请重读后核对。");
      }
      decided(receipt);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setSubmitting(false);
    }
  }

  return <div className="flex flex-col gap-1.5 rounded-md bg-muted/50 p-2.5">
    <p className="font-semibold">{refLabel(proposal.target)}</p>
    <div className="flex flex-wrap items-center gap-1.5">
      <span className="text-muted-foreground line-through wrap-anywhere">{proposal.before || "（空）"}</span>
      <ArrowRight className="size-3.5 text-muted-foreground" aria-label="改为" />
      <span className="font-semibold wrap-anywhere">{proposal.after}</span>
    </div>
    <p>{proposal.rationale}</p>
    <SourceList sources={proposal.sources} />
    <p className="text-xs text-muted-foreground wrap-anywhere">{proposal.author} · {formatDateTime(proposal.createdAt)}</p>
    {state.kind === "open" ? <div className="mt-1 flex flex-col gap-2.5">
      <Field>
        <FieldLabel htmlFor={`${id}-by`}>处理人</FieldLabel>
        <Input id={`${id}-by`} value={by} onChange={(event) => setBy(event.target.value)} autoComplete="name" />
      </Field>
      <Field>
        <FieldLabel htmlFor={`${id}-reason`}>理由（可选）</FieldLabel>
        <Input id={`${id}-reason`} value={reason} onChange={(event) => setReason(event.target.value)} />
      </Field>
      {error && <p className={alertClass} role="alert">{error}</p>}
      <div className="flex flex-wrap items-center gap-2">
        <Button type="button" size="sm" onClick={() => void decide("accept")} disabled={submitting}>采纳</Button>
        <Button type="button" size="sm" variant="outline" onClick={() => void decide("reject")} disabled={submitting}>拒绝</Button>
      </div>
    </div> : <p className="text-xs text-muted-foreground wrap-anywhere" role="status">
      {state.kind === "accepted" ? "已采纳" : "已拒绝"} · {state.by} · {formatDateTime(state.at)}
      {state.kind === "rejected" && state.reason && `：${state.reason}`}
    </p>}
  </div>;
}
