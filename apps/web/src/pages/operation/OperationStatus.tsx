import { Empty, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Progress } from "@/components/ui/progress";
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
        <div className="mx-auto mt-14 grid max-w-[560px] grid-cols-[1fr_auto] gap-2 rounded-lg border bg-card p-5">
          <span>{state.step}</span>
          <span className="text-muted-foreground">{state.done}/{state.total}</span>
          {/* 组件只用 value 画进度条，不传给 Radix，读屏用的数值在这里补上 */}
          <Progress className="col-span-full" value={(state.done / state.total) * 100} aria-label={state.step}
            aria-valuenow={state.done} aria-valuemax={state.total} aria-valuetext={`${state.done}/${state.total}`} />
        </div>
      );
    case "failed":
      return (
        <div className="mx-auto mt-14 max-w-[560px]">
          <p role="alert" className="rounded-md bg-destructive-soft px-3 py-2 text-sm text-destructive wrap-anywhere">
            {state.reason}
          </p>
        </div>
      );
    case "conflict":
    case "needsConfirmation":
      return (
        <div className="mx-auto mt-14 max-w-[640px]">
          <Section title={stateLabels[state.kind]} count={state.findings.length}>
            <FindingList findings={state.findings} />
          </Section>
        </div>
      );
    default: {
      const Icon = stateIcons[state.kind];
      const summary = stateSummary(state);
      return (
        <Empty className="mx-auto mt-14 max-w-[560px]">
          <EmptyHeader>
            <EmptyMedia variant="icon">
              <Icon />
            </EmptyMedia>
            <EmptyTitle>{summary ? `${stateLabels[state.kind]} · ${summary}` : stateLabels[state.kind]}</EmptyTitle>
          </EmptyHeader>
        </Empty>
      );
    }
  }
}
