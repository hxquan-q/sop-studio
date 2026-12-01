import type { CalloutPlacementDto } from "../lib/api";
import { BACKDROP_SIZE_PX, boxAttachPoint, clampRect } from "../lib/callout";

interface StationViewCalloutsProps {
  src: string;
  alt: string;
  callouts: CalloutPlacementDto[];
}

export function StationViewCallouts({ src, alt, callouts }: StationViewCalloutsProps) {
  const [width, height] = BACKDROP_SIZE_PX;
  return (
    <div className="agent-station-image">
      <img src={src} alt={alt} />
      <svg
        className="agent-station-callouts"
        viewBox={`0 0 ${width} ${height}`}
        preserveAspectRatio="none"
        role="img"
        aria-label="工位标注"
      >
        {callouts.filter((callout) => callout.visible).map((callout) => {
          const box = clampRect(callout.box_rect_px);
          const [attachX, attachY] = boxAttachPoint(callout.anchor_px, box);
          return (
            <g key={callout.id}>
              <line
                x1={callout.anchor_px[0]}
                y1={callout.anchor_px[1]}
                x2={attachX}
                y2={attachY}
                stroke="#1d1d1f"
                strokeWidth="1"
              />
              <rect
                x={box[0]}
                y={box[1]}
                width={box[2] - box[0]}
                height={box[3] - box[1]}
                rx="4"
                fill="#ffffff"
                stroke="#1d1d1f"
                strokeWidth="1"
              />
              <text
                x={box[0] + 8}
                y={(box[1] + box[3]) / 2}
                dominantBaseline="middle"
                fontFamily="-apple-system, 'SF Pro Text', 'PingFang SC', 'Microsoft YaHei', sans-serif"
                fontSize="13"
                fill="#1d1d1f"
              >
                {callout.label}
              </text>
              <circle
                cx={callout.anchor_px[0]}
                cy={callout.anchor_px[1]}
                r="4.5"
                fill="#ffffff"
                stroke="#d93025"
                strokeWidth="1.5"
              />
              {callout.member_anchors_px?.map(([x, y], index) => (
                <circle
                  key={`${callout.id}-member-${index}`}
                  data-member-anchor="true"
                  cx={x}
                  cy={y}
                  r="2.5"
                  fill="none"
                  stroke="#d93025"
                  strokeWidth="1"
                />
              ))}
            </g>
          );
        })}
      </svg>
    </div>
  );
}
