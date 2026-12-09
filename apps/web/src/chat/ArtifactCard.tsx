import { ArrowUpRight, ChevronDown, Download, FileImage, FileSpreadsheet } from "lucide-react";
import { useState } from "react";
import {
  Attachment, AttachmentActions, AttachmentContent, AttachmentDescription, AttachmentMedia, AttachmentTitle,
} from "@/components/ui/attachment";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { WorkbenchStatus } from "@/components/workbench";
import { projectFileUrl, revisionUrl } from "../lib/api";
import type { Route } from "../lib/route";
import { formatBytes, formatDateTime } from "../lib/labels";
import type { Revision } from "../model/Revision";
import { ArtifactPreview } from "./ArtifactPreview";
import type { Workspace } from "./labels";
import type { ChatArtifact } from "./replay";

/** 事件是留档，不是当前状态。只有仍能在此项目对上的产物才提供打开入口。 */
export function describeArtifact(artifact: ChatArtifact, ws: Workspace) {
  if (ws.project.id !== ws.projectId) return null;
  let evidence: Revision | undefined;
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
      evidence = match;
    }
  }
  return { title, detail, action, target, preview, download, evidence };
}

export function ArtifactCard({ artifact, ws, onNavigate }: {
  artifact: ChatArtifact; ws: Workspace; onNavigate: (route: Route) => void;
}) {
  const item = describeArtifact(artifact, ws);
  if (!item) return null;
  const { title, detail, action, target, preview, download, evidence } = item;
  const route = target;
  return <Attachment className="w-full gap-2 px-2 py-2" role="group" aria-label={title}>
    {preview ? <ArtifactThumbnail key={preview} source={preview} />
      : <AttachmentMedia>{artifact.kind === "panel" ? <FileImage /> : <FileSpreadsheet />}</AttachmentMedia>}
    <AttachmentContent className="min-w-0 basis-[8rem] px-0! py-0!">
      <AttachmentTitle className="whitespace-normal wrap-anywhere">{title}</AttachmentTitle>
      <AttachmentDescription className="whitespace-normal wrap-anywhere">{detail}</AttachmentDescription>
      {evidence && <AttachmentDescription className="whitespace-normal">对话内不可预览 · 可下载或查看修订</AttachmentDescription>}
      {!route && <AttachmentDescription className="whitespace-normal">
        {artifact.kind === "panel" ? "在工序页核对当前图位" : "在生成与复审页核对已归档修订"}
      </AttachmentDescription>}
      {route && artifact.kind === "panel" && artifact.write.state.kind === "draft" && <WorkbenchStatus tone="warning" className="mt-1">图位草稿</WorkbenchStatus>}
    </AttachmentContent>
    {route && action && <AttachmentActions className="ml-auto min-w-0 flex-wrap gap-1">
      {preview && <ArtifactPreview key={preview} title={title} location={detail} fileUrl={preview} draft={artifact.kind === "panel" && artifact.write.state.kind === "draft"} navigate={() => onNavigate(route)} />}
      <Button type="button" size="xs" variant="ghost" aria-label={action} onClick={() => onNavigate(route)}>
        {artifact.kind === "workbook" ? "查看修订" : "查看配图"}<ArrowUpRight data-icon="inline-end" />
      </Button>
      {download && <Button asChild size="xs" variant="outline">
        <a href={download}><Download data-icon="inline-start" />下载 XLSX</a>
      </Button>}
    </AttachmentActions>}
    {evidence && <WorkbookEvidence revision={evidence} />}
  </Attachment>;
}


function ArtifactThumbnail({ source }: { source: string }) {
  const [failed, setFailed] = useState(false);
  return <AttachmentMedia variant={failed ? "icon" : "image"}>
    {failed ? <FileImage aria-hidden="true" /> : <img src={source} alt="" loading="lazy" onError={() => setFailed(true)} />}
  </AttachmentMedia>;
}

function WorkbookEvidence({ revision }: { revision: Revision }) {
  const origin = revision.origin.kind === "excelReturn" ? `Excel 回传 · ${revision.origin.fileName}`
    : revision.origin.kind === "regenerated" ? "Studio 重新生成" : "Studio 生成";
  return (
    <Collapsible className="group/evidence w-full min-w-0 border-t pt-1">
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
