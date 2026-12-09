import { Download, Image as ImageIcon } from "lucide-react";
import { useEffect, useRef, useState, type MouseEvent } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger,
} from "@/components/ui/dialog";
import { Spinner } from "@/components/ui/spinner";
import { projectFileUrl } from "../lib/api";
import type { PageWrite } from "../model/PageWrite";
import type { Workspace } from "./labels";

type Preview = { id: string; pageId: string; projectId: string; sheet: string; slot: number; image: string };

export function panelPreviews(ws: Workspace | undefined, conversationProject: string | undefined,
  turnId: string, writes: readonly PageWrite[]): Preview[] {
  if (!ws || ws.project.id !== ws.projectId || conversationProject !== ws.projectId) return [];
  const pages = new Map(ws.pages.map((page) => [page.id, page]));
  const seen = new Set<string>();
  const previews: Preview[] = [];
  for (const write of writes) {
    if (write.projectId !== ws.projectId || write.turnId !== turnId || write.target.kind !== "panel" ||
        (write.actor.kind !== "agent" && write.actor.kind !== "subAgent") || write.state.kind === "reverted" || !/^media\/[0-9a-f]{16}\.png$/.test(write.after)) continue;
    const page = pages.get(write.pageId);
    const target = write.target.id;
    const index = page?.panels.findIndex(({ id, image }) => id === target && image === write.after) ?? -1;
    if (!page || index < 0) continue;
    const key = JSON.stringify([page.id, target]);
    if (seen.has(key)) continue;
    seen.add(key);
    previews.push({ id: target, pageId: page.id, projectId: ws.projectId, sheet: page.sheetName, slot: index + 1, image: write.after });
  }
  return previews;
}

function PanelPreviewContent({ url, label, panelId }: { url: string; label: string; panelId: string }) {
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
            <img src={url} alt={label} onLoad={() => setLoaded(true)} onError={() => setFailed(true)}
              className={`col-start-1 row-start-1 max-h-[min(54dvh,36rem)] w-full object-contain ${loaded ? "" : "invisible"}`} />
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

export function PanelPreview({ entry }: { entry: Preview }) {
  const description = `${entry.sheet} · 图位 ${entry.slot} · ${entry.id}`;
  return (
    <Dialog>
      <DialogTrigger asChild>
        <Button variant="outline" size="xs" aria-label={`预览 ${description}`}><ImageIcon />预览图位 {entry.slot}</Button>
      </DialogTrigger>
      <DialogContent showCloseButton={false} className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>预览工序配图</DialogTitle>
          <DialogDescription className="wrap-anywhere">{description}</DialogDescription>
        </DialogHeader>
        <PanelPreviewContent url={projectFileUrl(entry.projectId, entry.image)} label={`${description} 的配图`} panelId={entry.id} />
      </DialogContent>
    </Dialog>
  );
}
