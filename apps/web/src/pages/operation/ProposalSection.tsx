import { ArrowRight } from "lucide-react";
import { useEffect, useId, useState } from "react";
import { Button } from "@/components/ui/button";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Section } from "../../components/Section";
import { SourceList } from "../../components/SourceList";
import { errorText } from "../../lib/api";
import { formatDateTime, refLabel } from "../../lib/labels";
import { decideProposal, listProposals } from "../../lib/proposals";
import type { Proposal } from "../../model/Proposal";
import { alertClass } from "./form";
import type { DraftSource } from "./usePageDrafts";

type Decision = "accept" | "reject";

/** 项目里落在本页的修改建议；决定后重读建议，采纳会改写页面，还要重读项目。 */
export function usePageProposals(source: DraftSource | undefined, pageId: string) {
  const projectId = source?.projectId;
  const [proposals, setProposals] = useState<Proposal[]>([]);
  const [error, setError] = useState("");
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    if (!projectId) return;
    const controller = new AbortController();
    listProposals(projectId, controller.signal).then(
      (list) => {
        if (controller.signal.aborted) return;
        setProposals(list);
        setError("");
      },
      (failure: unknown) => {
        if (!controller.signal.aborted) setError(errorText(failure));
      },
    );
    return () => controller.abort();
  }, [projectId, attempt]);
  const decided = (decision: Decision) => {
    if (decision === "accept") source?.refresh();
    setAttempt((value) => value + 1);
  };
  return { proposals: proposals.filter((item) => item.pageId === pageId), error, decided };
}

export function ProposalSection({ projectId, proposals, error, decided }: {
  projectId: string;
  proposals: Proposal[];
  error: string;
  decided: (decision: Decision) => void;
}) {
  return (
    <Section title="修改建议" count={proposals.length}>
      {error && <p className={alertClass} role="alert">{error}</p>}
      <div className="flex flex-col gap-2">
        {proposals.map((proposal) => (
          <ProposalCard key={proposal.id} projectId={projectId} proposal={proposal} decided={decided} />
        ))}
      </div>
    </Section>
  );
}

function ProposalCard({ projectId, proposal, decided }: {
  projectId: string;
  proposal: Proposal;
  decided: (decision: Decision) => void;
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
      await decideProposal(projectId, proposal.id, decision, { by: by.trim(), reason: reason.trim() || undefined });
      decided(decision);
    } catch (failure) {
      setError(errorText(failure));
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
    </div> : <p className="text-xs text-muted-foreground wrap-anywhere">
      {state.kind === "accepted" ? "已采纳" : "已拒绝"} · {state.by} · {formatDateTime(state.at)}
      {state.kind === "rejected" && state.reason && `：${state.reason}`}
    </p>}
  </div>;
}
