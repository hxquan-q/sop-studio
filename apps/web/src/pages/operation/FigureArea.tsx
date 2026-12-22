import type { CSSProperties } from "react";
import { Badge } from "@/components/ui/badge";
import type { Callout } from "../../model/Callout";
import type { Panel } from "../../model/Panel";
import type { Rect } from "../../model/Rect";
import { figureBounds, leaderStart, toPercent } from "../../lib/emu";
import { fixtureUrl } from "../../data/fixtures";
import { cellFor } from "./drafts";
import { Changed, Pick, usePreview } from "./preview";

/** 表格里标注文字约 9pt（114300 EMU），按图区宽度换算成 cqw；cqw 要在图区的子元素上解析，所以经自定义属性传下去。 */
const CALLOUT_FONT_EMU = 114300;

function boxStyle(rect: Rect, bounds: Rect) {
  const box = toPercent(rect, bounds);
  return { left: `${box.left}%`, top: `${box.top}%`, width: `${box.width}%`, height: `${box.height}%` };
}

export function FigureArea({ panels, callouts, assetUrl = fixtureUrl, bounds = figureBounds(panels, callouts) }: {
  panels: Panel[]; callouts: Callout[]; assetUrl?: (path: string) => string; bounds?: Rect | null;
}) {
  const { selected, drafts } = usePreview();
  if (!bounds) {
    return (
      <div className="grid place-items-center rounded-xs border border-dashed border-input bg-muted/30 px-4 py-10 text-xs text-muted-foreground">
        无图
      </div>
    );
  }
  const dot = bounds.cx / 260;
  const isSelected = (id: string) => selected?.kind === "callout" && selected.id === id;
  return (
    <div
      className="@container relative w-full"
      style={
        {
          aspectRatio: `${bounds.cx} / ${bounds.cy}`,
          "--callout-font": `${(CALLOUT_FONT_EMU / bounds.cx) * 100}cqw`,
        } as CSSProperties
      }
    >
      {panels.map((panel) => {
        const target = { kind: "panel", id: panel.id } as const;
        // 之后又出过图时，旧草稿挂的图已不在位上。
        const draft = cellFor(drafts, target)?.after === panel.image;
        return <Pick key={panel.id} target={target} look="panel" style={boxStyle(panel.rect, bounds)}
          label={draft ? `草稿图 · ${panel.id}` : panel.id}>
          <img src={assetUrl(panel.image)} alt="" draggable={false} className="pointer-events-none block size-full object-fill select-none" />
          {draft && <Badge variant="outline" className="pointer-events-none absolute top-1 left-1 z-2 bg-review-soft text-review">草稿</Badge>}
        </Pick>;
      })}
      {callouts.map((callout) => (
        <Pick key={callout.id} target={{ kind: "callout", id: callout.id }} look="callout" style={boxStyle(callout.rect, bounds)}>
          <Changed target={{ kind: "callout", id: callout.id }}>{callout.text}</Changed>
        </Pick>
      ))}
      <svg
        className="pointer-events-none absolute inset-0 z-2 size-full overflow-visible"
        viewBox={`${bounds.x} ${bounds.y} ${bounds.cx} ${bounds.cy}`}
        preserveAspectRatio="none"
        aria-hidden="true"
      >
        {callouts.map((callout) => {
          const start = leaderStart(callout.rect, callout.tip);
          const active = isSelected(callout.id);
          return (
            <g key={callout.id}>
              <line x1={start.x} y1={start.y} x2={callout.tip.x} y2={callout.tip.y} vectorEffect="non-scaling-stroke"
                className={active ? "stroke-primary stroke-2" : "stroke-foreground stroke-[1.25]"} />
              <circle cx={callout.tip.x} cy={callout.tip.y} r={dot} className={active ? "fill-primary" : "fill-foreground"} />
            </g>
          );
        })}
      </svg>
    </div>
  );
}
