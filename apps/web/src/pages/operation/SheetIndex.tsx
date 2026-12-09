import { List } from "lucide-react";
import { useRef } from "react";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";

export const sheetSections = {
  figure: "工序图",
  materials: "物料与工装",
  steps: "作业步骤",
  record: "文控记录",
} as const;

export function SheetIndex({ prefix }: { prefix: string }) {
  const target = useRef<string | null>(null);
  return <DropdownMenu>
    <DropdownMenuTrigger asChild>
      <Button type="button" variant="ghost" size="sm" aria-label="定位纸面内容"><List data-icon="inline-start" />定位</Button>
    </DropdownMenuTrigger>
    <DropdownMenuContent align="end" onCloseAutoFocus={(event) => {
      const section = target.current && document.getElementById(target.current);
      target.current = null;
      if (section) {
        event.preventDefault();
        section.scrollIntoView?.({ block: "start", inline: "nearest" });
        section.focus({ preventScroll: true });
      }
    }}>
      <DropdownMenuGroup>
        {Object.entries(sheetSections).map(([key, label]) => <DropdownMenuItem key={key}
          onSelect={() => { target.current = `${prefix}-${key}`; }}>{label}</DropdownMenuItem>)}
      </DropdownMenuGroup>
    </DropdownMenuContent>
  </DropdownMenu>;
}
