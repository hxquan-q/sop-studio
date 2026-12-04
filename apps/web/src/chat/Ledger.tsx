import { Button, IconButton } from "@raystack/apsara";
import {
  ChevronDown, Circle, CircleCheck, CircleMinus, ListChecks, LoaderCircle, MessageCircleQuestion, OctagonAlert, ScanSearch, X,
  type LucideIcon,
} from "lucide-react";
import { cancelTask } from "../lib/chat";
import { navigate } from "../lib/route";
import type { LedgerTask } from "../model/LedgerTask";
import type { TaskState } from "../model/TaskState";

const STATES: Record<TaskState["kind"], { slot: string; icon: LucideIcon; label: string }> = {
  todo: { slot: "todo", icon: Circle, label: "待做" },
  inProgress: { slot: "doing", icon: LoaderCircle, label: "进行中" },
  verifying: { slot: "verifying", icon: ScanSearch, label: "核验中" },
  done: { slot: "done", icon: CircleCheck, label: "完成" },
  blocked: { slot: "stuck", icon: OctagonAlert, label: "卡住" },
  cancelled: { slot: "cancelled", icon: CircleMinus, label: "取消" },
  awaitingAnswer: { slot: "asking", icon: MessageCircleQuestion, label: "等你回答" },
};

const LIVE = new Set<TaskState["kind"]>(["todo", "inProgress", "verifying", "awaitingAnswer"]);

/** 任务账本：贴在输入框上方，Agent 拆出的任务和各自进度。 */
export function Ledger({ tasks, cid, run }: {
  tasks: LedgerTask[];
  cid?: string;
  run: (action: () => Promise<unknown>) => Promise<boolean>;
}) {
  if (!tasks.length) return null;
  const counted = tasks.filter((t) => t.state.kind !== "cancelled");
  const done = counted.filter((t) => t.state.kind === "done").length;
  const stuck = tasks.filter((t) => t.state.kind === "blocked").length;
  const asking = tasks.filter((t) => t.state.kind === "awaitingAnswer").length;
  return (
    <details className="chat-ledger">
      <summary>
        <ListChecks size={14} strokeWidth={2} />
        <span className="chat-ledger-title">{`任务 ${done}/${counted.length}`}</span>
        {stuck > 0 && <span className="chat-ledger-flag" data-tone="danger">{`卡住 ${stuck}`}</span>}
        {asking > 0 && <span className="chat-ledger-flag" data-tone="warning">{`等你回答 ${asking}`}</span>}
        <ChevronDown size={14} strokeWidth={2} className="chat-chev" />
      </summary>
      <ol>
        {tasks.map((task) => {
          const { slot, icon: C, label } = STATES[task.state.kind];
          const live = LIVE.has(task.state.kind);
          const meta = task.state.kind === "awaitingAnswer" ? "等你回答" : task.rework > 0 ? `返工 ${task.rework}` : undefined;
          const operationId = task.operationIds[0];
          return (
            <li data-state={slot} key={task.id}>
              <span className="chat-ledger-line">
                <span className="chat-ledger-icon" role="img" aria-label={label} title={label}>
                  <C size={14} strokeWidth={2} className={slot === "doing" ? "chat-spin" : undefined} />
                </span>
                <span className="chat-ledger-name">{task.title}</span>
                {meta && <span className="chat-ledger-meta">{meta}</span>}
                {live && cid && (
                  <IconButton size={2} aria-label={`取消 ${task.title}`} className="chat-ledger-cancel"
                    onClick={() => void run(() => cancelTask(cid, task.id))}>
                    <X size={13} strokeWidth={2} />
                  </IconButton>
                )}
              </span>
              {task.state.kind === "blocked" && (
                <span className="chat-ledger-reason">
                  <span>{task.state.reason}</span>
                  {operationId && (
                    <Button size="small" variant="outline" color="neutral" onClick={() => navigate({ page: "operation", operationId })}>
                      去处理
                    </Button>
                  )}
                </span>
              )}
            </li>
          );
        })}
      </ol>
    </details>
  );
}
