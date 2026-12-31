import { RotateCcw } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { WorkbenchSection, WorkbenchState, WorkbenchStatus } from "@/components/workbench";
import { getViewerBlocks, importViewerBlocks } from "@/lib/api";
import { formatDateTime } from "@/lib/labels";
import type { IngestRecord } from "@/model/IngestRecord";
import type { ViewerBlocksView } from "@/model/ViewerBlocksView";
import { useViewerData, useViewerImport } from "./useViewerImport";

type Props = { projectId: string; ingest: IngestRecord; disabled: boolean };

export function ViewerBlocksPanel(props: Props) {
  return <ProjectBlocks key={props.projectId} {...props} />;
}

function ProjectBlocks({ projectId, ingest, disabled }: Props) {
  // 项目重读后按最新 BOM 裁定重新关联模块。
  const { result, retry, accept } = useViewerData(projectId, ingest, getViewerBlocks);
  const view: ViewerBlocksView | undefined = result.status === "ready" ? result.data : undefined;
  const upload = useViewerImport({
    projectId, disabled, action: view?.imported || result.status === "error" ? "重新导入" : "导入模块",
    fileLabel: "查看器模块顺序", signerLabel: "导入人", submit: importViewerBlocks,
    imported: (next) => {
      accept(next);
      toast.success(`已导入 ${next.blocks.length} 个模块`);
    },
  });

  return (
    <WorkbenchSection title="装配模块" variant="plain" headingLevel={3} className="gap-2 border-t px-4 py-3"
      bodyClassName="empty:hidden"
      meta={view && (view.imported ? <>
        <WorkbenchStatus>{view.blocks.length} 个模块</WorkbenchStatus>
        {view.by && <span>{view.by}</span>}
        {view.importedAt && <time dateTime={view.importedAt}>{formatDateTime(view.importedAt)}</time>}
      </> : <WorkbenchStatus>未导入</WorkbenchStatus>)}
      actions={result.status !== "loading" && upload.controls}>
      {result.status === "loading" && <WorkbenchState kind="loading" title="读取装配模块" className="py-3" />}
      {result.status === "error" && <WorkbenchState kind="error" title="读不到装配模块"
        description={result.error} className="py-3 whitespace-pre-wrap"
        actions={<Button type="button" size="sm" variant="outline" onClick={retry} disabled={upload.busy}>
          <RotateCcw data-icon="inline-start" />重新读取
        </Button>} />}
      {upload.alert}
      {view?.imported && <div className={`-mx-4 -mb-3 max-h-80 overflow-auto border-t ${upload.alert ? "mt-2" : ""}`}>
        <Table aria-label="装配模块顺序" className="table-fixed text-xs">
          <TableHeader className="bg-muted/35">
            <TableRow className="h-9">
              <TableHead scope="col" className="w-14 text-right">序号</TableHead>
              <TableHead scope="col">模块名</TableHead>
              <TableHead scope="col" className="w-16 text-right">实例数</TableHead>
              <TableHead scope="col" className="w-1/3 px-4">关联 BOM 行</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {view.blocks.map((block, index) => (
              <TableRow key={block.id} className="h-9">
                <TableCell className="text-right text-muted-foreground">{index + 1}</TableCell>
                <TableCell className="font-medium whitespace-normal wrap-anywhere">{block.name}</TableCell>
                <TableCell className="text-right">{block.paths.length}</TableCell>
                <TableCell className="px-4 font-mono text-xs whitespace-normal wrap-anywhere">
                  {block.bomRows.length ? block.bomRows.join("、") : <span className="text-muted-foreground">未关联</span>}
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </div>}
    </WorkbenchSection>
  );
}
