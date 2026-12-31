import { FileUp } from "lucide-react";
import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Spinner } from "@/components/ui/spinner";
import { errorText } from "@/lib/api";
import { engineerName, onWrites, rememberEngineer } from "@/lib/chat";
import { useResource } from "@/lib/useResource";
import type { IngestRecord } from "@/model/IngestRecord";
import type { ViewerImport } from "@/model/ViewerImport";
import { alertClass } from "./operation/form";

const MAX_BYTES = 16 * 1024 * 1024;

/** 只有在最近一次提交后发起的重读，才能替换这一份回执。 */
export function useViewerData<T>(projectId: string, ingest: IngestRecord, read: (id: string, signal: AbortSignal) => Promise<T>) {
  const revision = useRef(0);
  const latestIngest = useRef(ingest);
  useLayoutEffect(() => { latestIngest.current = ingest; }, [ingest]);
  const [receipt, setReceipt] = useState<{ status: "ready"; data: T }>();
  const load = useCallback(async (signal: AbortSignal) => {
    const started = revision.current;
    try {
      return await read(projectId, signal);
    } finally {
      if (!signal.aborted && started === revision.current) setReceipt(undefined);
    }
  }, [projectId, ingest, read]);
  const { result, retry, refresh } = useResource(load);
  function accept(data: T) {
    revision.current += 1;
    // 并发重读可能已经包含后续裁定。保留当前画面，等提交后的读取确定关联行。
    if (latestIngest.current !== ingest) refresh();
    else setReceipt({ status: "ready", data });
  }
  return { result: receipt ?? result, retry, refresh, accept };
}

// JSON.parse 会把重复的行号或裁定覆盖成最后一个值。对比规范化前后的成员数，忽略字符串里的冒号。
function memberCount(text: string) {
  let count = 0;
  let quoted = false;
  for (let i = 0; i < text.length; i += 1) {
    if (text[i] === "\\") i += 1;
    else if (text[i] === '"') quoted = !quoted;
    else if (!quoted && text[i] === ":") count += 1;
  }
  return count;
}

type ImportOptions<FileData, Receipt> = {
  projectId: string;
  action: string;
  signerLabel: string;
  fileLabel: string;
  disabled: boolean;
  submit: (projectId: string, payload: ViewerImport<FileData>) => Promise<Receipt>;
  imported: (receipt: Receipt, file: FileData) => void;
};

/** 两种文件共用选取、署名和提交过程。字段和归档证据由导入接口核对。 */
export function useViewerImport<FileData, Receipt>({
  projectId, action, signerLabel, fileLabel, disabled, submit, imported,
}: ImportOptions<FileData, Receipt>) {
  const id = useId();
  const picker = useRef<HTMLInputElement>(null);
  const signer = useRef<HTMLInputElement>(null);
  const [by, setBy] = useState(engineerName);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const current = useRef<AbortController | null>(null);
  const edited = useRef(false);
  const disabledNow = useRef(disabled);
  const locked = disabled || busy;

  useLayoutEffect(() => () => {
    if (!current.current) return;
    current.current.abort();
    current.current = null;
    setBusy(false);
    setError("");
  }, [projectId]);
  useLayoutEffect(() => { disabledNow.current = disabled; }, [disabled]);
  useEffect(() => onWrites(() => {
    if (!edited.current && !current.current) setBy(engineerName());
  }), []);

  function needSigner() {
    signer.current?.focus();
  }

  function ready() {
    if (locked || current.current) return false;
    if (by.trim()) return true;
    setError(`请填写${signerLabel}`);
    needSigner();
    return false;
  }

  async function upload(file: File) {
    if (!ready()) return;
    const task = new AbortController();
    current.current = task;
    setBusy(true);
    setError("");
    try {
      if (file.size > MAX_BYTES) throw new Error("查看器文件超过 16 MiB");
      const text = await file.text();
      if (task.signal.aborted) return;
      if (disabledNow.current) throw new Error("项目正在更新，请稍后重试");
      let data: FileData;
      try {
        data = JSON.parse(text);
        if (memberCount(text) !== memberCount(JSON.stringify(data))) throw new Error("核对或模块文件含有重复字段");
      } catch (reason) {
        throw new Error(`无法解析 JSON 文件：${errorText(reason)}`);
      }
      const name = by.trim();
      const receipt = await submit(projectId, { by: name, file: data });
      if (task.signal.aborted) return;
      setBy(name);
      edited.current = false;
      rememberEngineer(name);
      imported(receipt, data);
    } catch (reason) {
      if (!task.signal.aborted) setError(errorText(reason));
    } finally {
      if (current.current === task) {
        setBusy(false);
        current.current = null;
      }
    }
  }

  const controls = (
    <div className="flex min-w-0 flex-wrap items-center gap-2">
      <div className="flex items-center gap-2">
        <Label htmlFor={id} className="shrink-0 text-xs text-muted-foreground">{signerLabel}</Label>
        <Input id={id} ref={signer} value={by} autoComplete="name" disabled={locked} className="h-7 w-28"
          onChange={(event) => {
            edited.current = true;
            setBy(event.target.value);
            if (error === `请填写${signerLabel}`) setError("");
          }} />
      </div>
      <input ref={picker} type="file" accept=".json" hidden aria-label={fileLabel} disabled={locked}
        onChange={(event) => {
          const file = event.currentTarget.files?.[0];
          event.currentTarget.value = "";
          if (file) void upload(file);
        }} />
      <Button type="button" size="sm" variant="outline" disabled={locked} aria-busy={busy}
        onClick={() => { if (ready()) picker.current?.click(); }}>
        {busy ? <Spinner aria-hidden="true" data-icon="inline-start" /> : <FileUp aria-hidden="true" data-icon="inline-start" />}
        {action}
      </Button>
    </div>
  );
  const alert = error && <p role="alert" className={`${alertClass} whitespace-pre-wrap`}>{error}</p>;
  return { by, busy, controls, alert, needSigner };
}
