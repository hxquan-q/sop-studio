import { useId, type ReactNode } from "react";
import { CircleAlert, Inbox } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Spinner } from "@/components/ui/spinner";
import { cn } from "@/lib/utils";

type HeadingSlots = {
  title: ReactNode;
  meta?: ReactNode;
  actions?: ReactNode;
};

function HeadingRow({ title, meta, actions, level, titleId, focusKey }: HeadingSlots & { level: 1 | 2 | 3; titleId?: string; focusKey?: string }) {
  const Heading = level === 1 ? "h1" : level === 2 ? "h2" : "h3";
  return (
    <div className="@container/heading min-w-0">
      <div className="flex min-w-0 flex-wrap items-start gap-x-4 gap-y-2">
        <div className="flex min-w-0 flex-[1_1_12rem] flex-col gap-1">
          <Heading id={titleId} data-canvas-focus={focusKey} tabIndex={focusKey === undefined ? undefined : -1}
            className={cn("font-heading font-semibold tracking-[-0.01em] wrap-anywhere", level === 1 ? "text-[17px]/6" : "text-[13px]/5",
              focusKey !== undefined && "rounded-sm focus-visible:ring-2 focus-visible:ring-ring")}>
            {title}
          </Heading>
          {meta != null && <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground wrap-anywhere empty:hidden">{meta}</div>}
        </div>
        {actions != null && <div className="flex w-full min-w-0 max-w-full flex-wrap items-center gap-2 empty:hidden @sm/heading:w-auto">{actions}</div>}
      </div>
    </div>
  );
}

export function WorkbenchPageHeader({
  title, meta, actions, children, className, id, titleId, focusKey,
}: HeadingSlots & { children?: ReactNode; className?: string; id?: string; titleId?: string; focusKey?: string }) {
  return (
    <header data-slot="workbench-page-header" id={id} className={cn("flex min-w-0 flex-col gap-3", className)}>
      <HeadingRow title={title} meta={meta} actions={actions} level={1} titleId={titleId} focusKey={focusKey} />
      {children}
    </header>
  );
}

export function WorkbenchSection({
  title, meta, actions, children, variant = "surface", headingLevel = 2, className, bodyClassName, id,
}: HeadingSlots & {
  children: ReactNode;
  variant?: "surface" | "plain";
  headingLevel?: 2 | 3;
  className?: string;
  bodyClassName?: string;
  id?: string;
}) {
  const titleId = useId();
  return (
    <section data-slot="workbench-section" id={id} aria-labelledby={titleId}
      className={cn("flex min-w-0 flex-col gap-3", variant === "surface" && "rounded-lg border border-border/80 bg-card p-4 text-card-foreground", className)}>
      <HeadingRow title={title} meta={meta} actions={actions} level={headingLevel} titleId={titleId} />
      <div className={cn("min-w-0", bodyClassName)}>{children}</div>
    </section>
  );
}

const toneClasses = {
  neutral: "bg-muted text-muted-foreground",
  info: "bg-info-soft text-info",
  success: "bg-success-soft text-success",
  warning: "bg-warning-soft text-warning",
  danger: "bg-destructive-soft text-destructive",
  review: "bg-review-soft text-review",
  conflict: "bg-conflict-soft text-conflict",
} as const;

export type WorkbenchTone = keyof typeof toneClasses;

export function WorkbenchStatus({
  tone = "neutral", children, className,
}: { tone?: WorkbenchTone; children: ReactNode; className?: string }) {
  return <Badge variant="outline" className={cn("h-auto min-h-5 max-w-full border-transparent text-start whitespace-normal wrap-anywhere", toneClasses[tone], className)}>{children}</Badge>;
}

export function WorkbenchState({
  kind, title, description, actions, className,
}: { kind: "empty" | "loading" | "error"; title: ReactNode; description?: ReactNode; actions?: ReactNode; className?: string }) {
  return (
    <Empty className={cn("gap-3 px-4 py-6", className)}>
      <EmptyHeader role={kind === "error" ? "alert" : kind === "loading" ? "status" : undefined}
        className="w-full min-w-0 max-w-md wrap-anywhere">
        <EmptyMedia variant="icon" aria-hidden="true"
          className={cn("mb-0", kind === "error" && "bg-destructive-soft text-destructive")}>
          {kind === "loading" ? <Spinner className="motion-reduce:animate-none" /> : kind === "error" ? <CircleAlert /> : <Inbox />}
        </EmptyMedia>
        <EmptyTitle>{title}</EmptyTitle>
        {description != null && <EmptyDescription>{description}</EmptyDescription>}
      </EmptyHeader>
      {actions != null && <EmptyContent>{actions}</EmptyContent>}
    </Empty>
  );
}
