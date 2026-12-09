import type { ReactNode } from "react";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

export type InspectorTab = {
  value: string;
  label: string;
  count?: number;
  content: ReactNode;
};

export function InspectorTabs({ tabs, value, change }: {
  tabs: InspectorTab[]; value: string; change: (value: string) => void;
}) {
  const current = tabs.some((tab) => tab.value === value) ? value : tabs[0]?.value;
  return <Tabs value={current} onValueChange={change} className="min-w-0 gap-0">
    <div className="overflow-x-auto border-b px-2">
      <TabsList variant="line" aria-label="检查内容">
        {tabs.map((tab) => <TabsTrigger key={tab.value} value={tab.value}>
          {tab.label}{tab.count !== undefined && <span className="text-xs tabular-nums">{tab.count}</span>}
        </TabsTrigger>)}
      </TabsList>
    </div>
    {tabs.map((tab) => <TabsContent key={tab.value} value={tab.value} className="m-0 min-w-0 p-4">
      {tab.content}
    </TabsContent>)}
  </Tabs>;
}
