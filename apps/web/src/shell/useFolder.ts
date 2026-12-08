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

  const load = useCallback((signal?: AbortSignal) => getFolder(projectId, signal).then(
    (next) => {
      setState(next);
      setError("");
    },
    (e: unknown) => {
      if (!signal?.aborted) setError(errorText(e));
    },
  ), [projectId]);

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

  const running = state?.import.kind === "running";
  useEffect(() => {
    if (!running) return;
    const timer = setInterval(() => void load(), POLL_MS);
    return () => clearInterval(timer);
  }, [running, load]);

  const previous = useRef(state?.import.kind);
  useEffect(() => {
    const kind = state?.import.kind;
    if (previous.current === "running" && kind === "imported") onImported();
    previous.current = kind;
  }, [state, onImported]);

  async function act(action: () => Promise<FolderState>) {
    setBusy(true);
    setError("");
    try {
      setState(await action());
    } catch (e) {
      setError(errorText(e));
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
