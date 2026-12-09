import { ChevronDown, CircleAlert, Download, FolderOpen, ListOrdered } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Spinner } from "@/components/ui/spinner";
import { ApiError, errorText } from "../../lib/api";
import { routeHref } from "../../lib/route";

export type WorkbookReturnState = { fileName: string } & (
  { kind: "reading" | "noPages" | "unmatched" } | { kind: "unknown"; detail: string }
);

export function returnFailure(fileName: string, error: unknown): WorkbookReturnState {
  if (error instanceof ApiError && error.status === 400) {
    if (error.code === "excelReturnNoProjectPages") return { kind: "noPages", fileName };
    if (error.code === "excelReturnNoMatchingSheets") return { kind: "unmatched", fileName };
  }
  return { kind: "unknown", fileName, detail: errorText(error) };
}

type SourceWorkbook = { number: number; href: string; stale: boolean };

export function WorkbookReturnFeedback({ state, source }: { state: WorkbookReturnState; source?: SourceWorkbook }) {
  const readyToDownload = source?.stale ? undefined : source;
  const content = state.kind === "noPages" ? {
    title: "项目还没有工序页",
    next: "先在本项目导入原件，或建立工序页，再回传 Excel。",
  } : state.kind === "unmatched" ? {
    title: "回传工作表与当前项目不匹配",
    next: readyToDownload
      ? "从当前项目下载工作簿再编辑，保留原工序工作表名称。修正后，用下方的「回传 XLSX」重新选档。"
      : (source?.stale ? `R${source.number} 已落后于当前工序。` : "还没有可用的归档工作簿。") +
        "先检查工序页并生成对应工作簿，再编辑回传，保留原工序工作表名称。",
  } : {
    title: "未能确认回传结果",
    next: "先查看下方的修订记录，再决定是否重新选档。不会自动再次回传。",
  };

  return (
    <section aria-label="Excel 回传反馈" className="grid min-w-0 gap-2.5 rounded-lg border bg-card px-4 py-3 @min-[48rem]/canvas:px-5">
      <div className="grid min-w-0 gap-1.5" role={state.kind === "reading" ? "status" : "alert"}>
        <div className="flex min-w-0 items-start gap-2">
          {state.kind === "reading" ? <Spinner aria-hidden="true" className="mt-0.5 shrink-0 text-primary" />
            : <CircleAlert aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-warning" />}
          <h2 className="text-sm font-semibold wrap-anywhere">{state.kind === "reading" ? "正在校验回传的 XLSX" : content.title}</h2>
        </div>
        <p className="text-xs text-muted-foreground wrap-anywhere">
          所选文件：<span className="font-mono text-foreground">{state.fileName}</span>
        </p>
        <p className="text-sm text-muted-foreground wrap-anywhere">
          {state.kind === "reading" ? "校验通过后才会切换到回传结果；现有归档仍显示在下方。"
            : <>{state.kind !== "unknown" && <strong className="font-medium text-foreground">本次回传未产生新修订。原有归档和签审不变。 </strong>}
                {content.next}</>}
        </p>
      </div>
      {state.kind === "noPages" && <Button asChild size="sm" variant="outline" className="justify-self-start">
        <a href={routeHref({ page: "project" })}><FolderOpen data-icon="inline-start" />前往项目资料</a>
      </Button>}
      {state.kind === "unmatched" && (readyToDownload
        ? <Button asChild size="sm" variant="outline" className="justify-self-start">
            <a href={readyToDownload.href}><Download data-icon="inline-start" />下载本项目工作簿 R{readyToDownload.number}</a>
          </Button>
        : <Button asChild size="sm" variant="outline" className="justify-self-start">
            <a href={routeHref({ page: "operation" })}><ListOrdered data-icon="inline-start" />查看当前工序</a>
          </Button>)}
      {state.kind === "unknown" && (state.detail.length > 160 || /[\r\n]/.test(state.detail)
        ? <Collapsible className="group/return-details min-w-0">
            <CollapsibleTrigger asChild>
              <Button size="sm" variant="ghost" className="px-2 text-muted-foreground">
                <ChevronDown data-icon="inline-start" className="group-data-[state=open]/return-details:rotate-180" />查看服务返回
              </Button>
            </CollapsibleTrigger>
            <CollapsibleContent>
              <p className="rounded-md bg-muted/50 px-3 py-2 text-xs whitespace-pre-wrap wrap-anywhere">{state.detail}</p>
            </CollapsibleContent>
          </Collapsible>
        : <p className="text-xs text-muted-foreground wrap-anywhere">{state.detail}</p>)}
    </section>
  );
}
