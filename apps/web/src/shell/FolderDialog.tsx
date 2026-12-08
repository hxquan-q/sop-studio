import { isTauri } from "@tauri-apps/api/core";
import { open as pickFolder } from "@tauri-apps/plugin-dialog";
import { FolderOpen } from "lucide-react";
import { useEffect, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle,
} from "@/components/ui/dialog";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { errorText } from "../lib/api";

/** 选一个本机文件夹：桌面版可以浏览，网页里填路径。 */
export function FolderDialog({ open, onOpenChange, title, description, action, initialPath = "", onSubmit }: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description?: string;
  action: string;
  initialPath?: string;
  /** 失败时抛错，错误显示在对话框里。 */
  onSubmit: (path: string) => Promise<void>;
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
    <Dialog open={open} onOpenChange={(next) => { if (!busy) onOpenChange(next); }}>
      <DialogContent className="sm:max-w-lg">
        <form onSubmit={(e) => void submit(e)} className="grid gap-4">
          <DialogHeader>
            <DialogTitle>{title}</DialogTitle>
            {description && <DialogDescription>{description}</DialogDescription>}
          </DialogHeader>
          <Field>
            <FieldLabel htmlFor="folder-path">文件夹</FieldLabel>
            <div className="flex gap-2">
              <Input id="folder-path" value={path} autoFocus spellCheck={false} className="font-mono text-xs"
                aria-invalid={error ? true : undefined} onChange={(e) => setPath(e.target.value)} />
              {desktop && (
                <Button type="button" variant="outline" onClick={() => void browse().catch((err) => setError(errorText(err)))}>
                  <FolderOpen />浏览
                </Button>
              )}
            </div>
            {error && <p role="alert" className="text-sm break-all text-destructive">{error}</p>}
          </Field>
          <DialogFooter>
            <Button type="button" variant="outline" disabled={busy} onClick={() => onOpenChange(false)}>取消</Button>
            <Button type="submit" disabled={busy || !path.trim()}>{busy && <Spinner />}{action}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
