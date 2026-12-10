import { FileSpreadsheet, Settings2 } from "lucide-react";
import { useEffect, useRef, type ReactNode } from "react";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { navigate, useRoute, type Route } from "../lib/route";

/** 画布只有两块：工作簿和设置。资料、复审、版式和模型设置都属于设置区。 */
export type CanvasArea = "workbook" | "settings";
type WorkbookRoute = Extract<Route, { page: "operation" }>;
type SettingsRoute = Exclude<Route, WorkbookRoute>;

export function canvasArea(route: Route): CanvasArea {
  return route.page === "operation" ? "workbook" : "settings";
}

export function useCanvasNav() {
  const route = useRoute();
  const lastWorkbook = useRef<WorkbookRoute>({ page: "operation" });
  const lastSettings = useRef<SettingsRoute>({ page: "project" });
  useEffect(() => {
    // 浏览器返回默认工序页也是一次导航，不应保留刚离开的续页。
    if (route.page === "operation") lastWorkbook.current = route;
    else lastSettings.current = route;
  }, [route]);

  function visit(area: CanvasArea) {
    navigate(area === "workbook" ? lastWorkbook.current : lastSettings.current);
  }

  return { route, visit };
}

export function CanvasFrame({ route, settingsLabel, onView, accessory, describedBy, nav, children }: {
  route: Route;
  settingsLabel: string;
  onView: (area: CanvasArea) => void;
  accessory?: ReactNode;
  describedBy?: string;
  nav?: ReactNode;
  children: ReactNode;
}) {
  const area = canvasArea(route);
  return (
    <Tabs value={area} onValueChange={(value) => onView(value as CanvasArea)} activationMode="manual"
      className="@container/frame h-full min-h-0 gap-0 bg-canvas">
      <header className="flex h-10 shrink-0 items-center gap-2 border-b bg-background px-2 sm:px-3">
        <TabsList variant="line" aria-label="画布" className="max-w-full gap-0 px-0 sm:gap-2">
          <TabsTrigger value="workbook" className="gap-1.5 px-2 data-active:text-primary">
            <FileSpreadsheet aria-hidden="true" className="size-3.5" />工作簿
          </TabsTrigger>
          <TabsTrigger value="settings" className="gap-1.5 px-2 data-active:text-primary">
            <Settings2 aria-hidden="true" className="size-3.5" />{settingsLabel}
          </TabsTrigger>
        </TabsList>
        {accessory && <div className="ml-auto flex min-w-0 items-center gap-2">{accessory}</div>}
      </header>
      <TabsContent value={area} className="flex min-h-0 flex-col @min-[44rem]/frame:flex-row">
        {nav}
        <main id="workbench-canvas" tabIndex={-1} aria-label={route.page === "settings" ? "模型设置" : "画布内容"}
          aria-describedby={describedBy}
          className="@container/canvas min-h-0 min-w-0 flex-1 overflow-auto focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-ring">
          {children}
        </main>
      </TabsContent>
    </Tabs>
  );
}
