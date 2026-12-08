import { Button, Dialog, Tabs } from "@raystack/apsara";
import { CircleCheck, Undo2 } from "lucide-react";
import { useState, type FormEvent } from "react";
import { errorText } from "../../lib/api";
import { confirmAllDrafts, confirmDrafts, engineerName, rememberEngineer, revertDrafts } from "../../lib/chat";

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
      {error && <span className="op-summary flow-error" role="alert">{error}</span>}
      <div className="op-toolbar-actions">
        <Tabs value={compare ? "diff" : "after"} onValueChange={(value) => setCompare(value === "diff")}
          variant="segmented" size="small" className="op-view">
          <Tabs.List>
            <Tabs.Tab value="after">改后</Tabs.Tab>
            <Tabs.Tab value="diff">对比</Tabs.Tab>
          </Tabs.List>
        </Tabs>
        <Button type="button" variant="outline" color="neutral" size="small" leadingIcon={<Undo2 size={14} />}
          disabled={busy} onClick={() => start("revert")}>撤回本页</Button>
        <Button type="button" size="small" leadingIcon={<CircleCheck size={14} />}
          disabled={busy} onClick={() => start("confirm")}>确认草稿</Button>
      </div>
      {asking && (
        <Dialog open onOpenChange={(open) => { if (!open) setAsking(undefined); }}>
          <Dialog.Content showCloseButton={false}>
            <Dialog.Header>
              <Dialog.Title>{actionLabels[asking]}</Dialog.Title>
            </Dialog.Header>
            <form onSubmit={submitName}>
              <Dialog.Body>
                <fieldset className="flow-fields">
                  <label>
                    {asking === "confirm" ? "确认人姓名" : "撤回人姓名"}
                    <input value={name} onChange={(event) => setName(event.target.value)} autoComplete="name" required autoFocus />
                  </label>
                </fieldset>
              </Dialog.Body>
              <Dialog.Footer>
                <Button type="submit" disabled={!name.trim()}>{actionLabels[asking]}</Button>
                <Button type="button" variant="outline" onClick={() => setAsking(undefined)}>取消</Button>
              </Dialog.Footer>
            </form>
          </Dialog.Content>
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
      <Button type="button" size="small" leadingIcon={<CircleCheck size={14} />}
        disabled={disabled || busy} onClick={() => { setError(""); setOpen(true); }}>
        {busy ? "正在确认…" : "确认全部草稿"}
      </Button>
      {open && (
        <Dialog open onOpenChange={(next) => { if (!next && !busy) setOpen(false); }}>
          <Dialog.Content showCloseButton={false}>
            <Dialog.Header>
              <Dialog.Title>确认全部草稿</Dialog.Title>
            </Dialog.Header>
            <form onSubmit={submit}>
              <Dialog.Body>
                {error && <p className="flow-error" role="alert">{error}</p>}
                <fieldset className="flow-fields">
                  <label>
                    确认人姓名
                    <input value={name} onChange={(event) => setName(event.target.value)} autoComplete="name" required autoFocus />
                  </label>
                </fieldset>
              </Dialog.Body>
              <Dialog.Footer>
                <Button type="submit" disabled={!name.trim() || busy}>确认全部草稿</Button>
                <Button type="button" variant="outline" disabled={busy} onClick={() => setOpen(false)}>取消</Button>
              </Dialog.Footer>
            </form>
          </Dialog.Content>
        </Dialog>
      )}
    </>
  );
}
