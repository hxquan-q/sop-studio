import { CircleCheck, Undo2 } from "lucide-react";
import { useId, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { errorText } from "../../lib/api";
import { confirmAllDrafts, confirmDrafts, engineerName, rememberEngineer, revertDrafts } from "../../lib/chat";
import { alertClass } from "./form";

type Action = "confirm" | "revert";

const actionLabels: Record<Action, string> = { confirm: "确认草稿", revert: "撤回本页" };

/** 页头的草稿操作：改后 / 对比切换、撤回本页、确认草稿。署名人没记下时先问一次。 */
export function DraftActions({ projectId, pageId, compare, setCompare, done }: {
  projectId: string;
  pageId: string;
  compare: boolean;
  setCompare: (compare: boolean) => void;
  /** 确认或撤回之后重读草稿和项目。 */
  done: () => void;
}) {
  const id = useId();
  const [asking, setAsking] = useState<Action>();
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function run(action: Action, by: string) {
    setBusy(true);
    setError("");
    try {
      await (action === "confirm" ? confirmDrafts : revertDrafts)(projectId, pageId, by);
      done();
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }

  function start(action: Action) {
    const by = engineerName();
    if (by) void run(action, by);
    else setAsking(action);
  }

  function submitName(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!asking || !name.trim()) return;
    rememberEngineer(name);
    setAsking(undefined);
    void run(asking, name.trim());
  }

  return (
    <>
      <div className="flex min-w-0 flex-wrap items-center gap-1.5">
        <ToggleGroup type="single" size="sm" spacing={0} variant="outline" aria-label="文字草稿显示"
          value={compare ? "diff" : "after"} onValueChange={(value) => { if (value) setCompare(value === "diff"); }}>
          <ToggleGroupItem value="after">改后</ToggleGroupItem>
          <ToggleGroupItem value="diff">对比</ToggleGroupItem>
        </ToggleGroup>
        <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => start("revert")}>
          <Undo2 data-icon="inline-start" />撤回本页
        </Button>
        <Button type="button" size="sm" disabled={busy} onClick={() => start("confirm")}>
          <CircleCheck data-icon="inline-start" />确认草稿
        </Button>
      </div>
      {error && <p className="basis-full text-sm wrap-anywhere text-destructive" role="alert">{error}</p>}
      {asking && (
        <Dialog open onOpenChange={(open) => { if (!open) setAsking(undefined); }}>
          <DialogContent showCloseButton={false} aria-describedby={undefined}>
            <DialogHeader>
              <DialogTitle>{actionLabels[asking]}</DialogTitle>
            </DialogHeader>
            <form onSubmit={submitName} className="flex flex-col gap-4">
              <Field>
                <FieldLabel htmlFor={id}>{asking === "confirm" ? "确认人姓名" : "撤回人姓名"}</FieldLabel>
                <Input id={id} value={name} onChange={(event) => setName(event.target.value)} autoComplete="name" required autoFocus />
              </Field>
              <DialogFooter>
                <Button type="button" variant="outline" onClick={() => setAsking(undefined)}>取消</Button>
                <Button type="submit" disabled={!name.trim()}>{actionLabels[asking]}</Button>
              </DialogFooter>
            </form>
          </DialogContent>
        </Dialog>
      )}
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
