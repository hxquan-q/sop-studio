import { Layers } from "lucide-react";
import { cn } from "@/lib/utils";

/** 产品标识：墨色圆角方块里的叠层图标，与工作台的主操作用同一颜色。 */
export function BrandMark({ className }: { className?: string }) {
  return (
    <span aria-hidden="true"
      className={cn("grid size-7 shrink-0 place-items-center rounded-lg bg-foreground text-background", className)}>
      <Layers className="size-3.5" strokeWidth={2.2} />
    </span>
  );
}
