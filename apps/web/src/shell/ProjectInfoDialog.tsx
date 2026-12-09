import { useState, type FormEvent } from "react";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { errorText, updateProject } from "../lib/api";
import type { Project } from "../model/Project";
import { ProjectEntryDialog } from "./ProjectEntryDialog";

/** 改项目名称、型号和版本；名称和型号会写进各工序页页眉。打开时才挂上，表单取那一刻的值。 */
export function ProjectInfoDialog({ project, open, onOpenChange, onSaved, returnFocus }: {
  project: Project;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onSaved: () => void;
  returnFocus?: HTMLElement;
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
    <ProjectEntryDialog open={open} onOpenChange={onOpenChange} title="项目信息" action="保存"
      onSubmit={(event) => void submit(event)} returnFocus={returnFocus}
      busy={busy} submitDisabled={!values.name.trim()} error={error}
    >
      <FieldGroup className="gap-4">
        {field("name", "名称")}
        {field("model", "型号", true)}
        {field("revision", "版本", true)}
      </FieldGroup>
    </ProjectEntryDialog>
  );
}
