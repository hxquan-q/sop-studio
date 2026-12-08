import { Button, Spinner } from "@raystack/apsara";
import { useState, type FormEvent } from "react";
import { createLayoutDraft, errorText, importLibrary } from "../lib/api";
import { navigate } from "../lib/route";
import type { CompanyLibrary } from "../model/CompanyLibrary";

export function LibraryImport({ onImported }: { onImported: (library: CompanyLibrary) => void }) {
  const [selected, setSelected] = useState<File[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setBusy(true);
    setError("");
    try {
      onImported(await importLibrary(selected));
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="new-project">
      <form className="new-project-form" onSubmit={submit}>
        <h1>导入公司库</h1>
        <fieldset className="flow-fields" disabled={busy}>
          <legend>公司库目录</legend>
          <label className="source-file">
            公司库文件夹
            <input type="file" ref={(input) => { input?.setAttribute("webkitdirectory", ""); }} required onChange={(event) => {
              setSelected(Array.from(event.target.files ?? []));
              setError("");
            }} />
          </label>
        </fieldset>
        {error && <p className="flow-error" role="alert">{error}</p>}
        <div className="flow-actions">
          <Button type="submit" disabled={busy || !selected.length}>
            {busy && <Spinner size={1} />}{busy ? "正在导入…" : "导入公司库"}
          </Button>
        </div>
      </form>
      <LayoutFromSop />
    </div>
  );
}

function LayoutFromSop() {
  const [file, setFile] = useState<File>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!file) return;
    setBusy(true);
    setError("");
    try {
      const draft = await createLayoutDraft(file);
      navigate({ page: "layout", draftId: draft.id });
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form className="new-project-form" onSubmit={submit}>
      <h1>从成品 SOP 新建版式</h1>
      <fieldset className="flow-fields" disabled={busy}>
        <legend>原件</legend>
        <label className="source-file">
          成品 SOP
          <input type="file" accept=".xlsx" required onChange={(event) => {
            setFile(event.currentTarget.files?.[0]);
            setError("");
          }} />
        </label>
      </fieldset>
      {error && <p className="flow-error" role="alert">{error}</p>}
      <div className="flow-actions">
        <Button type="submit" disabled={busy || !file}>
          {busy && <Spinner size={1} />}{busy ? "正在读取…" : "新建版式"}
        </Button>
      </div>
    </form>
  );
}
