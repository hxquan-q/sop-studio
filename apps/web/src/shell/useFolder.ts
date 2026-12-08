import { useCallback, useEffect, useRef, useState } from "react";
import { assignFileRole, errorText, getFolder, importFolder, uploadToFolder } from "../lib/api";
import { onWrites } from "../lib/chat";
import type { FileRole } from "../model/FileRole";
import type { FolderState } from "../model/FolderState";

const POLL_MS = 1500;

export type FolderView = {
  state?: FolderState;
  error: string;
  busy: boolean;
  upload: (files: readonly File[]) => void;
  assign: (path: string, role: FileRole | null) => void;
  importNow: () => void;
  reload: () => void;
};

/**
 * 项目文件夹的现状。回到窗口、Agent 写入后重读；导入进行中轮询，导入完成时通知项目重读。
 * 没有文件夹的项目不读。
 */
export function useFolder(projectId: string, enabled: boolean, onImported: () => void): FolderView {
  const [state, setState] = useState<FolderState>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  // 读取各取一个序号，只采用最新发出那次的结果：轮询、回到窗口和 Agent 写入可能同时在途，先发的可能后到。
  const latest = useRef(0);
  const latestWrite = useRef(0);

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

  // 写操作的结果是写之后的状态：只让位于更晚的写，并作废写完之前发出的读。
  async function act(action: () => Promise<FolderState>) {
    const seq = ++latestWrite.current;
    setBusy(true);
    setError("");
    try {
      const next = await action();
      if (seq !== latestWrite.current) return;
      latest.current += 1;
      setState(next);
    } catch (e) {
      if (seq === latestWrite.current) setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  return {
    state,
    error,
    busy,
    upload: (files) => void act(() => uploadToFolder(projectId, files)),
    assign: (path, role) => void act(() => assignFileRole(projectId, path, role)),
    importNow: () => void act(() => importFolder(projectId)),
    reload: () => void load(),
  };
}
