import type { ReactNode } from "react";

export type FieldRow = { label: string; value: ReactNode; emphasis?: boolean };

export function FieldList({ rows }: { rows: FieldRow[] }) {
  return (
    <dl className="sop-fields">
      {rows.map((row) => (
        <div key={row.label} className={row.emphasis ? "is-emphasis" : undefined}>
          <dt>{row.label}</dt>
          <dd>{row.value === "" || row.value === undefined || row.value === null ? <span className="sop-none">—</span> : row.value}</dd>
        </div>
      ))}
    </dl>
  );
}
