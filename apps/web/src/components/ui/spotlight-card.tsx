// Source: https://reactbits.dev/r/SpotlightCard-TS-TW.json — MIT + Commons Clause (React Bits).
import { useState, type CSSProperties, type HTMLAttributes, type PointerEvent } from "react";
import { cn } from "../../lib/utils";

export function SpotlightCard({ className, children, onPointerMove, ...props }: HTMLAttributes<HTMLDivElement>) {
  const [point, setPoint] = useState({ x: 50, y: 50 });
  function move(event: PointerEvent<HTMLDivElement>) {
    const rect = event.currentTarget.getBoundingClientRect();
    setPoint({ x: ((event.clientX - rect.left) / rect.width) * 100, y: ((event.clientY - rect.top) / rect.height) * 100 });
    onPointerMove?.(event);
  }
  return (
    <div
      className={cn("agent-spotlight-card", className)}
      style={{ "--spot-x": `${point.x}%`, "--spot-y": `${point.y}%` } as CSSProperties}
      onPointerMove={move}
      {...props}
    >
      {children}
    </div>
  );
}
