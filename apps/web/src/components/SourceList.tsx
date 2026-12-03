import type { Source } from "../model/Source";
import { sourceKindLabels } from "../lib/labels";

export function SourceList({ sources }: { sources: Source[] }) {
  if (sources.length === 0) return <p className="sop-none">未记录来源</p>;
  return (
    <ul className="sop-sources">
      {sources.map((source, index) => (
        <li key={`${source.kind}-${source.reference}-${index}`}>
          <span className="sop-source-kind">{sourceKindLabels[source.kind]}</span>
          <code>{source.reference}</code>
          {source.note && <span className="sop-source-note">{source.note}</span>}
        </li>
      ))}
    </ul>
  );
}
