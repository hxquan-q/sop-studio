"use client";

import type { CSSProperties, HTMLAttributes } from "react";
import { cn } from "../../lib/utils";

export interface ShimmerProps extends HTMLAttributes<HTMLSpanElement> {
  duration?: number;
  spread?: number;
}

export function Shimmer({
  className,
  children,
  duration = 2,
  spread = 2,
  style,
  ...props
}: ShimmerProps) {
  return (
    <span
      className={cn("inline-block animate-pulse text-muted-foreground", className)}
      style={{ "--spread": `${String(children ?? "").length * spread}px`, "--duration": `${duration}s`, ...style } as CSSProperties}
      {...props}
    >
      {children}
    </span>
  );
}
