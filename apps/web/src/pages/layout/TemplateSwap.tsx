import { Button, Spinner } from "@raystack/apsara";
import { useCallback, useState, type FormEvent } from "react";
import { draftTemplateShapes, errorText, replaceTemplate } from "../../lib/api";
import { announceWrites } from "../../lib/chat";
import { useResource } from "../../lib/useResource";
import type { Layout } from "../../model/Layout";
import type { ShapeChoice } from "../../model/ShapeChoice";

function choiceLabel(choice: ShapeChoice) {
  const name = [choice.name, choice.cell, String(choice.id)].filter(Boolean).join(" · ");
  return choice.solidFill ? name : `${name}（无纯色填充）`;
}

/** 用草稿当前工作表给已有版式换母版；工作表变了由调用方换 key 重建。 */
export function TemplateSwap({ draftId, layouts, matches, disabled }: {
  draftId: string;
  layouts: readonly Layout[];
  matches: readonly string[];
  disabled: boolean;
}) {
  const [layoutId, setLayoutId] = useState(() => matches[0] ?? layouts[0]?.id ?? "");
  const [mapping, setMapping] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [done, setDone] = useState("");
  const loader = useCallback(
    (signal: AbortSignal) => draftTemplateShapes(draftId, layoutId, signal).then((shapes) => ({ layoutId, shapes })),
    [draftId, layoutId],
  );
  const { result, retry } = useResource(loader);
  // 换了目标版式、新结果还没回来时，旧结果不能拿来提交。
  const shapes = result.status === "ready" && result.data.layoutId === layoutId ? result.data.shapes : undefined;
  const loading = result.status === "loading" || (result.status === "ready" && !shapes);
  const complete = shapes !== undefined && shapes.missing.every((target) => mapping[target]);

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!shapes) return;
    setBusy(true);
    setError("");
    setDone("");
    try {
      await replaceTemplate(draftId, {
        layoutId,
        mapping: shapes.missing.map((target) => ({ target, id: Number(mapping[target]) })),
      });
      announceWrites([]);
      setDone(layoutId);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form className="layout-form" onSubmit={submit}>
      <fieldset className="flow-fields" disabled={disabled || busy}>
        <legend>换母版</legend>
        <label>目标版式<select value={layoutId} onChange={(event) => {
          setLayoutId(event.currentTarget.value);
          setMapping({});
          setDone("");
        }}>
          {layouts.map((layout) => <option key={layout.id} value={layout.id}>{layout.name} · {layout.id}</option>)}
        </select></label>
        {loading && <div className="flow-status" role="status"><Spinner size={2} aria-label="读取中" /></div>}
        {result.status === "error" && (
          <div className="flow-actions">
            <p className="flow-error" role="alert">{result.error}</p>
            <Button type="button" size="small" variant="outline" color="neutral" onClick={retry}>重试</Button>
          </div>
        )}
        {shapes && shapes.missing.map((target) => (
          <label key={target}><code>{target}</code>
            <select required value={mapping[target] ?? ""} onChange={(event) => {
              const id = event.currentTarget.value;
              setMapping((current) => ({ ...current, [target]: id }));
            }}>
              <option value="" disabled>请选择</option>
              {shapes.candidates.map((choice) => (
                <option key={choice.id} value={String(choice.id)}>{choiceLabel(choice)}</option>
              ))}
            </select>
          </label>
        ))}
      </fieldset>
      {error && <p className="flow-error" role="alert">{error}</p>}
      {done && <p className="layout-done" role="status">已更新 <code>{done}</code> 的母版</p>}
      <div className="flow-actions">
        <Button type="submit" disabled={disabled || busy || !complete}>
          {busy && <Spinner size={1} />}{busy ? "正在抽取…" : "抽取并更新母版"}
        </Button>
      </div>
    </form>
  );
}
