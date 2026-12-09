import { FileCheck2 } from "lucide-react";
import { useId, useLayoutEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { readRevisionReceipt, type ReceiptIssue, type ReceiptScope } from "../../lib/revisionReceipt";

const issueText: Record<ReceiptIssue, string> = {
  unsupported: "当前服务版本不提供归档凭证，原有 XLSX 下载入口不受影响。",
  missingRevision: "找不到所选修订的归档记录。请刷新复审页确认修订。",
  archiveUnavailable: "归档工作簿读不到，凭证和 XLSX 均无法下载。请从备份恢复该修订的原件。",
  archiveMismatch: "归档工作簿摘要校验未通过，凭证和 XLSX 均无法下载。请从备份恢复该修订的原件。",
  forbidden: "当前无法读取此归档凭证。请确认你能访问所选项目与修订。",
  unexpectedReceipt: "返回的凭证与当前项目或修订归档信息不一致，未下载。请刷新复审页后再试。",
  unsupportedFormat: "服务返回了无法识别的归档凭证格式，未下载。",
  unavailable: "暂时读不到归档凭证。请重试。",
};

type Feedback = { message: string; tone: "status" | "alert" };

function saveReceipt(file: Blob, revision: number) {
  const url = URL.createObjectURL(file);
  const link = document.createElement("a");
  link.href = url;
  link.download = `revision-${revision}-receipt.json`;
  link.hidden = true;
  try {
    document.body.appendChild(link);
    link.click();
  } finally {
    link.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 0);
  }
}

export function RevisionReceiptDownload(scope: ReceiptScope) {
  const help = useId();
  const request = useRef<AbortController>(null);
  const [reading, setReading] = useState(false);
  const [feedback, setFeedback] = useState<Feedback>();
  // The parent keys this component by project, revision and archive identity.
  // Switching either while a read is pending must not start a stale download.
  useLayoutEffect(() => () => request.current?.abort(), []);

  async function download() {
    if (request.current) return;
    const abort = new AbortController();
    request.current = abort;
    setFeedback(undefined);
    setReading(true);
    try {
      const result = await readRevisionReceipt(scope, abort.signal);
      if (abort.signal.aborted) return;
      if (result.kind !== "ready") {
        setFeedback({ message: issueText[result.kind], tone: result.kind === "unsupported" ? "status" : "alert" });
        return;
      }
      saveReceipt(result.file, scope.revision);
      setFeedback({ tone: "status", message: result.observed
        ? "已请求下载。凭证记录归档摘要、工作表和内嵌图位。"
        : "已请求下载。凭证记录归档摘要，未读取工作表或图位。" });
    } catch {
      if (!abort.signal.aborted) setFeedback({ tone: "alert", message: "未能启动归档凭证下载，请重试。" });
    } finally {
      request.current = null;
      if (!abort.signal.aborted) setReading(false);
    }
  }

  return (
    <div className="grid min-w-0 gap-1.5 border-t bg-muted/20 px-4 py-2.5 @min-[48rem]/canvas:px-5">
      <div className="flex min-w-0 flex-wrap items-center justify-between gap-x-4 gap-y-2">
        <p id={help} className="min-w-0 flex-1 basis-48 text-xs text-muted-foreground wrap-anywhere">
          凭证只对应本修订的归档 XLSX；不是签章，也不证明历史 CAD 或 BOM 来源。
        </p>
        <Button type="button" size="sm" variant="outline" aria-describedby={help}
          aria-disabled={reading || undefined} className="aria-disabled:opacity-50" onClick={() => void download()}>
          {reading ? <Spinner aria-hidden="true" data-icon="inline-start" /> : <FileCheck2 data-icon="inline-start" />}
          下载归档凭证
        </Button>
      </div>
      {reading && <p role="status" className="text-xs text-muted-foreground">正在读取归档凭证…</p>}
      {feedback && <p role={feedback.tone}
        className={feedback.tone === "alert" ? "text-xs text-destructive wrap-anywhere" : "text-xs text-muted-foreground wrap-anywhere"}>
        {feedback.message}
      </p>}
    </div>
  );
}
