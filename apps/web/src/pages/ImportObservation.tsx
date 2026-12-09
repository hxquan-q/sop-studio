import type { Ref } from "react";
import { Spinner } from "@/components/ui/spinner";
import type { FolderImport } from "@/model/FolderImport";
import type { ImportPhase } from "@/model/ImportPhase";

const phaseLabels: Record<ImportPhase, string> = {
  preparing: "准备导入",
  copySources: "暂存项目原件",
  checkWorkbookSources: "核对工作簿来源",
  readStepAssembly: "读取 STEP 装配",
  prepareRouteAndBom: "整理工艺路线与 BOM",
  saveProject: "保存项目资料",
};

export function importDuration(seconds: number) {
  if (!Number.isSafeInteger(seconds) || seconds < 0) return;
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor(seconds / 60) % 60;
  const remainder = seconds % 60;
  return [hours ? `${hours} 小时` : "", hours || minutes ? `${minutes} 分` : "", `${remainder} 秒`]
    .filter(Boolean).join(" ");
}

export function ImportObservation({ status, stale, phaseRef }: {
  status: Extract<FolderImport, { kind: "running" }>; stale: boolean; phaseRef?: Ref<HTMLParagraphElement>;
}) {
  const sample = status.progress;
  const phase = sample && Object.hasOwn(phaseLabels, sample.phase) ? phaseLabels[sample.phase] : status.stage || "正在导入";
  const total = sample && importDuration(sample.elapsedSeconds);
  const current = sample && sample.phaseElapsedSeconds <= sample.elapsedSeconds ? importDuration(sample.phaseElapsedSeconds) : undefined;

  return (
    <section aria-label="应用观察到的导入状态" className="grid min-w-0 gap-2 rounded-md border border-primary/15 bg-primary-soft/25 p-3">
      <div className="grid min-w-0 gap-0.5">
        <span className="text-xs font-medium text-muted-foreground">{stale ? "上次读取的阶段" : "应用记录的阶段"}</span>
        <p ref={phaseRef} tabIndex={-1} role={stale ? undefined : "status"}
          className="flex min-w-0 items-start gap-2 rounded-sm font-medium text-primary wrap-anywhere focus-visible:outline-2 focus-visible:outline-ring">
          {!stale && <Spinner aria-hidden="true" className="mt-0.5 shrink-0" />}
          <span className="min-w-0 wrap-anywhere">{phase}</span>
        </p>
      </div>
      {(total || current) && (
        <>
          <dl className="flex min-w-0 flex-wrap gap-x-4 gap-y-1 text-xs">
            {total && <div className="flex gap-1.5"><dt className="text-muted-foreground">作业耗时</dt><dd className="font-medium tabular-nums">{total}</dd></div>}
            {current && <div className="flex gap-1.5"><dt className="text-muted-foreground">阶段耗时</dt><dd className="font-medium tabular-nums">{current}</dd></div>}
          </dl>
          <p className="text-xs text-muted-foreground wrap-anywhere">耗时来自最近一次应用采样，不代表 CAD 响应或完成进度。</p>
        </>
      )}
    </section>
  );
}
