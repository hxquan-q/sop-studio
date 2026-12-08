import { EyeOff, Star } from "lucide-react";
import { useMemo, useState } from "react";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Toggle } from "@/components/ui/toggle";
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
import { CommentCount, openCount } from "./operation/CommentSection";

/** 只列出少量工序时直接给出工序号，多了只计数。 */
const LIST_CODES_UP_TO = 4;

/** 每种状态的色对：进度条、图标与工序号、按下的统计、表格里的摘要。 */
const stateTones: Record<StateKind, { bar: string; text: string; pressed: string; detail: string }> = {
  generating: { bar: "bg-primary", text: "text-primary", pressed: "data-[state=on]:bg-primary-soft", detail: "text-primary" },
  failed: { bar: "bg-destructive", text: "text-destructive", pressed: "data-[state=on]:bg-destructive-soft", detail: "text-destructive" },
  conflict: { bar: "bg-conflict", text: "text-conflict", pressed: "data-[state=on]:bg-conflict-soft", detail: "text-conflict" },
  needsConfirmation: { bar: "bg-warning", text: "text-warning", pressed: "data-[state=on]:bg-warning-soft", detail: "text-warning" },
  readyForReview: { bar: "bg-review", text: "text-review", pressed: "data-[state=on]:bg-review-soft", detail: "text-muted-foreground" },
  signed: { bar: "bg-success", text: "text-success", pressed: "data-[state=on]:bg-success-soft", detail: "text-muted-foreground" },
  draft: { bar: "bg-muted-foreground/50", text: "text-muted-foreground", pressed: "data-[state=on]:bg-muted", detail: "text-muted-foreground" },
};

const statClass = "h-auto w-full flex-col items-stretch gap-0.5 border border-transparent px-2.5 py-2 text-left font-normal disabled:opacity-100 data-[state=on]:border-input";
const statLabelClass = "flex items-center gap-1.5 text-muted-foreground";
const statCountClass = "text-base font-semibold text-foreground";

function StateOverview({
  project,
  filter,
  onFilter,
}: {
  project: Project;
  filter: StateKind | null;
  onFilter: (kind: StateKind | null) => void;
}) {
  const groups = stateOrder.map((kind) => ({
    kind,
    operations: project.route.filter((operation) => operation.state.kind === kind),
  }));
  const total = project.route.length;
  return (
    <section className="rounded-lg border bg-card p-4" aria-label="工序状态">
      <div className="flex h-2.5 gap-0.5 overflow-hidden rounded-full">
        {groups
          .filter((group) => group.operations.length > 0)
          .map((group) => (
            <span
              key={group.kind}
              className={cn("min-w-1.5", stateTones[group.kind].bar)}
              style={{ flexGrow: group.operations.length }}
              title={`${stateLabels[group.kind]} ${group.operations.length}`}
            />
          ))}
      </div>
      <div className="mt-3.5 grid grid-cols-8 gap-2">
        <Toggle className={cn(statClass, "data-[state=on]:bg-muted")} pressed={filter === null} onPressedChange={() => onFilter(null)}>
          <span className={statLabelClass}>全部</span>
          <span className={statCountClass}>{total}</span>
        </Toggle>
        {groups.map(({ kind, operations }) => {
          const Icon = stateIcons[kind];
          const tone = stateTones[kind];
          return (
            <div key={kind} className="grid content-start gap-1.5 data-empty:opacity-45" data-empty={operations.length === 0 || undefined}>
              <Toggle
                className={cn(statClass, tone.pressed)}
                pressed={filter === kind}
                disabled={operations.length === 0}
                onPressedChange={() => onFilter(filter === kind ? null : kind)}
              >
                <span className={statLabelClass}>
                  <Icon className={cn("size-3.5", tone.text)} />
                  {stateLabels[kind]}
                </span>
                <span className={statCountClass}>{operations.length}</span>
              </Toggle>
              {operations.length > 0 && operations.length <= LIST_CODES_UP_TO && (
                <span className="flex flex-wrap gap-x-2 gap-y-1 px-2.5 font-mono text-xs">
                  {operations.map((operation) => (
                    <a key={operation.id} className={cn("hover:underline", tone.text)} href={routeHref({ page: "operation", operationId: operation.id })}>
                      {operation.code}
                    </a>
                  ))}
                </span>
              )}
            </div>
          );
        })}
      </div>
    </section>
  );
}

