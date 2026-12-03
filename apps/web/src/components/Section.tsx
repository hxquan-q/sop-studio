import type { ReactNode } from "react";

type SectionProps = {
  title: ReactNode;
  count?: number;
  aside?: ReactNode;
  className?: string;
  children: ReactNode;
};

export function Section({ title, count, aside, className, children }: SectionProps) {
  return (
    <section className={className ? `sop-section ${className}` : "sop-section"}>
      <header className="sop-section-head">
        <h3>
          {title}
          {count !== undefined && <span className="sop-count">{count}</span>}
        </h3>
        {aside}
      </header>
      {children}
    </section>
  );
}
