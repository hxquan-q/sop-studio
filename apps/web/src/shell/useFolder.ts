import { useCallback, useEffect, useRef, useState } from "react";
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

/**
 * 项目文件夹的现状。回到窗口、Agent 写入后重读；导入进行中轮询，导入完成时通知项目重读。
 * 没有文件夹的项目不读。
 */
export function useFolder(projectId: string, enabled: boolean, onImported: () => void): FolderView {
  const [state, setState] = useState<FolderState>();
  const [error, setError] = useState("");
  const [actionError, setActionError] = useState("");
  const [busy, setBusy] = useState(false);
  const [scanning, setScanning] = useState(false);
  const writing = useRef(false);
  const scanningManually = useRef(false);
  // 读取各取一个序号，只采用最新发出那次的结果：轮询、回到窗口和 Agent 写入可能同时在途，先发的可能后到。
  const latest = useRef(0);

  const load = useCallback((signal?: AbortSignal) => {
    const seq = ++latest.current;
    return getFolder(projectId, signal).then(
      (next) => {
        if (seq !== latest.current) return;
        setState(next);
        setError("");
      },
      (e: unknown) => {
        if (seq === latest.current && !signal?.aborted) setError(errorText(e));
      },
    );
  }, [projectId]);

  useEffect(() => {
    if (!enabled) return;
    const abort = new AbortController();
    void load(abort.signal);
    const reload = () => void load();
    window.addEventListener("focus", reload);
    const unsubscribe = onWrites(reload);
    return () => {
      abort.abort();
      window.removeEventListener("focus", reload);
      unsubscribe();
    };
  }, [enabled, load]);

  // 上一次读完再排下一次，慢请求不会叠起来。
  const running = state?.import.kind === "running";
  useEffect(() => {
    if (!running) return;
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    const next = () => {
      timer = setTimeout(() => void load().finally(() => { if (!stopped) next(); }), POLL_MS);
    };
    next();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, [running, load]);

  // 导入可能由别的窗口发起，这里只看到从未导入变成已导入，所以不要求中间读到过进行中。
  const previous = useRef(state?.import.kind);
  useEffect(() => {
    const kind = state?.import.kind;
    if (previous.current && previous.current !== "imported" && kind === "imported") onImported();
    previous.current = kind;
  }, [state, onImported]);

  // 写回状态优先于写完之前发出的读。背景扫描不能抹掉一次手工操作的错误。
  async function act(action: () => Promise<FolderState>): Promise<void> {
    if (writing.current) throw new Error("正在处理文件");
    writing.current = true;
    setBusy(true);
    setActionError("");
    try {
      const next = await action();
      latest.current += 1;
      setState(next);
      setError("");
    } finally {
      writing.current = false;
      setBusy(false);
    }
  }

  const intake = useSourceIntake((files) => act(() => uploadToFolder(projectId, files)));

  function reload() {
    if (scanningManually.current) return;
    scanningManually.current = true;
    setScanning(true);
    void load().finally(() => {
      scanningManually.current = false;
      setScanning(false);
    });
  }

  function report(action: () => Promise<FolderState>) {
    void act(action).catch((e: unknown) => setActionError(errorText(e)));
  }

  return {
    state,
    error,
    actionError,
    busy,
    scanning,
    intake,
    assign: (path, role) => report(() => assignFileRole(projectId, path, role)),
    importNow: () => report(() => importFolder(projectId)),
    omitReference: (approval) => act(() => omitReference(projectId, approval)),
    reload,
  };
}
