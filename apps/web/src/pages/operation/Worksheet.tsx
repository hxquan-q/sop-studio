import { Check, ChevronDown, ChevronLeft, ChevronRight, ChevronUp, Copy, Search, X, ZoomIn, ZoomOut } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { cn } from "@/lib/utils";
import type { Page } from "../../model/Page";
import { ApiError, getPageWorksheet } from "../../lib/api";
import type { SheetPreview } from "../../model/SheetPreview";
import type { SheetGrid } from "../../model/SheetGrid";
import type { SheetMap } from "../../model/SheetMap";
import { cellName, columnName, coverMerges, emuToPx, indexSheet, mergeAt, parseCell, rangeName, type Cell, type Range } from "../layout/sheet";
import { figureBounds } from "../../lib/emu";
import { panelPosition } from "../../lib/labels";
import { FigureArea } from "./FigureArea";
import { worksheetValues } from "./worksheetValues";

const ZOOM_STEPS = [0.75, 0.9, 1, 1.25, 1.5];

export function Worksheet({ page, map, area, assetUrl }: {
  page: Page; map: SheetMap; area: Range; assetUrl?: (path: string) => string;
}) {
  const values = useMemo(() => worksheetValues(page, map), [page, map]);
  const primary = (id: string) => !panelPosition(page.id, id)?.figurePage;
  const primaryPage = { ...page, panels: page.panels.filter(panel => primary(panel.id)), callouts: page.callouts.filter(callout => primary(callout.panelId)) };
  return <Grid page={primaryPage} area={area} grid={map.grid} values={values} merges={[]} assetUrl={assetUrl} />;
}

type GridProps = {
  page: Page; sheetName?: string; area: Range; grid: SheetGrid; values: Map<string, string>; merges: Range[];
  assetUrl?: (path: string) => string; cell?: string; visit?: number; shapes?: SheetPreview["shapes"];
};

export function LiveWorksheet({ projectId, page, assetUrl, cell, visit }: Pick<GridProps, "page" | "assetUrl" | "cell" | "visit"> & { projectId: string }) {
  const [attempt, setAttempt] = useState(0);
  const [part, setPart] = useState(1);
  const [result, setResult] = useState<
    { pageId: string; part: number; count: number; preview: SheetPreview } |
    { pageId: string; part: number; attempt: number; count: number; error: string }
  >();
  useEffect(() => {
    if (cell) setPart(1);
  }, [cell, visit]);
  // 页内容一变（如 Agent 写入）就重读，读完前仍显示同一页的旧表，不闪、不丢选区。
  useEffect(() => {
    const controller = new AbortController();
    getPageWorksheet(projectId, page.id, part, controller.signal).then(read => {
      if (!controller.signal.aborted) setResult({ pageId: page.id, part, ...read });
    }).catch((error: Error) => {
      if (controller.signal.aborted) return;
      if (part > 1 && error instanceof ApiError && error.status === 404) setPart(1);
      else setResult(previous => ({ pageId: page.id, part, attempt, error: error.message,
        count: previous?.pageId === page.id ? previous.count : 1 }));
    });
    return () => controller.abort();
  }, [projectId, page, part, attempt]);
  const last = result?.pageId === page.id ? result : undefined;
  const current = last?.part === part && (!("error" in last) || last.attempt === attempt) ? last : undefined;
  const preview = current && "preview" in current ? current.preview : undefined;
  const count = last?.count ?? 1;
  const index = useMemo(() => preview && indexSheet(preview), [preview]);
  return <div className="flex h-full min-h-0 flex-col">
    {(count > 1 || preview) && <div className="flex min-h-8 shrink-0 flex-wrap items-center gap-2 border-b border-border/70 bg-muted/25 px-2 py-1">
      {count > 1 && <nav aria-label="工序工作表分页" className="flex shrink-0 items-center gap-1">
        <Button type="button" size="icon-xs" variant="ghost" aria-label="上一张工作表" disabled={part === 1} onClick={() => setPart(part - 1)}><ChevronLeft /></Button>
        {count <= 8 && (
          <div className="flex items-center gap-0.5">
            {Array.from({ length: count }, (_, index) => {
              const target = index + 1;
              return (
                <Button key={target} type="button" size="xs" variant={part === target ? "secondary" : "ghost"}
                  aria-current={part === target ? "page" : undefined}
                  aria-label={`第 ${target} 张工作表`}
                  className={cn("h-6 min-w-6 px-1.5 font-mono text-[11px] tabular-nums",
                    part === target && "bg-background text-foreground shadow-xs")}
                  onClick={() => setPart(target)}>
                  {target}
                </Button>
              );
            })}
          </div>
        )}
        <output className="px-1 text-xs text-muted-foreground tabular-nums">{part} / {count}</output>
        <Button type="button" size="icon-xs" variant="ghost" aria-label="下一张工作表" disabled={part >= count} onClick={() => setPart(part + 1)}><ChevronRight /></Button>
      </nav>}
      {preview && <span className="truncate font-mono text-xs text-foreground/85">{preview.sheet}</span>}
      {count > 1 && <span className="ml-auto shrink-0 rounded-full bg-muted px-2 py-0.5 text-[11px] text-muted-foreground tabular-nums">
        {part === 1 ? "主表" : `续页 ${part - 1}`}
      </span>}
    </div>}
    {!current ? <div role="status" className="flex items-center gap-2 p-4 text-sm text-muted-foreground">
      <Spinner aria-hidden="true" />正在读取工作表…
    </div> :
      preview && index?.area ? <Grid key={part} page={page} sheetName={preview.sheet} area={index.area} grid={preview.grid} values={index.texts} merges={index.merges}
        shapes={preview.shapes} assetUrl={assetUrl} cell={part === 1 ? cell : undefined} visit={visit} /> :
        <div className="flex flex-wrap items-center gap-3 p-4 text-sm">
          <p role="alert" className="text-destructive">工作表读取失败：{"error" in current ? current.error : "无效的工作表范围"}</p>
          <Button type="button" size="sm" variant="outline" onClick={() => setAttempt(n => n + 1)}>重试</Button>
        </div>}
  </div>;
}

