import * as React from "react"

export function useIsNarrow(breakpoint: number) {
  const [isNarrow, setIsNarrow] = React.useState(() => window.innerWidth < breakpoint)

  React.useEffect(() => {
    const mql = window.matchMedia(`(max-width: ${breakpoint - 1}px)`)
    const onChange = () => {
      setIsNarrow(window.innerWidth < breakpoint)
    }
    mql.addEventListener("change", onChange)
    onChange()
    return () => mql.removeEventListener("change", onChange)
  }, [breakpoint])

  return isNarrow
}

export function useIsMobile() {
  return useIsNarrow(768)
}
