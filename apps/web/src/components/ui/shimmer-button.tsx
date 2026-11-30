// Source: https://magicui.design/r/shimmer-button.json — MIT (Magic UI), adapted with native disabled semantics.
import type { ButtonHTMLAttributes, ReactNode } from "react";
import { cn } from "../../lib/utils";

export function ShimmerButton({ className, children, ...props }: ButtonHTMLAttributes<HTMLButtonElement> & { children: ReactNode }) {
  return <button className={cn("agent-shimmer-button", className)} {...props}>{children}</button>;
}
