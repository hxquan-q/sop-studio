import { createContext, useContext, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";
import type { FieldRef } from "../../model/FieldRef";
import { sameRef } from "../../lib/fieldRef";

type Preview = {
  selected: FieldRef | null;
  select: (ref: FieldRef | null) => void;
  flagged: FieldRef[];
};

const PreviewContext = createContext<Preview>({ selected: null, select: () => {}, flagged: [] });

export const PreviewProvider = PreviewContext.Provider;

export function usePreview(): Preview {
  return useContext(PreviewContext);
}

type PickProps = {
  target: FieldRef;
  className?: string;
  style?: CSSProperties;
  label?: string;
  children: ReactNode;
};

export function Pick({ target, className, style, label, children }: PickProps) {
  const { selected, select, flagged } = usePreview();
  const isSelected = selected !== null && sameRef(selected, target);
  const isFlagged = flagged.some((ref) => sameRef(ref, target));
  const classes = ["pick", className, isSelected && "is-selected", isFlagged && "is-flagged"].filter(Boolean).join(" ");
  const choose = () => select(isSelected ? null : target);
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      event.stopPropagation();
      choose();
    }
  };
  return (
    <div
      role="button"
      tabIndex={0}
      aria-pressed={isSelected}
      aria-label={label}
      className={classes}
      style={style}
      onClick={(event) => {
        event.stopPropagation();
        choose();
      }}
      onKeyDown={onKeyDown}
    >
      {children}
    </div>
  );
}
