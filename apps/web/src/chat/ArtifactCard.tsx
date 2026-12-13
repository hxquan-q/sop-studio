import { ArrowUpRight, ChevronDown, Download, FileImage, FileSpreadsheet } from "lucide-react";
import { useState, type ComponentProps, type ReactNode } from "react";
import {
  Attachment, AttachmentActions, AttachmentContent, AttachmentDescription, AttachmentMedia, AttachmentTitle,
} from "@/components/ui/attachment";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { WorkbenchStatus, type WorkbenchTone } from "@/components/workbench";
import { cn } from "@/lib/utils";
import { projectFileUrl, revisionUrl } from "../lib/api";
import { projectRouteHref, selectedProjectId, type Route } from "../lib/route";
import { formatBytes, formatDateTime } from "../lib/labels";
import type { Revision } from "../model/Revision";
import { ArtifactPreview } from "./ArtifactPreview";
import type { Workspace } from "./labels";
import type { ChatArtifact } from "./replay";

/** 事件是留档，不是当前状态。只有仍能在此项目对上的产物才提供打开入口。 */
export function describeArtifact(artifact: ChatArtifact, ws: Workspace) {
  if (ws.project.id !== ws.projectId) return null;
  let revisionEvidence: Revision | undefined;
  let title: string, detail: string, action: string | undefined, target: Route | undefined, preview: string | undefined, download: string | undefined;
  if (artifact.kind === "panel") {
    const { write } = artifact;
    if (write.projectId !== ws.projectId || write.target.kind !== "panel" || !/^media\/[a-f0-9]{16}\.png$/.test(write.after)) return null;
    const id = write.target.id;
    const page = ws.pages.find((p) => p.id === write.pageId);
    const op = ws.project.route.find((o) => page && o.id === page.operationId);
    const panel = page?.panels.find((p) => p.id === id && p.image === write.after);
    const prefix = `Panel_${write.pageId}_`;
    const place = /^(0|[1-9]\d{0,5})(?:_(\d)of(\d))?$/.exec(id.startsWith(prefix) ? id.slice(prefix.length) : "");
    const cell = place?.[2] === undefined ? "" : ` · 第 ${Number(place[2]) + 1}/${place[3]} 格`;
    const position = place ? `图位 ${Number(place[1]) + 1}${cell}` : id;
    title = `工序配图 · ${position}`;
    if (write.state.kind === "reverted") detail = "这次配图已撤回";
    else if (page && op && panel) {
      preview = projectFileUrl(ws.projectId, panel.image);
      target = { page: "operation", operationId: op.id, pageId: page.id,
        panelFocus: { projectId: ws.projectId, id: panel.id, image: panel.image } };
      detail = `${op.code} ${op.name} · ${page.sheetName}`;
      action = `定位图位 · ${detail} · ${position} · ${ws.project.name}`;
    } else detail = "当前项目中未匹配到此版本的配图";
  } else {
    const { projectId, revision, sha256 } = artifact.workbook;
    if (projectId !== ws.projectId || !Number.isSafeInteger(revision) || revision < 1 || !/^[a-f0-9]{64}$/.test(sha256)) return null;
    const match = ws.revisions?.find((r) => r.number === revision && r.file.sha256 === sha256);
    title = `SOP 工作簿 · R${revision}`;
    detail = match ? `XLSX · ${formatBytes(match.file.size)}` : "当前项目中未匹配到此修订的文件摘要";
    if (match) {
      target = { page: "review", revision };
      action = `查看修订 R${revision} · ${ws.project.name}`;
      download = revisionUrl(projectId, revision);
      revisionEvidence = match;
    }
  }
  return { title, detail, action, target, preview, download, revisionEvidence };
}

export type WorkbookLanding = { origin: HTMLAnchorElement; sha256: string };
export type ArtifactNavigation = (route: Route, projectId: string, workbook?: WorkbookLanding) => void;

