import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";

export type RailItem = {
  label: string;
  icon: LucideIcon;
  count?: number;
  tone?: "accent" | "warning";
  content: ReactNode;
};

const countTones = {
  accent: "bg-review",
  warning: "bg-warning",
};

/** 主区变窄时检查器收成的图标栏，点图标在左侧弹出对应内容；宽屏下由样式隐藏。 */
export function InspectorRail({ items }: { items: RailItem[] }) {
  return (
    <div className="row-start-3 hidden w-10 flex-col items-center gap-1 border-l bg-card py-2 @max-[1180px]/opmain:flex"
      role="toolbar" aria-orientation="vertical" aria-label="检查器">
      {items.map(({ label, icon: Icon, count, tone, content }) => (
        <Popover key={label}>
          <span className="relative inline-flex">
            <Tooltip>
              <TooltipTrigger asChild>
                <PopoverTrigger asChild>
                  <Button type="button" variant="ghost" size="icon-sm" aria-label={label}>
                    <Icon />
                  </Button>
                </PopoverTrigger>
              </TooltipTrigger>
              <TooltipContent side="left">{label}</TooltipContent>
            </Tooltip>
            {count !== undefined && (
              <span className={cn("pointer-events-none absolute -top-[3px] -right-[5px] h-3.5 min-w-3.5 rounded-full px-[3px] text-center text-[10px] leading-3.5 font-semibold text-white",
                tone ? countTones[tone] : "bg-destructive")}>
                {count}
              </span>
            )}
          </span>
          <PopoverContent side="left" align="start" className="max-h-[min(560px,calc(100dvh-96px))] w-[min(340px,calc(100vw-3rem))] gap-0 overflow-auto p-0">
            {content}
          </PopoverContent>
        </Popover>
      ))}
    </div>
  );
}
