import { Box, ClipboardCheck, FileImage, FileSpreadsheet, FileText, FolderOpen, ListOrdered, RotateCcw, X } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { WorkbenchState, WorkbenchStatus, type WorkbenchTone } from "@/components/workbench";
import { fileRole, isOutput, roleLabels } from "@/lib/folder";
import { originLabel, stateLabels, type StateKind } from "../lib/labels";
import { folderOriginalUrl } from "../lib/api";
import { routeHref, type Route } from "../lib/route";
import type { FolderFile } from "../model/FolderFile";
import type { FolderState } from "../model/FolderState";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";
import { cn } from "@/lib/utils";

const row = "flex h-8 w-full min-w-0 items-center gap-2 rounded-md px-2 text-left text-[13px] text-foreground/80 outline-none hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/40 aria-[current=page]:bg-primary-soft aria-[current=page]:text-primary";

const stateTones: Record<StateKind, WorkbenchTone> = {
  generating: "info",
  failed: "danger",
  conflict: "conflict",
  needsConfirmation: "warning",
  readyForReview: "review",
  signed: "success",
  draft: "warning",
};

function RouteLink({ route, onNavigate, icon, label, current, trailing }: {
  route: Route; onNavigate: (route: Route) => void; icon: ReactNode; label: string; current?: boolean; trailing?: ReactNode;
}) {
  return (
    <a href={routeHref(route)} aria-current={current ? "page" : undefined}
      onClick={(event) => { event.preventDefault(); onNavigate(route); }}
      className={row}>
      {icon}
      <span className="min-w-0 flex-1 truncate">{label}</span>
      {trailing}
    </a>
  );
}

function roleText(state: FolderState, file: FolderFile) {
  if (isOutput(state, file)) return "输出";
  const role = fileRole(file);
  if (role) return roleLabels[role];
  return file.recognized.map((item) => roleLabels[item]).join(" / ");
}

function fileIcon(file: FolderFile) {
  const name = file.path.toLowerCase();
  if (/\.(png|jpe?g|webp|gif|svg|bmp)$/.test(name)) return FileImage;
  if (/\.(xlsx?|xlsm|csv|ods)$/.test(name) || file.recognized.some((item) => item === "bom" || item === "route" || item === "finishedSop")) return FileSpreadsheet;
  if (/\.(step|stp|iges|igs|stl|brep)$/.test(name) || file.recognized.includes("step")) return Box;
  return FileText;
}

function SectionHeader({ title, count, action }: { title: string; count?: number | string; action?: ReactNode }) {
  return (
    <div className="flex h-7 items-center gap-2 px-2">
      <h3 className="min-w-0 flex-1 text-[11px] font-medium tracking-wide text-muted-foreground">{title}</h3>
      {count !== undefined && <span className="text-[11px] text-muted-foreground tabular-nums">{count}</span>}
      {action}
    </div>
  );
}

