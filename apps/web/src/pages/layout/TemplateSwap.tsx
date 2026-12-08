import { useCallback, useId, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Field, FieldLabel, FieldLegend, FieldSet } from "@/components/ui/field";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Spinner } from "@/components/ui/spinner";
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
  const uid = useId();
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
  const locked = disabled || busy;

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
    <form className="grid gap-4" onSubmit={submit}>
      <FieldSet className="min-w-0 gap-2.5" disabled={locked}>
        <FieldLegend variant="label" className="font-semibold">换母版</FieldLegend>
        <Field className="gap-1.5">
          <FieldLabel htmlFor={`${uid}-layout`}>目标版式</FieldLabel>
          <Select value={layoutId} disabled={locked} onValueChange={(next) => {
            setLayoutId(next);
            setMapping({});
            setDone("");
          }}>
            <SelectTrigger id={`${uid}-layout`}><SelectValue /></SelectTrigger>
            <SelectContent>
              {layouts.map((layout) => <SelectItem key={layout.id} value={layout.id}>{layout.name} · {layout.id}</SelectItem>)}
            </SelectContent>
          </Select>
        </Field>
        {loading && <div className="flex items-center gap-2" role="status"><Spinner aria-label="读取中" /></div>}
        {result.status === "error" && (
          <div className="flex flex-wrap items-center gap-2">
            <p className="text-destructive wrap-anywhere" role="alert">{result.error}</p>
            <Button type="button" size="sm" variant="outline" onClick={retry}>重试</Button>
          </div>
        )}
        {shapes && shapes.missing.map((target, at) => (
          <Field key={target} className="gap-1.5">
            <FieldLabel htmlFor={`${uid}-target-${at}`}><code className="font-mono text-xs">{target}</code></FieldLabel>
            <Select required value={mapping[target] ?? ""} disabled={locked} onValueChange={(id) => {
              setMapping((current) => ({ ...current, [target]: id }));
            }}>
              <SelectTrigger id={`${uid}-target-${at}`}><SelectValue placeholder="请选择" /></SelectTrigger>
              <SelectContent>
                {shapes.candidates.map((choice) => (
                  <SelectItem key={choice.id} value={String(choice.id)}>{choiceLabel(choice)}</SelectItem>
                ))}
              </SelectContent>
            </Select>
          </Field>
        ))}
      </FieldSet>
      {error && <p className="text-destructive wrap-anywhere" role="alert">{error}</p>}
      {done && <p className="text-success wrap-anywhere" role="status">已更新 <code className="font-mono">{done}</code> 的母版</p>}
      <div className="flex flex-wrap items-center gap-2">
        <Button type="submit" disabled={disabled || busy || !complete}>
          {busy && <Spinner />}{busy ? "正在抽取…" : "抽取并更新母版"}
        </Button>
      </div>
    </form>
  );
}
