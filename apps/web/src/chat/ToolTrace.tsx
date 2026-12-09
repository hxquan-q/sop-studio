import { CircleCheck, CircleDashed, Clock3, FileImage, FileSpreadsheet, ListChecks, LoaderCircle, OctagonX, Pause, PenLine, ShieldAlert, Unplug, Wrench, type LucideIcon } from "lucide-react";
import { useId } from "react";
import {
  Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceDescription, TraceIcon, TraceLine, TraceTitle,
} from "@/components/ui/trace";
import { WorkbenchStatus, type WorkbenchTone } from "@/components/workbench";
import { cn } from "@/lib/utils";
import { renderEvidence, toolState, type ToolPhase, type ToolState } from "./executionStatus";
import { formatDuration } from "./labels";
import type { JobView, ToolCall } from "./replay";
import { toolAnchorId } from "./turnNavigation";

const STATES: Record<ToolState, { label: string; tone: WorkbenchTone; icon: LucideIcon }> = {
  done: { label: "调用完成", tone: "success", icon: CircleCheck },
  running: { label: "调用中", tone: "info", icon: LoaderCircle },
  paused: { label: "暂停待回执", tone: "warning", icon: Pause },
  unsynced: { label: "调用未同步", tone: "neutral", icon: Unplug },
  blocked: { label: "未获准", tone: "warning", icon: ShieldAlert },
  failed: { label: "调用失败", tone: "danger", icon: OctagonX },
  unknown: { label: "调用无回执", tone: "neutral", icon: CircleDashed },
};
const TOOL_ICONS: Record<string, LucideIcon> = {
  bom: FileSpreadsheet, generate: FileSpreadsheet, write_page: PenLine, render: FileImage,
  render_status: FileImage, view_image: FileImage, tasks: ListChecks, start_task: ListChecks, submit_task: ListChecks,
};

export function ToolTrace({ calls, phase, jobs, connected, anchor }: {
  calls: ToolCall[]; phase: ToolPhase; jobs?: Record<string, JobView>; connected: boolean; anchor?: string;
}) {
  if (!calls.length) return null;
  const counts = new Map<ToolState, number>();
  for (const call of calls) {
    const state = toolState(call, phase);
    counts.set(state, (counts.get(state) ?? 0) + 1);
  }
  return (
    <Trace className="gap-0 divide-y border-y bg-card" role="group" aria-label="工具调用">
      {calls.length > 1 && <div role="status" className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-0.5 rounded-t-md bg-muted/40 px-2.5 py-1.5 text-xs text-muted-foreground">
        <span className="font-medium text-foreground">工具调用 {calls.length} 次</span>
        {(Object.keys(STATES) as ToolState[]).map((state) => counts.has(state)
          ? <span className="whitespace-nowrap" key={state}>{STATES[state].label} {counts.get(state)}</span> : null)}
      </div>}
      {calls.map((call, index) => <Tool key={`${call.callId}:${index}`} call={call} phase={phase}
        jobs={jobs} connected={connected} id={anchor ? toolAnchorId(anchor, index) : undefined} />)}
    </Trace>
  );
}

function Tool({ call, phase, jobs, connected, id }: {
  call: ToolCall; phase: ToolPhase; jobs?: Record<string, JobView>; connected: boolean; id?: string;
}) {
  const state = toolState(call, phase);
  const { label, tone, icon: StatusIcon } = STATES[state];
  const Icon = state === "done" ? TOOL_ICONS[call.tool] ?? Wrench : StatusIcon;
  const render = renderEvidence(call, jobs, connected);
  const nextStep = state === "blocked" ? "核对前置条件或工程师审批。"
    : state === "failed" ? "工具调用未完成，不会自动重试。" : undefined;
  const important = render?.tone === "danger" || state === "failed";
  const duration = call.finishedAt && Date.parse(call.finishedAt) - Date.parse(call.startedAt);
  const nextStepId = useId();
  return (
    <TraceCollapsible id={id} tabIndex={id ? -1 : undefined} data-state-kind={state} className="focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring">
      <TraceCollapsibleTrigger className="min-h-9 w-full gap-2 px-2.5 py-1.5 hover:bg-muted/45 focus-visible:ring-inset"
        aria-describedby={nextStep ? nextStepId : undefined}>
        <TraceLine className="grid w-full flex-1 grid-cols-[1rem_minmax(0,1fr)] items-start gap-2">
          <TraceIcon className="mt-0.5"><Icon className={cn(state === "running" && "text-primary motion-safe:animate-spin",
            important && "text-destructive", state === "blocked" && "text-warning")} /></TraceIcon>
          <span className="flex min-w-0 flex-col gap-0.5">
            <span className="flex min-w-0 flex-wrap items-start gap-x-2 gap-y-1">
              <TraceTitle className="flex-[1_1_9rem] text-xs/5 font-semibold whitespace-normal text-foreground wrap-anywhere">
                {call.title}
              </TraceTitle>
              <TraceDescription className="flex min-w-0 max-w-full">
                <WorkbenchStatus tone={render?.tone ?? tone}>{render?.label ?? label}</WorkbenchStatus>
              </TraceDescription>
            </span>
            {render && <TraceDescription className="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-0.5 text-xs leading-4 text-muted-foreground">
              <span>提交出图请求</span>
              {render.count && <span className="font-mono">{render.count}</span>}
            </TraceDescription>}
          </span>
        </TraceLine>
      </TraceCollapsibleTrigger>
      {nextStep && <p id={nextStepId} className={cn("mx-2.5 mb-1.5 ml-[2.125rem] min-w-0 rounded-sm border-l-2 px-2 py-1 text-xs wrap-anywhere",
        important ? "border-destructive/45 bg-destructive-soft/40 text-destructive"
          : "border-warning/45 bg-warning-soft/40 text-foreground")}>{nextStep}</p>}
      <TraceCollapsibleContent className="mx-2.5! ml-[2.125rem]! mt-0! pb-1">
        {state === "unknown" && <p className="mb-1 text-xs wrap-anywhere">这一轮已结束，没有收到此调用的结果。</p>}
        {render?.label === "出图失败" && <p className="mb-1 text-xs text-destructive">核对工序图位后再决定是否重试。</p>}
        <dl className="flex min-w-0 flex-wrap gap-x-4 gap-y-1 text-xs">
          <div className="min-w-0"><dt>调用</dt><dd className="font-mono text-foreground wrap-anywhere">{call.tool}</dd></div>
          {typeof duration === "number" && Number.isFinite(duration) && duration >= 0 && (
            <div><dt className="flex items-center gap-1"><Clock3 aria-hidden="true" className="size-3" />调用耗时</dt>
              <dd className="text-foreground">{duration < 1000 ? "< 1 秒" : formatDuration(duration)}</dd></div>
          )}
          {Boolean(call.pages?.length) && <div className="min-w-0"><dt>写入页</dt><dd className="font-mono text-foreground wrap-anywhere">{call.pages?.join("、")}</dd></div>}
        </dl>
      </TraceCollapsibleContent>
    </TraceCollapsible>
  );
}
