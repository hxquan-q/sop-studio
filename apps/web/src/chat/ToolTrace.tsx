import { CircleCheck, CircleDashed, Clock3, CornerUpLeft, FileImage, FileSpreadsheet, ListChecks, LoaderCircle, MessageCircleQuestion, OctagonX, Pause, PenLine, ScanSearch, ShieldAlert, Unplug, Wrench, type LucideIcon } from "lucide-react";
import { useId } from "react";
import {
  Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceDescription, TraceIcon, TraceLine, TraceTitle,
} from "@/components/ui/trace";
import { Button } from "@/components/ui/button";
import { WorkbenchStatus, type WorkbenchTone } from "@/components/workbench";
import { cn } from "@/lib/utils";
import { engineerGate, renderEvidence, toolState, type ToolPhase, type ToolState } from "./executionStatus";
import { formatDuration } from "./labels";
import type { JobView, ToolCall } from "./replay";
import { toolAnchorId } from "./turnNavigation";

const STATES: Record<ToolState, { label: string; tone: WorkbenchTone; icon: LucideIcon }> = {
  done: { label: "调用完成", tone: "neutral", icon: CircleCheck },
  running: { label: "调用中", tone: "info", icon: LoaderCircle },
  paused: { label: "暂停待回执", tone: "warning", icon: Pause },
  unsynced: { label: "调用未同步", tone: "neutral", icon: Unplug },
  blocked: { label: "待处理", tone: "warning", icon: ShieldAlert },
  returned: { label: "已退回", tone: "neutral", icon: CornerUpLeft },
  failed: { label: "调用失败", tone: "danger", icon: OctagonX },
  unknown: { label: "调用无回执", tone: "neutral", icon: CircleDashed },
};
const BLOCK_HINTS = {
  cad: { label: "需先选件", details: "出图焦点尚无有效确认；先核对工程师指认的 STEP 实例。", icon: MessageCircleQuestion },
  image: { label: "待人工核图", details: "本次调用未向 Agent 提供图片，请由工程师核图。", icon: FileImage },
};

function blockHint(call: ToolCall) {
  const gate = engineerGate(call);
  return gate && BLOCK_HINTS[gate];
}

function compactDuration(ms: number) {
  if (ms < 1000) return `${Math.max(0, Math.round(ms))}ms`;
  const secs = ms / 1000;
  if (secs < 60) return `${secs.toFixed(1)}s`;
  const mins = Math.floor(secs / 60);
  const rest = Math.round(secs % 60);
  return rest ? `${mins}m${rest}s` : `${mins}m`;
}

const TOOL_ICONS: Record<string, LucideIcon> = {
  bom: FileSpreadsheet, generate: FileSpreadsheet, write_page: PenLine, render: FileImage,
  render_status: FileImage, view_image: FileImage, tasks: ListChecks, start_task: ListChecks, complete_task: ListChecks,
  check: ScanSearch,
};

export function ToolTrace({ calls, phase, jobs, connected, anchor, questionAction }: {
  calls: ToolCall[]; phase: ToolPhase; jobs?: Record<string, JobView>; connected: boolean; anchor?: string;
  questionAction?: (call: ToolCall) => (() => void) | undefined;
}) {
  if (!calls.length) return null;
  const rows = calls.map((call) => {
    const state = toolState(call, phase);
    const render = renderEvidence(call, jobs, connected);
    const hint = blockHint(call);
    return { call, state, render, hint, label: hint?.label ?? render?.label ?? STATES[state].label };
  });
  const counts = new Map<string, number>();
  for (const { label } of rows) counts.set(label, (counts.get(label) ?? 0) + 1);
  return (
    <Trace className="relative min-w-0 gap-0 pl-2" role="group" aria-label="工具调用">
      <span aria-hidden="true" className="absolute top-2 bottom-2 left-[9px] w-px bg-border" />
      {calls.length > 1 && <div role="status" className="relative flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-0.5 py-1 pr-2 pl-5 text-xs text-muted-foreground tabular-nums">
        <span className="font-medium text-foreground">工具调用 {calls.length} 次</span>
        {[...counts].map(([label, count]) =>
          <span className="max-w-full whitespace-normal" key={label}>{label} {count}</span>)}
      </div>}
      {rows.map((row, index) => <Tool key={`${row.call.callId}:${index}`} {...row}
        id={anchor ? toolAnchorId(anchor, index) : undefined} onLocate={questionAction?.(row.call)} />)}
    </Trace>
  );
}

