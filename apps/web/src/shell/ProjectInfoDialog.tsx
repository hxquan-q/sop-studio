import { useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { errorText, updateProject } from "../lib/api";
import type { Project } from "../model/Project";

/** 改项目名称、型号和版本；名称和型号会写进各工序页页眉。打开时才挂上，表单取那一刻的值。 */
export function ProjectInfoDialog({ project, open, onOpenChange, onSaved }: {
  project: Project;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onSaved: () => void;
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
      <DialogContent className="sm:max-w-md" aria-describedby={undefined}>
        <form onSubmit={(e) => void submit(e)} className="grid gap-4">
          <DialogHeader>
            <DialogTitle>项目信息</DialogTitle>
          </DialogHeader>
          <FieldGroup>
            {field("name", "名称")}
            {field("model", "型号", true)}
            {field("revision", "版本", true)}
          </FieldGroup>
          {error && <p role="alert" className="text-sm break-all text-destructive">{error}</p>}
          <DialogFooter>
            <Button type="button" variant="outline" disabled={busy} onClick={() => onOpenChange(false)}>取消</Button>
            <Button type="submit" disabled={busy || !values.name.trim()}>{busy && <Spinner />}保存</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
