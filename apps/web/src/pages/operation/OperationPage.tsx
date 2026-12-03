import { Button, EmptyState, Spinner, Tabs } from "@raystack/apsara";
import { FileText, Star } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import type { CompanyLibrary } from "../../model/CompanyLibrary";
import type { FieldRef } from "../../model/FieldRef";
import type { Finding } from "../../model/Finding";
import type { IngestRecord } from "../../model/IngestRecord";
import type { Operation } from "../../model/Operation";
import type { Page } from "../../model/Page";
import type { Project } from "../../model/Project";
import type { ReviewHistory } from "../../model/ReviewHistory";
import type { RecipeUpdate } from "../../model/RecipeUpdate";
import { FieldList } from "../../components/FieldList";
import { Section } from "../../components/Section";
import { StateBadge, stateSummary } from "../../components/StateBadge";
import { operationKindLabels, sheetKindLabels } from "../../lib/labels";
import { routeHref } from "../../lib/route";
import type { useRenderJob } from "../../lib/useRenderJob";
import { AgentPanel } from "./AgentPanel";
import { Inspector } from "./Inspector";
import { OperationStatus } from "./OperationStatus";
import { PreviewProvider } from "./preview";
import { RecipeEditor } from "./RecipeEditor";
import { RenderForm } from "./RenderForm";
import { SheetPreview } from "./SheetPreview";

type OperationPageProps = {
  project: Project;
  library: CompanyLibrary | null;
  review: ReviewHistory | null;
  pages: Page[];
  operationId?: string;
  assetUrl?: (path: string) => string;
  render?: ReturnType<typeof useRenderJob>;
  authoring?: {
    ingest: IngestRecord;
    save: (id: string, recipe: RecipeUpdate) => Promise<void>;
    locked: boolean;
  };
  /** Agent 已配置时提供；断开模型时为空，人工编审不受影响。 */
  agent?: { projectId: string; refresh: () => void };
};

/** 本页的发现：工序状态里的，加上最新修订审计中落在本页的，按编号去重。 */
function pageFindings(operation: Operation, page: Page, review: ReviewHistory | null): Finding[] {
  const fromState =
    operation.state.kind === "conflict" || operation.state.kind === "needsConfirmation" ? operation.state.findings : [];
  const latest = review?.audits.reduce<ReviewHistory["audits"][number] | undefined>(
    (best, audit) => (!best || audit.revision > best.revision ? audit : best),
    undefined,
  );
  const generatedFromCurrentPage = latest && !page.overrides.some((entry) => entry.revision > latest.revision);
  const fromAudit = generatedFromCurrentPage ? latest.findings.filter((finding) => finding.pageId === page.id) : [];
  const seen = new Set<string>();
  return [...fromState, ...fromAudit].filter((finding) => {
    if (seen.has(finding.id)) return false;
    seen.add(finding.id);
    return true;
  });
}

function OperationList({ route, activeId, pageOps }: { route: Operation[]; activeId: string; pageOps: Set<string> }) {
  const activeRef = useRef<HTMLAnchorElement>(null);
  const mounted = useRef(false);
  useEffect(() => {
    activeRef.current?.scrollIntoView({ block: mounted.current ? "nearest" : "center" });
    mounted.current = true;
  }, [activeId]);
  return (
    <nav className="op-list" aria-label="工序">
      {route.map((operation) => {
        const active = operation.id === activeId;
        return (
          <a
            key={operation.id}
            ref={active ? activeRef : undefined}
            href={routeHref({ page: "operation", operationId: operation.id })}
            className={active ? "op-item is-active" : "op-item"}
            aria-current={active ? "page" : undefined}
          >
            <span className="op-item-line">
              <code>{operation.code}</code>
              {operation.keyStation && <Star className="op-star" size={12} aria-label="关键工位" />}
              {pageOps.has(operation.id) && <FileText className="op-has-page" size={12} aria-label="有页面" />}
              <StateBadge state={operation.state} />
            </span>
            <span className="op-item-name">{operation.name}</span>
          </a>
        );
      })}
    </nav>
  );
}

