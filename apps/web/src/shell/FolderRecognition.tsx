import { WorkbenchStatus } from "@/components/workbench";
import { fileRole, isOutput, requiredSources, roleLabels, sourceStatus, type SourceStatus } from "@/lib/folder";
import type { FolderFile } from "@/model/FolderFile";
import type { FolderState } from "@/model/FolderState";
import type { Project } from "@/model/Project";
import { FolderStatus } from "../pages/SourceImportFeedback";

function SourceRow({ label, files, status }: { label: string; files: FolderFile[]; status?: SourceStatus }) {
  return (
    <div className="grid min-w-0 grid-cols-[5rem_minmax(0,1fr)] items-center gap-2">
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="flex min-w-0 items-center gap-2">
        {files.length > 1 ? <WorkbenchStatus tone={status === "duplicated" ? "warning" : "neutral"}>{files.length} 份</WorkbenchStatus>
          : files[0] ? <code className="line-clamp-2 min-w-0 wrap-anywhere" title={files[0].path}>{files[0].path}</code>
          : status === "missing" ? <WorkbenchStatus tone="warning">缺少</WorkbenchStatus>
          : <span className="text-muted-foreground">{status ? "未列出" : "可选"}</span>}
        {status === "changed" && <WorkbenchStatus tone="warning">已改动</WorkbenchStatus>}
        {!status && files.length > 0 && <WorkbenchStatus>可选</WorkbenchStatus>}
      </dd>
    </div>
  );
}

export function FolderRecognition({ project, state }: { project: Project; state: FolderState }) {
  if (!project.folder || project.id !== state.projectId || project.folder !== state.folder) return null;
  // 参考样张只标识用途，不表示已套用版式或作为工艺来源。
  const references = state.files.filter((file) => !isOutput(state, file) && fileRole(file) === "finishedSop");
  return (
    <section aria-label="文件夹识别" className="grid min-w-0 gap-2 border-t pt-3 text-xs">
      <div role="status" className="flex min-w-0 items-center gap-2">
        <span className="font-medium">项目资料</span>
        <FolderStatus folder={{ state, error: "" }} />
        {state.import.kind === "running" && <span className="min-w-0 truncate text-muted-foreground">{state.import.stage}</span>}
      </div>
      {!state.missing && <dl className="grid min-w-0 gap-1.5">
        {requiredSources.map(({ label, roles }) => {
          const entry = sourceStatus(state, roles);
          const role = entry.files.length === 1 && entry.files[0] ? fileRole(entry.files[0]) : undefined;
          return <SourceRow key={label} label={role ? roleLabels[role] : label} {...entry} />;
        })}
        <SourceRow label={roleLabels.finishedSop} files={references} />
      </dl>}
    </section>
  );
}
