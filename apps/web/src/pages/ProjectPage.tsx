import { Table, Tabs } from "@raystack/apsara";
import { EyeOff, Star } from "lucide-react";
import { useMemo, useState } from "react";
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
    <section className="state-overview" aria-label="工序状态">
      <div className="state-bar">
        {groups
          .filter((group) => group.operations.length > 0)
          .map((group) => (
            <span
              key={group.kind}
              className={`state-seg state-${group.kind}`}
              style={{ flexGrow: group.operations.length }}
              title={`${stateLabels[group.kind]} ${group.operations.length}`}
            />
          ))}
      </div>
      <div className="state-legend">
        <button type="button" className="state-stat" aria-pressed={filter === null} onClick={() => onFilter(null)}>
          <span className="state-stat-label">全部</span>
          <span className="state-stat-count">{total}</span>
        </button>
        {groups.map(({ kind, operations }) => {
          const Icon = stateIcons[kind];
          return (
            <div key={kind} className={`state-stat-wrap state-${kind}`} data-empty={operations.length === 0 || undefined}>
              <button
                type="button"
                className="state-stat"
                aria-pressed={filter === kind}
                disabled={operations.length === 0}
                onClick={() => onFilter(filter === kind ? null : kind)}
              >
                <span className="state-stat-label">
                  <Icon size={13} strokeWidth={2.2} className="state-icon" />
                  {stateLabels[kind]}
                </span>
                <span className="state-stat-count">{operations.length}</span>
              </button>
              {operations.length > 0 && operations.length <= LIST_CODES_UP_TO && (
                <span className="state-codes">
                  {operations.map((operation) => (
                    <a key={operation.id} href={routeHref({ page: "operation", operationId: operation.id })}>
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
  if (views.length === 0) return <p className="sop-none">无视图</p>;
  return (
    <ul className="view-list">
      {views.map((view) => {
        const uses = pages.flatMap((page) =>
          page.panels.filter((panel) => panel.viewId === view.id).map((panel) => ({ page, panel })),
        );
        const asset =
          view.source.kind === "historical" || view.source.kind === "fixedAsset" ? view.source.asset : uses[0]?.panel.image;
        return (
          <li key={view.id} className="view-item">
            <div className="view-thumb">{asset ? <img src={assetUrl(asset)} alt="" loading="lazy" /> : null}</div>
            <div className="view-body">
              <div className="view-title">
                <code>{view.id}</code>
                <span>{viewPurposeLabels[view.purpose]}</span>
                <span className={`view-source view-source--${view.source.kind}`}>{viewSourceLabels[view.source.kind]}</span>
              </div>
              {view.source.kind === "historical" && <p className="view-reason">{view.source.reason}</p>}
              {uses.length > 0 && (
                <div className="view-uses">
                  {uses.map(({ page, panel }) => (
                    <a key={panel.id} href={routeHref({ page: "operation", operationId: page.operationId })}>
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
    <div className="project-layout">
      <div className="project-main">
        <StateOverview project={project} filter={filter} onFilter={setFilter} />
        <Table className="route-table">
          <Table.Header>
            <Table.Row>
              <Table.Head>工序号</Table.Head>
              <Table.Head>名称</Table.Head>
              <Table.Head>类别</Table.Head>
              <Table.Head className="col-flag">关键</Table.Head>
              <Table.Head className="col-flag">不投料</Table.Head>
              <Table.Head>状态</Table.Head>
              <Table.Head>详情</Table.Head>
            </Table.Row>
          </Table.Header>
          <Table.Body>
            {rows.map((operation) => (
              <Table.Row
                key={operation.id}
                interactive
                onClick={() => navigate({ page: "operation", operationId: operation.id })}
              >
                <Table.Cell>
                  <a
                    className="route-code"
                    href={routeHref({ page: "operation", operationId: operation.id })}
                    onClick={(event) => event.stopPropagation()}
                  >
                    {operation.code}
                  </a>
                </Table.Cell>
                <Table.Cell>{operation.name}</Table.Cell>
                <Table.Cell className="muted">{operationKindLabels[operation.kind]}</Table.Cell>
                <Table.Cell className="col-flag">
                  {operation.keyStation && <Star size={14} className="op-star" aria-label="关键工位" />}
                </Table.Cell>
                <Table.Cell className="col-flag">{operation.noNewMaterial && <span className="flag-dot" aria-label="不投料" />}</Table.Cell>
                <Table.Cell>
                  <StateBadge state={operation.state} />
                  <CommentCount count={openCount(comments, pages.filter((page) => page.operationId === operation.id).map((page) => page.id))} />
                </Table.Cell>
                <Table.Cell className={`route-detail state-${operation.state.kind}`}>{stateSummary(operation.state)}</Table.Cell>
              </Table.Row>
            ))}
          </Table.Body>
        </Table>
      </div>
      <aside className="project-side">
        <Tabs value={sideTab} onValueChange={(value) => setSideTab(String(value))} variant="segmented" size="small">
          <Tabs.List>
            <Tabs.Tab value="book">工作簿 {project.book.length}</Tabs.Tab>
            <Tabs.Tab value="views">视图 {project.views.length}</Tabs.Tab>
          </Tabs.List>
          <Tabs.Content value="book">
            <table className="book-table">
              <thead>
                <tr>
                  <th className="col-seq">#</th>
                  <th>工作表</th>
                  <th>类型</th>
                  <th className="col-flag">隐藏</th>
                </tr>
              </thead>
              <tbody>
                {project.book.map((sheet, index) => (
                  <tr key={sheet.sheetName} className={sheet.hidden ? "is-hidden" : undefined}>
                    <td className="col-seq">{index + 1}</td>
                    <td>
                      {sheet.operationId ? (
                        <a href={routeHref({ page: "operation", operationId: sheet.operationId })}>{sheet.sheetName}</a>
                      ) : (
                        sheet.sheetName
                      )}
                    </td>
                    <td className="muted">{sheetKindLabels[sheet.kind]}</td>
                    <td className="col-flag">{sheet.hidden && <EyeOff size={14} aria-label="隐藏" />}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </Tabs.Content>
          <Tabs.Content value="views">
            <ViewList views={project.views} pages={pages} assetUrl={assetUrl} />
          </Tabs.Content>
        </Tabs>
      </aside>
    </div>
  );
}
