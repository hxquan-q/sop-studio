import type { ReviewHistory } from "../model/ReviewHistory";
import type { ReviewState } from "../model/ReviewState";
import type { SignGate } from "../model/SignGate";

/** 夹具只存修订历史；签署条件按 sop-store `review::gates` 的同一规则推出。 */
export function reviewState(history: ReviewHistory): ReviewState {
  const gates = history.revisions.map((revision) => {
    const unchecked = history.diffs
      .filter((diff) => diff.to === revision.number)
      .flatMap((diff) => diff.changes)
      .filter((change) => change.kind === "fileOnly" || !change.covered);
    const confirmed = history.confirmations.some(
      (item) => item.revision === revision.number && item.sha256 === revision.file.sha256,
    );
    const audit = history.audits.find((item) => item.revision === revision.number);
    let gate: SignGate;
    if (!audit) gate = "unaudited";
    else if (audit.verdict === "draft") gate = "draft";
    else if (audit.verdict === "blocked") gate = "blocked";
    else if (audit.verdict === "needsReview" || unchecked.length > 0) gate = confirmed ? "ready" : "needsConfirmation";
    else gate = "ready";
    return { revision: revision.number, gate, unchecked };
  });
  return { history, gates };
}
