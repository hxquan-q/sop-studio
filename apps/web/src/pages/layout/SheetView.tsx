import { ZoomIn, ZoomOut } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type CSSProperties, type MouseEvent, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import type { SheetPreview } from "../../model/SheetPreview";
import { IconAction } from "./IconAction";
import {
  cellName,
  cellRange,
  coverMerges,
  indexSheet,
  parseRange,
  rangeBox,
  rangeName,
  rectBox,
  sheetLayout,
  type Range,
} from "./sheet";

/** 点格、拖选区域、点形状。 */
export type PickMode = "cell" | "range" | "shape";
export type MarkTone = "field" | "table" | "slot" | "issue" | "selection";
export type ShapeTone = "checkbox" | "candidate" | "removed";
export type Mark = { range: string; tone: MarkTone };

const ZOOMS = [0.5, 0.75, 1, 1.25, 1.5, 2];

const CELL = "absolute overflow-hidden border-r border-b border-border/75 px-0.5 py-px break-all whitespace-pre-wrap"
  + " group-data-[mode=range]/sheet:cursor-cell group-data-[mode=cell]/sheet:cursor-pointer group-data-[mode=cell]/sheet:hover:bg-primary-soft";
const SHAPE = "absolute overflow-hidden border border-muted-foreground bg-transparent p-0 text-left text-inherit"
  + " data-[kind=group]:border-dashed data-[kind=picture]:border-transparent data-[kind=picture]:bg-primary/12"
  + " data-[tone=checkbox]:outline-2 data-[tone=checkbox]:outline-offset-1 data-[tone=checkbox]:outline-primary"
  + " data-[tone=candidate]:outline-2 data-[tone=candidate]:outline-offset-2 data-[tone=candidate]:outline-dashed data-[tone=candidate]:outline-warning"
  + " data-[tone=removed]:outline-2 data-[tone=removed]:outline-destructive"
  + " data-[tone=removed]:bg-[repeating-linear-gradient(45deg,transparent_0_4px,color-mix(in_srgb,var(--destructive)_30%,transparent)_4px_6px)]";
const MARK = "pointer-events-none absolute border-2 border-transparent"
  + " data-[tone=field]:border-primary data-[tone=field]:bg-primary/10"
  + " data-[tone=table]:border-success data-[tone=table]:bg-success/8"
  + " data-[tone=slot]:border-review data-[tone=slot]:bg-review/6"
  + " data-[tone=issue]:border-destructive data-[tone=issue]:bg-destructive/14"
  + " data-[tone=selection]:border-dashed data-[tone=selection]:border-muted-foreground data-[tone=selection]:bg-foreground/5";

function cellOf(target: EventTarget): string | undefined {
  return target instanceof Element ? target.closest<HTMLElement>("[data-cell]")?.dataset.cell : undefined;
}

