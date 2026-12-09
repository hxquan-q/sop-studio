import {
  ChevronDown, Circle, CircleCheck, CircleMinus, ListChecks, LoaderCircle, MessageCircleQuestion, OctagonAlert, ScanSearch, X,
  type LucideIcon,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { cn } from "@/lib/utils";
import { cancelTask } from "../lib/chat";
import type { Route } from "../lib/route";
import type { LedgerTask } from "../model/LedgerTask";
import type { TaskState } from "../model/TaskState";

const STATES: Record<TaskState["kind"], { icon: LucideIcon; label: string; tone: string }> = {
  todo: { icon: Circle, label: "待做", tone: "text-muted-foreground" },
  inProgress: { icon: LoaderCircle, label: "进行中", tone: "text-primary animate-spin" },
  verifying: { icon: ScanSearch, label: "核验中", tone: "text-review" },
  done: { icon: CircleCheck, label: "完成", tone: "text-success" },
  blocked: { icon: OctagonAlert, label: "卡住", tone: "text-destructive" },
  cancelled: { icon: CircleMinus, label: "取消", tone: "text-muted-foreground" },
  awaitingAnswer: { icon: MessageCircleQuestion, label: "等你回答", tone: "text-warning" },
};

const LIVE = new Set<TaskState["kind"]>(["todo", "inProgress", "verifying", "awaitingAnswer"]);

/** 任务账本：贴在输入框上方，Agent 拆出的任务和各自进度。 */
export function Ledger({ tasks, cid, run, onNavigate }: {
  tasks: LedgerTask[];
  cid?: string;
  run: (action: () => Promise<unknown>) => Promise<boolean>;
  onNavigate: (route: Route) => void;
}) {
  if (!tasks.length) return null;
  const counted = tasks.filter((t) => t.state.kind !== "cancelled");
  const done = counted.filter((t) => t.state.kind === "done").length;
  const stuck = tasks.filter((t) => t.state.kind === "blocked").length;
  const asking = tasks.filter((t) => t.state.kind === "awaitingAnswer").length;
  return (
    <Collapsible className="group/ledger rounded-xl border bg-card">
      <CollapsibleTrigger className="flex w-full items-center gap-2 rounded-xl px-3 py-2 text-left text-sm outline-none hover:bg-muted/50 focus-visible:ring-3 focus-visible:ring-ring/50">
        <ListChecks className="size-4 text-muted-foreground" />
        <span className="font-medium">{`任务 ${done}/${counted.length}`}</span>
        {stuck > 0 && <Badge variant="outline" className="border-transparent bg-destructive-soft text-destructive">{`卡住 ${stuck}`}</Badge>}
        {asking > 0 && <Badge variant="outline" className="border-transparent bg-warning-soft text-warning">{`等你回答 ${asking}`}</Badge>}
        <ChevronDown className="ml-auto size-4 text-muted-foreground transition-transform group-data-[state=open]/ledger:rotate-180" />
      </CollapsibleTrigger>
      <CollapsibleContent>
        <ol className="flex max-h-64 flex-col gap-0.5 overflow-y-auto border-t px-1.5 py-1.5">
          {tasks.map((task) => {
            const { icon: C, label, tone } = STATES[task.state.kind];
            const live = LIVE.has(task.state.kind);
            const meta = task.state.kind === "awaitingAnswer" ? "等你回答" : task.rework > 0 ? `返工 ${task.rework}` : undefined;
            const operationId = task.operationIds[0];
            return (
              <li key={task.id} className="group/task rounded-md px-1.5 py-1 hover:bg-muted/50">
                <span className="flex items-center gap-2">
                  <span role="img" aria-label={label} title={label} className="flex shrink-0">
                    <C className={cn("size-4", tone)} />
                  </span>
                  <span className={cn("min-w-0 flex-1 truncate",
                    task.state.kind === "cancelled" && "text-muted-foreground line-through",
                    task.state.kind === "done" && "text-muted-foreground")}>
                    {task.title}
                  </span>
                  {meta && <span className="shrink-0 text-xs text-muted-foreground">{meta}</span>}
                  {live && cid && (
                    <Button size="icon-xs" variant="ghost" aria-label={`取消 ${task.title}`}
                      className="opacity-0 group-hover/task:opacity-100 focus-visible:opacity-100"
                      onClick={() => void run(() => cancelTask(cid, task.id))}>
                      <X />
                    </Button>
                  )}
                </span>
                {task.state.kind === "blocked" && (
                  <span className="mt-1 ml-6 flex items-center gap-2 text-xs text-destructive">
                    <span className="min-w-0 flex-1">{task.state.reason}</span>
                    {operationId && (
                      <Button size="xs" variant="outline" onClick={() => onNavigate({ page: "operation", operationId })}>去处理</Button>
                    )}
                  </span>
                )}
              </li>
            );
          })}
        </ol>
      </CollapsibleContent>
    </Collapsible>
  );
}