function PageWorkspace({
  operation,
  page,
  project,
  library,
  review,
  assetUrl,
  authoring,
  render,
  agent,
}: {
  operation: Operation;
  page: Page;
  project: Project;
  library: CompanyLibrary | null;
  review: ReviewHistory | null;
  assetUrl?: (path: string) => string;
  authoring?: OperationPageProps["authoring"];
  render?: OperationPageProps["render"];
  agent?: OperationPageProps["agent"];
}) {
  const [selected, setSelected] = useState<FieldRef | null>(null);
  const [editing, setEditing] = useState<"recipe" | "render">();
  const [draft, setDraft] = useState<{ draft: RecipeUpdate; problem?: string }>();
  const slots = library?.layouts.find((layout) => layout.id === page.layoutId)?.map.panelSlots ?? [];
  const job = render?.job?.pageId === page.id ? render?.job : undefined;
  const findings = useMemo(() => pageFindings(operation, page, review), [operation, page, review]);
  const flagged = useMemo(() => findings.map((finding) => finding.target), [findings]);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setSelected(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  return (
    <PreviewProvider value={{ selected, select: setSelected, flagged }}>
      <div className="op-canvas">
        <SheetPreview page={page} assetUrl={assetUrl} isIngested={Boolean(authoring)} />
      </div>
      <aside className="op-side">
        {editing === "recipe" && authoring ? (
          <RecipeEditor page={page} operation={operation} route={project.route} ingest={authoring.ingest}
            locked={authoring.locked} save={(recipe) => authoring.save(page.id, recipe)}
            draft={draft?.draft} problem={draft?.problem}
            close={() => {
              setEditing(undefined);
              setDraft(undefined);
            }} />
        ) : editing === "render" && authoring && render ? (
          <RenderForm page={page} ingest={authoring.ingest} slots={slots}
            start={(order) => render.start(page.id, order)} close={() => setEditing(undefined)} />
        ) : (
          <>
            {authoring && <div className="recipe-entry flow-actions">
              <Button type="button" onClick={() => setEditing("recipe")} disabled={authoring.locked}>编制工序</Button>
              {render && slots.length > 0 && <Button type="button" variant="outline" onClick={() => setEditing("render")}
                disabled={authoring.locked}>生成工序图</Button>}
            </div>}
            {render?.pollError && (!render.job || job?.state.kind === "running") ? <div className="recipe-entry">
              <p className="flow-error" role="alert">无法查询出图进度：{render.pollError}</p>
              <Button type="button" variant="outline" onClick={render.resume}>继续查询</Button>
            </div> : job?.state.kind === "running" && <div className="recipe-entry flow-status" role="status">
              <Spinner size={2} />{job.state.stage}
            </div>}
            {job?.state.kind === "failed" && <p className="recipe-entry flow-error" role="alert">{job.state.reason}</p>}
            {job?.state.kind === "done" && job.state.findings.length > 0 && <div className="recipe-entry" role="status">
              <Section title="配图待核对">
                <ul>{job.state.findings.map((item) => <li key={item.id}>{item.message}</li>)}</ul>
              </Section>
            </div>}
            {agent && <AgentPanel projectId={agent.projectId} pageId={page.id} refresh={agent.refresh}
              openDraft={authoring && !authoring.locked ? (next, problem) => {
                setDraft({ draft: next, problem });
                setEditing("recipe");
              } : undefined} />}
            <Inspector page={page} project={project} library={library} findings={findings} selected={selected}
              onSelect={setSelected} isIngested={Boolean(authoring)} />
          </>
        )}
      </aside>
    </PreviewProvider>
  );
}

export function OperationPage({ project, library, review, pages, operationId, assetUrl, authoring, render, agent }: OperationPageProps) {
  const pagesByOperation = useMemo(() => {
    const map = new Map<string, Page[]>();
    pages.forEach((page) => map.set(page.operationId, [...(map.get(page.operationId) ?? []), page]));
    return map;
  }, [pages]);
  const fallback = project.route.find((operation) => pagesByOperation.has(operation.id)) ?? project.route[0];
  const operation = project.route.find((item) => item.id === operationId) ?? fallback;
  const [pageIndex, setPageIndex] = useState(0);
  useEffect(() => setPageIndex(0), [operation?.id]);

  if (!operation) {
    return <EmptyState className="sop-empty" icon={<FileText size={28} />} heading="没有工序" />;
  }
  const operationPages = pagesByOperation.get(operation.id) ?? [];
  const page = operationPages[pageIndex] ?? operationPages[0];
  const sheets = project.book.filter((sheet) => sheet.operationId === operation.id);
  const summary = stateSummary(operation.state);

  return (
    <div className="op-layout">
      <OperationList route={project.route} activeId={operation.id} pageOps={new Set(pagesByOperation.keys())} />
      <div className="op-center">
        <div className="op-toolbar">
          <code className="op-code">{operation.code}</code>
          <h1>{operation.name}</h1>
          <StateBadge state={operation.state} />
          {page && summary && <span className="op-summary">{summary}</span>}
          <span className="op-toolbar-spacer" />
          {operationPages.length > 1 ? (
            <Tabs value={String(pageIndex)} onValueChange={(value) => setPageIndex(Number(value))} variant="segmented" size="small">
              <Tabs.List>
                {operationPages.map((item, index) => (
                  <Tabs.Tab key={item.id} value={String(index)}>
                    {item.sheetName}
                  </Tabs.Tab>
                ))}
              </Tabs.List>
            </Tabs>
          ) : (
            page && (
              <span className="op-sheet">
                {page.sheetName} · {page.document.page}/{page.document.pages}
              </span>
            )
          )}
        </div>
        {page ? (
          <PageWorkspace key={page.id} operation={operation} page={page} project={project} library={library} review={review}
            assetUrl={assetUrl} authoring={authoring} render={render} agent={agent} />
        ) : (
          <>
            <div className="op-canvas">
              <OperationStatus operation={operation} />
            </div>
            <aside className="op-side">
              <div className="inspector">
                <Section title="工序">
                  <FieldList
                    rows={[
                      { label: "类别", value: operationKindLabels[operation.kind] },
                      { label: "关键工位", value: operation.keyStation ? "是" : "否" },
                      { label: "不投料", value: operation.noNewMaterial ? "是" : "否" },
                      {
                        label: "工作表",
                        value: sheets.map((sheet) => `${sheet.sheetName}（${sheetKindLabels[sheet.kind]}）`).join("、"),
                      },
                    ]}
                  />
                </Section>
              </div>
            </aside>
          </>
        )}
      </div>
    </div>
  );
}
