import { ChevronDown, ChevronLeft, ChevronRight, ListTree, Sheet } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList } from "@/components/ui/command";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { navigate, routeHref } from "../../lib/route";
import { stateLabels, type StateKind } from "../../lib/labels";
import type { Comment } from "../../model/Comment";
import type { Operation } from "../../model/Operation";
import type { Page } from "../../model/Page";
import { CommentCount, openCount } from "./CommentSection";

const stateDot: Record<StateKind, string> = {
  generating: "bg-primary",
  failed: "bg-destructive",
  conflict: "bg-conflict",
  needsConfirmation: "bg-warning",
  readyForReview: "bg-review",
  signed: "bg-success",
  draft: "bg-muted-foreground/50",
};

function RouteArrow({ operation, previous }: { operation?: Operation; previous?: boolean }) {
  const label = previous ? "上一道工序" : "下一道工序";
  const Icon = previous ? ChevronLeft : ChevronRight;
  return <Tooltip>
    <TooltipTrigger asChild>
      <Button type="button" size="icon-sm" variant="ghost" aria-label={label} disabled={!operation}
        onClick={() => operation && navigate({ page: "operation", operationId: operation.id })}>
        <Icon />
      </Button>
    </TooltipTrigger>
    <TooltipContent>{label}</TooltipContent>
  </Tooltip>;
}

export function OperationNavigator({ route, active }: { route: Operation[]; active: Operation }) {
  const [open, setOpen] = useState(false);
  const index = route.findIndex((item) => item.id === active.id);
  return <nav aria-label="切换工序" className="flex shrink-0 items-center gap-0.5">
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button type="button" size="sm" variant="outline" aria-label="查找工序">
          <ListTree data-icon="inline-start" />{index + 1} / {route.length}<ChevronDown data-icon="inline-end" />
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-[min(20rem,calc(100vw-2rem))] p-0">
        <Command label="搜索工序">
          <CommandInput placeholder="工序号或名称" />
          <CommandList>
            <CommandEmpty>没有匹配的工序</CommandEmpty>
            <CommandGroup heading="工艺路线">
              {route.map((item) => <CommandItem key={item.id} value={item.id} keywords={[item.code, item.name]}
                data-checked={item.id === active.id} onSelect={() => {
                  setOpen(false);
                  if (item.id !== active.id) navigate({ page: "operation", operationId: item.id });
                }}>
                <code className="shrink-0 font-mono text-xs">{item.code}</code>
                <span aria-hidden="true" title={stateLabels[item.state.kind]}
                  className={`size-1.5 shrink-0 rounded-full ${stateDot[item.state.kind]}`} />
                <span className="min-w-0 truncate">{item.name}</span>
              </CommandItem>)}
            </CommandGroup>
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
    <RouteArrow operation={route[index - 1]} previous />
    <RouteArrow operation={route[index + 1]} />
  </nav>;
}

/** 跳页走真实工作表链接，保留后退、复制和新标签页。 */
export function SheetNavigation({ pages, page, comments }: { pages: Page[]; page?: Page; comments: Comment[] }) {
  if (!pages.length) return null;
  return <nav aria-label="工作表" data-slot="sheet-navigation" className="flex min-w-0 max-w-full shrink-0 items-center gap-1 overflow-x-auto border-t border-border bg-sidebar/70 px-2 py-1.5 [mask-image:linear-gradient(to_right,transparent,black_0.5rem,black_calc(100%_-_0.5rem),transparent)]">
    {pages.map((item) => <Button asChild size="sm" className="shrink-0 rounded-md border-0 aria-[current=page]:bg-background aria-[current=page]:font-medium aria-[current=page]:text-foreground aria-[current=page]:shadow-xs" key={item.id} variant={page?.id === item.id ? "secondary" : "ghost"}>
      <a href={routeHref({ page: "operation", operationId: item.operationId, pageId: item.id })}
        aria-current={page?.id === item.id ? "page" : undefined}
        data-canvas-focus={page?.id === item.id ? `sheet:${item.id}` : undefined}>
        <Sheet aria-hidden="true" data-icon="inline-start" />
        {item.sheetName}<CommentCount count={openCount(comments, [item.id])} />
      </a>
    </Button>)}
  </nav>;
}
