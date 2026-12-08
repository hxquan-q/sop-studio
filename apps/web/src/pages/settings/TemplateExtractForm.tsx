import { Button, Spinner } from "@raystack/apsara";
import { useEffect, useState, type FormEvent } from "react";
import {
  errorText,
  extractLibraryTemplate,
  getLibrary,
  inspectTemplateShapes,
  inspectWorkbookSheets,
  type TemplateShapeReport,
} from "../../lib/api";
import type { CompanyLibrary } from "../../model/CompanyLibrary";
import "./settings.css";

export function TemplateExtractForm({ initialFile }: { initialFile?: File }) {
  const [library, setLibrary] = useState<CompanyLibrary>();
  const [layoutId, setLayoutId] = useState("");
  const [file, setFile] = useState<File>();
  const [sheets, setSheets] = useState<string[]>([]);
  const [sheet, setSheet] = useState("");
  const [shapeReport, setShapeReport] = useState<TemplateShapeReport>();
  const [mapping, setMapping] = useState<Record<string, string>>({});
  const [inspectingShapes, setInspectingShapes] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [done, setDone] = useState("");

  useEffect(() => {
    const abort = new AbortController();
    getLibrary(abort.signal).then(
      (lib) => {
        if (!lib || abort.signal.aborted) return;
        setLibrary(lib);
        setLayoutId((prev) => prev || lib.layouts[0]?.id || "");
      },
      () => {},
    );
    return () => abort.abort();
  }, []);

  useEffect(() => {
    if (initialFile) void onPickFile(initialFile);
  }, [initialFile]);

  useEffect(() => {
    setShapeReport(undefined);
    setMapping({});
    if (!file || !sheet || !layoutId) {
      setInspectingShapes(false);
      return;
    }
    let cancelled = false;
    setInspectingShapes(true);
    setError("");
    inspectTemplateShapes(file, sheet, layoutId).then(
      (report) => {
        if (cancelled) return;
        setShapeReport(report);
        setInspectingShapes(false);
      },
      (failure) => {
        if (cancelled) return;
        setError(errorText(failure));
        setInspectingShapes(false);
      },
    );
    return () => {
      cancelled = true;
    };
  }, [file, sheet, layoutId]);

  async function onPickFile(next: File | undefined) {
    setFile(next);
    setSheets([]);
    setSheet("");
    setShapeReport(undefined);
    setMapping({});
    setError("");
    setDone("");
    if (!next) return;
    setBusy(true);
    try {
      const res = await inspectWorkbookSheets(next);
      setSheets(res.sheets);
      setSheet(res.sheets[0] ?? "");
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!file || !sheet || !layoutId) return;
    setBusy(true);
    setError("");
    setDone("");
    try {
      const pairs = Object.entries(mapping)
        .filter(([, id]) => id !== "")
        .map(([target, id]) => ({ id: Number(id), target }));
      const updated = await extractLibraryTemplate(file, sheet, layoutId, pairs);
      setLibrary(updated);
      setDone(`已从「${sheet}」更新版式 ${layoutId} 母版`);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }

  const missing = shapeReport?.missing ?? [];
  const candidates = shapeReport?.candidates ?? [];
  const missingUnmapped = missing.some((target) => !mapping[target]);

  return (
    <form className="settings-form" onSubmit={submit}>
      <fieldset className="flow-fields" disabled={busy || !library?.layouts.length}>
        <label>
          目标版式
          <select value={layoutId} onChange={(e) => setLayoutId(e.currentTarget.value)} required>
            {(library?.layouts ?? []).map((l) => (
              <option key={l.id} value={l.id}>{l.name} ({l.id})</option>
            ))}
          </select>
        </label>
        <label>
          参考 SOP 工作簿（.xlsx）
          <input type="file" accept=".xlsx" onChange={(e) => void onPickFile(e.currentTarget.files?.[0])} />
          {file && <span className="template-file-name">{file.name}</span>}
        </label>
        {sheets.length > 0 && (
          <label>
            抽取工作表
            <select value={sheet} onChange={(e) => setSheet(e.currentTarget.value)} required>
              {sheets.map((name) => <option key={name} value={name}>{name}</option>)}
            </select>
          </label>
        )}
        {missing.length > 0 && (
          <div className="template-mapping">
            {missing.map((target) => (
              <label key={target}>
                {target}
                <select
                  value={mapping[target] ?? ""}
                  onChange={(e) => {
                    const id = e.currentTarget.value;
                    setMapping((prev) => ({ ...prev, [target]: id }));
                  }}
                >
                  <option value="">选择候选形状…</option>
                  {candidates.map((c) => (
                    <option key={c.id} value={String(c.id)}>
                      {`${c.name}${c.cell ? ` · ${c.cell}` : ""} · id=${c.id}${c.solidFill ? "" : "（无纯色填充）"}`}
                    </option>
                  ))}
                </select>
              </label>
            ))}
          </div>
        )}
      </fieldset>
      {error && <p className="flow-error" role="alert">{error}</p>}
      {done && <p className="settings-ok" role="status">{done}</p>}
      <div className="flow-actions">
        <Button type="submit" size="small" disabled={busy || inspectingShapes || !file || !sheet || !layoutId || (missing.length > 0 && missingUnmapped)}>
          {busy && <Spinner size={1} />}{busy ? "正在处理…" : "抽取并更新母版"}
        </Button>
      </div>
    </form>
  );
}
