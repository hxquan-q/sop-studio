import type { FormEventHandler, ReactNode } from "react";
import { useId } from "react";
import { Button } from "@/components/ui/button";
import { alertClass } from "./form";

export function EditorForm({ title, sheetName, submit, submitLabel, cancelLabel, busy, close, error, children }: {
  title: string; sheetName: string; submit: FormEventHandler<HTMLFormElement>; submitLabel: string;
  cancelLabel: string; busy: boolean; close: () => void; error: string; children: ReactNode;
}) {
  const titleId = useId();
  return <form aria-labelledby={titleId} onSubmit={submit} className="flex min-h-0 flex-1 flex-col">
    <header className="flex shrink-0 items-center justify-between gap-2 border-b px-4 py-3">
      <h2 id={titleId} className="text-sm font-semibold">{title}</h2>
      <span className="min-w-0 truncate font-mono text-xs text-muted-foreground">{sheetName}</span>
    </header>
    <div className="flex min-h-0 flex-1 flex-col gap-5 overflow-auto p-4">{children}</div>
    <footer className="flex shrink-0 flex-col gap-2 border-t bg-card px-4 py-2">
      {error && <p className={alertClass} role="alert">{error}</p>}
      <div className="flex flex-wrap items-center justify-end gap-2">
        <Button type="button" size="sm" variant="outline" disabled={busy} onClick={close}>{cancelLabel}</Button>
        <Button type="submit" size="sm" disabled={busy}>{submitLabel}</Button>
      </div>
    </footer>
  </form>;
}
