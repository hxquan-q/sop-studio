// Source: https://reactbits.dev/r/ShinyText-TS-TW.json — MIT + Commons Clause (React Bits), simplified and reduced-motion aware.
import { useReducedMotion } from "motion/react";
import type { HTMLAttributes } from "react";
import { cn } from "../../lib/utils";

export function ShinyText({ className, children, ...props }: HTMLAttributes<HTMLSpanElement>) {
  const reduce = useReducedMotion();
  return <span className={cn("agent-name-shine", reduce && "agent-motion-reduced", className)} {...props}>{children}</span>;
}
