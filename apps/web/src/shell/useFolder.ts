import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { assignFileRole, errorText, getFolder, importFolder, omitReference, uploadToFolder } from "../lib/api";
import { onWrites } from "../lib/chat";
import type { FileRole } from "../model/FileRole";
import type { FolderState } from "../model/FolderState";
import type { OmitReference } from "../model/OmitReference";
import { useSourceIntake, type SourceIntake } from "./useSourceIntake";

const POLL_MS = 1500;

export type FolderView = {
  state?: FolderState;
  error: string;
  actionError: string;
  busy: boolean;
  scanning: boolean;
  intake: SourceIntake;
  assign: (path: string, role: FileRole | null) => void;
  importNow: () => void;
  omitReference: (approval: OmitReference) => Promise<void>;
  reload: () => void;
};

type Binding = { projectId: string; folderPath: string | undefined };
type Read = { binding: Binding; state?: FolderState; error: string };

/**
 * 项目和当前目录共同拥有扫描结果。窗口回焦、Agent 写入、重绑与导入轮询可并发，不串目录。
 */
export function useFolder(projectId: string, folderPath: string | undefined, refreshProject: () => void): FolderView {
  const binding = useMemo((): Binding => ({ projectId, folderPath }), [projectId, folderPath]);
  const owner = useRef<Binding | undefined>(undefined);
  useLayoutEffect(() => {
    owner.current = binding;
    return () => { if (owner.current === binding) owner.current = undefined; };
  }, [binding]);

  const [read, setRead] = useState<Read>();
  const state = read?.binding === binding ? read.state : undefined;
  const error = read?.binding === binding ? read.error : "";
  const [actionFailure, setActionFailure] = useState<{ binding: Binding; reason: string }>();
  const [busy, setBusy] = useState(false);
  const [scanOwner, setScanOwner] = useState<Binding>();
  const writing = useRef(false);
  const manualScan = useRef<Binding | undefined>(undefined);
  const latest = useRef(0);

  const load = useCallback((signal?: AbortSignal) => {
    if (!binding.folderPath || owner.current !== binding) return Promise.resolve();
    const seq = ++latest.current;
    const current = () => owner.current === binding && seq === latest.current && !signal?.aborted;
    const failed = (reason: string) => {
      setRead((prior) => ({ binding, state: prior?.binding === binding ? prior.state : undefined, error: reason }));
    };
    return getFolder(binding.projectId, signal).then(
      (next) => {
        if (!current()) return;
        if (next.projectId !== binding.projectId) {
          failed("读取结果不属于当前项目，请重新扫描");
        } else if (next.folder !== binding.folderPath) {
          // 可能从另一个窗口重新定位：先读取当前项目绑定，不展示未核验的列表。
          refreshProject();
        } else {
          setRead({ binding, state: next, error: "" });
        }
      },
      (cause: unknown) => {
        if (current()) failed(errorText(cause));
      },
    );
  }, [binding, refreshProject]);

  useEffect(() => {
    if (!binding.folderPath) return;
    const abort = new AbortController();
    const reload = () => void load(abort.signal);
    reload();
    window.addEventListener("focus", reload);
    const unsubscribe = onWrites(reload);
    return () => {
      abort.abort();
      window.removeEventListener("focus", reload);
      unsubscribe();
    };
  }, [binding, load]);

  // 上一次读完再排下一次，慢请求不会叠起来。
  const running = state?.import.kind === "running";
  useEffect(() => {
    if (!running) return;
    const abort = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    const next = () => {
      timer = setTimeout(() => void load(abort.signal).finally(() => { if (!abort.signal.aborted) next(); }), POLL_MS);
    };
    next();
    return () => {
      abort.abort();
      clearTimeout(timer);
    };
  }, [running, load]);

  // 新目录的首次结果不与旧目录的等待或已导入状态比较。
  const previous = useRef<{ binding: Binding; kind: FolderState["import"]["kind"] | undefined } | undefined>(undefined);
  useEffect(() => {
    const kind = state?.import.kind;
    const prior = previous.current;
    if (prior?.binding === binding && prior.kind && prior.kind !== "imported" && kind === "imported") refreshProject();
    previous.current = { binding, kind };
  }, [binding, state, refreshProject]);

  // 写回只作用于发起时的目录；背景扫描不覆盖一次手工操作的错误。
  async function act(action: () => Promise<FolderState>): Promise<void> {
    if (writing.current) throw new Error("正在处理文件");
    writing.current = true;
    setBusy(true);
    setActionFailure(undefined);
    try {
      const next = await action();
      if (owner.current !== binding || next.projectId !== binding.projectId || next.folder !== binding.folderPath) {
        if (owner.current === binding && next.projectId === binding.projectId) refreshProject();
        throw new Error("项目文件夹已更换，请先核对操作结果");
      }
      latest.current += 1;
      setRead({ binding, state: next, error: "" });
    } finally {
      writing.current = false;
      setBusy(false);
    }
  }

  const intake = useSourceIntake((files) => act(() => uploadToFolder(projectId, files)));

  function reload() {
    if (manualScan.current === binding) return;
    manualScan.current = binding;
    setScanOwner(binding);
    void load().finally(() => {
      if (manualScan.current !== binding) return;
      manualScan.current = undefined;
      setScanOwner(undefined);
    });
  }

  function report(action: () => Promise<FolderState>) {
    void act(action).catch((cause: unknown) => {
      if (owner.current === binding) setActionFailure({ binding, reason: errorText(cause) });
    });
  }

  return {
    state,
    error,
    actionError: actionFailure?.binding === binding ? actionFailure.reason : "",
    busy,
    scanning: scanOwner === binding,
    intake,
    assign: (path, role) => report(() => assignFileRole(projectId, path, role)),
    importNow: () => report(() => importFolder(projectId)),
    omitReference: (approval) => act(() => omitReference(projectId, approval)),
    reload,
  };
}
