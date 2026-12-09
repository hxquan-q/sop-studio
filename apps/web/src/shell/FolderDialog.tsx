import { isTauri } from "@tauri-apps/api/core";
import { open as pickFolder } from "@tauri-apps/plugin-dialog";
import { FolderOpen } from "lucide-react";
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle,
} from "@/components/ui/dialog";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { errorText } from "../lib/api";

/** 选一个本机文件夹：桌面版可以浏览，网页里填路径。 */
export function FolderDialog({ open, onOpenChange, title, action, initialPath = "", onSubmit, onDismissed }: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  action: string;
  initialPath?: string;
  /** 失败时抛错，错误显示在对话框里。 */
  onSubmit: (path: string) => Promise<void>;
  onDismissed?: () => void;
}) {
  const [path, setPath] = useState(initialPath);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const desktop = isTauri();
  const input = useRef<HTMLInputElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  const errorId = useId();

  useEffect(() => {
    if (!open) return;
    setPath(initialPath);
    setError("");
  }, [open, initialPath]);

  function changePath(next: string) {
    setPath(next);
    setError("");
  }

  async function browse() {
    const picked = await pickFolder({ directory: true, multiple: false, defaultPath: path || undefined });
    if (typeof picked === "string") changePath(picked);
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
      <DialogContent className="gap-0 overflow-hidden p-0 sm:max-w-lg" aria-describedby={undefined}
        onOpenAutoFocus={(event) => {
          const active = document.activeElement;
          opener.current = active instanceof HTMLElement && active !== document.body ? active : null;
          event.preventDefault();
          input.current?.focus();
        }}
        onCloseAutoFocus={(event) => {
          onDismissed?.();
          const target = opener.current;
          opener.current = null;
          // This dialog is controlled from outside the Radix trigger, including from the empty project view.
          if (!target?.isConnected || target.closest("[inert]")) return;
          if (document.activeElement !== document.body && document.activeElement !== target) return;
          event.preventDefault();
          target.focus();
        }}>
        <form onSubmit={(e) => void submit(e)} className="flex max-h-[calc(100dvh-2rem)] min-h-0 flex-col">
          <DialogHeader className="shrink-0 border-b px-4 py-3 pr-12">
            <DialogTitle>{title}</DialogTitle>
          </DialogHeader>
          <div data-project-dialog-body className="min-h-0 flex-1 overflow-y-auto overscroll-contain p-4">
            <Field>
              <FieldLabel htmlFor="folder-path">文件夹</FieldLabel>
              <div className="flex min-w-0 gap-2">
                <Input ref={input} id="folder-path" value={path} readOnly={busy} spellCheck={false} className="min-w-0 font-mono text-xs"
                  aria-invalid={error ? true : undefined} aria-describedby={error ? errorId : undefined}
                  onChange={(e) => changePath(e.target.value)} />
                {desktop && (
                  <Button type="button" variant="outline" disabled={busy} onClick={() => void browse().catch((err) => setError(errorText(err)))}>
                    <FolderOpen />浏览
                  </Button>
                )}
              </div>
              {error && <p id={errorId} role="alert" className="text-sm break-all text-destructive">{error}</p>}
            </Field>
          </div>
          <DialogFooter className="m-0 shrink-0 flex-row justify-end px-4 py-3">
            <Button type="button" variant="outline" disabled={busy} onClick={() => onOpenChange(false)}>取消</Button>
            <Button type="submit" disabled={!path.trim()} aria-disabled={busy || undefined}>
              {busy && <Spinner aria-hidden="true" />}{busy ? `正在${action}…` : action}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