function ViewList({ views, pages, assetUrl }: { views: View[]; pages: Page[]; assetUrl: (path: string) => string }) {
  if (views.length === 0) return <p className="text-sm text-muted-foreground">无视图</p>;
  return (
    <ul className="grid gap-3">
      {views.map((view) => {
        const uses = pages.flatMap((page) =>
          page.panels.filter((panel) => panel.viewId === view.id).map((panel) => ({ page, panel })),
        );
        const asset =
          view.source.kind === "historical" || view.source.kind === "fixedAsset" ? view.source.asset : uses[0]?.panel.image;
        return (
          <li key={view.id} className="grid gap-2.5 rounded-lg border p-3">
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
                    <a key={panel.id} className="text-primary hover:underline" href={routeHref({ page: "operation", operationId: page.operationId })}>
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

export function ProjectPage({ project, pages, assetUrl = fixtureUrl, comments = [] }: {
  project: Project;
  pages: Page[];
  assetUrl?: (path: string) => string;
  comments?: Comment[];
}) {
  const [filter, setFilter] = useState<StateKind | null>(null);
  const [sideTab, setSideTab] = useState("book");
  const rows = useMemo(
    () => (filter ? project.route.filter((operation) => operation.state.kind === filter) : project.route),
    [project.route, filter],
  );
  return (
    <div className="grid h-full grid-cols-[minmax(0,1fr)_380px] @max-[880px]/canvas:grid-cols-1 @max-[880px]/canvas:grid-rows-[minmax(0,1fr)_auto]">
      <div className="overflow-auto bg-canvas px-6 pt-5 pb-8">
        <StateOverview project={project} filter={filter} onFilter={setFilter} />
        <div className="mt-4 overflow-hidden rounded-lg border bg-card">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>工序号</TableHead>
                <TableHead>名称</TableHead>
                <TableHead>类别</TableHead>
                <TableHead className="w-14 text-center">关键</TableHead>
                <TableHead className="w-14 text-center">不投料</TableHead>
                <TableHead>状态</TableHead>
                <TableHead>详情</TableHead>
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
                      className="font-mono font-semibold text-foreground hover:text-primary"
                      href={routeHref({ page: "operation", operationId: operation.id })}
                      onClick={(event) => event.stopPropagation()}
                    >
                      {operation.code}
                    </a>
                  </TableCell>
                  <TableCell>{operation.name}</TableCell>
                  <TableCell className="text-muted-foreground">{operationKindLabels[operation.kind]}</TableCell>
                  <TableCell className="w-14 text-center">
                    {operation.keyStation && <Star className="inline size-3.5 fill-current text-foreground" aria-label="关键工位" />}
                  </TableCell>
                  <TableCell className="w-14 text-center">
                    {operation.noNewMaterial && <span className="inline-block size-1.75 rounded-full bg-foreground/80" aria-label="不投料" />}
                  </TableCell>
                  <TableCell>
                    <div className="flex items-center gap-1.5">
                      <StateBadge state={operation.state} />
                      <CommentCount count={openCount(comments, pages.filter((page) => page.operationId === operation.id).map((page) => page.id))} />
                    </div>
                  </TableCell>
                  <TableCell className={cn("max-w-80 truncate", stateTones[operation.state.kind].detail)}>{stateSummary(operation.state)}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      </div>
      <aside className="flex min-h-0 flex-col overflow-auto border-l bg-card p-4 @max-[880px]/canvas:max-h-[45vh] @max-[880px]/canvas:border-t @max-[880px]/canvas:border-l-0">
        <Tabs value={sideTab} onValueChange={setSideTab} className="gap-3">
          <TabsList>
            <TabsTrigger value="book">工作簿 {project.book.length}</TabsTrigger>
            <TabsTrigger value="views">视图 {project.views.length}</TabsTrigger>
          </TabsList>
          <TabsContent value="book">
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead className="h-8 w-10 px-1 text-center text-muted-foreground">#</TableHead>
                  <TableHead className="h-8 px-1 text-muted-foreground">工作表</TableHead>
                  <TableHead className="h-8 px-1 text-muted-foreground">类型</TableHead>
                  <TableHead className="h-8 w-10 px-1 text-center text-muted-foreground">隐藏</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {project.book.map((sheet, index) => (
                  <TableRow key={sheet.sheetName} className={sheet.hidden ? "text-muted-foreground" : undefined}>
                    <TableCell className="w-10 px-1 py-1.5 text-center text-muted-foreground">{index + 1}</TableCell>
                    <TableCell className="px-1 py-1.5">
                      {sheet.operationId ? (
                        <a className="hover:text-primary hover:underline" href={routeHref({ page: "operation", operationId: sheet.operationId })}>
                          {sheet.sheetName}
                        </a>
                      ) : (
                        sheet.sheetName
                      )}
                    </TableCell>
                    <TableCell className="px-1 py-1.5 text-muted-foreground">{sheetKindLabels[sheet.kind]}</TableCell>
                    <TableCell className="w-10 px-1 py-1.5 text-center text-muted-foreground">
                      {sheet.hidden && <EyeOff className="inline size-3.5" aria-label="隐藏" />}
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </TabsContent>
          <TabsContent value="views">
            <ViewList views={project.views} pages={pages} assetUrl={assetUrl} />
          </TabsContent>
        </Tabs>
      </aside>
    </div>
  );
}
