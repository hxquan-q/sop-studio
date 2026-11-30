// Source: https://magicui.design/r/blur-fade.json — MIT (Magic UI), adapted for reduced motion.
import { motion, useReducedMotion, type MotionProps } from "motion/react";
import type { ReactNode } from "react";

export function BlurFade({ children, className, duration = 0.35, ...props }: MotionProps & { children: ReactNode; className?: string; duration?: number }) {
  const reduce = useReducedMotion();
  return (
    <motion.div
      className={className}
      initial={reduce ? false : { opacity: 0, y: 6, filter: "blur(3px)" }}
      animate={{ opacity: 1, y: 0, filter: "blur(0px)" }}
      transition={{ duration: reduce ? 0 : duration, ease: "easeOut" }}
      {...props}
    >
      {children}
    </motion.div>
  );
}
