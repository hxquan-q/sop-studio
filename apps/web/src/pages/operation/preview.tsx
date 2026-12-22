import { createContext, useContext, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";
import { cn } from "@/lib/utils";
import type { FieldRef } from "../../model/FieldRef";
import { sameRef } from "../../lib/fieldRef";
import { cellFor, type DraftCell } from "./drafts";

type Preview = {
  selected: FieldRef | null;
  select: (ref: FieldRef | null, origin?: HTMLElement) => void;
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

type Look = "cell" | "panel" | "callout";

type Tones = { base: string; selected: string; flagged: string; changed: string; idle: string };

/** 选中、有发现、被 Agent 改过可能同时成立，只取一种：选中 > 有发现 > 改过；表格格子选中时仍保留发现的底色。 */
const looks: Record<Look, Tones> = {
  cell: {
    base: "",
    selected: "bg-primary-soft inset-ring-2 inset-ring-primary",
    flagged: "bg-destructive-soft inset-ring inset-ring-destructive/45",
    changed: "bg-review-soft inset-ring inset-ring-review/40",
    idle: "hover:bg-primary-soft hover:inset-ring hover:inset-ring-primary/30",
  },
  panel: {
    base: "absolute rounded-none",
    selected: "outline-2 outline-offset-2 outline-primary",
    flagged: "outline-2 outline-destructive/50",
    changed: "outline-2 outline-review/70",
    idle: "hover:outline hover:outline-dashed hover:outline-primary/30",
  },
  callout: {
    base: "absolute z-1 border border-foreground bg-card/92 px-[0.3em] text-(length:--callout-font) leading-[1.2] whitespace-pre-line wrap-anywhere",
    selected: "z-3 border-primary bg-card ring-2 ring-primary",
    flagged: "border-destructive bg-destructive-soft inset-ring inset-ring-destructive/45",
    changed: "bg-review-soft inset-ring inset-ring-review/40",
    idle: "hover:z-3 hover:bg-card hover:ring-2 hover:ring-primary/30",
  },
};

function lookClass(look: Look, isSelected: boolean, isFlagged: boolean, isChanged: boolean) {
  const tones = looks[look];
  if (isSelected && isFlagged) return cn(tones.base, tones.selected, look === "cell" && "bg-destructive-soft");
  if (isSelected) return cn(tones.base, tones.selected);
  if (isFlagged) return cn(tones.base, tones.flagged);
  if (isChanged) return cn(tones.base, tones.changed);
  return cn(tones.base, tones.idle);
}

type PickProps = {
  target: FieldRef;
  className?: string;
  style?: CSSProperties;
  label?: string;
  /** 图区的配图和标注框有各自的选中样式。 */
  look?: Look;
  children: ReactNode;
};

export function Pick({ target, className, style, label, look = "cell", children }: PickProps) {
  const { selected, select, flagged, drafts } = usePreview();
  const isSelected = selected !== null && sameRef(selected, target);
  const isFlagged = flagged.some((ref) => sameRef(ref, target));
  const isChanged = cellFor(drafts, target) !== undefined;
  const classes = cn(
    "cursor-pointer rounded-xs transition-[background-color,box-shadow] duration-120 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring",
    className,
    lookClass(look, isSelected, isFlagged, isChanged),
  );
  const choose = (origin: HTMLElement) => select(isSelected ? null : target, origin);
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      event.stopPropagation();
      choose(event.currentTarget);
    }
  };
  return (
    <div
      role="button"
      tabIndex={0}
      aria-pressed={isSelected}
      aria-label={label}
      data-sheet-panel={target.kind === "panel" ? target.id : undefined}
      className={classes}
      style={style}
      onClick={(event) => {
        event.stopPropagation();
        choose(event.currentTarget);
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
    <span className="inline-flex flex-wrap items-baseline gap-x-1 gap-y-0.5">
      {cell.before && <s className="rounded-xs bg-destructive-soft/60 px-1 line-through text-muted-foreground">{cell.before}</s>}
      {cell.after && <ins className="rounded-xs bg-review-soft px-1 font-semibold text-review no-underline">{cell.after}</ins>}
    </span>
  );
}
