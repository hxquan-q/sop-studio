import { CircleCheck, Undo2 } from "lucide-react";
import { useId, useRef, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { AlertDialog, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle } from "@/components/ui/alert-dialog";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { errorText } from "../../lib/api";
import { confirmAllDrafts, confirmDrafts, engineerName, rememberEngineer, revertDrafts } from "../../lib/chat";
import { alertClass } from "./form";

type Action = "confirm" | "revert";

const actionLabels: Record<Action, string> = { confirm: "确认草稿", revert: "撤回本页" };

/** 姓名可以记住，确认和撤回仍需工程师逐页决定。撤回要确认具体工作表。 */
export function DraftActions({ projectId, pageId, operationCode, sheetName, count, compare, setCompare, done }: {
  projectId: string;
  pageId: string;
  operationCode: string;
  sheetName: string;
  count: number;
  compare: boolean;
  setCompare: (compare: boolean) => void;
  /** 确认或撤回之后重读草稿和项目。 */
  done: () => void;
}) {
  const id = useId();
  const opener = useRef<HTMLButtonElement>(null);
  const [asking, setAsking] = useState<Action>();
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  function start(action: Action, button: HTMLButtonElement) {
    opener.current = button;
    setName(engineerName());
    setError("");
    setAsking(action);
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const by = name.trim();
    if (!asking || !by || busy) return;
    setBusy(true);
    setError("");
    try {
      await (asking === "confirm" ? confirmDrafts : revertDrafts)(projectId, pageId, by);
      rememberEngineer(by);
      setAsking(undefined);
      done();
      return true;
    } catch (failure) {
      setError(errorText(failure));
      return false;
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <div className="flex min-w-0 flex-wrap items-center gap-1.5">
        <ToggleGroup type="single" size="sm" spacing={0} variant="outline" aria-label="草稿显示"
          value={compare ? "diff" : "after"} onValueChange={(value) => { if (value) setCompare(value === "diff"); }}>
          <ToggleGroupItem value="after">改后</ToggleGroupItem>
          <ToggleGroupItem value="diff">对比</ToggleGroupItem>
        </ToggleGroup>
        <Button type="button" variant="outline" size="sm" disabled={busy} onClick={(event) => start("revert", event.currentTarget)}>
          <Undo2 data-icon="inline-start" />撤回本页
        </Button>
        <Button type="button" size="sm" disabled={busy} onClick={(event) => start("confirm", event.currentTarget)}>
          <CircleCheck data-icon="inline-start" />确认草稿
        </Button>
      </div>
      {asking && <AlertDialog open onOpenChange={(open) => { if (!open && !busy) setAsking(undefined); }}>
        <AlertDialogContent onCloseAutoFocus={(event) => {
          if (opener.current?.isConnected) { event.preventDefault(); opener.current.focus({ preventScroll: true }); }
        }}>
          <AlertDialogHeader>
            <AlertDialogTitle>{asking === "revert" ? "撤回本页草稿？" : actionLabels[asking]}</AlertDialogTitle>
            {asking === "revert" ? (
              <AlertDialogDescription asChild>
                <dl className="grid w-full grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1 text-left">
                  <dt>工序</dt><dd className="font-mono text-foreground">{operationCode}</dd>
                  <dt>工作表</dt><dd className="wrap-anywhere text-foreground">{sheetName}</dd>
                  <dt>撤回</dt><dd>本页待确认草稿</dd>
                  <dt>保留</dt><dd>其他工作表、已确认内容</dd>
                </dl>
              </AlertDialogDescription>
            ) : <AlertDialogDescription>{sheetName} · {count} 项草稿</AlertDialogDescription>}
          </AlertDialogHeader>
          <form onSubmit={submit} className="flex flex-col gap-4">
            <Field>
              <FieldLabel htmlFor={id}>{asking === "confirm" ? "确认人姓名" : "撤回人姓名"}</FieldLabel>
              <Input id={id} value={name} onChange={(event) => setName(event.target.value)} autoComplete="name" disabled={busy} required />
            </Field>
            {error && <p className={alertClass} role="alert">{error}</p>}
            <AlertDialogFooter>
              <AlertDialogCancel disabled={busy}>取消</AlertDialogCancel>
              <Button type="submit" variant={asking === "revert" ? "destructive" : "default"} disabled={!name.trim() || busy}>
                {asking === "revert" ? (busy ? "正在撤回…" : "撤回本页草稿") : actionLabels[asking]}
              </Button>
            </AlertDialogFooter>
          </form>
        </AlertDialogContent>
      </AlertDialog>}
    </>
  );
}

/** 签审页批量确认本项目全部待确认草稿，需工程师显式触发并记下确认人姓名。 */
export function BatchConfirmDrafts({ projectId, disabled, done }: {
  projectId: string;
  disabled?: boolean;
  done: () => void;
}) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const [name, setName] = useState(() => engineerName());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const by = name.trim();
    if (!by) return;
    rememberEngineer(by);
    setBusy(true);
    setError("");
    try {
      await confirmAllDrafts(projectId, by);
      setOpen(false);
      done();
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <Button type="button" size="sm" disabled={disabled || busy} onClick={() => { setError(""); setOpen(true); }}>
        <CircleCheck data-icon="inline-start" />
        {busy ? "正在确认…" : "确认全部草稿"}
      </Button>
      {open && (
        <Dialog open onOpenChange={(next) => { if (!next && !busy) setOpen(false); }}>
          <DialogContent showCloseButton={false} aria-describedby={undefined}>
            <DialogHeader>
              <DialogTitle>确认全部草稿</DialogTitle>
            </DialogHeader>
            <form onSubmit={submit} className="flex flex-col gap-4">
              {error && <p className={alertClass} role="alert">{error}</p>}
              <Field>
                <FieldLabel htmlFor={id}>确认人姓名</FieldLabel>
                <Input id={id} value={name} onChange={(event) => setName(event.target.value)} autoComplete="name" required autoFocus />
              </Field>
              <DialogFooter>
                <Button type="button" variant="outline" disabled={busy} onClick={() => setOpen(false)}>取消</Button>
                <Button type="submit" disabled={!name.trim() || busy}>确认全部草稿</Button>
              </DialogFooter>
            </form>
          </DialogContent>
        </Dialog>
      )}
    </>
  );
}
