import { ArrowUpRight, Download, FileImage, FileSpreadsheet } from "lucide-react";
import type { ComponentProps, ReactNode } from "react";
import {
  Attachment, AttachmentActions, AttachmentContent, AttachmentDescription, AttachmentMedia, AttachmentTitle,
} from "@/components/ui/attachment";
import { Button } from "@/components/ui/button";
import { WorkbenchStatus } from "@/components/workbench";
import { projectFileUrl, revisionUrl } from "../lib/api";
import { projectRouteHref, selectedProjectId, type Route } from "../lib/route";
import { formatBytes } from "../lib/labels";
import type { Workspace } from "./labels";
import type { ChatArtifact } from "./replay";

/** 事件是留档，不是当前状态。只有仍能在此项目对上的产物才提供打开入口。 */
export function describeArtifact(artifact: ChatArtifact, ws: Workspace) {
  if (ws.project.id !== ws.projectId) return null;
  let title: string, detail: string, action: string | undefined, target: Route | undefined, preview: string | undefined, download: string | undefined;
  if (artifact.kind === "panel") {
    const { write } = artifact;
    if (write.projectId !== ws.projectId || write.target.kind !== "panel" || !/^media\/[a-f0-9]{16}\.png$/.test(write.after)) return null;
    const id = write.target.id;
    const page = ws.pages.find((p) => p.id === write.pageId);
    const op = ws.project.route.find((o) => page && o.id === page.operationId);
    const panel = page?.panels.find((p) => p.id === id && p.image === write.after);
    const prefix = `Panel_${write.pageId}_`;
    const slot = id.startsWith(prefix) ? id.slice(prefix.length) : "";
    const position = /^(0|[1-9]\d{0,5})$/.test(slot) ? `图位 ${Number(slot) + 1}` : id;
    title = `工序配图 · ${position}`;
    if (write.state.kind === "reverted") detail = "这次配图已撤回";
    else if (page && op && panel) {
      preview = projectFileUrl(ws.projectId, panel.image);
      target = { page: "operation", operationId: op.id, pageId: page.id,
        panelFocus: { projectId: ws.projectId, id: panel.id, image: panel.image } };
      detail = `${op.code} ${op.name} · ${page.sheetName}`;
      action = `查看配图：${detail} · ${position}`;
    } else detail = "当前项目中未匹配到此版本的配图";
  } else {
    const { projectId, revision, sha256 } = artifact.workbook;
    if (projectId !== ws.projectId || !Number.isSafeInteger(revision) || revision < 1 || !/^[a-f0-9]{64}$/.test(sha256)) return null;
    const match = ws.revisions?.find((r) => r.number === revision && r.file.sha256 === sha256);
    title = `SOP 工作簿 · R${revision}`;
    detail = match ? `XLSX · ${formatBytes(match.file.size)}` : "当前项目中未匹配到此修订的文件摘要";
    if (match) {
      target = { page: "review", revision };
      action = `查看工作簿修订 R${revision}`;
      download = revisionUrl(projectId, revision);
    }
  }
  return { title, detail, action, target, preview, download };
}

export type ArtifactNavigation = (route: Route, projectId: string) => void;

export function ArtifactLink({ projectId, route, label, onNavigate, children, size = "xs", variant = "ghost" }: {
  projectId: string; route: Route; label: string; onNavigate: ArtifactNavigation; children: ReactNode;
} & Pick<ComponentProps<typeof Button>, "size" | "variant">) {
  return <Button asChild size={size} variant={variant}>
    <a href={projectRouteHref(projectId, route)} aria-label={label} onClick={(event) => {
      if ((selectedProjectId() ?? projectId) !== projectId) { event.preventDefault(); return; }
      if (event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      onNavigate(route, projectId);
    }}>
      {children}<ArrowUpRight data-icon="inline-end" />
    </a>
  </Button>;
}

export function ArtifactCard({ artifact, ws, onNavigate }: {
  artifact: ChatArtifact; ws: Workspace; onNavigate: ArtifactNavigation;
}) {
  const item = describeArtifact(artifact, ws);
  if (!item) return null;
  const { title, detail, action, target, preview, download } = item;
  const route = target;
  return <Attachment className="w-full gap-2 px-2 py-2" role="group" aria-label={title}>
    <AttachmentMedia variant={preview ? "image" : "icon"}>
      {preview ? <img src={preview} alt="" loading="lazy" /> : artifact.kind === "panel" ? <FileImage /> : <FileSpreadsheet />}
    </AttachmentMedia>
    <AttachmentContent className="min-w-[8rem] px-0! py-0!">
      <AttachmentTitle className="whitespace-normal wrap-anywhere">{title}</AttachmentTitle>
      <AttachmentDescription className="whitespace-normal wrap-anywhere">{detail}</AttachmentDescription>
      {route && artifact.kind === "panel" && artifact.write.state.kind === "draft" && <WorkbenchStatus tone="warning" className="mt-1">图位草稿</WorkbenchStatus>}
    </AttachmentContent>
    {route && action && <AttachmentActions className="ml-auto min-w-0 flex-wrap gap-1">
      <ArtifactLink projectId={ws.projectId} route={route} label={action} onNavigate={onNavigate}>
        {artifact.kind === "workbook" ? "查看修订" : "查看配图"}
      </ArtifactLink>
      {download && <Button asChild size="xs" variant="outline">
        <a href={download}><Download data-icon="inline-start" />下载 XLSX</a>
      </Button>}
    </AttachmentActions>}
  </Attachment>;
}
