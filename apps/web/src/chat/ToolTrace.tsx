import { CircleCheck, CircleDashed, Clock3, FileImage, FileSpreadsheet, ListChecks, LoaderCircle, OctagonX, PenLine, ShieldAlert, Wrench, type LucideIcon } from "lucide-react";
import {
  Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceDescription, TraceIcon, TraceLine, TraceTitle,
} from "@/components/ui/trace";
import { WorkbenchStatus, type WorkbenchTone } from "@/components/workbench";
import { cn } from "@/lib/utils";
import { formatDuration } from "./labels";
import type { ToolCall } from "./replay";
import { toolAnchorId } from "./turnNavigation";

type ToolState = "done" | "running" | "blocked" | "failed" | "unknown";
const STATES: Record<ToolState, { label: string; tone: WorkbenchTone; icon: LucideIcon }> = {
  done: { label: "已完成", tone: "success", icon: CircleCheck },
  running: { label: "执行中", tone: "info", icon: LoaderCircle },
  blocked: { label: "未获准", tone: "warning", icon: ShieldAlert },
  failed: { label: "失败", tone: "danger", icon: OctagonX },
  unknown: { label: "结果未返回", tone: "neutral", icon: CircleDashed },
};
const TOOL_ICONS: Record<string, LucideIcon> = {
  bom: FileSpreadsheet, generate: FileSpreadsheet, write_page: PenLine, render: FileImage,
  render_status: FileImage, view_image: FileImage, tasks: ListChecks, start_task: ListChecks, submit_task: ListChecks,
};

function stateOf(call: ToolCall, live: boolean): ToolState {
  if (!call.outcome) return live ? "running" : "unknown";
  return call.outcome.kind === "ok" ? "done" : call.outcome.kind;
}

export function ToolTrace({ calls, live, anchor }: { calls: ToolCall[]; live: boolean; anchor?: string }) {
  if (!calls.length) return null;
  return (
    <Trace className="gap-1">
      {calls.map((call, index) => <Tool key={`${call.callId}:${index}`} call={call} live={live} id={anchor ? toolAnchorId(anchor, index) : undefined} />)}
    </Trace>
  );
}

function Tool({ call, live, id }: { call: ToolCall; live: boolean; id?: string }) {
  const state = stateOf(call, live);
  const { label, tone, icon: StatusIcon } = STATES[state];
  const Icon = state === "done" ? TOOL_ICONS[call.tool] ?? Wrench : StatusIcon;
  const reason = state === "blocked" ? "请求未通过工具检查。请核对前置条件或工程师审批。"
    : state === "failed" ? "工具没有完成。不会自动重试。" : undefined;
  const duration = call.finishedAt && Date.parse(call.finishedAt) - Date.parse(call.startedAt);
  return (
    <TraceCollapsible id={id} tabIndex={id ? -1 : undefined} data-state-kind={state} className="rounded-md focus-visible:ring-2 focus-visible:ring-ring">
      <TraceCollapsibleTrigger className="min-h-7 hover:bg-muted/45">
        <TraceLine status={state === "failed" ? "error" : undefined} className="min-w-0 flex-wrap gap-x-1.5 gap-y-0.5">
          <TraceIcon><Icon className={cn(state === "running" && "text-primary motion-safe:animate-spin")} /></TraceIcon>
          <TraceTitle className="whitespace-normal wrap-anywhere">{call.title}</TraceTitle>
          <TraceDescription><WorkbenchStatus tone={tone}>{label}</WorkbenchStatus></TraceDescription>
        </TraceLine>
      </TraceCollapsibleTrigger>
      {reason && <p className={cn("ml-6 text-xs wrap-anywhere", state === "blocked" ? "text-warning" : "text-destructive")}>{reason}</p>}
      <TraceCollapsibleContent>
        <dl className="flex min-w-0 flex-wrap gap-x-4 gap-y-1 text-xs">
          <div className="min-w-0"><dt>调用</dt><dd className="font-mono text-foreground wrap-anywhere">{call.tool}</dd></div>
          {typeof duration === "number" && Number.isFinite(duration) && duration >= 0 && (
            <div><dt className="flex items-center gap-1"><Clock3 aria-hidden="true" className="size-3" />耗时</dt>
              <dd className="text-foreground">{duration < 1000 ? "< 1 秒" : formatDuration(duration)}</dd></div>
          )}
          {Boolean(call.pages?.length) && <div className="min-w-0"><dt>写入页</dt><dd className="font-mono text-foreground wrap-anywhere">{call.pages?.join("、")}</dd></div>}
        </dl>
      </TraceCollapsibleContent>
    </TraceCollapsible>
  );
}