export function ArtifactLink({ projectId, route, label, onNavigate, children, workbookSha256, size = "xs", variant = "ghost" }: {
  projectId: string; route: Route; label: string; onNavigate: ArtifactNavigation; children: ReactNode; workbookSha256?: string;
} & Pick<ComponentProps<typeof Button>, "size" | "variant">) {
  return <Button asChild size={size} variant={variant}>
    <a href={projectRouteHref(projectId, route)} aria-label={label} onClick={(event) => {
      if ((selectedProjectId() ?? projectId) !== projectId) { event.preventDefault(); return; }
      if (event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      onNavigate(route, projectId, workbookSha256 ? { origin: event.currentTarget, sha256: workbookSha256 } : undefined);
    }}>
      {children}<ArrowUpRight data-icon="inline-end" />
    </a>
  </Button>;
}

function cardStatus(artifact: ChatArtifact, matched: boolean, thumbnailFailed: boolean): {
  label: string; tone: WorkbenchTone;
} {
  if (artifact.kind === "panel" && artifact.write.state.kind === "reverted") return { label: "已撤回", tone: "neutral" };
  if (!matched) return { label: "未核验", tone: "neutral" };
  if (thumbnailFailed) return { label: "缩略图读取失败", tone: "danger" };
  if (artifact.kind === "workbook") return { label: "已归档", tone: "success" };
  return artifact.write.state.kind === "draft" ? { label: "图位草稿", tone: "warning" }
    : { label: "图位已确认", tone: "success" };
}

export function ArtifactCard({ artifact, ws, onNavigate, primaryDownload = false }: {
  artifact: ChatArtifact; ws: Workspace; onNavigate: ArtifactNavigation; primaryDownload?: boolean;
}) {
  const [failedSource, setFailedSource] = useState<string>();
  const item = describeArtifact(artifact, ws);
  if (!item) return null;
  const { title, detail, action, target, preview, download, revisionEvidence } = item;
  const location = `${detail} · ${ws.project.name}`;
  const thumbnailFailed = Boolean(preview && preview === failedSource);
  const status = cardStatus(artifact, Boolean(target), thumbnailFailed);
  const locate = target && action && (
    <ArtifactLink projectId={ws.projectId} route={target} label={action} size={primaryDownload ? "sm" : "xs"} variant={preview ? "ghost" : "outline"}
      workbookSha256={revisionEvidence?.file.sha256} onNavigate={onNavigate}>
      {revisionEvidence ? `查看修订 R${revisionEvidence.number}` : "定位图位"}
    </ArtifactLink>
  );

  return (
    <Attachment size="sm" state={thumbnailFailed ? "error" : "done"} role="group" aria-label={title}
      className={cn("@container/artifact block w-full min-w-0 rounded-lg p-0!",
        primaryDownload && "border-primary/35 bg-primary-soft/40")}>
      <div className={cn("grid min-w-0 grid-cols-[auto_minmax(0,1fr)] items-start gap-x-2.5 gap-y-2 p-2.5 @min-[29rem]/artifact:grid-cols-[auto_minmax(0,1fr)_auto] @min-[29rem]/artifact:items-center",
          primaryDownload && "gap-3 p-3 @min-[29rem]/artifact:p-4")}>
        <AttachmentMedia variant={preview && !thumbnailFailed ? "image" : "icon"}
          className={cn("size-11! self-start rounded-md border border-border/80 bg-muted/45",
            primaryDownload && "self-center rounded-lg border-primary/20 bg-background text-primary [&_svg]:size-6!")}>
          {preview && !thumbnailFailed
            ? <img key={preview} src={preview} alt="" loading="lazy" className="size-full object-contain!" onError={() => setFailedSource(preview)} />
            : artifact.kind === "panel" ? <FileImage aria-hidden="true" /> : <FileSpreadsheet aria-hidden="true" />}
        </AttachmentMedia>
        <AttachmentContent className="min-w-0 px-0! py-0!">
          <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
            <AttachmentTitle className={cn("text-xs/5 font-semibold whitespace-normal wrap-anywhere", primaryDownload && "text-base/6")}>{title}</AttachmentTitle>
            <WorkbenchStatus tone={status.tone}>{status.label}</WorkbenchStatus>
          </div>
          <AttachmentDescription className="whitespace-normal wrap-anywhere">{detail}</AttachmentDescription>
          {revisionEvidence && !primaryDownload && <AttachmentDescription className="whitespace-normal">对话内不可预览 · 可下载或查看修订</AttachmentDescription>}
          {!target && <AttachmentDescription className="whitespace-normal">
            {artifact.kind === "panel" ? "在工序页核对当前图位" : "在生成与复审页核对已归档修订"}
          </AttachmentDescription>}
        </AttachmentContent>
        {target && action && <AttachmentActions className="col-span-full min-w-0 flex-wrap gap-1.5 @min-[29rem]/artifact:col-span-1 @min-[29rem]/artifact:col-start-3 @min-[29rem]/artifact:row-start-1 @min-[29rem]/artifact:justify-end">
          {preview && <ArtifactPreview key={preview} title={title} location={location} fileUrl={preview}
            draft={artifact.kind === "panel" && artifact.write.state.kind === "draft"}
            locate={(close) => (
              <ArtifactLink projectId={ws.projectId} route={target} label={`在工序定位图位 · ${title} · ${location}`} size="sm" variant="default"
                onNavigate={(route, id) => { close(); onNavigate(route, id); }}>在工序定位图位</ArtifactLink>
            )} />}
          {!primaryDownload && locate}
          {download && revisionEvidence && <Button asChild size={primaryDownload ? "sm" : "xs"} variant={primaryDownload ? "default" : "ghost"}>
            <a href={download} aria-label={`下载 XLSX · R${revisionEvidence.number} · ${ws.project.name}`}>
              <Download data-icon="inline-start" />下载 XLSX
            </a>
          </Button>}
          {primaryDownload && locate}
        </AttachmentActions>}
      </div>
      {revisionEvidence && <WorkbookEvidence revision={revisionEvidence} />}
    </Attachment>
  );
}

function WorkbookEvidence({ revision }: { revision: Revision }) {
  const origin = revision.origin.kind === "excelReturn" ? `Excel 回传 · ${revision.origin.fileName}`
    : revision.origin.kind === "regenerated" ? "Studio 重新生成" : "Studio 生成";
  return (
    <Collapsible className="group/evidence min-w-0 rounded-b-[inherit] border-t border-border/75 bg-background/60 px-2.5 py-1">
      <CollapsibleTrigger asChild>
        <Button type="button" size="xs" variant="ghost">
          归档凭证<ChevronDown data-icon="inline-end" className="group-data-[state=open]/evidence:rotate-180" />
        </Button>
      </CollapsibleTrigger>
      <CollapsibleContent>
        <dl className="grid min-w-0 grid-cols-[auto_minmax(0,1fr)] gap-x-2 gap-y-1 px-2 py-1.5 text-xs">
          <dt className="text-muted-foreground">来源</dt><dd className="min-w-0 wrap-anywhere">{origin}</dd>
          <dt className="text-muted-foreground">归档时间</dt><dd>{formatDateTime(revision.createdAt)}</dd>
          <dt className="text-muted-foreground">SHA-256</dt><dd><code className="min-w-0 wrap-anywhere">{revision.file.sha256}</code></dd>
        </dl>
      </CollapsibleContent>
    </Collapsible>
  );
}
