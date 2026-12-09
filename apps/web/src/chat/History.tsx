import { History as HistoryIcon, Search, Trash2 } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { InputGroup, InputGroupAddon, InputGroupInput } from "@/components/ui/input-group";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import type { Conversation } from "../model/Conversation";
import { relativeTime } from "./labels";

export type HistoryGroup = { id: string; name: string; items: Conversation[] };

/** 按项目分组，未归项目的放最后。 */
export function groupByProject(list: readonly Conversation[], names: ReadonlyMap<string, string>): HistoryGroup[] {
  const groups = new Map<string, Conversation[]>();
  for (const c of list) {
    const key = c.projectId ?? "";
    groups.set(key, [...(groups.get(key) ?? []), c]);
  }
  return [...groups]
    .map(([id, items]) => ({ id, name: id ? names.get(id) ?? id : "未归项目", items }))
    .sort((a, b) => Number(!a.id) - Number(!b.id));
}

/** 对话标题栏里的历史对话：搜索、打开、删除。 */
export function History({ groups, error, current, onOpen, onDelete }: {
  groups: HistoryGroup[];
  error: string;
  current?: string;
  onOpen: (cid: string) => void;
  onDelete: (cid: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const q = query.trim().toLowerCase();
  const shown = groups
    .map((g) => ({ ...g, items: g.items.filter((c) => !q || c.title.toLowerCase().includes(q)) }))
    .filter((g) => g.items.length > 0);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <Tooltip>
        <TooltipTrigger asChild>
          <PopoverTrigger asChild>
            <Button size="icon-sm" variant="ghost" aria-label="对话历史"><HistoryIcon /></Button>
          </PopoverTrigger>
        </TooltipTrigger>
        <TooltipContent>对话历史</TooltipContent>
      </Tooltip>
      <PopoverContent align="end" className="flex w-80 flex-col gap-0 p-0">
        <div className="border-b p-2">
          <InputGroup className="h-7">
            <InputGroupAddon><Search /></InputGroupAddon>
            <InputGroupInput placeholder="搜索对话" aria-label="搜索对话" value={query} onChange={(e) => setQuery(e.currentTarget.value)} />
          </InputGroup>
        </div>
        {error && <p role="alert" className="px-3 py-2 text-xs text-destructive">{error}</p>}
        <nav aria-label="对话列表" className="max-h-96 overflow-y-auto p-1">
          {shown.map((group) => (
            <section key={group.id} className="py-1">
              <h3 className="truncate px-2 py-1 text-xs font-medium text-muted-foreground">{group.name}</h3>
              <ul>
                {group.items.map((c) => {
                  const isCurrent = c.id === current;
                  return (
                    <li key={c.id} className="group/row relative">
                      <button type="button" aria-current={isCurrent ? "true" : undefined}
                        onClick={() => {
                          if (!isCurrent) onOpen(c.id);
                          setOpen(false);
                        }}
                        className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 pr-8 text-left text-sm outline-none hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50 aria-[current=true]:bg-primary-soft aria-[current=true]:text-primary">
                        <span className="min-w-0 flex-1 truncate">{c.title}</span>
                        {isCurrent
                          ? <span className="shrink-0 whitespace-nowrap text-xs font-medium">当前对话</span>
                          : <span className="shrink-0 text-xs text-muted-foreground group-hover/row:invisible">{relativeTime(c.updatedAt)}</span>}
                      </button>
                      <Button size="icon-xs" variant="ghost" aria-label={`删除对话 ${c.title}`}
                        className="absolute top-1/2 right-1 -translate-y-1/2 opacity-0 group-hover/row:opacity-100 focus-visible:opacity-100"
                        onClick={() => onDelete(c.id)}>
                        <Trash2 />
                      </Button>
                    </li>
                  );
                })}
              </ul>
            </section>
          ))}
        </nav>
      </PopoverContent>
    </Popover>
  );
}
