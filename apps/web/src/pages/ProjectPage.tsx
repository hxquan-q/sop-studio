import { ArrowRight, EyeOff, FolderOpen, Search } from "lucide-react";
import { useMemo, useRef, useState, type Ref } from "react";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { WorkbenchPageHeader, WorkbenchState, WorkbenchStatus } from "@/components/workbench";
import { InputGroup, InputGroupAddon, InputGroupInput } from "@/components/ui/input-group";
import { Separator } from "@/components/ui/separator";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { Comment } from "../model/Comment";
import type { IngestRecord } from "../model/IngestRecord";
import type { Page } from "../model/Page";
import type { ReferenceImportDecision } from "../model/ReferenceImportDecision";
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
  allRef,
}: {
  project: Project;
  filter: StateKind | null;
  onFilter: (kind: StateKind | null) => void;
  allRef: Ref<HTMLButtonElement>;
}) {
  const counts = new Map<StateKind, number>();
  for (const { state } of project.route) counts.set(state.kind, (counts.get(state.kind) ?? 0) + 1);
  const groups = stateOrder.map((kind) => ({
    kind,
    count: counts.get(kind) ?? 0,
  })).filter((group) => group.count > 0);
  return (
    <ToggleGroup type="single" aria-label="按工序状态筛选" size="sm" spacing={0}
      value={filter ?? "all"} onValueChange={(value) => onFilter(value && value !== "all" ? value as StateKind : null)}
      className="flex w-full flex-wrap justify-start gap-0.5">
      <ToggleGroupItem ref={allRef} value="all" className="h-7 rounded-md border-0 bg-transparent px-2 text-xs data-[state=on]:bg-muted data-[state=on]:text-foreground data-[state=on]:shadow-none">全部 <span className="text-muted-foreground">{project.route.length}</span></ToggleGroupItem>
      {groups.map(({ kind, count }) => {
        const Icon = stateIcons[kind];
        return <ToggleGroupItem key={kind} value={kind} className="h-7 rounded-md border-0 bg-transparent px-2 text-xs data-[state=on]:bg-muted data-[state=on]:text-foreground data-[state=on]:shadow-none">
          <Icon className={stateTones[kind]} />{stateLabels[kind]} <span className="text-muted-foreground">{count}</span>
        </ToggleGroupItem>;
      })}
    </ToggleGroup>
  );
}

function ViewList({ views, pages, route, assetUrl }: {
  views: View[]; pages: Page[]; route: Project["route"]; assetUrl: (path: string) => string;
}) {
  const [operationFilter, setOperationFilter] = useState<string>("all");
  if (views.length === 0) return <WorkbenchState kind="empty" title="无视图" />;
  const opById = new Map(route.map((op) => [op.id, op]));
  const items = views.map((view) => {
    const uses = pages.flatMap((page) =>
      page.panels.filter((panel) => panel.viewId === view.id).map((panel) => ({ page, panel })),
    );
    const opIds = new Set(uses.map(({ page }) => page.operationId));
    return { view, uses, opIds };
  });
  const usedOperations = route.filter((op) => items.some((item) => item.opIds.has(op.id)));
  const activeFilter = operationFilter !== "all" && usedOperations.some((op) => op.id === operationFilter)
    ? operationFilter : "all";
  const visible = activeFilter === "all" ? items : items.filter((item) => item.opIds.has(activeFilter));
  return (
    <div className="grid gap-3">
      {usedOperations.length > 1 && (
        <div role="group" aria-label="按工序筛选视图" className="flex flex-wrap items-center gap-1">
          <Button type="button" size="xs" variant="outline" aria-pressed={activeFilter === "all"}
            className="rounded-full aria-pressed:border-primary aria-pressed:bg-primary-soft aria-pressed:text-primary"
            onClick={() => setOperationFilter("all")}>
            全部 {views.length}
          </Button>
          {usedOperations.map((op) => {
            const count = items.filter((item) => item.opIds.has(op.id)).length;
            return (
              <Button key={op.id} type="button" size="xs" variant="outline" aria-pressed={activeFilter === op.id}
                className="rounded-full aria-pressed:border-primary aria-pressed:bg-primary-soft aria-pressed:text-primary"
                onClick={() => setOperationFilter(activeFilter === op.id ? "all" : op.id)}>
                <code className="font-mono text-[11px]">{op.code}</code>
                <span>{op.name}</span>
                <span className="text-muted-foreground tabular-nums">{count}</span>
              </Button>
            );
          })}
        </div>
      )}
      <ul className="grid grid-cols-[repeat(auto-fill,minmax(min(100%,15rem),1fr))] gap-3">
        {visible.map(({ view, uses }) => {
          const asset =
            view.source.kind === "historical" || view.source.kind === "fixedAsset" ? view.source.asset : uses[0]?.panel.image;
          return (
            <li key={view.id} className="grid gap-2.5 rounded-lg border border-border bg-card p-3">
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
                    {uses.map(({ page, panel }) => {
                      const op = opById.get(page.operationId);
                      return (
                        <a key={panel.id} className="text-primary hover:underline" href={routeHref({ page: "operation", operationId: page.operationId, pageId: page.id })}>
                          {op ? `${op.code} · ` : ""}{page.sheetName}
                        </a>
                      );
                    })}
                  </div>
                )}
              </div>
            </li>
          );
        })}
      </ul>
    </div>
  );
}

