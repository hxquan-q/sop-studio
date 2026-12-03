import { EmptyState, Spinner, Tabs, Theme } from "@raystack/apsara";
import { FileSearch } from "lucide-react";
import { useEffect, useRef } from "react";
import { useFixtures } from "./data/fixtures";
import { navigate, useRoute, type Route } from "./lib/route";
import { ProjectPage } from "./pages/ProjectPage";
import { OperationPage } from "./pages/operation/OperationPage";
import { ReviewPage } from "./pages/ReviewPage";

function Missing({ file }: { file: string }) {
  return (
    <EmptyState
      className="sop-empty"
      icon={<FileSearch size={28} strokeWidth={1.6} />}
      heading={`未读取到${file === "project.json" ? "项目" : "签审"}数据`}
      subHeading={file}
    />
  );
}

export function App() {
  const fixtures = useFixtures();
  const route = useRoute();
  const lastOperation = useRef<string | undefined>(undefined);
  const lastRevision = useRef<number | undefined>(undefined);
  useEffect(() => {
    if (route.page === "operation" && route.operationId) lastOperation.current = route.operationId;
    if (route.page === "review" && route.revision !== undefined) lastRevision.current = route.revision;
  }, [route]);

  const go = (page: string) => {
    const next: Route =
      page === "operation"
        ? { page, operationId: lastOperation.current }
        : page === "review"
          ? { page, revision: lastRevision.current }
          : { page: "project" };
    navigate(next);
  };

  const project = fixtures?.project ?? null;
  let body;
  if (!fixtures) {
    body = (
      <div className="sop-loading">
        <Spinner size={3} aria-label="读取中" />
      </div>
    );
  } else if (!project) {
    body = <Missing file="project.json" />;
  } else if (route.page === "operation") {
    body = (
      <OperationPage
        project={project}
        library={fixtures.library}
        review={fixtures.review?.history ?? null}
        pages={fixtures.pages}
        operationId={route.operationId}
      />
    );
  } else if (route.page === "review") {
    body = fixtures.review ? (
      <ReviewPage review={fixtures.review} pages={fixtures.pages} revision={route.revision} />
    ) : (
      <Missing file="review.json" />
    );
  } else {
    body = <ProjectPage project={project} pages={fixtures.pages} />;
  }

  return (
    <Theme value={{ appearance: "light" }} className="sop-app">
      <header className="sop-topbar">
        <div className="sop-brand">
          <span className="sop-brand-name">{project?.name ?? "SOP Studio"}</span>
          {project && (
            <span className="sop-brand-meta">
              <code>{project.model}</code>
              {project.revision}
            </span>
          )}
        </div>
        <Tabs value={route.page} onValueChange={(value) => go(String(value))} variant="segmented" className="sop-nav">
          <Tabs.List>
            <Tabs.Tab value="project">项目</Tabs.Tab>
            <Tabs.Tab value="operation">工序编审</Tabs.Tab>
            <Tabs.Tab value="review">签审</Tabs.Tab>
          </Tabs.List>
        </Tabs>
      </header>
      <main className="sop-main">{body}</main>
    </Theme>
  );
}
