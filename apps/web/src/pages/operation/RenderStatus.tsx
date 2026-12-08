import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { WorkbenchStatus } from "@/components/workbench";
import { routeHref } from "../../lib/route";
import type { useRenderJob } from "../../lib/useRenderJob";
import type { Page } from "../../model/Page";
import { alertClass } from "./form";

export function RenderStatus({ pageId, pages, render }: {
  pageId: string; pages: Page[]; render: ReturnType<typeof useRenderJob>;
}) {
  const state = render.jobForPage(pageId)?.state;
  const other = render.job?.state.kind === "running" && render.job.pageId !== pageId ? render.job : undefined;
  const otherPage = other && pages.find((item) => item.id === other.pageId);
  if (!state && !render.pollError && !other) return null;

  return <div role="group" aria-label="配图进度" className="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 pb-2 text-xs text-muted-foreground @min-[42rem]/opmain:px-4">
    {render.pollError ? <>
      <p className={alertClass} role="alert">无法查询出图进度：{render.pollError}</p>
      <Button type="button" size="sm" variant="outline" onClick={render.resume}>继续查询</Button>
    </> : <>
      {state?.kind === "running" && <span role="status" className="flex items-center gap-2">
        <Spinner aria-hidden="true" />本页配图 · {state.stage}
      </span>}
      {state?.kind === "failed" && <p className={alertClass} role="alert">本页出图失败：{state.reason}</p>}
      {state?.kind === "done" && <div role="status" className="flex flex-wrap items-center gap-2">
        {state.findings.length === 0 ? <WorkbenchStatus tone="success">本页出图完成</WorkbenchStatus> : <>
          <WorkbenchStatus tone="warning">配图待核对 · {state.findings.length}</WorkbenchStatus>
          <ul>{state.findings.map((item) => <li key={item.id}>{item.message}</li>)}</ul>
        </>}
      </div>}
      {other?.state.kind === "running" && <span role="status" className="flex flex-wrap items-center gap-1.5">
        <Spinner aria-hidden="true" />其他工作表正在出图：
        {otherPage ? <a className="font-medium text-primary underline underline-offset-2"
          href={routeHref({ page: "operation", operationId: otherPage.operationId, pageId: otherPage.id })}>
          {otherPage.sheetName}
        </a> : <code>{other.pageId}</code>}
        · {other.state.stage}
      </span>}
    </>}
  </div>;
}
