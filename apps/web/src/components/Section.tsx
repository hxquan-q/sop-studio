import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

type SectionProps = {
  title: ReactNode;
  count?: number;
  aside?: ReactNode;
  className?: string;
  children: ReactNode;
};

export function Section({ title, count, aside, className, children }: SectionProps) {
  return (
    <section data-slot="section" className={cn("flex min-w-0 flex-col gap-2", className)}>
      <header className="flex items-center justify-between gap-2">
        <h3 className="flex items-baseline gap-1.5 text-sm font-semibold">
          {title}
          {count !== undefined && <span className="font-medium text-muted-foreground">{count}</span>}
        </h3>
        {aside}
      </header>
      {children}
    </section>
  );
}
