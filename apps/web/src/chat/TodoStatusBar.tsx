import { Check, ChevronDown } from "lucide-react";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Progress } from "@/components/ui/progress";
import { cn } from "@/lib/utils";
import type { Route } from "../lib/route";
import type { LedgerTask } from "../model/LedgerTask";
import { Ledger } from "./Ledger";

/** 输入框上方的单行任务进度条；点开看完整账本。 */
export function TodoStatusBar({ tasks, cid, connected = true, run, onNavigate }: {
  tasks: LedgerTask[];
  cid?: string;
  connected?: boolean;
  run: (action: () => Promise<unknown>) => Promise<boolean>;
  onNavigate: (route: Route) => void;
}) {
  if (!tasks.length) return null;
  const counted = tasks.filter((task) => task.state.kind !== "cancelled");
  const done = counted.filter((task) => task.state.kind === "done").length;
  const active = tasks.find((task) => task.state.kind === "inProgress" || task.state.kind === "verifying");
  const waiting = tasks.find((task) => task.state.kind === "blocked" || task.state.kind === "awaitingAnswer");
  const allDone = counted.length > 0 && done === counted.length;
  const current = active ?? waiting ?? counted.find((task) => task.state.kind === "todo") ?? counted.at(-1);
  const title = allDone ? "全部完成" : current?.title ?? "任务";
  const percent = counted.length ? Math.round((done / counted.length) * 100) : 100;
  const running = Boolean(active);

  return (
    <Popover>
      <PopoverTrigger asChild>
        <button type="button" aria-label={`任务进度 ${done}/${counted.length} · ${title}`}
          className="flex w-full min-w-0 items-center gap-2 rounded-lg border border-border bg-card px-2.5 py-1.5 text-left text-xs outline-none hover:bg-muted/40 focus-visible:ring-2 focus-visible:ring-ring/40">
          <span aria-hidden="true" className="relative flex size-2 shrink-0 items-center justify-center">
            {running && <span className="absolute inline-flex size-full rounded-full bg-info opacity-60 motion-safe:animate-ping" />}
            <span className={cn("relative inline-flex size-2 rounded-full",
              allDone ? "bg-success" : running ? "bg-info" : waiting ? "bg-warning" : "bg-muted-foreground")} />
          </span>
          {allDone && <Check aria-hidden="true" className="size-3.5 shrink-0 text-success" />}
          <span className="shrink-0 font-medium text-foreground tabular-nums">{`${done}/${counted.length}`}</span>
          <span title={title}
            className={cn("min-w-0 flex-1 truncate text-muted-foreground", running && "tool-call-shimmer-text text-foreground")}>
            {title}
          </span>
          <ChevronDown aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
        </button>
      </PopoverTrigger>
      <PopoverContent side="top" align="start" collisionPadding={8}
        className="w-80 min-w-0 max-w-[calc(100dvw-1rem)] gap-0 p-0">
        <div className="flex flex-col gap-2 border-b border-border px-3 py-2">
          <div className="flex items-center justify-between gap-2 text-xs">
            <span className="font-medium">任务</span>
            <span className="text-muted-foreground tabular-nums">{`${done}/${counted.length}`}</span>
          </div>
          <Progress value={percent} aria-label="任务进度" />
        </div>
        <Ledger tasks={tasks} cid={cid} connected={connected} run={run} onNavigate={onNavigate} defaultOpen variant="panel" />
      </PopoverContent>
    </Popover>
  );
}
