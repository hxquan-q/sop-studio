import { ChevronLeft, ChevronRight } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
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
    {(count > 1 || preview) && <div className="flex min-h-7 shrink-0 items-center gap-2 border-b px-2">
      {count > 1 && <nav aria-label="工序工作表分页" className="flex shrink-0 items-center gap-2">
        <Button type="button" size="icon-sm" variant="ghost" aria-label="上一张工作表" disabled={part === 1} onClick={() => setPart(part - 1)}><ChevronLeft /></Button>
        <output className="text-sm tabular-nums">{part} / {count}</output>
        <Button type="button" size="icon-sm" variant="ghost" aria-label="下一张工作表" disabled={part >= count} onClick={() => setPart(part + 1)}><ChevronRight /></Button>
      </nav>}
      {preview && <span className="truncate font-mono text-xs">{preview.sheet}</span>}
    </div>}
    {!current ? <p role="status" className="p-4">正在读取工作表…</p> :
      preview && index?.area ? <Grid key={part} page={page} sheetName={preview.sheet} area={index.area} grid={preview.grid} values={index.texts} merges={index.merges}
        shapes={preview.shapes} assetUrl={assetUrl} cell={part === 1 ? cell : undefined} visit={visit} /> :
        <div className="flex items-center gap-3 p-4">
          <p role="alert">工作表读取失败：{"error" in current ? current.error : "无效的工作表范围"}</p>
          <button type="button" className="underline" onClick={() => setAttempt(n => n + 1)}>重试</button>
        </div>}
  </div>;
}

function Grid({ page, sheetName = page.sheetName, area, grid, values, merges, assetUrl, cell: linked, visit, shapes }: GridProps) {
  const root = useRef<HTMLElement>(null);
  const reached = useRef<string | undefined>(undefined);
  const [anchor, setAnchor] = useState<Cell>({ col: area.c1, row: area.r1 });
  const [end, setEnd] = useState(anchor);
  const range = coverMerges({ c1: Math.min(anchor.col, end.col), c2: Math.max(anchor.col, end.col),
    r1: Math.min(anchor.row, end.row), r2: Math.max(anchor.row, end.row) }, merges);
  const name = anchor.col === end.col && anchor.row === end.row ? cellName(anchor) : rangeName(range);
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
  const columns = grid.columnsEmu.slice(area.c1, area.c2 + 1);
  const rows = grid.rowsEmu.slice(area.r1 - 1, area.r2);
  const sizes = (emus: number[]) => emus.map(n => emuToPx(n, 1) + "px").join(" ");
  const header = "sticky z-10 grid place-items-center border-r border-b bg-muted font-mono text-xs text-muted-foreground";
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
    className="flex h-full min-h-0 flex-col focus-visible:outline-ring">
    <div className="flex min-h-8 shrink-0 items-center border-b bg-card text-sm">
      <output aria-label="名称框" className="min-w-24 border-r px-3 font-mono">{name}</output>
      <i aria-hidden="true" className="px-3 font-serif text-muted-foreground">ƒx</i>
      <output aria-label="编辑栏" className="max-h-20 overflow-auto whitespace-pre-wrap">{values.get(cellName(anchor))}</output>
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
            let displayWidth = emuToPx(columns[j]!, 1);
            if (value && !shapes) {
              for (let next = j + 1; next < columns.length; next++) {
                if (values.get(cellName({ col: next + area.c1, row: cell.row }))) break;
                displayWidth += emuToPx(columns[next]!, 1);
              }
            }
            return <button key={j} type="button" data-cell={address} aria-label={address} aria-pressed={selected}
              style={{ gridColumn: `${j + 2} / span ${merge ? merge.c2 - merge.c1 + 1 : 1}`, gridRow: `${i + 2} / span ${merge ? merge.r2 - merge.r1 + 1 : 1}` }}
              tabIndex={active ? 0 : -1} className="relative min-h-0 min-w-0 border-r border-b text-left text-xs whitespace-pre aria-pressed:bg-primary-soft aria-pressed:inset-ring aria-pressed:inset-ring-primary"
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
            style={{ left: `calc(2.5rem + ${emuToPx(rect.x, 1)}px)`, top: `calc(1.5rem + ${emuToPx(rect.y, 1)}px)`,
              width: emuToPx(rect.cx, 1), height: emuToPx(rect.cy, 1), backgroundColor: s.fill && "#" + s.fill }}>{s.text}</span>;
        })}
        {bounds && <div className="pointer-events-none absolute [&_[role=button]]:pointer-events-auto"
          style={{ left: `calc(2.5rem + ${emuToPx(bounds.x - offset(grid.columnsEmu, area.c1), 1)}px)`,
            top: `calc(1.5rem + ${emuToPx(bounds.y - offset(grid.rowsEmu, area.r1 - 1), 1)}px)`, width: emuToPx(bounds.cx, 1) }}>
          <FigureArea panels={panels} callouts={callouts} assetUrl={assetUrl} />
        </div>}
      </div>
    </div>
  </article>;
}
