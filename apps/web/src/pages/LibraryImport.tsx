import { Button, Spinner } from "@raystack/apsara";
import { useState, type FormEvent } from "react";
import { errorText, importLibrary } from "../lib/api";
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
    </div>
  );
}