function Tool({ call, state, render, hint, label, id, onLocate }: {
  call: ToolCall; state: ToolState; render: ReturnType<typeof renderEvidence>;
  hint: ReturnType<typeof blockHint>; label: string; id?: string; onLocate?: () => void;
}) {
  const { tone, icon: StatusIcon } = STATES[state];
  const Icon = hint?.icon ?? (render?.kind === "pending" || render?.kind === "missing" ? Clock3
    : render?.kind === "running" ? LoaderCircle : render?.kind === "failed" ? OctagonX
    : render?.kind === "cancelled" || render?.kind === "unsynced" ? CircleDashed
    : state === "done" ? TOOL_ICONS[call.tool] ?? Wrench : StatusIcon);
  const nextStep = hint?.details ?? (state === "failed" ? "工具调用未完成，不会自动重试。" : undefined);
  const important = render?.tone === "danger" || state === "failed";
  const elapsed = call.finishedAt ? Date.parse(call.finishedAt) - Date.parse(call.startedAt) : undefined;
  const duration = typeof elapsed === "number" && Number.isFinite(elapsed) && elapsed >= 0 ? elapsed : undefined;
  const durationLabel = duration === undefined ? undefined : compactDuration(duration);
  const nextStepId = useId();
  return (
    <TraceCollapsible id={id} tabIndex={id ? -1 : undefined} data-state-kind={state} className="focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring">
      <TraceCollapsibleTrigger className="min-h-9 w-full gap-2 rounded-lg px-2 py-1.5 hover:bg-muted/40 focus-visible:ring-inset"
        aria-describedby={nextStep ? nextStepId : undefined}>
        <TraceLine className="grid w-full flex-1 grid-cols-[1rem_minmax(0,1fr)] items-start gap-2">
          <TraceIcon className={cn("mt-0.5 grid size-5! place-items-center rounded-full bg-background ring-1 ring-border",
            (render?.kind === "running" || state === "running") && "ring-primary/40")}><Icon className={cn("size-3", (render?.kind === "running" || state === "running") && "text-primary motion-safe:animate-spin",
            important && "text-destructive", state === "blocked" && "text-warning")} /></TraceIcon>
          <span className="flex min-w-0 flex-col gap-0.5">
            <span className="flex min-w-0 flex-wrap items-start gap-x-2 gap-y-1">
              <TraceTitle className={cn("flex-[1_1_7rem] text-xs/5 font-medium whitespace-normal text-foreground wrap-anywhere",
                (render?.kind === "running" || state === "running") && "tool-call-shimmer-text")}>
                {call.title}
              </TraceTitle>
              <TraceDescription className="flex min-w-0 max-w-full">
                <WorkbenchStatus tone={render?.tone ?? tone}>{label}</WorkbenchStatus>
              </TraceDescription>
              {durationLabel && <span className="shrink-0 font-mono text-[11px] text-muted-foreground tabular-nums">{durationLabel}</span>}
            </span>
            {render && <TraceDescription className="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-0.5 text-xs leading-4 text-muted-foreground">
              <span>提交出图请求</span>
              {render.count && <span className="font-mono">{render.count}</span>}
            </TraceDescription>}
          </span>
        </TraceLine>
      </TraceCollapsibleTrigger>
      {nextStep && <div className={cn("mx-2.5 mb-1.5 ml-[2.125rem] flex min-w-0 flex-wrap items-center justify-between gap-1.5 rounded-sm border-l-2 px-2 py-1 text-xs",
        important ? "border-destructive/45 bg-destructive-soft/40 text-destructive"
          : "border-warning/45 bg-warning-soft/40 text-foreground")}>
        <p id={nextStepId} className="min-w-0 wrap-anywhere">{nextStep}</p>
        {onLocate && <Button type="button" size="xs" variant="outline" onClick={onLocate}>定位选件提问</Button>}
      </div>}
      <TraceCollapsibleContent className="mx-2.5! ml-[2.125rem]! mt-0! pb-1">
        {state === "unknown" && <p className="mb-1 text-xs wrap-anywhere">这一轮已结束，没有收到此调用的结果。</p>}
        {state === "returned" && <p className="mb-1 text-xs wrap-anywhere">Studio 未执行，原因已交给 Agent。</p>}
        {render?.kind === "failed" && <p className="mb-1 text-xs text-destructive">核对工序图位后再决定是否重试。</p>}
        <dl className="flex min-w-0 flex-wrap gap-x-4 gap-y-1 text-xs">
          <div className="min-w-0"><dt>调用</dt><dd className="font-mono text-foreground wrap-anywhere">{call.tool}</dd></div>
          {duration !== undefined && (
            <div><dt className="flex items-center gap-1"><Clock3 aria-hidden="true" className="size-3" />调用耗时</dt>
              <dd className="text-foreground">{duration < 1000 ? "< 1 秒" : formatDuration(duration)}</dd></div>
          )}
          {Boolean(call.pages?.length) && <div className="min-w-0"><dt>写入页</dt><dd className="font-mono text-foreground wrap-anywhere">{call.pages?.join("、")}</dd></div>}
        </dl>
      </TraceCollapsibleContent>
    </TraceCollapsible>
  );
}
