import { Badge } from "@raystack/apsara";
import type { Finding } from "../model/Finding";
import type { FieldRef } from "../model/FieldRef";
import { refLabel } from "../lib/labels";
import { SourceList } from "./SourceList";

type FindingListProps = {
  findings: Finding[];
  /** 提供时，点击发现会选中它指向的字段。 */
  onPick?: (target: FieldRef, finding: Finding) => void;
};

export function FindingList({ findings, onPick }: FindingListProps) {
  if (findings.length === 0) return <p className="sop-none">无发现</p>;
  return (
    <ul className="sop-findings">
      {[...findings].sort((a, b) => Number(b.severity === "blocking") - Number(a.severity === "blocking")).map((finding) => {
        const body = (
          <>
            <span className="sop-finding-target">
              {finding.pageId && <code>{finding.pageId}</code>}
              {refLabel(finding.target)}
              {finding.severity === "blocking" && <Badge variant="danger" size="micro">阻断</Badge>}
            </span>
            <span className="sop-finding-message">{finding.message}</span>
            {(finding.expected !== undefined || finding.actual !== undefined) && (
              <span className="sop-finding-values">
                {finding.expected !== undefined && (
                  <span>
                    依据 <b>{finding.expected || "（空）"}</b>
                  </span>
                )}
                {finding.actual !== undefined && (
                  <span>
                    文件 <b>{finding.actual || "（空）"}</b>
                  </span>
                )}
              </span>
            )}
          </>
        );
        return (
          <li key={`${finding.pageId ?? ""}:${finding.id}`} className="sop-finding">
            {onPick ? (
              <button type="button" className="sop-finding-main" onClick={() => onPick(finding.target, finding)}>
                {body}
              </button>
            ) : (
              <div className="sop-finding-main">{body}</div>
            )}
            {finding.sources.length > 0 && <SourceList sources={finding.sources} />}
          </li>
        );
      })}
    </ul>
  );
}
