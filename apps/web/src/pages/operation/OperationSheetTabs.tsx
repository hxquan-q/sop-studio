import { ScrollArea as ScrollAreaPrimitive } from "radix-ui";
import { useLayoutEffect, useRef } from "react";
import { ScrollBar } from "@/components/ui/scroll-area";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { CommentCount } from "./CommentSection";

type SheetTab = { id: string; name: string; openComments: number };

export function OperationSheetTabs({ items, activeId, onSelect }: {
  items: readonly SheetTab[];
  activeId?: string;
  onSelect: (id: string) => void;
}) {
  const viewport = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const scroller = viewport.current;
    const tabs = list.current;
    if (!scroller || !tabs) return;
    const reveal = () => {
      const active = tabs.querySelector('[aria-selected="true"]');
      if (!active) return;
      const bounds = scroller.getBoundingClientRect();
      const tab = active.getBoundingClientRect();
      const inset = 3;
      // Read the actual bounds, but scroll only the tab strip (not the Canvas).
      if (tab.left < bounds.left + inset) scroller.scrollLeft += tab.left - bounds.left - inset;
      else if (tab.right > bounds.right - inset) scroller.scrollLeft += tab.right - bounds.right + inset;
    };
    reveal();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(reveal);
    observer.observe(scroller);
    observer.observe(tabs);
    return () => observer.disconnect();
  }, [activeId]);

  return (
    <Tabs value={activeId ?? ""} onValueChange={onSelect} className="min-w-0 max-w-full">
      <ScrollAreaPrimitive.Root type="auto"
        className="relative min-w-0 max-w-full overflow-hidden [&:has([data-slot=scroll-area-scrollbar])]:pb-2">
        <ScrollAreaPrimitive.Viewport ref={viewport} data-operation-sheet-tab-viewport
          className="max-w-full overscroll-x-contain">
          <TabsList ref={list} aria-label="工序页签"
            className="w-max justify-start group-data-horizontal/tabs:h-7">
            {items.map((item) => (
              <TabsTrigger key={item.id} value={item.id} title={item.name}
                className="max-w-[min(14rem,65vw)] flex-none focus-visible:ring-inset">
                <span className="min-w-0 truncate">{item.name}</span>
                <CommentCount count={item.openComments} />
              </TabsTrigger>
            ))}
          </TabsList>
        </ScrollAreaPrimitive.Viewport>
        <ScrollBar orientation="horizontal" className="h-2" />
      </ScrollAreaPrimitive.Root>
    </Tabs>
  );
}
