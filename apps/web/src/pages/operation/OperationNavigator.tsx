import { ChevronDown, ChevronLeft, ChevronRight, ListTree, Sheet } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList } from "@/components/ui/command";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { navigate, routeHref } from "../../lib/route";
import type { Comment } from "../../model/Comment";
import type { Operation } from "../../model/Operation";
import type { Page } from "../../model/Page";
import { CommentCount, openCount } from "./CommentSection";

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
export function SheetNavigation({ pages, page, comments }: { pages: Page[]; page: Page; comments: Comment[] }) {
  if (pages.length <= 1) return <div aria-label={`当前工作表 · ${page.sheetName}`} role="group" tabIndex={-1}
    data-canvas-focus={`sheet:${page.id}`}
    className="flex min-w-0 items-center gap-2 rounded-sm text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring">
    <Sheet aria-hidden="true" className="size-4 shrink-0" />
    <span className="truncate text-sm font-medium text-foreground" title={page.sheetName}>{page.sheetName}</span>
    <CommentCount count={openCount(comments, [page.id])} />
  </div>;
  return <nav aria-label="工作表" data-slot="sheet-navigation" className="flex min-w-0 max-w-full items-center gap-1 overflow-x-auto p-0.5">
    {pages.map((item) => <Button asChild size="sm" key={item.id} variant={page.id === item.id ? "secondary" : "ghost"}>
      <a href={routeHref({ page: "operation", operationId: item.operationId, pageId: item.id })}
        aria-current={page.id === item.id ? "page" : undefined}
        data-canvas-focus={page.id === item.id ? `sheet:${item.id}` : undefined}>
        <Sheet aria-hidden="true" data-icon="inline-start" />
        {item.sheetName}<CommentCount count={openCount(comments, [item.id])} />
      </a>
    </Button>)}
  </nav>;
}
