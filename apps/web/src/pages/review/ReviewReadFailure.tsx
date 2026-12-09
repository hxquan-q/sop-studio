import { ChevronDown, CircleAlert, RotateCcw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Spinner } from "@/components/ui/spinner";
import { WorkbenchPageHeader } from "@/components/workbench";
import { ReviewReadError } from "../../lib/api";

export function ReviewReadFailure({ projectName, revision, error, cause, reading, onRetry }: {
  projectName?: string;
  revision?: number;
  error: string;
  cause: unknown;
  reading: boolean;
  onRetry: (focused: boolean) => void;
}) {
  const reviewRead = cause instanceof ReviewReadError;
  const forbidden = reviewRead && (cause.status === 401 || cause.status === 403);
  const missing = reviewRead && (cause.status === 404 || cause.status === 405);
  const title = forbidden ? "当前请求无权读取复审记录" : missing ? "服务没有返回复审记录"
    : reviewRead ? "复审记录读取失败" : "复审所需资料读取失败";
  return (
    <div className="mx-auto flex min-h-full w-full max-w-6xl flex-col gap-4 bg-canvas px-3 py-4 @min-[40rem]/canvas:px-5">
      <WorkbenchPageHeader title="工作簿与复审" meta={projectName} />
      <section aria-label="复审读取状态" className="grid min-w-0 gap-3 rounded-lg border bg-card p-4">
        {revision !== undefined && <p className="text-xs text-muted-foreground">R{revision} · 请求查看的修订</p>}
        <div role="alert" className="grid min-w-0 gap-1.5">
          <h2 className="flex min-w-0 items-start gap-2 text-sm font-semibold wrap-anywhere">
            <CircleAlert aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-warning" />{title}
          </h2>
          <p className="text-sm text-muted-foreground wrap-anywhere">
            {forbidden && "请核对当前工程的访问权限。"}
            尚未读取复审证据，不能判断是否有变更或已完成签审。
          </p>
        </div>
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <Button type="button" size="sm" variant="outline" aria-disabled={reading || undefined}
            className="aria-disabled:opacity-50" onClick={(event) => {
              if (!reading) onRetry(document.activeElement === event.currentTarget);
            }}>
            {reading ? <Spinner aria-hidden="true" data-icon="inline-start" /> : <RotateCcw data-icon="inline-start" />}
            重新读取复审
          </Button>
          {reading && <span role="status" className="text-xs text-muted-foreground">正在重新读取复审…</span>}
        </div>
        {error && <Collapsible className="group/review-read min-w-0">
          <CollapsibleTrigger asChild>
            <Button type="button" variant="ghost" size="sm" className="px-2 text-muted-foreground">
              <ChevronDown data-icon="inline-start" className="group-data-[state=open]/review-read:rotate-180" />
              查看读取详情
            </Button>
          </CollapsibleTrigger>
          <CollapsibleContent>
            <p className="rounded-md bg-muted/50 p-2.5 text-xs whitespace-pre-wrap wrap-anywhere">{error}</p>
          </CollapsibleContent>
        </Collapsible>}
      </section>
    </div>
  );
}
