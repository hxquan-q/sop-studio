// Source: https://magicui.design/r/border-beam.json — MIT (Magic UI), with reduced-motion support.
import { motion, useReducedMotion, type Transition } from "motion/react";

export function BorderBeam({ duration = 4, className }: { duration?: number; className?: string }) {
  const reduce = useReducedMotion();
  if (reduce) return null;
  return (
    <div aria-hidden className="agent-beam-track">
      <motion.span
        className={className ?? "agent-beam"}
        animate={{ offsetDistance: ["0%", "100%"] }}
        transition={{ duration, ease: "linear", repeat: Infinity } satisfies Transition}
      />
    </div>
  );
}
