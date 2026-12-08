import { useRef, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Field, FieldLabel, FieldSet } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { confirmRevision, errorText, signRevision } from "../lib/api";
import { signRoleLabels } from "../lib/labels";
import type { Revision } from "../model/Revision";
import type { SignRole } from "../model/SignRole";

export type DecisionInvoker = () => HTMLButtonElement | null;

export type RevisionAction = (
  | { kind: "confirm"; revision: Revision }
  | { kind: "sign"; revision: Revision; role: SignRole }
) & { invoker?: DecisionInvoker };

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
  const submitting = useRef(false);
  const submitButton = useRef<HTMLButtonElement>(null);

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (submitting.current || !name.trim()) return;
    submitting.current = true;
    submitButton.current?.focus();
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
    } finally {
      submitting.current = false;
    }
  }

  return (
    <Dialog open onOpenChange={(open) => { if (!open && !submitting.current) close(); }}>
      <DialogContent showCloseButton={false} aria-describedby={undefined}
        onCloseAutoFocus={(event) => {
          const target = action.invoker?.();
          if (!target?.isConnected || target.disabled || target.closest("[inert]")) return;
          if (document.activeElement !== document.body && document.activeElement !== target) return;
          event.preventDefault();
          target.focus();
        }}>
        <DialogHeader>
          <DialogTitle>修订 {revision.number} · {isConfirmation ? "确认改动" : `${signRoleLabels[action.role]}署名`}</DialogTitle>
        </DialogHeader>
        <form className="grid gap-4" onSubmit={submit}>
          <FieldSet className="min-w-0 gap-3" disabled={busy}>
            <Field>
              <FieldLabel htmlFor="revision-decision-name">{isConfirmation ? "确认人姓名" : "署名人姓名"}</FieldLabel>
              <Input id="revision-decision-name" value={name} onChange={(event) => setName(event.target.value)} required />
            </Field>
            {isConfirmation && (
              <Field>
                <FieldLabel htmlFor="revision-decision-note">确认说明（选填）</FieldLabel>
                <Textarea id="revision-decision-note" value={note} onChange={(event) => setNote(event.target.value)} />
              </Field>
            )}
            {error && <p className="text-destructive wrap-anywhere" role="alert">{error}</p>}
          </FieldSet>
          <DialogFooter>
            <Button ref={submitButton} type="submit" disabled={!name.trim()} aria-disabled={busy || undefined}>
              {busy ? "正在提交…" : isConfirmation ? "确认此修订" : "确认署名"}
            </Button>
            <Button type="button" variant="outline" disabled={busy} onClick={close}>取消</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
