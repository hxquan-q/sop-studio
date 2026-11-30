// Source: https://magicui.design/r/shimmer-button.json | MIT (Magic UI).
import React, { type ComponentPropsWithoutRef, type CSSProperties } from "react"
import { useReducedMotion } from "motion/react"

import { cn } from "../../lib/utils"

export interface ShimmerButtonProps extends ComponentPropsWithoutRef<"button"> {
  shimmerColor?: string
  shimmerSize?: string
  borderRadius?: string
  shimmerDuration?: string
  background?: string
  className?: string
  children?: React.ReactNode
}

export const ShimmerButton = React.forwardRef<
  HTMLButtonElement,
  ShimmerButtonProps
>(
  (
    {
      shimmerColor = "var(--sop-surface)",
      shimmerSize = "0.05em",
      shimmerDuration = "3s",
      borderRadius = "var(--sop-radius)",
      background = "var(--sop-accent)",
      className,
      children,
      disabled,
      ...props
    },
    ref
  ) => {
    const reduce = useReducedMotion()
    const animate = !reduce && !disabled
    return (
      <button
        style={
          {
            "--spread": "90deg",
            "--shimmer-color": shimmerColor,
            "--radius": borderRadius,
            "--speed": shimmerDuration,
            "--cut": shimmerSize,
            "--bg": disabled ? "var(--sop-line)" : background,
            color: disabled ? "var(--sop-muted)" : undefined,
          } as CSSProperties
        }
        className={cn(
          "group relative z-0 flex min-h-8 cursor-pointer items-center justify-center gap-2 overflow-hidden [border-radius:var(--radius)] border border-border px-3 py-2 whitespace-nowrap text-sm text-surface [background:var(--bg)] disabled:cursor-not-allowed disabled:opacity-100 disabled:active:translate-y-0",
          "transform-gpu transition-transform duration-300 ease-in-out active:translate-y-px",
          className
        )}
        ref={ref}
        disabled={disabled}
        {...props}
      >
        {animate ? (
          <div className={cn("-z-30 blur-[2px]", "@container-[size] absolute inset-0 overflow-visible")}>
            <div className="animate-shimmer-slide absolute inset-0 aspect-[1] h-[100cqh] rounded-none [mask:none]">
              <div className="animate-spin-around absolute -inset-full w-auto [translate:0_0] rotate-0 [background:conic-gradient(from_calc(270deg-(var(--spread)*0.5)),transparent_0,var(--shimmer-color)_var(--spread),transparent_var(--spread))]" />
            </div>
          </div>
        ) : null}
        {children}

        {/* Highlight */}
        <div
          className={cn(
            "absolute inset-0 size-full",

            "rounded-2xl px-4 py-1.5 text-sm font-medium [box-shadow:inset_0_-8px_10px_color-mix(in_srgb,var(--sop-surface)_12%,transparent)]",

            // transition
            "transform-gpu transition-all duration-300 ease-in-out",

            // on hover
            "group-hover:[box-shadow:inset_0_-6px_10px_color-mix(in_srgb,var(--sop-surface)_24%,transparent)]",

            // on click
            "group-active:[box-shadow:inset_0_-10px_10px_color-mix(in_srgb,var(--sop-surface)_24%,transparent)]"
          )}
        />

        {/* backdrop */}
        <div
          className={cn(
            "absolute inset-(--cut) -z-20 [border-radius:var(--radius)] [background:var(--bg)]"
          )}
        />
      </button>
    )
  }
)

ShimmerButton.displayName = "ShimmerButton"
