import { ChevronRight, FileImage, FileSpreadsheet } from "lucide-react";
import {
  Attachment, AttachmentContent, AttachmentDescription, AttachmentMedia, AttachmentTitle, AttachmentTrigger,
} from "@/components/ui/attachment";
import { projectFileUrl } from "../lib/api";
import type { Route } from "../lib/route";
import { formatBytes } from "../lib/labels";
import type { Workspace } from "./labels";
import type { ChatArtifact } from "./replay";

/** 事件是留档，不是当前状态。只有仍能在此项目对上的产物才提供打开入口。 */
export function ArtifactCard({ artifact, ws, onNavigate }: {
  artifact: ChatArtifact; ws: Workspace; onNavigate: (route: Route) => void;
}) {
  if (ws.project.id !== ws.projectId) return null;
  let title: string, detail: string, action: string | undefined, target: Route | undefined, preview: string | undefined;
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
    }
  }
  return <Attachment className="w-full max-w-sm" role="group" aria-label={title}>
    <AttachmentMedia variant={preview ? "image" : "icon"}>
      {preview ? <img src={preview} alt="" loading="lazy" /> : artifact.kind === "panel" ? <FileImage /> : <FileSpreadsheet />}
    </AttachmentMedia>
    <AttachmentContent><AttachmentTitle>{title}</AttachmentTitle><AttachmentDescription>{detail}</AttachmentDescription></AttachmentContent>
    {target && action ? <>
      <ChevronRight className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
      <AttachmentTrigger aria-label={action} onClick={() => onNavigate(target)} />
    </> : null}
  </Attachment>;
}
