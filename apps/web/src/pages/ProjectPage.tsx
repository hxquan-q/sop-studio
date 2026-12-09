import { ArrowRight, EyeOff, FileSpreadsheet, Image, ListOrdered, Star } from "lucide-react";
import { useMemo, useState } from "react";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Empty, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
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
      className="w-full flex-wrap justify-start px-2 py-1.5">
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
  if (views.length === 0) return <Empty className="border bg-card">
    <EmptyHeader><EmptyMedia variant="icon"><Image /></EmptyMedia><EmptyTitle>无视图</EmptyTitle></EmptyHeader>
  </Empty>;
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
              {asset ? <img className="max-h-35 max-w-full object-contain" src={assetUrl(asset)} alt="" loading="lazy" /> : null}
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
  const [tab, setTab] = useState("route");
  const selectedState = project.route.some(({ state }) => state.kind === filter) ? filter : null;
  const rows = selectedState ? project.route.filter(({ state }) => state.kind === selectedState) : project.route;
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
      <header className="flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-0 flex-1">
          <h1 className="truncate text-base font-semibold" title={project.name}>{project.name}</h1>
          {(project.folder || project.model || project.revision) && (
            <p className="truncate font-mono text-xs text-muted-foreground" title={project.folder}>
              {[project.model, project.revision, project.folder].filter(Boolean).join(" · ")}
            </p>
          )}
        </div>
        {activeRoute && <Button asChild size="sm">
          <a href={routeHref({ page: "operation" })}>进入工序 <ArrowRight data-icon="inline-end" /></a>
        </Button>}
      </header>
      {sources && <SourceWorkbench {...sources} />}
      <Tabs value={tab} onValueChange={setTab} className="min-w-0 gap-2">
        <TabsList variant="line" aria-label="项目内容" className="max-w-full">
          <TabsTrigger value="route">工艺路线 <span>{project.route.length}</span></TabsTrigger>
          <TabsTrigger value="book">工作簿 <span className="tabular-nums">{project.book.length}</span></TabsTrigger>
          <TabsTrigger value="views">视图 <span className="tabular-nums">{project.views.length}</span></TabsTrigger>
        </TabsList>
        <TabsContent value="route" className="overflow-hidden rounded-lg border bg-card">
          {activeRoute ? <>
          <StateOverview project={project} filter={selectedState} onFilter={setFilter} />
          <Separator />
          <Table aria-label="工艺路线">
            <TableHeader>
              <TableRow>
                <TableHead>工序号</TableHead>
                <TableHead>名称</TableHead>
                <TableHead className="@max-[720px]/canvas:hidden">类别</TableHead>
                <TableHead className="w-12 text-center @max-[480px]/canvas:hidden">关键</TableHead>
                <TableHead className="w-12 text-center @max-[480px]/canvas:hidden">不投料</TableHead>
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
                    {stateSummary(operation.state) && (
                      <span className={cn("block truncate text-xs", stateTones[operation.state.kind])}>
                        {stateSummary(operation.state)}
                      </span>
                    )}
                  </TableCell>
                  <TableCell className="text-muted-foreground @max-[720px]/canvas:hidden">{operationKindLabels[operation.kind]}</TableCell>
                  <TableCell className="w-12 text-center @max-[480px]/canvas:hidden">
                    {operation.keyStation && <Star className="inline size-3.5 fill-current text-foreground" aria-label="关键工位" />}
                  </TableCell>
                  <TableCell className="w-12 text-center @max-[480px]/canvas:hidden">
                    {operation.noNewMaterial && <span className="inline-block size-1.75 rounded-full bg-foreground/80" aria-label="不投料" />}
                  </TableCell>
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
          </> : (
            <Empty>
              <EmptyHeader><EmptyMedia variant="icon"><ListOrdered /></EmptyMedia><EmptyTitle>暂无工序</EmptyTitle></EmptyHeader>
            </Empty>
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
              {project.book.map((sheet, index) => (
                <TableRow key={sheet.sheetName} className={sheet.hidden ? "text-muted-foreground" : undefined}>
                  <TableCell className="w-12 text-center text-muted-foreground tabular-nums">{index + 1}</TableCell>
                  <TableCell>
                    {sheet.operationId ? (
                      <a className="hover:text-primary hover:underline" href={routeHref({ page: "operation", operationId: sheet.operationId,
                        pageId: pages.find((page) => page.sheetName === sheet.sheetName && page.operationId === sheet.operationId)?.id })}>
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
                </TableRow>
              ))}
            </TableBody>
          </Table> : (
            <Empty>
              <EmptyHeader><EmptyMedia variant="icon"><FileSpreadsheet /></EmptyMedia><EmptyTitle>暂无工作表</EmptyTitle></EmptyHeader>
            </Empty>
          )}
        </TabsContent>
        <TabsContent value="views">
          <ViewList views={project.views} pages={pages} assetUrl={assetUrl} />
        </TabsContent>
      </Tabs>
    </div>
  );
}
