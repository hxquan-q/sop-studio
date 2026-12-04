import { IconButton, Popover } from "@raystack/apsara";
import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";

export type RailItem = {
  label: string;
  icon: LucideIcon;
  count?: number;
  tone?: "accent";
  content: ReactNode;
};

/** 主区变窄时检查器收成的图标栏，点图标在左侧弹出对应内容；宽屏下由样式隐藏。 */
export function InspectorRail({ items }: { items: RailItem[] }) {
  return (
    <div className="op-rail" role="toolbar" aria-orientation="vertical" aria-label="检查器">
      {items.map(({ label, icon: Icon, count, tone, content }) => (
        <Popover key={label}>
          <span className="op-rail-item">
            <Popover.Trigger render={<IconButton size={3} aria-label={label} />}>
              <Icon size={16} />
            </Popover.Trigger>
            {count !== undefined && <span className="op-rail-count" data-tone={tone}>{count}</span>}
          </span>
          <Popover.Content side="left" align="start" className="op-rail-pop">
            {content}
          </Popover.Content>
        </Popover>
      ))}
    </div>
  );
}
