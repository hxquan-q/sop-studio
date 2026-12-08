import { Badge } from "@/components/ui/badge";
import type { Source } from "../model/Source";
import { sourceKindLabels } from "../lib/labels";

export function SourceList({ sources }: { sources: Source[] }) {
  if (sources.length === 0) return <p className="text-xs text-muted-foreground">未记录来源</p>;
  return (
    <ul className="flex flex-col gap-1.5">
      {sources.map((source, index) => (
        <li key={`${source.kind}-${source.reference}-${index}`} className="flex flex-wrap items-baseline gap-x-2 gap-y-1 text-xs">
          <Badge variant="secondary">{sourceKindLabels[source.kind]}</Badge>
          <code className="font-mono wrap-anywhere">{source.reference}</code>
          {source.note && <span className="basis-full text-muted-foreground">{source.note}</span>}
        </li>
      ))}
    </ul>
  );
}
