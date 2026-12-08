import { ArrowRight, EyeOff, Search } from "lucide-react";
import { useMemo, useState } from "react";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { WorkbenchPageHeader, WorkbenchState, WorkbenchStatus } from "@/components/workbench";
import { Input } from "@/components/ui/input";
import { Separator } from "@/components/ui/separator";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { Comment } from "../model/Comment";
import type { Page } from "../model/Page";
import type { Project } from "../model/Project";
import type { View } from "../model/View";
import { StateBadge, stateIcons, stateSummary } from "../components/StateBadge";
import { fixtureUrl } from "../data/fixtures";
import {
  operationKindLabels,
  sheetKindLabels,
  stateLabels,
  stateOrder,
  viewPurposeLabels,
  viewSourceLabels,
  type StateKind,
} from "../lib/labels";
import { navigate, routeHref } from "../lib/route";
import type { FolderView } from "../shell/useFolder";
import { CommentCount, openCount } from "./operation/CommentSection";
import { SourceWorkbench } from "./SourceWorkbench";

const stateTones: Record<StateKind, string> = {
  generating: "text-primary",
  failed: "text-destructive",
  conflict: "text-conflict",
  needsConfirmation: "text-warning",
  readyForReview: "text-review",
  signed: "text-success",
  draft: "text-muted-foreground",
};

function StateOverview({
  project,
  filter,
  onFilter,
}: {
  project: Project;
  filter: StateKind | null;
  onFilter: (kind: StateKind | null) => void;
}) {
  const counts = new Map<StateKind, number>();
  for (const { state } of project.route) counts.set(state.kind, (counts.get(state.kind) ?? 0) + 1);
  const groups = stateOrder.map((kind) => ({
    kind,
    count: counts.get(kind) ?? 0,
  })).filter((group) => group.count > 0);
  return (
    <ToggleGroup type="single" aria-label="按工序状态筛选" size="sm" spacing={1}
      value={filter ?? "all"} onValueChange={(value) => onFilter(value && value !== "all" ? value as StateKind : null)}
      className="w-full flex-wrap justify-start">
      <ToggleGroupItem value="all">全部 <span className="text-muted-foreground">{project.route.length}</span></ToggleGroupItem>
      {groups.map(({ kind, count }) => {
        const Icon = stateIcons[kind];
        return <ToggleGroupItem key={kind} value={kind}>
          <Icon className={stateTones[kind]} />{stateLabels[kind]} <span className="text-muted-foreground">{count}</span>
        </ToggleGroupItem>;
      })}
    </ToggleGroup>
  );
}

function ViewList({ views, pages, assetUrl }: { views: View[]; pages: Page[]; assetUrl: (path: string) => string }) {
  if (views.length === 0) return <WorkbenchState kind="empty" title="无视图" />;
  return (
    <ul className="grid grid-cols-[repeat(auto-fill,minmax(min(100%,15rem),1fr))] gap-3">
      {views.map((view) => {
        const uses = pages.flatMap((page) =>
          page.panels.filter((panel) => panel.viewId === view.id).map((panel) => ({ page, panel })),
        );
        const asset =
          view.source.kind === "historical" || view.source.kind === "fixedAsset" ? view.source.asset : uses[0]?.panel.image;
        return (
          <li key={view.id} className="grid gap-2.5 rounded-lg border bg-card p-3">
            <div className="grid h-35 place-items-center rounded-md bg-muted">
              {asset ? <img className="max-h-35 max-w-full object-contain" src={assetUrl(asset)} alt="" loading="lazy" /> : <span className="text-xs text-muted-foreground">无预览图</span>}
            </div>
            <div className="grid gap-1.5 text-sm">
              <div className="flex flex-wrap items-baseline gap-2">
                <code className="font-mono text-xs font-semibold">{view.id}</code>
                <span>{viewPurposeLabels[view.purpose]}</span>
                <Badge variant="outline" className={view.source.kind === "historical" ? "bg-warning-soft text-warning" : "text-muted-foreground"}>
                  {viewSourceLabels[view.source.kind]}
                </Badge>
              </div>
              {view.source.kind === "historical" && <p className="text-muted-foreground">{view.source.reason}</p>}
              {uses.length > 0 && (
                <div className="flex flex-wrap gap-2">
                  {uses.map(({ page, panel }) => (
                    <a key={panel.id} className="text-primary hover:underline" href={routeHref({ page: "operation", operationId: page.operationId, pageId: page.id })}>
                      {page.sheetName}
                    </a>
                  ))}
                </div>
              )}
            </div>
          </li>
        );
      })}
    </ul>
  );
}

