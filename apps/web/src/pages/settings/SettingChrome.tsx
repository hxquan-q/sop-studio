import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

const SEGMENT_TONES = ["bg-primary", "bg-info", "bg-review", "bg-warning", "bg-success", "bg-muted-foreground/50"];

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const exponent = Math.min(units.length - 1, Math.floor(Math.log(bytes) / Math.log(1024)));
  const value = bytes / 1024 ** exponent;
  return `${value >= 100 || exponent === 0 ? Math.round(value) : value.toFixed(1)} ${units[exponent]}`;
}

export function SettingSection({ id, title, action, children, className }: {
  id: string;
  title: string;
  action?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section id={id} aria-labelledby={`${id}-title`} className={cn("min-w-0 scroll-mt-6", className)}>
      <div className="mb-2.5 flex min-h-7 min-w-0 items-center justify-between gap-3 px-1">
        <h2 id={`${id}-title`} className="min-w-0 truncate text-[13px] font-semibold tracking-[-0.01em]">{title}</h2>
        {action}
      </div>
      <div className="min-w-0 overflow-hidden rounded-xl border border-border/70 bg-card shadow-[var(--shadow-card)]">
        {children}
      </div>
    </section>
  );
}

export function SettingRow({ title, meta, icon: Icon, border = true, children, className }: {
  title: ReactNode;
  meta?: ReactNode;
  icon?: LucideIcon;
  border?: boolean;
  children?: ReactNode;
  className?: string;
}) {
  return (
    <div
      data-slot="setting-row"
      className={cn(
        "flex flex-wrap items-center justify-between gap-x-4 gap-y-2 px-4 py-3",
        border && "border-b border-border/60 last:border-b-0",
        className,
      )}
    >
      <div className="flex min-w-0 items-center gap-2.5">
        {Icon && (
          <span className="flex size-7 shrink-0 items-center justify-center rounded-lg border border-border/70 bg-muted/50 text-muted-foreground">
            <Icon className="size-3.5" aria-hidden="true" />
          </span>
        )}
        <div className="min-w-0">
          <div className="text-[13px] font-medium text-foreground">{title}</div>
          {meta && <div className="mt-0.5 text-xs text-muted-foreground">{meta}</div>}
        </div>
      </div>
      {children !== undefined && <div className="flex min-w-0 flex-wrap items-center justify-end gap-2">{children}</div>}
    </div>
  );
}

export function StorageBar({ segments, totalBytes }: {
  segments: { id: string; label: string; bytes: number }[];
  totalBytes: number;
}) {
  const total = totalBytes > 0 ? totalBytes : segments.reduce((sum, item) => sum + item.bytes, 0);
  return (
    <div className="grid gap-2">
      <div className="flex h-2.5 w-full overflow-hidden rounded-full bg-muted" role="presentation">
        {total > 0 && segments.map((segment, index) => segment.bytes > 0 ? (
          <div key={segment.id} title={segment.label}
            className={cn("h-full border-r border-card/70 last:border-r-0", SEGMENT_TONES[index % SEGMENT_TONES.length])}
            style={{ width: `${Math.max((segment.bytes / total) * 100, 1.5)}%` }} />
        ) : null)}
      </div>
      <ul className="flex flex-wrap gap-x-3 gap-y-1 text-xs text-muted-foreground">
        {segments.map((segment, index) => (
          <li key={segment.id} className="inline-flex items-center gap-1.5">
            <span aria-hidden="true" className={cn("size-2 rounded-full", SEGMENT_TONES[index % SEGMENT_TONES.length])} />
            <span>{segment.label}</span>
            <span className="text-foreground tabular-nums">{formatBytes(segment.bytes)}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}
