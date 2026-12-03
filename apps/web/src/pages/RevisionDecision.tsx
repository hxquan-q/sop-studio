import { Button, Dialog } from "@raystack/apsara";
import { useState, type FormEvent } from "react";
import { confirmRevision, errorText, signRevision } from "../lib/api";
import { signRoleLabels } from "../lib/labels";
import type { Revision } from "../model/Revision";
import type { SignRole } from "../model/SignRole";

export type RevisionAction =
  | { kind: "confirm"; revision: Revision }
  | { kind: "sign"; revision: Revision; role: SignRole };

export function RevisionDecision({ projectId, action, close, onSaved }: {
  projectId: string;
  action: RevisionAction;
  close: () => void;
  onSaved: () => void;
}) {
  const { revision } = action;
  const isConfirmation = action.kind === "confirm";
  const [busy, setBusy] = useState(false);
  const [name, setName] = useState("");
  const [note, setNote] = useState("");
  const [error, setError] = useState("");

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy || !name.trim()) return;
    setBusy(true);
    setError("");
    try {
      const identity = { name: name.trim(), sha256: revision.file.sha256 };
      if (isConfirmation) {
        await confirmRevision(projectId, revision.number, { ...identity, note });
      } else {
        await signRevision(projectId, revision.number, { ...identity, role: action.role });
      }
      onSaved();
    } catch (failure) {
      setError(errorText(failure));
      setBusy(false);
    }
  }

  return (
    <Dialog open onOpenChange={(open) => { if (!open && !busy) close(); }}>
      <Dialog.Content showCloseButton={false}>
        <Dialog.Header>
          <Dialog.Title>修订 {revision.number} · {isConfirmation ? "确认改动" : `${signRoleLabels[action.role]}署名`}</Dialog.Title>
        </Dialog.Header>
        <form onSubmit={submit}>
          <Dialog.Body>
            <fieldset className="flow-fields" disabled={busy}>
              <label>{isConfirmation ? "确认人姓名" : "署名人姓名"}<input value={name} onChange={(event) => setName(event.target.value)} required /></label>
              {isConfirmation && <label>确认说明（选填）<textarea value={note} onChange={(event) => setNote(event.target.value)} /></label>}
              {error && <p className="flow-error" role="alert">{error}</p>}
            </fieldset>
          </Dialog.Body>
          <Dialog.Footer>
            <Button type="submit" disabled={busy || !name.trim()}>
              {busy ? "正在提交…" : isConfirmation ? "确认此修订" : "确认署名"}
            </Button>
            <Button type="button" variant="outline" disabled={busy} onClick={close}>取消</Button>
          </Dialog.Footer>
        </form>
      </Dialog.Content>
    </Dialog>
  );
}
