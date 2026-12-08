import { CircleCheck, CircleDashed, Clock3, FileImage, FileSpreadsheet, ListChecks, LoaderCircle, OctagonX, Pause, PenLine, ShieldAlert, Unplug, Wrench, type LucideIcon } from "lucide-react";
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
    <Trace className="gap-1" role="group" aria-label="工具调用">
      {calls.length > 1 && <div role="status" className="flex flex-wrap items-baseline gap-x-2.5 gap-y-1 text-xs text-muted-foreground">
        <span className="font-medium">工具调用 {calls.length} 次</span>
        {(Object.keys(STATES) as ToolState[]).map((state) => counts.has(state)
          ? <span key={state}>{STATES[state].label} {counts.get(state)}</span> : null)}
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
  const reason = state === "blocked" ? "请求未通过工具检查。请核对前置条件或工程师审批。"
    : state === "failed" ? "工具调用未完成。不会自动重试。"
      : state === "unknown" ? "这一轮已结束，没有收到此调用的结果。" : undefined;
  const duration = call.finishedAt && Date.parse(call.finishedAt) - Date.parse(call.startedAt);
  return (
    <TraceCollapsible id={id} tabIndex={id ? -1 : undefined} data-state-kind={state} className="rounded-md focus-visible:ring-2 focus-visible:ring-ring">
      <TraceCollapsibleTrigger className="min-h-7 hover:bg-muted/45">
        <TraceLine status={state === "failed" ? "error" : undefined} className="min-w-0 flex-wrap gap-x-1.5 gap-y-0.5">
          <TraceIcon><Icon className={cn(state === "running" && "text-primary motion-safe:animate-spin")} /></TraceIcon>
          <TraceTitle className="whitespace-normal wrap-anywhere">{call.title}</TraceTitle>
          <TraceDescription><WorkbenchStatus tone={render ? "neutral" : tone}>{render ? "提交出图请求" : label}</WorkbenchStatus></TraceDescription>
          {render && <TraceDescription className="inline-flex flex-wrap items-center gap-1">
            <WorkbenchStatus tone={render.tone}>{render.label}</WorkbenchStatus>
            {render.count && <span className="text-xs">{render.count}</span>}
          </TraceDescription>}
        </TraceLine>
      </TraceCollapsibleTrigger>
      <TraceCollapsibleContent>
        {reason && <p className={cn("mb-1 text-xs wrap-anywhere", state === "blocked" ? "text-warning" : state === "failed" ? "text-destructive" : "text-muted-foreground")}>{reason}</p>}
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
