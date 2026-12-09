import { isTauri } from "@tauri-apps/api/core";
import { open as pickFolder } from "@tauri-apps/plugin-dialog";
import { FolderOpen } from "lucide-react";
import { useEffect, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { errorText } from "../lib/api";
import { ProjectEntryDialog } from "./ProjectEntryDialog";

/** 选一个本机文件夹：桌面版可以浏览，网页里填路径。 */
export function FolderDialog({ open, onOpenChange, title, action, initialPath = "", onSubmit, returnFocus, onDismissed }: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  action: string;
  initialPath?: string;
  /** 失败时抛错，错误显示在对话框里。 */
  onSubmit: (path: string) => Promise<void>;
  returnFocus?: HTMLElement;
  onDismissed?: () => void;
}) {
  const [path, setPath] = useState(initialPath);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const desktop = isTauri();

  useEffect(() => {
    if (!open) return;
    setPath(initialPath);
    setError("");
  }, [open, initialPath]);

  async function browse() {
    const picked = await pickFolder({ directory: true, multiple: false, defaultPath: path || undefined });
    if (typeof picked === "string") setPath(picked);
  }

  async function submit(e: FormEvent) {
    e.preventDefault();
    const value = path.trim();
    if (!value || busy) return;
    setBusy(true);
    setError("");
    try {
      await onSubmit(value);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <ProjectEntryDialog open={open} onOpenChange={onOpenChange} title={title} action={action}
      onSubmit={(event) => void submit(event)} returnFocus={returnFocus} onDismissed={onDismissed}
      busy={busy} submitDisabled={!path.trim()} error={error} wide
    >
      <Field>
        <FieldLabel htmlFor="folder-path">文件夹</FieldLabel>
        <div className="flex min-w-0 gap-2">
          <Input id="folder-path" value={path} autoFocus spellCheck={false} className="min-w-0 font-mono text-xs"
            aria-invalid={error ? true : undefined} onChange={(e) => setPath(e.target.value)} />
          {desktop && (
            <Button type="button" variant="outline" onClick={() => void browse().catch((err) => setError(errorText(err)))}>
              <FolderOpen />浏览
            </Button>
          )}
        </div>
      </Field>
    </ProjectEntryDialog>
  );
}
