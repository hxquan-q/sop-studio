import { CircleCheck, Undo2 } from "lucide-react";
import { useId, useState, type FormEvent } from "react";
import {
  AlertDialog, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter,
  AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { errorText } from "../../lib/api";
import { confirmAllDrafts, confirmDrafts, engineerName, rememberEngineer, revertDrafts } from "../../lib/chat";
import { alertClass } from "./form";

type Action = "confirm" | "revert";

/** 页头的草稿操作。撤回要确认具体工作表；确认原有署名规则不变。 */
export function DraftActions({ projectId, pageId, operationCode, sheetName, compare, setCompare, done }: {
  projectId: string;
  pageId: string;
  operationCode: string;
  sheetName: string;
  compare: boolean;
  setCompare: (compare: boolean) => void;
  /** 确认或撤回之后重读草稿和项目。 */
  done: () => void;
}) {
  const id = useId();
  const [askingName, setAskingName] = useState(false);
  const [reverting, setReverting] = useState(false);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function run(action: Action, by: string) {
    setBusy(true);
    setError("");
    try {
      await (action === "confirm" ? confirmDrafts : revertDrafts)(projectId, pageId, by);
      done();
      return true;
    } catch (failure) {
      setError(errorText(failure));
      return false;
    } finally {
      setBusy(false);
    }
  }

  function startConfirm() {
    const by = engineerName();
    if (by) void run("confirm", by);
    else setAskingName(true);
  }

  function submitName(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const by = name.trim();
    if (!by || busy) return;
    rememberEngineer(by);
    setAskingName(false);
    void run("confirm", by);
  }

  function changeReverting(open: boolean) {
    if (busy) return;
    if (open) {
      setName(engineerName());
      setError("");
    }
    setReverting(open);
  }

  async function submitRevert(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const by = name.trim();
    if (!by || busy) return;
    rememberEngineer(by);
    if (await run("revert", by)) setReverting(false);
  }

  return (
    <AlertDialog open={reverting} onOpenChange={changeReverting}>
      {error && !reverting && <span className="min-w-0 truncate text-sm text-destructive" role="alert">{error}</span>}
      <div className="flex flex-none items-center gap-2">
        <Tabs value={compare ? "diff" : "after"} onValueChange={(value) => setCompare(value === "diff")}>
          <TabsList className="group-data-horizontal/tabs:h-7">
            <TabsTrigger value="after">改后</TabsTrigger>
            <TabsTrigger value="diff">对比</TabsTrigger>
          </TabsList>
        </Tabs>
        <AlertDialogTrigger asChild>
          <Button type="button" variant="outline" size="sm" disabled={busy}>
            <Undo2 data-icon="inline-start" />撤回本页
          </Button>
        </AlertDialogTrigger>
        <Button type="button" size="sm" disabled={busy} onClick={startConfirm}>
          <CircleCheck data-icon="inline-start" />确认草稿
        </Button>
      </div>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>撤回本页草稿？</AlertDialogTitle>
          <AlertDialogDescription asChild>
            <dl className="grid w-full grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1 text-left">
              <dt>工序</dt><dd className="font-mono text-foreground">{operationCode}</dd>
              <dt>工作表</dt><dd className="wrap-anywhere text-foreground">{sheetName}</dd>
              <dt>撤回</dt><dd>本页待确认草稿</dd>
              <dt>保留</dt><dd>其他工作表、已确认内容</dd>
            </dl>
          </AlertDialogDescription>
        </AlertDialogHeader>
        <form onSubmit={(event) => void submitRevert(event)} className="flex flex-col gap-4">
          {error && <p className={alertClass} role="alert">{error}</p>}
          <Field>
            <FieldLabel htmlFor={id}>撤回人姓名</FieldLabel>
            <Input id={id} value={name} onChange={(event) => setName(event.target.value)}
              autoComplete="name" required disabled={busy} />
          </Field>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={busy}>取消</AlertDialogCancel>
            <Button type="submit" variant="destructive" disabled={!name.trim() || busy}>
              {busy ? "正在撤回…" : "撤回本页草稿"}
            </Button>
          </AlertDialogFooter>
        </form>
      </AlertDialogContent>
      {askingName && (
        <Dialog open onOpenChange={(open) => { if (!open) setAskingName(false); }}>
          <DialogContent showCloseButton={false} aria-describedby={undefined}>
            <DialogHeader>
              <DialogTitle>确认草稿</DialogTitle>
            </DialogHeader>
            <form onSubmit={submitName} className="flex flex-col gap-4">
              <Field>
                <FieldLabel htmlFor={id}>确认人姓名</FieldLabel>
                <Input id={id} value={name} onChange={(event) => setName(event.target.value)} autoComplete="name" required autoFocus />
              </Field>
              <DialogFooter>
                <Button type="button" variant="outline" onClick={() => setAskingName(false)}>取消</Button>
                <Button type="submit" disabled={!name.trim()}>确认草稿</Button>
              </DialogFooter>
            </form>
          </DialogContent>
        </Dialog>
      )}
    </AlertDialog>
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
