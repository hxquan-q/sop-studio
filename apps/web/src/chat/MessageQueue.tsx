import { ChevronDown, ChevronUp, ListOrdered, Pencil, Trash2, Zap } from "lucide-react";
import { Button } from "@/components/ui/button";
import type { ChatMode } from "../model/ChatMode";
import type { ModelRef } from "../model/ModelRef";
import type { UserMessage } from "../model/UserMessage";

export type QueuedMessage = { id: string; text: string; message: UserMessage; mode: ChatMode; model: ModelRef };

/** 本轮运行期间排队的跟进消息。 */
export function MessageQueue({ items, pausedReason, onMove, onSendNow, onEdit, onRemove, onResume, onClear }: {
  items: QueuedMessage[];
  pausedReason?: string;
  onMove: (id: string, direction: -1 | 1) => void;
  onSendNow: (id: string) => void;
  onEdit: (id: string) => void;
  onRemove: (id: string) => void;
  onResume: () => void;
  onClear: () => void;
}) {
  if (!items.length) return null;
  return (
    <div role="region" aria-label="待发队列"
      className="flex min-w-0 flex-col gap-1 rounded-lg border border-border bg-card px-2.5 py-2 text-xs">
      <div className="flex min-w-0 items-center gap-2">
        <ListOrdered aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
        <span className="shrink-0 font-medium">{`待发队列 · ${items.length}`}</span>
      </div>
      {pausedReason && (
        <div className="flex min-w-0 flex-wrap items-center gap-1.5 rounded-md border border-warning/25 bg-warning-soft px-2 py-1">
          <span role="status" className="min-w-0 flex-1 font-medium text-warning" title={pausedReason}>队列已暂停</span>
          <Button size="xs" variant="outline" onClick={onResume}>继续发送</Button>
          <Button size="xs" variant="ghost" onClick={onClear}>清空</Button>
        </div>
      )}
      <ol className="flex min-w-0 flex-col gap-0.5">
        {items.map((item, index) => {
          const preview = item.text.trim() || "仅附件";
          return (
            <li key={item.id} className="flex min-w-0 items-center gap-0.5 rounded-md px-1 py-0.5 hover:bg-muted/40">
              <span className="min-w-0 flex-1 truncate text-foreground" title={preview}>{preview}</span>
              <Button size="icon-xs" variant="ghost" aria-label="上移" title="上移" disabled={index === 0}
                className="shrink-0 text-muted-foreground" onClick={() => onMove(item.id, -1)}>
                <ChevronUp />
              </Button>
              <Button size="icon-xs" variant="ghost" aria-label="下移" title="下移" disabled={index === items.length - 1}
                className="shrink-0 text-muted-foreground" onClick={() => onMove(item.id, 1)}>
                <ChevronDown />
              </Button>
              <Button size="xs" variant="ghost" aria-label="立即插话" title="立即插话" className="shrink-0 gap-1"
                onClick={() => onSendNow(item.id)}>
                <Zap aria-hidden="true" />立即插话
              </Button>
              <Button size="icon-xs" variant="ghost" aria-label="编辑" title="编辑" className="shrink-0 text-muted-foreground"
                onClick={() => onEdit(item.id)}>
                <Pencil />
              </Button>
              <Button size="icon-xs" variant="ghost" aria-label="删除" title="删除" className="shrink-0 text-muted-foreground"
                onClick={() => onRemove(item.id)}>
                <Trash2 />
              </Button>
            </li>
          );
        })}
      </ol>
    </div>
  );
}