export function SheetView({ preview, mode, marks, shapeTones, selectable, reveal, toolbar, status, onCell, onRange, onShape }: {
  preview: SheetPreview;
  mode: PickMode;
  marks: readonly Mark[];
  shapeTones?: ReadonlyMap<number, ShapeTone>;
  /** 点形状时能点的形状。 */
  selectable?: ReadonlySet<number>;
  /** 要滚到可见处的区域；换一个对象就再滚一次。 */
  reveal?: { range: string };
  toolbar?: ReactNode;
  /** 当前指认提示或取消动作。 */
  status?: ReactNode;
  /** 点在合并区里时给合并区左上格。 */
  onCell?: (cell: string) => void;
  /** 拖选的区域已扩到盖住相交的合并区。 */
  onRange?: (range: string) => void;
  onShape?: (id: number) => void;
}) {
  const [zoomAt, setZoomAt] = useState(1);
  const [hoveredCell, setHoveredCell] = useState<string>();
  const zoom = ZOOMS[zoomAt] ?? 1;
  const index = useMemo(() => indexSheet(preview), [preview]);
  const layout = useMemo(() => index.area && sheetLayout(index.area, preview.grid, zoom), [index, preview.grid, zoom]);
  const scroller = useRef<HTMLDivElement>(null);
  const dragFrom = useRef<string | undefined>(undefined);
  const dragTo = useRef<string | undefined>(undefined);
  const [dragging, setDragging] = useState<string>();
  const active = dragging !== undefined;

  const span = (from: string, to: string) => {
    const range = parseRange(`${from}:${to}`);
    return range && rangeName(coverMerges(range, index.merges));
  };

  function drag(from: string, to: string) {
    const range = span(from, to);
    dragFrom.current = from;
    dragTo.current = range;
    setDragging(range);
  }

  // 松开可能落在视图外，所以在 window 上收尾；区域从 ref 取，不依赖哪次渲染注册的监听。
  useEffect(() => {
    if (!active) return;
    const finish = () => {
      const range = dragTo.current;
      dragFrom.current = undefined;
      dragTo.current = undefined;
      setDragging(undefined);
      if (range) onRange?.(range);
    };
    window.addEventListener("mouseup", finish);
    return () => window.removeEventListener("mouseup", finish);
  }, [active, onRange]);

  useEffect(() => {
    const range = reveal && parseRange(reveal.range);
    const box = range && layout && rangeBox(layout, range);
    const element = scroller.current;
    if (!box || !element) return;
    element.scrollLeft = Math.max(0, box.left - 24);
    element.scrollTop = Math.max(0, box.top - 24);
    // 只跟 reveal 走：缩放后不再跳回上次要求的位置。
  }, [reveal]);

  // 格子很多，拖选时只重画高亮，格子层按预览和缩放缓存。
  const cells = useMemo(() => {
    const area = index.area;
    if (!area || !layout) return null;
    const covered = new Set<string>();
    const merged = new Map<string, Range>();
    for (const merge of index.merges) {
      merged.set(cellName({ col: merge.c1, row: merge.r1 }), merge);
      for (let row = merge.r1; row <= Math.min(merge.r2, area.r2); row++) {
        for (let col = merge.c1; col <= Math.min(merge.c2, area.c2); col++) {
          if (row !== merge.r1 || col !== merge.c1) covered.add(cellName({ col, row }));
        }
      }
    }
    const out: ReactNode[] = [];
    for (let row = area.r1; row <= area.r2; row++) {
      for (let col = area.c1; col <= area.c2; col++) {
        const name = cellName({ col, row });
        if (covered.has(name)) continue;
        const box = rangeBox(layout, merged.get(name) ?? cellRange({ col, row }));
        if (box) out.push(<div key={name} className={CELL} data-cell={name} style={box}>{index.texts.get(name)}</div>);
      }
    }
    return <div className="absolute inset-0">{out}</div>;
  }, [index, layout]);

  function down(event: MouseEvent) {
    if (mode !== "range" || event.button !== 0) return;
    const cell = cellOf(event.target);
    if (!cell) return;
    event.preventDefault();
    drag(cell, cell);
  }

  function over(event: MouseEvent) {
    const cell = cellOf(event.target);
    setHoveredCell(cell);
    const from = dragFrom.current;
    if (from && cell) drag(from, cell);
  }

  function click(event: MouseEvent) {
    if (mode !== "cell") return;
    const cell = cellOf(event.target);
    if (cell) onCell?.(cell);
  }

  const shown = dragging ? [...marks, { range: dragging, tone: "selection" as const }] : marks;
  const activeAddress = dragging ?? hoveredCell;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b bg-card px-3 py-1.5">
        {toolbar}
        {status}
        <span className="ml-auto inline-flex items-center gap-1 text-xs text-muted-foreground">
          {activeAddress && (
            <code aria-label="指针位置" className="rounded bg-muted px-1.5 py-0.5 font-mono text-[11px] text-foreground tabular-nums">
              {activeAddress}
            </code>
          )}
          <IconAction label="缩小" disabled={zoomAt === 0} onClick={() => setZoomAt(zoomAt - 1)}>
            <ZoomOut className="size-3.5" />
          </IconAction>
          <Button type="button" variant="ghost" size="xs" aria-label="重置缩放"
            className="min-w-10 px-1.5 font-mono text-[11px] text-muted-foreground tabular-nums"
            onClick={() => setZoomAt(2)}>
            <output aria-label="缩放">{Math.round(zoom * 100)}%</output>
          </Button>
          <IconAction label="放大" disabled={zoomAt === ZOOMS.length - 1} onClick={() => setZoomAt(zoomAt + 1)}>
            <ZoomIn className="size-3.5" />
          </IconAction>
        </span>
      </div>
      <div className="min-h-0 flex-1 overflow-auto" ref={scroller}>
        {layout ? (
          <div className="group/sheet relative m-4 bg-card leading-[1.2] text-foreground ring-1 ring-border select-none"
            role="group" aria-label={`工作表 ${preview.sheet}`} data-mode={mode}
            style={{ width: layout.xs.at(-1), height: layout.ys.at(-1), fontSize: 10 * zoom }}
            onMouseDown={down} onMouseOver={over} onMouseLeave={() => setHoveredCell(undefined)} onClick={click}>
            {cells}
            {preview.shapes.map((shape) => {
              if (!shape.rect) return null;
              const style: CSSProperties = { ...rectBox(shape.rect, zoom) };
              if (shape.kind !== "picture" && shape.fill) style.background = `#${shape.fill}`;
              const tone = shapeTones?.get(shape.id);
              return mode === "shape" && selectable?.has(shape.id) ? (
                <button key={shape.id} type="button" className={`${SHAPE} cursor-pointer`} data-kind={shape.kind} data-tone={tone}
                  style={style} aria-label={`${shape.name} ${shape.id}`} onClick={() => onShape?.(shape.id)}>{shape.text}</button>
              ) : (
                <div key={shape.id} className={`${SHAPE} pointer-events-none`} data-kind={shape.kind} data-tone={tone} style={style}>
                  {shape.text}
                </div>
              );
            })}
            {shown.map((mark, at) => {
              const range = parseRange(mark.range);
              const box = range && rangeBox(layout, range);
              return box && <div key={at} className={MARK} data-tone={mark.tone} style={box} />;
            })}
          </div>
        ) : (
          <p className="m-4 text-destructive wrap-anywhere" role="alert">{`读不出画出范围 ${preview.area}`}</p>
        )}
      </div>
    </div>
  );
}
