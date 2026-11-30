// Source: https://magicui.design/r/animated-shiny-text.json | MIT (Magic UI).
import {
  type ComponentPropsWithoutRef,
  type CSSProperties,
  type FC,
} from "react"
import { useReducedMotion } from "motion/react"

import { cn } from "../../lib/utils"

export interface AnimatedShinyTextProps extends ComponentPropsWithoutRef<"span"> {
  shimmerWidth?: number
}

export const AnimatedShinyText: FC<AnimatedShinyTextProps> = ({
  children,
  className,
  shimmerWidth = 100,
  ...props
}) => {
  const reduce = useReducedMotion()
  return (
    <span
      style={
        {
          "--shiny-width": `${shimmerWidth}px`,
        } as CSSProperties
      }
      className={cn(
        "mx-auto max-w-md text-text/70",

        // Shine effect
        "animate-shiny-text bg-size-[var(--shiny-width)_100%] bg-clip-text bg-position-[0_0] bg-no-repeat [transition:background-position_1s_cubic-bezier(.6,.6,0,1)_infinite]",

        // Shine gradient
        "bg-linear-to-r from-transparent via-accent/80 via-50% to-transparent",

        reduce ? "[animation:none] [transition:none]" : "",
        className
      )}
      {...props}
    >
      {children}
    </span>
  )
}