/** 单格取原文；多格按行换行、列制表符拼成 TSV，合并区只保留左上格。 */
export function serializeSelection(range: Range, values: Map<string, string>, merges: readonly Range[]): string {
  const lines: string[] = [];
  for (let row = range.r1; row <= range.r2; row++) {
    const rowValues: string[] = [];
    for (let col = range.c1; col <= range.c2; col++) {
      const merge = mergeAt(merges, { col, row });
      const covered = merge && (merge.c1 !== col || merge.r1 !== row);
      rowValues.push(covered ? "" : values.get(cellName({ col, row })) ?? "");
    }
    lines.push(rowValues.join("\t"));
  }
  return lines.join("\n");
}

function Grid({ page, sheetName = page.sheetName, area, grid, values, merges, assetUrl, cell: linked, visit, shapes }: GridProps) {
  const root = useRef<HTMLElement>(null);
  const reached = useRef<string | undefined>(undefined);
  const searchInput = useRef<HTMLInputElement>(null);
  const copyTimer = useRef<number | undefined>(undefined);
  const [anchor, setAnchor] = useState<Cell>({ col: area.c1, row: area.r1 });
  const [end, setEnd] = useState(anchor);
  const [scale, setScale] = useState(1);
  const [searchOpen, setSearchOpen] = useState(false);
  const [term, setTerm] = useState("");
  const [matchIndex, setMatchIndex] = useState(0);
  const [copied, setCopied] = useState(false);
  const range = coverMerges({ c1: Math.min(anchor.col, end.col), c2: Math.max(anchor.col, end.col),
    r1: Math.min(anchor.row, end.row), r2: Math.max(anchor.row, end.row) }, merges);
  const name = anchor.col === end.col && anchor.row === end.row ? cellName(anchor) : rangeName(range);
  const copyText = serializeSelection(range, values, merges);
  const canCopy = copyText.trim().length > 0;

  useEffect(() => () => window.clearTimeout(copyTimer.current), []);

  useEffect(() => {
    const target = linked && parseCell(linked);
    // 每次点链接只定位一次；之后重读工作表不再抢走焦点。
    const request = `${linked}#${visit ?? 0}`;
    if (!target || reached.current === request) return;
    const merge = mergeAt(merges, target);
    const first = merge ? { col: merge.c1, row: merge.r1 } : target;
    const button = root.current?.querySelector<HTMLElement>(`[data-cell="${cellName(first)}"]`);
    if (button) {
      reached.current = request;
      setAnchor(first);
      setEnd(first);
      button.focus();
      button.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    }
  }, [linked, visit, merges]);

  useEffect(() => {
    if (searchOpen) searchInput.current?.focus();
  }, [searchOpen]);

  const matches = useMemo(() => {
    if (!term) return [];
    const needle = term.toLowerCase();
    const found: Cell[] = [];
    for (const [address, text] of values) {
      if (!text.toLowerCase().includes(needle)) continue;
      const cell = parseCell(address);
      if (!cell || cell.col < area.c1 || cell.col > area.c2 || cell.row < area.r1 || cell.row > area.r2) continue;
      found.push(cell);
    }
    return found.sort((a, b) => a.row - b.row || a.col - b.col);
  }, [term, values, area]);

  const activeMatch = matches.length ? Math.min(matchIndex, matches.length - 1) : -1;
  const activeMatchKey = activeMatch >= 0 ? cellName(matches[activeMatch]!) : undefined;
  const matched = useMemo(() => new Set(matches.map((cell) => cellName(cell))), [matches]);

  useEffect(() => {
    if (!searchOpen || activeMatch < 0) return;
    const cell = matches[activeMatch]!;
    const merge = mergeAt(merges, cell);
    const first = merge ? { col: merge.c1, row: merge.r1 } : cell;
    setAnchor(first);
    setEnd(first);
    root.current?.querySelector<HTMLElement>(`[data-cell="${cellName(first)}"]`)
      ?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }, [searchOpen, activeMatchKey, matches, activeMatch, merges]);

  function flashCopied() {
    setCopied(true);
    window.clearTimeout(copyTimer.current);
    copyTimer.current = window.setTimeout(() => setCopied(false), 1500);
  }

  function copySelection() {
    if (!canCopy) return;
    const result = navigator.clipboard?.writeText(copyText);
    if (!result) return;
    if (typeof result.then === "function") void result.then(flashCopied, () => {});
    else flashCopied();
  }

  function closeSearch() {
    setSearchOpen(false);
    setTerm("");
    setMatchIndex(0);
    root.current?.focus();
  }

  function stepMatch(delta: number) {
    if (!matches.length) return;
    setMatchIndex((current) => {
      const base = Math.min(current, matches.length - 1);
      return (base + delta + matches.length) % matches.length;
    });
  }

  function changeTerm(next: string) {
    setTerm(next);
    setMatchIndex(0);
  }

  function zoomBy(delta: number) {
    setScale((current) => {
      const index = ZOOM_STEPS.findIndex((step) => Math.abs(step - current) < 1e-6);
      const next = Math.min(ZOOM_STEPS.length - 1, Math.max(0, (index < 0 ? 2 : index) + delta));
      return ZOOM_STEPS[next] ?? 1;
    });
  }

  const zoomIndex = ZOOM_STEPS.findIndex((step) => Math.abs(step - scale) < 1e-6);

  function onArticleKeyDown(event: ReactKeyboardEvent<HTMLElement>) {
    const target = event.target as HTMLElement | null;
    if (target?.closest("input, textarea, select, [contenteditable='true']")) return;
    if (!(event.ctrlKey || event.metaKey) || event.altKey) return;
    const key = event.key.toLowerCase();
    if (key === "f" && !event.shiftKey) {
      event.preventDefault();
      setSearchOpen(true);
      searchInput.current?.focus();
      return;
    }
    if (key === "c" && !event.shiftKey) {
      if (window.getSelection()?.toString()) return;
      if (!canCopy) return;
      event.preventDefault();
      copySelection();
    }
  }

  const columns = grid.columnsEmu.slice(area.c1, area.c2 + 1);
  const rows = grid.rowsEmu.slice(area.r1 - 1, area.r2);
  const sizes = (emus: number[]) => emus.map(n => emuToPx(n, scale) + "px").join(" ");
  const header = "sticky z-10 grid place-items-center border-r border-b border-border/70 bg-muted font-mono text-xs text-muted-foreground transition-colors hover:bg-muted/40";
  const drawings = shapes && new Map(shapes.map(shape => [`${shape.kind}:${shape.name}`, shape]));
  const panels = drawings ? page.panels.flatMap(panel => {
    const picture = drawings.get(`picture:${panel.id}`);
    return picture ? [{ ...panel, rect: picture.rect ?? panel.rect }] : [];
  }) : page.panels;
  const panelIds = new Set(panels.map(panel => panel.id));
  const callouts = drawings ? page.callouts.flatMap(callout => {
    const shape = drawings.get(`shape:${callout.id}`);
    return shape && panelIds.has(callout.panelId) ? [{ ...callout, rect: shape.rect ?? callout.rect }] : [];
  }) : page.callouts;
  const bounds = figureBounds(panels, callouts);
  const offset = (emus: number[], count: number) => emus.slice(0, count).reduce((sum, n) => sum + n, 0);
  function choose(cell: Cell, extend: boolean) {
    if (!extend) setAnchor(cell);
    setEnd(cell);
  }
  return <article ref={root} data-canvas-focus={`page:${page.id}`} tabIndex={-1} aria-label={`作业指导书 · ${sheetName}`}
    onKeyDown={onArticleKeyDown}
    className="flex h-full min-h-0 flex-col focus-visible:outline-ring">
    <div className="flex min-h-8 shrink-0 items-center gap-0.5 border-b border-border/70 bg-card px-1 text-sm">
      <output aria-label="名称框" className="min-w-24 self-stretch border-r border-border/70 px-3 py-1.5 font-mono">{name}</output>
      <i aria-hidden="true" className="px-2 font-serif text-muted-foreground">ƒx</i>
      <output aria-label="编辑栏" className="max-h-20 min-w-0 flex-1 overflow-auto whitespace-pre-wrap px-1 py-1.5">{values.get(cellName(anchor))}</output>
      {searchOpen ? <>
        <Input ref={searchInput} aria-label="查找单元格" value={term} onChange={event => changeTerm(event.target.value)}
          onKeyDown={event => {
            if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); closeSearch(); }
            else if (event.key === "Enter") { event.preventDefault(); stepMatch(event.shiftKey ? -1 : 1); }
          }}
          className="h-6 w-28 rounded-md border-border/80 bg-transparent px-2 text-xs" />
        <span className="min-w-9 text-center text-xs text-muted-foreground tabular-nums">
          {matches.length ? `${activeMatch + 1}/${matches.length}` : "0/0"}
        </span>
        <Button type="button" size="icon-xs" variant="ghost" aria-label="上一处" disabled={!matches.length}
          onClick={() => stepMatch(-1)}><ChevronUp /></Button>
        <Button type="button" size="icon-xs" variant="ghost" aria-label="下一处" disabled={!matches.length}
          onClick={() => stepMatch(1)}><ChevronDown /></Button>
        <Button type="button" size="icon-xs" variant="ghost" aria-label="关闭查找" onClick={closeSearch}><X /></Button>
      </> : <Button type="button" size="icon-xs" variant="ghost" aria-label="查找单元格"
        onClick={() => setSearchOpen(true)}><Search /></Button>}
      <Button type="button" size="icon-xs" variant="ghost" aria-label="复制选区内容" disabled={!canCopy}
        onClick={copySelection}>{copied ? <Check /> : <Copy />}</Button>
      <Button type="button" size="icon-xs" variant="ghost" aria-label="缩小工作表"
        disabled={zoomIndex <= 0} onClick={() => zoomBy(-1)}><ZoomOut /></Button>
      <Button type="button" size="xs" variant="ghost" aria-label="重置缩放"
        className="px-1.5 font-mono text-[11px] tabular-nums" onClick={() => setScale(1)}>{Math.round(scale * 100)}%</Button>
      <Button type="button" size="icon-xs" variant="ghost" aria-label="放大工作表"
        disabled={zoomIndex >= ZOOM_STEPS.length - 1} onClick={() => zoomBy(1)}><ZoomIn /></Button>
    </div>
    <div className="min-h-0 flex-1 overflow-auto overscroll-contain bg-canvas">
      <div className="relative isolate grid w-max bg-card" style={{ gridTemplateColumns: "2.5rem " + sizes(columns),
        gridTemplateRows: "1.5rem " + sizes(rows) }}>
        <span aria-hidden="true" className={header + " top-0 left-0 z-20"} />
        {columns.map((_, i) => <span key={i} data-active={i + area.c1 >= range.c1 && i + area.c1 <= range.c2} className={header + " top-0 data-[active=true]:bg-primary-soft data-[active=true]:text-primary"}>{columnName(i + area.c1)}</span>)}
        {rows.map((_, i) => <div key={i} className="contents">
          <span data-active={i + area.r1 >= range.r1 && i + area.r1 <= range.r2} className={header + " left-0 data-[active=true]:bg-primary-soft data-[active=true]:text-primary"}>{i + area.r1}</span>
          {columns.map((_, j) => {
            const cell = { col: j + area.c1, row: i + area.r1 };
            const merge = mergeAt(merges, cell);
            if (merge && (merge.c1 !== cell.col || merge.r1 !== cell.row)) return null;
            const address = cellName(cell);
            const active = cell.col === end.col && cell.row === end.row;
            const selected = cell.col >= range.c1 && cell.col <= range.c2 && cell.row >= range.r1 && cell.row <= range.r2;
            const value = values.get(address);
            // 长文字延伸到本行后续空格，选择范围仍按实际行列计算。
            let displayWidth = emuToPx(columns[j]!, scale);
            if (value && !shapes) {
              for (let next = j + 1; next < columns.length; next++) {
                if (values.get(cellName({ col: next + area.c1, row: cell.row }))) break;
                displayWidth += emuToPx(columns[next]!, scale);
              }
            }
            return <button key={j} type="button" data-cell={address} aria-label={address} aria-pressed={selected}
              style={{ gridColumn: `${j + 2} / span ${merge ? merge.c2 - merge.c1 + 1 : 1}`, gridRow: `${i + 2} / span ${merge ? merge.r2 - merge.r1 + 1 : 1}` }}
              tabIndex={active ? 0 : -1} className={cn(
                "relative min-h-0 min-w-0 border-r border-b border-border/70 text-left text-xs whitespace-pre transition-colors hover:bg-muted/25 focus-visible:z-1 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring focus-visible:ring-inset aria-pressed:bg-primary-soft aria-pressed:inset-ring-2 aria-pressed:inset-ring-primary",
                matched.has(address) && !selected && "bg-warning-soft/70",
              )}
              onClick={e => choose(cell, e.shiftKey)} onKeyDown={e => {
                const moves: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
                const move = moves[e.key];
                if (!move) return;
                e.preventDefault();
                const destination = { col: Math.min(area.c2, Math.max(area.c1, (move[0] > 0 && merge ? merge.c2 : cell.col) + move[0])),
                  row: Math.min(area.r2, Math.max(area.r1, (move[1] > 0 && merge ? merge.r2 : cell.row) + move[1])) };
                const into = mergeAt(merges, destination);
                const next = into ? { col: into.c1, row: into.r1 } : destination;
                choose(next, e.shiftKey);
                e.currentTarget.closest("article")?.querySelector<HTMLElement>(`[data-cell="${cellName(next)}"]`)?.focus();
              }}>{value && <span className="pointer-events-none absolute inset-y-0 left-0 flex items-center overflow-hidden px-1"
                style={{ width: shapes ? "100%" : displayWidth, whiteSpace: shapes ? "pre-wrap" : undefined }}>{value}</span>}</button>;
          })}
        </div>)}
        {shapes?.filter(s => s.kind === "shape" && s.rect && !page.callouts.some(c => c.id === s.name)).map(s => {
          const rect = s.rect!;
          return <span key={s.id} className="pointer-events-none absolute overflow-hidden text-xs"
            style={{ left: `calc(2.5rem + ${emuToPx(rect.x, scale)}px)`, top: `calc(1.5rem + ${emuToPx(rect.y, scale)}px)`,
              width: emuToPx(rect.cx, scale), height: emuToPx(rect.cy, scale), backgroundColor: s.fill && "#" + s.fill }}>{s.text}</span>;
        })}
        {bounds && <div className="pointer-events-none absolute [&_[role=button]]:pointer-events-auto"
          style={{ left: `calc(2.5rem + ${emuToPx(bounds.x - offset(grid.columnsEmu, area.c1), scale)}px)`,
            top: `calc(1.5rem + ${emuToPx(bounds.y - offset(grid.rowsEmu, area.r1 - 1), scale)}px)`, width: emuToPx(bounds.cx, scale) }}>
          <FigureArea panels={panels} callouts={callouts} assetUrl={assetUrl} />
        </div>}
      </div>
    </div>
  </article>;
}