export function ProjectPage({ project, pages, assetUrl = fixtureUrl, comments = [], sources }: {
  project: Project;
  pages: Page[];
  assetUrl?: (path: string) => string;
  comments?: Comment[];
  sources?: { folder?: FolderView; archived: boolean; onRelocate: () => void; disabled: boolean };
}) {
  const [filter, setFilter] = useState<StateKind | null>(null);
  const [query, setQuery] = useState("");
  const [tab, setTab] = useState("route");
  const selectedState = project.route.some(({ state }) => state.kind === filter) ? filter : null;
  const needle = query.trim().toLocaleLowerCase();
  const rows = project.route.filter((op) => (!selectedState || op.state.kind === selectedState) &&
    (!needle || [op.code, op.name].some((value) => value.toLocaleLowerCase().includes(needle))));
  const pageIds = useMemo(() => {
    const result = new Map<string, string[]>();
    for (const page of pages) {
      const ids = result.get(page.operationId) ?? [];
      ids.push(page.id);
      result.set(page.operationId, ids);
    }
    return result;
  }, [pages]);
  const activeRoute = project.route.length > 0;
  return (
    <div className="mx-auto flex min-h-full w-full max-w-6xl flex-col gap-4 bg-canvas px-3 py-4 @min-[40rem]/canvas:px-5">
      <WorkbenchPageHeader title={project.name}
        meta={<span className="wrap-anywhere">{[project.model, project.revision, project.folder].filter(Boolean).join(" · ")}</span>}
        actions={activeRoute && <Button asChild size="sm">
          <a href={routeHref({ page: "operation" })}>进入工序 <ArrowRight data-icon="inline-end" /></a>
        </Button>} />
      {sources && <SourceWorkbench {...sources} />}
      <Tabs value={tab} onValueChange={setTab} className="min-w-0 gap-2">
        <TabsList variant="line" aria-label="项目内容" className="max-w-full">
          <TabsTrigger value="route">工艺路线 <span>{project.route.length}</span></TabsTrigger>
          <TabsTrigger value="book">工作簿 <span className="tabular-nums">{project.book.length}</span></TabsTrigger>
          <TabsTrigger value="views">视图 <span className="tabular-nums">{project.views.length}</span></TabsTrigger>
        </TabsList>
        <TabsContent value="route" className="overflow-hidden rounded-lg border bg-card">
          {activeRoute ? <>
          <div className="flex flex-wrap items-center justify-between gap-1 px-2 py-1.5">
            <div className="min-w-0"><StateOverview project={project} filter={selectedState} onFilter={setFilter} /></div>
            <label className="relative mx-1 my-0.5 w-full @min-[40rem]/canvas:w-52">
              <Search aria-hidden="true" className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" />
              <Input aria-label="查找工序号或名称" placeholder="查找工序号或名称" className="h-8 pl-8" value={query} onChange={(e) => setQuery(e.target.value)} />
            </label>
          </div>
          <Separator />
          <Table aria-label="工艺路线">
            <TableHeader>
              <TableRow>
                <TableHead>工序号</TableHead>
                <TableHead>名称</TableHead>
                <TableHead className="@max-[720px]/canvas:hidden">类别</TableHead>
                <TableHead>状态</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {rows.map((operation) => (
                <TableRow
                  key={operation.id}
                  className="cursor-pointer"
                  onClick={() => navigate({ page: "operation", operationId: operation.id })}
                >
                  <TableCell>
                    <a
                      className="inline-flex rounded-sm font-mono text-xs font-semibold text-primary hover:underline focus-visible:ring-2 focus-visible:ring-ring"
                      aria-label={`打开工序 ${operation.code} ${operation.name}`}
                      href={routeHref({ page: "operation", operationId: operation.id })}
                      onClick={(event) => event.stopPropagation()}
                    >
                      {operation.code}
                    </a>
                  </TableCell>
                  <TableCell className="max-w-0 w-full whitespace-normal">
                    <span className="block truncate" title={operation.name}>{operation.name}</span>
                    {(operation.keyStation || operation.noNewMaterial) && <div className="mt-0.5 flex flex-wrap gap-1">
                      {operation.keyStation && <WorkbenchStatus tone="info">关键工位</WorkbenchStatus>}
                      {operation.noNewMaterial && <WorkbenchStatus>不投料</WorkbenchStatus>}
                    </div>}
                    {stateSummary(operation.state) && (
                      <span className={cn("block truncate text-xs", stateTones[operation.state.kind])}>
                        {stateSummary(operation.state)}
                      </span>
                    )}
                  </TableCell>
                  <TableCell className="text-muted-foreground @max-[720px]/canvas:hidden">{operationKindLabels[operation.kind]}</TableCell>
                  <TableCell>
                    <div className="flex items-center gap-1.5">
                      <StateBadge state={operation.state} />
                      <CommentCount count={openCount(comments, pageIds.get(operation.id) ?? [])} />
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
          {rows.length === 0 && <WorkbenchState kind="empty" title="没有匹配的工序" actions={<Button size="sm" variant="outline"
            onClick={() => { setQuery(""); setFilter(null); }}>清除筛选</Button>} />}
          </> : (
            <WorkbenchState kind="empty" title="暂无工序" />
          )}
        </TabsContent>
        <TabsContent value="book" className="overflow-hidden rounded-lg border bg-card">
          {project.book.length > 0 ? <Table aria-label="工作簿">
            <TableHeader>
              <TableRow>
                <TableHead className="w-12 text-center">#</TableHead>
                <TableHead>工作表</TableHead>
                <TableHead>类型</TableHead>
                <TableHead className="w-12 text-center">隐藏</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {project.book.map((sheet, index) => {
                const page = sheet.operationId ? pages.find((item) => item.sheetName === sheet.sheetName && item.operationId === sheet.operationId) : undefined;
                return <TableRow key={sheet.sheetName} className={sheet.hidden ? "text-muted-foreground" : undefined}>
                  <TableCell className="w-12 text-center text-muted-foreground tabular-nums">{index + 1}</TableCell>
                  <TableCell>
                    {page ? (
                      <a className="hover:text-primary hover:underline" href={routeHref({ page: "operation", operationId: page.operationId, pageId: page.id })}>
                        {sheet.sheetName}
                      </a>
                    ) : (
                      sheet.sheetName
                    )}
                  </TableCell>
                  <TableCell className="text-muted-foreground">{sheetKindLabels[sheet.kind]}</TableCell>
                  <TableCell className="w-12 text-center text-muted-foreground">
                    {sheet.hidden && <EyeOff className="inline size-3.5" aria-label="隐藏" />}
                  </TableCell>
                </TableRow>;
              })}
            </TableBody>
          </Table> : (
            <WorkbenchState kind="empty" title="暂无工作表" />
          )}
        </TabsContent>
        <TabsContent value="views">
          <ViewList views={project.views} pages={pages} assetUrl={assetUrl} />
        </TabsContent>
      </Tabs>
    </div>
  );
}
