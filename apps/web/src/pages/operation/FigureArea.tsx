import type { CSSProperties } from "react";
import type { Callout } from "../../model/Callout";
import type { Panel } from "../../model/Panel";
import type { Rect } from "../../model/Rect";
import { figureBounds, leaderStart, toPercent } from "../../lib/emu";
import { fixtureUrl } from "../../data/fixtures";
import { Changed, Pick, usePreview } from "./preview";

/** 表格里标注文字约 9pt（114300 EMU），按图区宽度换算成 cqw；cqw 要在 .figure 的子元素上解析，所以经自定义属性传下去。 */
const CALLOUT_FONT_EMU = 114300;

function boxStyle(rect: Rect, bounds: Rect) {
  const box = toPercent(rect, bounds);
  return { left: `${box.left}%`, top: `${box.top}%`, width: `${box.width}%`, height: `${box.height}%` };
}

export function FigureArea({ panels, callouts, assetUrl = fixtureUrl }: { panels: Panel[]; callouts: Callout[]; assetUrl?: (path: string) => string }) {
  const { selected } = usePreview();
  const bounds = figureBounds(panels, callouts);
  if (!bounds) return <div className="figure-empty">无图</div>;
  const dot = bounds.cx / 260;
  const isSelected = (id: string) => selected?.kind === "callout" && selected.id === id;
  return (
    <div
      className="figure"
      style={
        {
          aspectRatio: `${bounds.cx} / ${bounds.cy}`,
          "--callout-font": `${(CALLOUT_FONT_EMU / bounds.cx) * 100}cqw`,
        } as CSSProperties
      }
    >
      {panels.map((panel) => (
        <Pick key={panel.id} target={{ kind: "panel", id: panel.id }} className="figure-panel" style={boxStyle(panel.rect, bounds)} label={panel.id}>
          <img src={assetUrl(panel.image)} alt="" draggable={false} />
        </Pick>
      ))}
      {callouts.map((callout) => (
        <Pick
          key={callout.id}
          target={{ kind: "callout", id: callout.id }}
          className="figure-callout"
          style={boxStyle(callout.rect, bounds)}
        >
          <Changed target={{ kind: "callout", id: callout.id }}>{callout.text}</Changed>
        </Pick>
      ))}
      <svg
        className="figure-leaders"
        viewBox={`${bounds.x} ${bounds.y} ${bounds.cx} ${bounds.cy}`}
        preserveAspectRatio="none"
        aria-hidden="true"
      >
        {callouts.map((callout) => {
          const start = leaderStart(callout.rect, callout.tip);
          return (
            <g key={callout.id} className={isSelected(callout.id) ? "is-selected" : undefined}>
              <line x1={start.x} y1={start.y} x2={callout.tip.x} y2={callout.tip.y} vectorEffect="non-scaling-stroke" />
              <circle cx={callout.tip.x} cy={callout.tip.y} r={dot} />
            </g>
          );
        })}
      </svg>
    </div>
  );
}
