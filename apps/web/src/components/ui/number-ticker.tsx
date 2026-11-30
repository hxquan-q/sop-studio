// Source: https://magicui.design/r/number-ticker.json — MIT (Magic UI).
import { useEffect, useRef } from "react";
import { useMotionValue, useReducedMotion, useSpring } from "motion/react";
import { cn } from "../../lib/utils";

export function NumberTicker({ value, className }: { value: number; className?: string }) {
  const ref = useRef<HTMLSpanElement>(null);
  const reduce = useReducedMotion();
  const motionValue = useMotionValue(value);
  const spring = useSpring(motionValue, { damping: 30, stiffness: 140 });
  useEffect(() => { if (!reduce) motionValue.set(value); }, [motionValue, reduce, value]);
  useEffect(() => spring.on("change", (latest) => {
    if (ref.current) ref.current.textContent = Math.round(latest).toLocaleString();
  }), [spring]);
  return <span ref={ref} className={cn("tabular-nums", className)} aria-label={String(value)}>{value}</span>;
}
