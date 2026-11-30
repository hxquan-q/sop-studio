// Source: https://magicui.design/r/animated-shiny-text.json — MIT (Magic UI).
import type { ComponentPropsWithoutRef } from "react";
import { cn } from "../../lib/utils";

export function AnimatedShinyText({ className, children, ...props }: ComponentPropsWithoutRef<"span">) {
  return <span className={cn("agent-shiny-text", className)} {...props}>{children}</span>;
}
