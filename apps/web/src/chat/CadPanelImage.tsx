import { LocateFixed } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { toPercent } from "../lib/emu";
import type { PageWrite } from "../model/PageWrite";
import type { Workspace } from "./labels";

// 图位可以留空或分格，不能把已有面板的排列顺序当作版式图位。
export function panelPosition(pageId: string, id: string) {
  const prefix = `Panel_${pageId}_`;
  if (!id.startsWith(prefix)) return;
  const match = /^(0|[1-9]\d{0,5})(?:_([0-3])of([2-4]))?$/.exec(id.slice(prefix.length));
  if (!match) return;
  const slot = Number(match[1]) + 1;
  if (!match[2]) return { slot };
  const index = Number(match[2]), count = Number(match[3]);
  if (index < count) return { slot, cell: `第 ${index + 1}/${count} 格` };
}

export function previewCad(ws: Workspace, write: PageWrite) {
  const target = write.target;
  if (target.kind !== "panel" || write.projectId !== ws.projectId || write.state.kind === "reverted") return;
  const page = ws.pages.find((p) => p.id === write.pageId);
  const panel = page?.panels.find((p) => p.id === target.id && p.image === write.after);
  if (!page || !panel || panel.rect.cx <= 0 || panel.rect.cy <= 0) return;
  const view = ws.project.views.find((v) => v.id === panel.viewId);
  if (view?.source.kind !== "cad") return;
  const { recipe } = view.source;
  const recorded = new Set(write.sources.filter((s) => s.kind === "cad").map((s) => s.reference));
  const verified = new Set(recipe.verified.filter((s) => s.kind === "cad").map((s) => s.reference));
  const tips = page.callouts.filter((c) => c.panelId === panel.id && c.anchorId);
  // 使用该图在纸面上已保存的标注尖端，不靠零件名、图像像素或实例顺序猜位置。
  const marks = recipe.selectors.flatMap(({ role, occurrencePath: path }) => {
    if (role !== "focus" || !recorded.has(path) || !verified.has(path)) return [];
    const [anchor, duplicate] = view.anchors.filter((a) => a.occurrencePath === path);
    if (!anchor || duplicate) return [];
    const [callout, ambiguous] = tips.filter((c) => c.anchorId === anchor.id);
    if (!callout || ambiguous) return [];
    const { left, top } = toPercent({ ...callout.tip, cx: 0, cy: 0 }, panel.rect);
    if (!(left > 0 && left < 100 && top > 0 && top < 100)) return [];
    return [{ path, label: callout.text, id: anchor.id, left, top }];
  });
  if (marks.length) return { marks, resolution: recipe.resolution };
}

export type PreviewCad = ReturnType<typeof previewCad>;

export function CadPanelImage({ src, alt, cad, onLoad, onError }: {
  src: string; alt: string; cad?: PreviewCad; onLoad: () => void; onError: () => void;
}) {
  const [size, setSize] = useState<[number, number]>();
  const [located, setLocated] = useState<string>();
  const marks = cad && size && size[0] === cad.resolution[0] && size[1] === cad.resolution[1] ? cad.marks : [];
  const active = marks.find((mark) => mark.id === located);
  return (
    <figure className="col-start-1 row-start-1 grid w-full min-w-0 justify-items-center">
      <div className="relative w-fit max-w-full">
        <img src={src} alt={alt} hidden={!size} className="max-h-[min(54dvh,34rem)] w-auto max-w-full"
          onLoad={({ currentTarget }) => { setSize([currentTarget.naturalWidth, currentTarget.naturalHeight]); onLoad(); }}
          onError={onError} />
        {active && <span role="img" aria-label={`STEP 实例 ${active.path} 的标注位置`}
          className="pointer-events-none absolute size-5 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-primary shadow-md ring-2 ring-background"
          style={{ left: `${active.left}%`, top: `${active.top}%` }} />}
      </div>
      {marks.length > 0 && <figcaption className="flex max-h-28 min-w-0 w-full flex-wrap gap-1.5 overflow-y-auto border-t bg-background p-2">
        {marks.map((mark) => (
          <Button key={mark.id} type="button" size="sm" variant="outline"
            className="h-auto min-h-9 min-w-0 max-w-full justify-start py-1.5 whitespace-normal aria-pressed:border-primary aria-pressed:bg-primary-soft aria-pressed:text-primary"
            aria-label={`定位 STEP 实例 ${mark.path} · ${mark.label}`} aria-pressed={mark === active}
            onClick={() => setLocated(mark === active ? undefined : mark.id)}>
            <LocateFixed aria-hidden="true" />
            <span className="min-w-0 text-left wrap-anywhere">STEP 实例 <code>{mark.path}</code> · {mark.label}</span>
          </Button>
        ))}
      </figcaption>}
    </figure>
  );
}