export function ProjectPage({ project, pages, assetUrl = fixtureUrl, comments = [], sources }: {
  project: Project;
  pages: Page[];
  assetUrl?: (path: string) => string;
  comments?: Comment[];
  sources?: { folder?: FolderView; archived: boolean; ingest?: IngestRecord; referenceDecision?: ReferenceImportDecision; onRelocate: () => void; disabled: boolean };
}) {
  const [filter, setFilter] = useState<StateKind | null>(null);
  const [query, setQuery] = useState("");
  const [tab, setTab] = useState("route");
  const allFilter = useRef<HTMLButtonElement>(null);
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
    <div className="mx-auto flex min-h-full w-full max-w-6xl flex-col gap-5 bg-background px-4 py-5 @min-[40rem]/canvas:px-6">
      <WorkbenchPageHeader title={project.name} titleId="project-overview-title" className="[&_h1]:text-lg/7"
        meta={<dl className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-1">
          {project.model && <div className="flex min-w-0 flex-wrap gap-x-1.5">
            <dt>型号</dt><dd className="font-mono text-foreground wrap-anywhere">{project.model}</dd>
          </div>}
          {project.revision && <div className="flex min-w-0 flex-wrap gap-x-1.5">
            <dt>版本</dt><dd className="font-mono text-foreground wrap-anywhere">{project.revision}</dd>
          </div>}
          {project.folder && <div className="flex min-w-0 items-baseline gap-1.5 max-sm:basis-full">
            <dt className="flex shrink-0 items-center gap-1"><FolderOpen aria-hidden="true" className="size-3.5" />目录</dt>
            <dd className="min-w-0 wrap-anywhere">{project.folder}</dd>
          </div>}
        </dl>}
        actions={activeRoute && <Button asChild size="sm">
          <a href={routeHref({ page: "operation" })}>进入工序 <ArrowRight data-icon="inline-end" /></a>
        </Button>} />
      {sources && <SourceWorkbench {...sources} project={project} />}
      <Tabs value={tab} onValueChange={setTab} className="min-w-0 gap-2">
        <TabsList variant="line" aria-label="项目内容" className="max-w-full">
          <TabsTrigger value="route">工艺路线 <span className="inline-flex min-w-4 items-center justify-center rounded-full bg-muted px-1.5 text-[11px] leading-4 text-muted-foreground tabular-nums">{project.route.length}</span></TabsTrigger>
          <TabsTrigger value="book">工作簿 <span className="inline-flex min-w-4 items-center justify-center rounded-full bg-muted px-1.5 text-[11px] leading-4 text-muted-foreground tabular-nums">{project.book.length}</span></TabsTrigger>
          <TabsTrigger value="views">视图 <span className="inline-flex min-w-4 items-center justify-center rounded-full bg-muted px-1.5 text-[11px] leading-4 text-muted-foreground tabular-nums">{project.views.length}</span></TabsTrigger>
        </TabsList>
        <TabsContent value="route" className="overflow-hidden rounded-lg border border-border bg-card">
          {activeRoute ? <>
          <div className="flex flex-wrap items-center justify-between gap-1 bg-muted/20 px-2 py-1.5">
            <div className="min-w-0"><StateOverview project={project} filter={selectedState} onFilter={setFilter} allRef={allFilter} /></div>
            <InputGroup className="mx-1 my-0.5 w-full @min-[40rem]/canvas:w-52">
              <InputGroupAddon><Search aria-hidden="true" /></InputGroupAddon>
              <InputGroupInput aria-label="查找工序号或名称" placeholder="查找工序号或名称" value={query} onChange={(e) => setQuery(e.target.value)} />
            </InputGroup>
          </div>
          <Separator />
          <Table aria-label="工艺路线">
            <TableHeader>
              <TableRow>
                <TableHead scope="col">工序号 / 名称</TableHead>
                <TableHead scope="col" className="@max-[720px]/canvas:hidden">类别</TableHead>
                <TableHead scope="col">状态</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {rows.map((operation) => (
                <TableRow
                  key={operation.id}
                  className="cursor-pointer"
                  onClick={() => navigate({ page: "operation", operationId: operation.id })}
                >
                  <TableCell className="w-full max-w-0 whitespace-normal">
                    <div className="grid min-w-0 gap-1 @min-[34rem]/canvas:grid-cols-[5rem_minmax(0,1fr)]">
                      <a
                        className="col-span-full grid min-w-0 items-baseline gap-x-1 gap-y-0.5 rounded-sm hover:text-primary hover:underline focus-visible:ring-2 focus-visible:ring-ring @min-[34rem]/canvas:grid-cols-subgrid"
                        aria-label={`打开工序 ${operation.code} ${operation.name}`}
                        href={routeHref({ page: "operation", operationId: operation.id })}
                        onClick={(event) => event.stopPropagation()}
                      >
                        <code className="text-xs font-semibold text-primary wrap-anywhere">{operation.code}</code>
                        <span className="font-medium wrap-anywhere">{operation.name}</span>
                      </a>
                      {(operation.keyStation || operation.noNewMaterial) && <div className="flex flex-wrap gap-1 @min-[34rem]/canvas:col-start-2">
                        {operation.keyStation && <WorkbenchStatus tone="info">关键工位</WorkbenchStatus>}
                        {operation.noNewMaterial && <WorkbenchStatus>不投料</WorkbenchStatus>}
                      </div>}
                      {stateSummary(operation.state) && (
                        <span className={cn("text-xs wrap-anywhere @min-[34rem]/canvas:col-start-2", stateTones[operation.state.kind])}>
                          {stateSummary(operation.state)}
                        </span>
                      )}
                    </div>
                  </TableCell>
                  <TableCell className="text-muted-foreground @max-[720px]/canvas:hidden">{operationKindLabels[operation.kind]}</TableCell>
                  <TableCell>
                    <div className="flex flex-col items-start gap-1.5 @min-[34rem]/canvas:flex-row @min-[34rem]/canvas:items-center">
                      <StateBadge state={operation.state} />
                      <CommentCount count={openCount(comments, pageIds.get(operation.id) ?? [])} />
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
          {rows.length === 0 && <WorkbenchState kind="empty" title="没有匹配的工序" actions={<Button size="sm" variant="outline"
            onClick={() => { setQuery(""); setFilter(null); allFilter.current?.focus(); }}>清除筛选</Button>} />}
          </> : (
            <WorkbenchState kind="empty" title="暂无工序"
              description="导入工艺路线后，工序会在这里显示。" />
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
                const op = sheet.operationId ? project.route.find((item) => item.id === sheet.operationId) : undefined;
                return <TableRow key={`${sheet.operationId ?? ""}:${sheet.sheetName}:${index}`} className={sheet.hidden ? "text-muted-foreground" : undefined}>
                  <TableCell className="w-12 text-center text-muted-foreground tabular-nums">{index + 1}</TableCell>
                  <TableCell>
                    <div className="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-0.5">
                      {op && <code className="shrink-0 font-mono text-xs text-muted-foreground">{op.code}</code>}
                      {page ? (
                        <a className="hover:text-primary hover:underline" href={routeHref({ page: "operation", operationId: page.operationId, pageId: page.id })}>
                          {sheet.sheetName}
                        </a>
                      ) : (
                        sheet.sheetName
                      )}
                    </div>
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
          <ViewList views={project.views} pages={pages} route={project.route} assetUrl={assetUrl} />
        </TabsContent>
      </Tabs>
    </div>
  );
}
