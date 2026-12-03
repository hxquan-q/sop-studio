import { Callout as Notice, EmptyState, Progress } from "@raystack/apsara";
import type { Operation } from "../../model/Operation";
import { FindingList } from "../../components/FindingList";
import { Section } from "../../components/Section";
import { stateIcons, stateSummary } from "../../components/StateBadge";
import { stateLabels } from "../../lib/labels";

/** 没有页面的工序：按状态显示进度、失败原因或发现。 */
export function OperationStatus({ operation }: { operation: Operation }) {
  const { state } = operation;
  switch (state.kind) {
    case "generating":
      return (
        <div className="op-status">
          <Progress value={state.done} max={state.total} className="op-progress">
            <Progress.Label>{state.step}</Progress.Label>
            <Progress.Value>{() => `${state.done}/${state.total}`}</Progress.Value>
            <Progress.Track />
          </Progress>
        </div>
      );
    case "failed":
      return (
        <div className="op-status">
          <Notice type="alert" className="op-notice">
            {state.reason}
          </Notice>
        </div>
      );
    case "conflict":
    case "needsConfirmation":
      return (
        <div className="op-status op-status--findings">
          <Section title={stateLabels[state.kind]} count={state.findings.length}>
            <FindingList findings={state.findings} />
          </Section>
        </div>
      );
    default: {
      const Icon = stateIcons[state.kind];
      const summary = stateSummary(state);
      return (
        <div className="op-status">
          <EmptyState icon={<Icon size={28} strokeWidth={1.6} />} heading={summary ? `${stateLabels[state.kind]} · ${summary}` : stateLabels[state.kind]} />
        </div>
      );
    }
  }
}