export function WorkspaceFiles({ project, folder, folderStatusUnknown, revisions = [], onNavigate, preview }: {
  project?: Project;
  folder?: FolderState;
  folderStatusUnknown?: boolean;
  revisions?: readonly Revision[];
  onNavigate: (route: Route) => void;
  preview?: ReactNode;
}) {
  const [query, setQuery] = useState("");
  const [changedOnly, setChangedOnly] = useState(false);
  const projectId = project?.id;
  useEffect(() => {
    setQuery("");
    setChangedOnly(false);
  }, [projectId]);

  if (!project) {
    return <div className="p-3"><WorkbenchState kind="empty" title="还没有项目" /></div>;
  }
  const files = folder?.projectId === project.id ? folder.files : undefined;
  const route = project.route ?? [];
  const history = [...revisions].sort((a, b) => b.number - a.number);
  const currentFolder = files !== undefined && !folder?.missing ? folder : undefined;
  const term = query.trim().toLowerCase();
  const hasChanged = files?.some((file) => file.source === "changed") ?? false;
  const changedFilter = changedOnly && hasChanged;
  const filtering = term.length > 0 || changedFilter;
  const visibleFiles = files?.filter((file) => {
    if (changedFilter && file.source !== "changed") return false;
    if (!term) return true;
    const label = folder ? roleText(folder, file) : "";
    return file.path.toLowerCase().includes(term) || label.toLowerCase().includes(term);
  });
  return (
    <div className="flex min-h-full flex-col gap-1 p-1.5 text-[13px]">
      <nav aria-label="项目入口" className="grid gap-px">
        <RouteLink route={{ page: "project" }} onNavigate={onNavigate} icon={<FolderOpen className="size-3.5 shrink-0 text-muted-foreground" />} label="项目资料" />
        <RouteLink route={{ page: "operation" }} onNavigate={onNavigate} icon={<FileSpreadsheet className="size-3.5 shrink-0 text-muted-foreground" />} label="工作簿" />
        <RouteLink route={{ page: "review" }} onNavigate={onNavigate} icon={<ClipboardCheck className="size-3.5 shrink-0 text-muted-foreground" />} label="生成与复审" />
      </nav>
      <section aria-label="项目文件" className="min-w-0 border-t border-border pt-1">
        <SectionHeader title="项目文件" count={files ? (filtering ? `${visibleFiles?.length ?? 0}/${files.length}` : files.length) : undefined}
          action={folderStatusUnknown ? <WorkbenchStatus tone="warning">状态未核验</WorkbenchStatus>
            : folder?.missing ? <WorkbenchStatus tone="warning">待定位</WorkbenchStatus>
              : folder?.truncated ? <WorkbenchStatus tone="warning">扫描未列全</WorkbenchStatus> : undefined} />
        {files && currentFolder && files.length > 0 && (
          <div className="flex min-w-0 items-center gap-1.5 px-2 pb-1.5">
            <div className="relative min-w-0 flex-1">
              <Input aria-label="筛选文件" placeholder="筛选文件…" value={query}
                onChange={(event) => setQuery(event.currentTarget.value)}
                className="h-7 bg-background/70 pr-7 text-xs" />
              {query && (
                <Button type="button" size="icon-xs" variant="ghost" aria-label="清除筛选"
                  className="absolute top-1/2 right-0.5 size-5 -translate-y-1/2"
                  onClick={() => setQuery("")}><X className="size-3" /></Button>
              )}
            </div>
            {hasChanged && (
              <Button type="button" size="xs" variant="outline" aria-pressed={changedOnly}
                className="h-7 shrink-0 rounded-full px-2 text-[11px] aria-pressed:bg-warning-soft aria-pressed:text-warning"
                onClick={() => setChangedOnly((value) => !value)}>仅看改动</Button>
            )}
          </div>
        )}
        {files && !folder?.missing ? (
          files.length > 0 ? (
            visibleFiles && visibleFiles.length > 0 ? (
              <ul aria-label="项目文件清单" className="flex min-w-0 flex-col gap-px">
                {visibleFiles.map((file) => {
                  const label = roleText(folder!, file);
                  const Icon = fileIcon(file);
                  const body = <>
                    <Icon aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
                    <code className="min-w-0 flex-1 truncate font-mono text-[11px]" title={file.path}>{file.path}</code>
                    {file.source === "changed" && <WorkbenchStatus tone="warning">已改动</WorkbenchStatus>}
                    {label && <span className="max-w-20 shrink-0 truncate text-[11px] text-muted-foreground">{label}</span>}
                  </>;
                  const className = cn(row, "h-7 gap-1.5 px-2 py-0 font-normal");
                  return (
                    <li key={file.path} className="min-w-0">
                      <a href={folderOriginalUrl(project.id, file.path)} target="_blank" rel="noreferrer" className={className}>{body}</a>
                    </li>
                  );
                })}
              </ul>
            ) : <p className="px-2 py-1 text-xs text-muted-foreground">没有匹配的文件</p>
          ) : <p className="px-2 py-1 text-xs text-muted-foreground">文件夹里没有可列出的文件</p>
        ) : (
          <div className="flex items-center gap-2 px-2 py-1 text-xs text-muted-foreground">
            {folder?.missing ? <RotateCcw aria-hidden="true" className="size-3.5 shrink-0" /> : null}
            <span className="min-w-0 flex-1 truncate" title={folder?.folder ?? project.folder}>{folder?.folder ?? project.folder ?? "未绑定项目文件夹"}</span>
          </div>
        )}
        {folder && !folder.missing && folder.import.kind === "running" && (
          <p role="status" className="px-2 py-1 text-xs text-info wrap-anywhere">{folder.import.stage}</p>
        )}
        {folder && !folder.missing && folder.import.kind === "failed" && (
          <p role="alert" className="px-2 py-1 text-xs text-destructive wrap-anywhere">{folder.import.reason}</p>
        )}
        {folder && !folder.missing && folder.import.kind === "waiting" && folder.import.missing.length > 0 && (
          <p className="px-2 py-1 text-xs text-warning">{`缺少原件 · ${folder.import.missing.length} 项`}</p>
        )}
        {folder && !folder.missing && folder.import.kind === "imported" && folder.import.changed.length > 0 && (
          <p className="px-2 py-1 text-xs text-warning">{`原件有改动 · ${folder.import.changed.length} 项`}</p>
        )}
      </section>
      <section aria-label="工序" className="min-w-0 border-t border-border pt-1">
        <SectionHeader title="工序" count={route.length} />
        {route.length > 0 ? (
          <ul aria-label="工序清单" className="flex min-w-0 flex-col gap-px">
            {route.map((operation) => (
              <li key={operation.id}>
                <RouteLink route={{ page: "operation", operationId: operation.id }} onNavigate={onNavigate}
                  icon={<ListOrdered aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />}
                  label={`${operation.code} ${operation.name}`}
                  trailing={(
                    <span aria-hidden="true" className="shrink-0">
                      <WorkbenchStatus tone={stateTones[operation.state.kind]} className="min-h-4 px-1.5 py-0 text-[10px]">
                        {stateLabels[operation.state.kind]}
                      </WorkbenchStatus>
                    </span>
                  )} />
                <span className="sr-only">{stateLabels[operation.state.kind]}</span>
              </li>
            ))}
          </ul>
        ) : <p className="px-2 py-1 text-xs text-muted-foreground">还没有工序</p>}
      </section>
      <section aria-label="修订" className="min-w-0 border-t border-border pt-1">
        <SectionHeader title="修订" count={history.length} />
        {history.length > 0 ? (
          <ul aria-label="修订清单" className="flex min-w-0 flex-col gap-px">
            {history.map((revision, index) => (
              <li key={revision.number}>
                <RouteLink route={{ page: "review", revision: revision.number }} onNavigate={onNavigate}
                  icon={<FileSpreadsheet aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />}
                  label={`R${revision.number} ${originLabel(revision.origin)}`} />
                {index === 0 && <span className="sr-only">最新</span>}
              </li>
            ))}
          </ul>
        ) : <p className="px-2 py-1 text-xs text-muted-foreground">还没有修订</p>}
      </section>
      {preview && <div data-slot="file-preview" className="min-w-0 border-t border-border pt-2">{preview}</div>}
    </div>
  );
}
