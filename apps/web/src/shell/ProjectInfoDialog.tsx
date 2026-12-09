import { FolderKanban } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { errorText, updateProject } from "../lib/api";
import type { Project } from "../model/Project";

/** 改项目名称、型号和版本；名称和型号会写进各工序页页眉。打开时才挂上，表单取那一刻的值。 */
export function ProjectInfoDialog({ project, open, onOpenChange, onSaved, returnFocusTo }: {
  project: Project;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onSaved: () => void;
  returnFocusTo?: HTMLButtonElement | null;
}) {
  const [values, setValues] = useState({ name: project.name, model: project.model, revision: project.revision });
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await updateProject(project.id, {
        name: values.name.trim() === project.name ? undefined : values.name.trim(),
        model: values.model.trim() === project.model ? undefined : values.model.trim(),
        revision: values.revision.trim() === project.revision ? undefined : values.revision.trim(),
      });
      onSaved();
      onOpenChange(false);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  }

  const field = (key: keyof typeof values, label: string, mono = false) => (
    <Field>
      <FieldLabel htmlFor={`project-${key}`}>{label}</FieldLabel>
      <Input id={`project-${key}`} value={values[key]} className={mono ? "font-mono" : undefined}
        onChange={(e) => setValues((v) => ({ ...v, [key]: e.target.value }))} />
    </Field>
  );

  return (
    <Dialog open={open} onOpenChange={(next) => { if (!busy) onOpenChange(next); }}>
      <DialogContent className="gap-0 overflow-hidden p-0 sm:max-w-md" onCloseAutoFocus={(event) => {
        if (!returnFocusTo?.isConnected || returnFocusTo.closest("[inert]")) return;
        if (document.activeElement !== document.body && document.activeElement !== returnFocusTo) return;
        event.preventDefault();
        returnFocusTo.focus();
      }}>
        <form onSubmit={(e) => void submit(e)} className="flex max-h-[calc(100dvh-2rem)] min-h-0 flex-col">
          <DialogHeader className="shrink-0 flex-row items-start gap-3 px-4 pt-4 pr-12 pb-2.5">
            <div className="grid size-9 shrink-0 place-items-center rounded-lg bg-primary-soft text-primary">
              <FolderKanban aria-hidden="true" className="size-4" />
            </div>
            <div className="flex min-w-0 flex-col gap-1.5">
              <DialogTitle className="text-lg/6">项目信息</DialogTitle>
              <DialogDescription>名称与型号会写入工序页页眉。修改项目信息不会移动原件。</DialogDescription>
            </div>
          </DialogHeader>
          <div data-project-dialog-body className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 pt-1 pb-4">
            {error && <p role="alert" tabIndex={0}
              className="mb-3 rounded-md bg-destructive-soft p-2.5 text-sm text-destructive wrap-anywhere focus-visible:outline-2 focus-visible:outline-ring">
              {error}
            </p>}
            <FieldGroup className="gap-3">
              {field("name", "名称")}
              <div className="grid gap-3 min-[360px]:grid-cols-2">
                {field("model", "型号", true)}
                {field("revision", "版本", true)}
              </div>
            </FieldGroup>
          </div>
          <DialogFooter className="m-0 shrink-0 flex-row justify-end bg-muted/40 px-4 py-3">
            <Button type="button" variant="ghost" disabled={busy} onClick={() => onOpenChange(false)}>取消</Button>
            <Button type="submit" disabled={busy || !values.name.trim()}>{busy && <Spinner />}保存</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
