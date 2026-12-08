import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export type FieldRow = { label: string; value: ReactNode; emphasis?: boolean };

export function FieldList({ rows }: { rows: FieldRow[] }) {
  return (
    <dl>
      {rows.map((row) => (
        <div key={row.label} className={cn("grid grid-cols-[88px_minmax(0,1fr)] items-baseline gap-3 border-b py-1.5 first:border-t",
          row.emphasis && "-mx-2 bg-primary-soft px-2")}>
          <dt className="text-xs text-muted-foreground">{row.label}</dt>
          <dd className={cn("min-w-0 wrap-anywhere", row.emphasis && "font-semibold")}>
            {row.value === "" || row.value === undefined || row.value === null ? <span className="text-muted-foreground">—</span> : row.value}
          </dd>
        </div>
      ))}
    </dl>
  );
}
