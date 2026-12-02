import { Download, Star } from "lucide-react";
import { useCallback, useState } from "react";
import { getPage, type CatalogPage, type Product } from "./api";
import { OperationAssistant } from "./OperationAssistant";
import { useResource } from "./useResource";

type PreviewMode = "draft" | "baseline";

function PagePreview({ src }: { src: string }) {
  const [status, setStatus] = useState<"loading" | "ready" | "error">("loading");
  const [attempt, setAttempt] = useState(0);

  return (
    <div className="next-preview">
      {status === "loading" && <p className="next-preview-status" role="status">正在载入 SOP 页面…</p>}
      {status === "error" && (
        <div className="next-preview-status">
          <p role="alert">SOP 页面载入失败</p>
          <button className="next-button" type="button" onClick={() => {
            setStatus("loading");
            setAttempt((value) => value + 1);
          }}>重新载入预览</button>
        </div>
      )}
      <iframe
        key={attempt}
        title="SOP 页面预览"
        sandbox=""
        src={src}
        onLoad={() => setStatus("ready")}
        onError={() => setStatus("error")}
      />
    </div>
  );
}

export function OperationWorkspace({ product, operation }: { product: Product; operation: CatalogPage }) {
  const load = useCallback((signal: AbortSignal) => getPage(product.id, operation.id, signal), [product.id, operation.id]);
  const { result, retry, replace } = useResource(load);
  const [mode, setMode] = useState<PreviewMode>("draft");
  const [previewPanel, setPreviewPanel] = useState<number>();

  const detail = result.status === "ready" ? result.data : undefined;
  const { id, name, stage, critical } = detail ?? operation;
  const preview = detail && new URL(mode === "draft" ? detail.preview_url : detail.baseline_url);
  if (preview && previewPanel !== undefined) preview.hash = `studio-panel-${previewPanel}`;
  const src = preview?.href;

  return (
    <>
      <section className="next-viewer" aria-labelledby="sop-page-heading">
        <header className="next-viewer-heading">
          <h1 id="sop-page-heading"><span className="next-page-code">{id}</span>{name !== id && <> {name}</>}</h1>
          <div className="next-operation-meta">
            <span>{product.name}</span>
            {stage && <span>{stage}</span>}
            {critical && <span className="next-critical"><Star size={14} aria-hidden="true" />关键工序</span>}
          </div>
        </header>

        {detail && src ? (
          <>
            <div className="next-viewer-toolbar">
              <div className="next-preview-modes" role="group" aria-label="SOP 页面版本">
                <button aria-pressed={mode === "baseline"} type="button" onClick={() => setMode("baseline")}>基线预览</button>
                <button aria-pressed={mode === "draft"} type="button" onClick={() => setMode("draft")}>
                  当前草稿 <span className="next-revision">R{detail.revision}</span>
                </button>
              </div>
              <a className="next-button" href={detail.draft_url} download>
                <Download size={16} aria-hidden="true" />下载工序草稿
              </a>
            </div>
            <PagePreview key={`${mode}:${mode === "draft" ? detail.revision : "baseline"}:${src}`} src={src} />
          </>
        ) : (
          <div className="next-work-state">
            {result.status === "loading" && <p role="status">正在读取工序和预览…</p>}
            {result.status === "error" && (
              <>
                <div role="alert"><h2>无法打开工序</h2><p>{result.error}</p></div>
                <button className="next-button" type="button" onClick={retry}>重新加载工序</button>
              </>
            )}
          </div>
        )}
      </section>
      <aside className="next-assistant" id="sop-assistant" tabIndex={-1} aria-labelledby="sop-assistant-heading">
        <h2 className="next-panel-heading" id="sop-assistant-heading">工序助手</h2>
        {detail ? (
          <OperationAssistant
            product={product}
            page={detail}
            onPageChange={(updated, panel) => {
              replace(updated);
              setMode("draft");
              if (panel !== undefined) setPreviewPanel(panel);
            }}
          />
        ) : (
          <p className="next-assistant-empty">工序载入后可查询原件证据或提议重排标注。</p>
        )}
      </aside>
    </>
  );
}
