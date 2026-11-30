import { XIcon } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import type { ComponentProps, HTMLAttributes } from "react";
import { Button } from "../ui/shadcn/button";
import { cn } from "../../lib/utils";

export type ArtifactProps = HTMLAttributes<HTMLDivElement>;

export function Artifact({ className, ...props }: ArtifactProps) {
  return <div className={cn("flex min-h-0 flex-col overflow-hidden rounded-lg border bg-card shadow-sm", className)} {...props} />;
}

export function ArtifactHeader({ className, ...props }: HTMLAttributes<HTMLDivElement>) {
  return <div className={cn("flex items-center justify-between gap-3 border-b bg-muted/50 px-4 py-3", className)} {...props} />;
}

export function ArtifactTitle({ className, ...props }: HTMLAttributes<HTMLParagraphElement>) {
  return <p className={cn("text-sm font-medium", className)} {...props} />;
}

export function ArtifactDescription({ className, ...props }: HTMLAttributes<HTMLParagraphElement>) {
  return <p className={cn("text-sm text-muted-foreground", className)} {...props} />;
}

export function ArtifactActions({ className, ...props }: HTMLAttributes<HTMLDivElement>) {
  return <div className={cn("flex items-center gap-1", className)} {...props} />;
}

export type ArtifactActionProps = ComponentProps<typeof Button> & {
  label: string;
  icon?: LucideIcon;
};

export function ArtifactAction({ label, icon: Icon, children, className, ...props }: ArtifactActionProps) {
  return (
    <Button aria-label={label} className={cn("size-8 p-0 text-muted-foreground", className)} size="icon-sm" type="button" variant="ghost" {...props}>
      {Icon ? <Icon className="size-4" aria-hidden="true" /> : children ?? <XIcon className="size-4" aria-hidden="true" />}
    </Button>
  );
}

export function ArtifactContent({ className, ...props }: HTMLAttributes<HTMLDivElement>) {
  return <div className={cn("min-h-0 flex-1 overflow-auto p-4", className)} {...props} />;
}
