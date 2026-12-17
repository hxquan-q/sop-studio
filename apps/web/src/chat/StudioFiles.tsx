import { ArrowLeft, Download, FileSpreadsheet, FileText, TriangleAlert } from "lucide-react";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { artifactUrl, errorText, listArtifacts } from "../lib/api";
import { onWrites } from "../lib/chat";
import type { ArtifactKind } from "../model/ArtifactKind";
import type { StudioArtifact } from "../model/StudioArtifact";

const labels: Record<ArtifactKind, string> = {
  part: "零件", detail: "局部细节", assembly: "组合件", assemblyPart: "组合件与零件",
  assemblyPair: "组合件与组合件", prefab: "预制件", docx: "Word 草稿", xlsx: "Excel 草稿",
};

export type ImageSelection = { files: StudioArtifact[]; current: StudioArtifact };
export type OpenImage = (selection: ImageSelection) => void;

function isImage(file: StudioArtifact) {
  return file.kind !== "docx" && file.kind !== "xlsx";
}

function downloadName(file: StudioArtifact) {
  return `${file.title.replace(/[\\/:*?"<>|]/g, "_")}.${isImage(file) ? "png" : file.kind}`;
}

export function ArtifactList({ files, onOpen }: { files: StudioArtifact[]; onOpen?: OpenImage }) {
  const images = files.filter(isImage);
  return <div className="grid min-w-0 grid-cols-[repeat(auto-fit,minmax(min(100%,10rem),1fr))] gap-2">
    {files.map((file, index) => {
      const Icon = file.kind === "docx" ? FileText : FileSpreadsheet;
      const key = `${file.sha256}-${index}`;
      if (!isImage(file)) return (
        <a key={key} href={artifactUrl(file)} download={downloadName(file)}
          className="col-span-full flex min-w-0 items-center gap-2.5 rounded-lg border px-3 py-2 hover:bg-muted">
          <Icon className="size-5 shrink-0 text-muted-foreground" />
          <span className="min-w-0 flex-1 truncate text-sm">{file.title}<small className="block text-muted-foreground">{labels[file.kind]} · {Math.ceil(file.size / 1024)} KB</small></span>
          <Download aria-hidden className="size-4" />
        </a>
      );
      return <button key={key} type="button" className="min-w-0 overflow-hidden rounded-lg border text-left hover:border-foreground/50"
        onClick={() => onOpen?.({ files: images, current: file })}>
        <img loading="lazy" alt="" src={artifactUrl(file)} className="aspect-[4/3] w-full bg-white object-contain" />
        <span className="block truncate px-2 pt-1.5 text-[13px] font-medium" title={file.title}>{file.title}</span>
        <span className="flex items-center gap-1 px-2 pb-2 text-xs text-muted-foreground">{labels[file.kind]}
          {file.warnings.length > 0 && <span className="ml-auto inline-flex items-center gap-1 text-warning"><TriangleAlert className="size-3" />待核</span>}
        </span>
      </button>;
    })}
  </div>;
}

export function ProjectFiles({ projectId, onOpen }: { projectId: string; onOpen: OpenImage }) {
  const [files, setFiles] = useState<StudioArtifact[]>([]);
  const [error, setError] = useState("");
  useEffect(() => {
    let pending: AbortController | undefined;
    function refresh() {
      pending?.abort();
      const abort = new AbortController();
      pending = abort;
      listArtifacts(projectId, abort.signal).then((items) => {
        if (abort.signal.aborted) return;
        setError("");
        setFiles(items.filter((file) => file.projectId === projectId));
      }, (reason: unknown) => {
        if (!abort.signal.aborted) setError(errorText(reason));
      });
    }
    refresh();
    const unsubscribe = onWrites(refresh);
    return () => { unsubscribe(); pending?.abort(); };
  }, [projectId]);
  if (error) return <p role="alert" className="text-xs text-destructive">{error}</p>;
  if (!files.length) return null;
  return <section className="space-y-2 p-2"><h3 className="text-xs font-medium text-muted-foreground">对话产物</h3>
    <ArtifactList files={files} onOpen={onOpen} />
  </section>;
}

export function ImageCanvas({ selection, onOpen, onClose }: { selection: ImageSelection; onOpen: OpenImage; onClose: () => void }) {
  const { current, files } = selection;
  return <section aria-label="局部视图" className="flex h-full min-h-0 flex-col gap-3 overflow-y-auto p-3">
    <header className="flex items-center gap-2">
      <Button variant="ghost" size="icon-sm" aria-label="返回工作区" onClick={onClose}><ArrowLeft /></Button>
      <h3 className="min-w-0 flex-1 truncate text-sm font-medium">{current.title}</h3>
      <Button variant="outline" size="sm" asChild><a href={artifactUrl(current)} download={downloadName(current)}><Download />原图</a></Button>
    </header>
    <img className="min-h-44 w-full flex-1 rounded-md bg-white object-contain" src={artifactUrl(current)} alt={current.title} />
    {files.length > 1 && <div className="flex shrink-0 gap-2 overflow-x-auto pb-1">
      {files.map((file, index) => <button type="button" key={index} aria-pressed={file === current} aria-label={file.title}
        className="shrink-0 overflow-hidden rounded border-2 border-transparent aria-pressed:border-foreground"
        onClick={() => onOpen({ files, current: file })}>
        <img loading="lazy" className="h-14 w-20 object-contain" src={artifactUrl(file)} alt="" />
      </button>)}
    </div>}
    <div className="space-y-1.5 text-xs leading-relaxed text-muted-foreground wrap-anywhere">
      <p>{labels[current.kind]} · {current.sources.map((source) => source.reference).join("、")}</p>
      {current.warnings.map((warning, index) => <p className="text-warning" key={index}>{warning}</p>)}
    </div>
  </section>;
}
