import { createContext, useContext, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";
import type { FieldRef } from "../../model/FieldRef";
import { sameRef } from "../../lib/fieldRef";
import { cellFor, type DraftCell } from "./drafts";

type Preview = {
  selected: FieldRef | null;
  select: (ref: FieldRef | null) => void;
  flagged: FieldRef[];
  /** 本页 Agent 草稿改过的格。 */
  drafts: DraftCell[];
  /** 对比视图：改过的格显示原值和新值。 */
  compare: boolean;
};

const PreviewContext = createContext<Preview>({ selected: null, select: () => {}, flagged: [], drafts: [], compare: false });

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
  const { selected, select, flagged, drafts } = usePreview();
  const isSelected = selected !== null && sameRef(selected, target);
  const isFlagged = flagged.some((ref) => sameRef(ref, target));
  const isChanged = cellFor(drafts, target) !== undefined;
  const classes = ["pick", className, isSelected && "is-selected", isFlagged && "is-flagged", isChanged && "is-agent-changed"]
    .filter(Boolean)
    .join(" ");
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

/** 格里的值；对比视图下改过的格显示原值和新值。 */
export function Changed({ target, children }: { target: FieldRef; children: ReactNode }) {
  const { drafts, compare } = usePreview();
  const cell = compare ? cellFor(drafts, target) : undefined;
  if (!cell) return children;
  return (
    <span className="op-diff">
      {cell.before && <s>{cell.before}</s>}
      {cell.after && <ins>{cell.after}</ins>}
    </span>
  );
}
