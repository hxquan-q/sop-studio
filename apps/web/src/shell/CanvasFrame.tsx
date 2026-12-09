import { ClipboardCheck, FolderOpen, ListOrdered } from "lucide-react";
import { useEffect, useRef, type ReactNode } from "react";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { navigate, useRoute, type Route } from "../lib/route";

export type CanvasView = "project" | "operation" | "review";
type CanvasRoute = Extract<Route, { page: CanvasView }>;

export function isCanvasRoute(route: Route): route is CanvasRoute {
  return route.page === "project" || route.page === "operation" || route.page === "review";
}

export function useCanvasNav() {
  const route = useRoute();
  const lastOperation = useRef<Extract<Route, { page: "operation" }> | undefined>(undefined);
  const lastRevision = useRef<Extract<Route, { page: "review" }> | undefined>(undefined);
  const lastWorkspace = useRef<CanvasRoute>({ page: "project" });
  useEffect(() => {
    // 浏览器返回默认工序页也是一次导航，不应保留刚离开的续页。
    if (route.page === "operation") lastOperation.current = route;
    if (route.page === "review") lastRevision.current = route;
    if (isCanvasRoute(route)) lastWorkspace.current = route;
  }, [route]);

  function visit(view: CanvasView) {
    navigate(view === "operation" ? lastOperation.current ?? { page: view }
      : view === "review" ? lastRevision.current ?? { page: view } : { page: "project" });
  }

  return { route, visit, backToWorkspace: () => navigate(lastWorkspace.current) };
}

export function CanvasFrame({ route, tabbed, onView, title, accessory, describedBy, children }: {
  route: Route;
  tabbed: boolean;
  onView: (view: CanvasView) => void;
  title?: string;
  accessory?: ReactNode;
  describedBy?: string;
  children: ReactNode;
}) {
  const frame = (
    <>
      <header className="flex h-10 shrink-0 items-center gap-2 border-b bg-background px-2 sm:px-3">
        {tabbed ? (
          <TabsList variant="line" aria-label="SOP 工作区" className="max-w-full gap-0 px-0 sm:gap-2">
            <TabsTrigger value="project" className="gap-1.5 px-2 data-active:text-primary">
              <FolderOpen aria-hidden="true" className="size-3.5" />资料
            </TabsTrigger>
            <TabsTrigger value="operation" className="gap-1.5 px-2 data-active:text-primary">
              <ListOrdered aria-hidden="true" className="size-3.5" />工序
            </TabsTrigger>
            <TabsTrigger value="review" className="gap-1.5 px-2 data-active:text-primary">
              <ClipboardCheck aria-hidden="true" className="size-3.5" />生成与复审
            </TabsTrigger>
          </TabsList>
        ) : (
          <h2 className="min-w-0 truncate px-1 text-sm font-semibold">{title}</h2>
        )}
        {accessory && <div className="ml-auto flex min-w-0 items-center gap-2">{accessory}</div>}
      </header>
      <main id="workbench-canvas" tabIndex={-1} aria-label={route.page === "settings" ? "模型设置" : "画布内容"}
        aria-describedby={describedBy}
        className="@container/canvas min-h-0 flex-1 overflow-auto focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-ring">
        {tabbed ? <TabsContent value={route.page} className="h-full min-h-0">{children}</TabsContent> : children}
      </main>
    </>
  );
  return tabbed
    ? <Tabs value={route.page} onValueChange={(value) => onView(value as CanvasView)} activationMode="manual"
      className="h-full min-h-0 gap-0 bg-canvas">{frame}</Tabs>
    : <div className="flex h-full min-h-0 flex-col bg-canvas">{frame}</div>;
}
