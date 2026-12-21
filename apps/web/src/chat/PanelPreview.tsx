import { Download, Image as ImageIcon } from "lucide-react";
import { useEffect, useRef, useState, type MouseEvent } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger,
} from "@/components/ui/dialog";
import { Spinner } from "@/components/ui/spinner";
import { projectFileUrl } from "../lib/api";
import { panelPosition, panelPositionLabel, type PanelPosition } from "../lib/labels";
import type { PageWrite } from "../model/PageWrite";
import type { Workspace } from "./labels";
import { CadPanelImage, previewCad, type PreviewCad } from "./CadPanelImage";

type PreviewLocation = PanelPosition & { id: string; pageId: string; projectId: string; sheet: string };
type Preview = PreviewLocation & { image: string; cad?: PreviewCad };
export type PanelArtifact =
  | { kind: "current"; entry: Preview }
  | { kind: "historical"; entry: PreviewLocation };

export function panelArtifacts(ws: Workspace | undefined, conversationProject: string | undefined,
  turnId: string, writes: readonly PageWrite[]): PanelArtifact[] {
  if (!ws || ws.project.id !== ws.projectId || conversationProject !== ws.projectId) return [];
  const pages = new Map(ws.pages.map((page) => [page.id, page]));
  const bySlot = new Map<string, PanelArtifact>();
  for (const write of writes) {
    if (write.projectId !== ws.projectId || write.turnId !== turnId || write.target.kind !== "panel" ||
        (write.actor.kind !== "agent" && write.actor.kind !== "subAgent") || write.state.kind === "reverted" || !/^media\/[0-9a-f]{16}\.png$/.test(write.after)) continue;
    const page = pages.get(write.pageId);
    const target = write.target.id;
    const index = page?.panels.findIndex(({ id }) => id === target) ?? -1;
    const current = page?.panels[index]?.image;
    if (!page || !current) continue;
    const key = JSON.stringify([page.id, target]);
    const entry = { id: target, pageId: page.id, projectId: ws.projectId, sheet: page.sheetName, ...(panelPosition(page.id, target) ?? { slot: index + 1 }) };
    if (current === write.after) bySlot.set(key, { kind: "current", entry: { ...entry, image: current, cad: previewCad(ws, write) } });
    // 同一轮先后写过多张时，仍使用当前匹配的图片。历史标记不携带可下载的旧路径。
    else if (!bySlot.has(key)) bySlot.set(key, { kind: "historical", entry });
  }
  return [...bySlot.values()];
}

export function panelPreviews(ws: Workspace | undefined, conversationProject: string | undefined,
  turnId: string, writes: readonly PageWrite[]): Preview[] {
  return panelArtifacts(ws, conversationProject, turnId, writes)
    .flatMap((artifact) => artifact.kind === "current" ? [artifact.entry] : []);
}

function PanelPreviewContent({ url, label, panelId, cad }: { url: string; label: string; panelId: string; cad?: PreviewCad }) {
  const [loaded, setLoaded] = useState(false);
  const [failed, setFailed] = useState(false);
  const filename = /^[a-z0-9_-]{1,64}$/i.test(panelId) ? panelId + ".png" : undefined;
  const [downloading, setDownloading] = useState(false);
  const [downloadFailed, setDownloadFailed] = useState(false);
  const active = useRef<AbortController | null>(null);
  useEffect(() => () => active.current?.abort(), []);

  async function download(event: MouseEvent<HTMLAnchorElement>) {
    if (event.button !== 0 || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    if (active.current) return;
    const request = new AbortController();
    active.current = request;
    setDownloading(true);
    setDownloadFailed(false);
    try {
      const response = await fetch(url, { signal: request.signal, cache: "no-store" });
      if (request.signal.aborted) return;
      const type = response.headers.get("content-type")?.split(";")[0]?.trim().toLowerCase();
      if (!response.ok || type !== "image/png") {
        setDownloadFailed(true);
        return;
      }
      const bytes = await response.blob();
      if (request.signal.aborted) return;
      if (!bytes.size) {
        setDownloadFailed(true);
        return;
      }
      const objectUrl = URL.createObjectURL(bytes);
      const anchor = document.createElement("a");
      anchor.href = objectUrl;
      anchor.download = filename ?? url.slice(url.lastIndexOf("/") + 1);
      anchor.hidden = true;
      document.body.appendChild(anchor);
      try {
        anchor.click();
      } finally {
        anchor.remove();
        // Let the browser take ownership before revoking the temporary URL.
        window.setTimeout(() => URL.revokeObjectURL(objectUrl), 1000);
      }
    } catch {
      if (!request.signal.aborted) setDownloadFailed(true);
    } finally {
      active.current = null;
      if (!request.signal.aborted) setDownloading(false);
    }
  }

  return (
    <>
      <div className="grid min-h-28 place-items-center overflow-hidden rounded-lg border bg-muted/30">
        {failed ? <p role="status" className="px-3 py-5 text-xs text-muted-foreground">图片暂不可用</p> : (
          <>
            {!loaded && <Spinner aria-label="读取工序配图" className="col-start-1 row-start-1" />}
            <CadPanelImage key={url} src={url} alt={label} cad={cad} onLoad={() => setLoaded(true)} onError={() => setFailed(true)} />
          </>
        )}
      </div>
      {downloadFailed && <p role="alert" className="text-xs text-destructive">图片下载失败</p>}
      <DialogFooter>
        <DialogClose asChild><Button variant="outline" size="sm">返回对话</Button></DialogClose>
        {loaded && !failed && (
          <Button size="sm" asChild className="aria-disabled:opacity-50">
            <a href={url} download={filename ?? true} aria-disabled={downloading} onClick={download}>
              {downloading ? <Spinner aria-hidden="true" /> : <Download />}
              {downloading ? "正在下载 PNG" : downloadFailed ? "重试下载 PNG" : "下载 PNG"}
            </a>
          </Button>
        )}
      </DialogFooter>
    </>
  );
}

export function PanelPreview({ entry, project, operation }: { entry: Preview; project?: string; operation?: string }) {
  const context = [project, operation, entry.sheet].filter(Boolean);
  const position = panelPositionLabel(entry);
  const action = "预览当前" + position;
  const title = [action, ...context, entry.id].join(" · ");
  const description = [...context, position, entry.id].join(" · ");
  return (
    <Dialog>
      <DialogTrigger asChild>
        <Button variant="outline" size="xs" aria-label={title}><ImageIcon />{action}</Button>
      </DialogTrigger>
      <DialogContent showCloseButton={false} className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>预览工序配图</DialogTitle>
          <DialogDescription className="wrap-anywhere">当前配图 · {description}</DialogDescription>
        </DialogHeader>
        <PanelPreviewContent url={projectFileUrl(entry.projectId, entry.image)} label={`${description} 的配图`} panelId={entry.id} cad={entry.cad} />
      </DialogContent>
    </Dialog>
  );
}
