import type { FormEvent, ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Spinner } from "@/components/ui/spinner";
import { cn } from "@/lib/utils";

type ProjectEntryDialogProps = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  action: string;
  onSubmit: (event: FormEvent) => void;
  returnFocus?: HTMLElement;
  onDismissed?: () => void;
  busy: boolean;
  submitDisabled?: boolean;
  wide?: boolean;
  error?: string;
  children: ReactNode;
};

export function ProjectEntryDialog({
  open, onOpenChange, title, action, onSubmit, returnFocus, onDismissed, busy, submitDisabled, wide, error, children,
}: ProjectEntryDialogProps) {
  return (
    <Dialog open={open} onOpenChange={(next) => { if (!busy) onOpenChange(next); }}>
      <DialogContent aria-describedby={undefined}
        className={cn(
          "flex max-h-[calc(100dvh-2rem)] flex-col gap-0 overflow-hidden p-0 sm:max-w-md",
          wide && "sm:max-w-lg",
        )}
        onCloseAutoFocus={(event) => {
          onDismissed?.();
          if (!returnFocus?.isConnected || !returnFocus.getClientRects().length || returnFocus.closest("[inert], [hidden]")) return;
          event.preventDefault();
          returnFocus.focus({ preventScroll: true });
        }}
      >
        <form onSubmit={onSubmit} className="grid min-h-0 grid-rows-[auto_minmax(0,1fr)_auto]">
          <DialogHeader className="border-b px-4 py-3 pr-12">
            <DialogTitle>{title}</DialogTitle>
          </DialogHeader>
          <div data-project-dialog-body className="min-h-0 space-y-4 overflow-y-auto overscroll-y-contain p-4">
            {error && <p role="alert" className="text-sm break-all text-destructive">{error}</p>}
            {children}
          </div>
          <DialogFooter className="m-0 flex-row justify-end bg-transparent px-4 py-3">
            <Button type="button" variant="outline" disabled={busy} onClick={() => onOpenChange(false)}>取消</Button>
            <Button type="submit" disabled={busy || submitDisabled}>{busy && <Spinner />}{action}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
