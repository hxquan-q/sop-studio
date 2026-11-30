// Source: https://magicui.design/r/animated-list.json — MIT (Magic UI), adapted for short transitions.
import { AnimatePresence, motion, useReducedMotion, type MotionProps } from "motion/react";
import { Children, useEffect, useMemo, useState, type ComponentPropsWithoutRef, type ReactNode } from "react";
import { cn } from "../../lib/utils";

export function AnimatedListItem({ children }: { children: ReactNode }) {
  const reduce = useReducedMotion();
  const animation: MotionProps = {
    initial: reduce ? false : { opacity: 0, y: 5 },
    animate: { opacity: 1, y: 0 },
    exit: { opacity: 0, y: -5 },
    transition: { duration: reduce ? 0 : 0.25, ease: "easeOut" },
  };
  return <motion.div {...animation} layout>{children}</motion.div>;
}

export function AnimatedList({ children, className, delay = 250, ...props }: ComponentPropsWithoutRef<"div"> & { children: ReactNode; delay?: number }) {
  const childrenArray = useMemo(() => Children.toArray(children), [children]);
  const [count, setCount] = useState(0);
  useEffect(() => {
    if (count >= childrenArray.length) return;
    const timer = window.setTimeout(() => setCount((value) => value + 1), delay);
    return () => window.clearTimeout(timer);
  }, [count, childrenArray.length, delay]);
  return (
    <div className={cn("flex flex-col gap-2", className)} {...props}>
      <AnimatePresence initial={false}>
        {childrenArray.slice(0, count).map((child, index) => (
          <AnimatedListItem key={index}>{child}</AnimatedListItem>
        ))}
      </AnimatePresence>
    </div>
  );
}
