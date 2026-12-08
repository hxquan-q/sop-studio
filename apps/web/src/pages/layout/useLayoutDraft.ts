import { useCallback, useEffect, useRef, useState } from "react";
import { errorText, layoutDraftPreview, saveLayoutDraft } from "../../lib/api";
import { useResource } from "../../lib/useResource";
import type { DraftCheckbox } from "../../model/DraftCheckbox";
import type { Layout } from "../../model/Layout";
import type { LayoutDraft } from "../../model/LayoutDraft";

const SAVE_DELAY = 600;

export type Work = { version: number; sheet: string; layout: Layout; checkboxes: DraftCheckbox[] };
export type SaveState = { status: "idle" | "saving" | "saved" } | { status: "error"; error: string };

/**
 * 草稿的工作副本。改动后防抖整体保存，保存依次排队，最后一次为准。
 * 保存回来时如果没有更新的改动，就换成服务端返回的草稿：网格按数字宽度重算，换了工作表时重新预填。
 */
export function useLayoutDraft(initial: LayoutDraft) {
  const id = initial.id;
  const [draft, setDraft] = useState(initial);
  const [work, setWork] = useState<Work>(() => ({
    version: 0, sheet: initial.sheet, layout: initial.layout, checkboxes: initial.checkboxes,
  }));
  const [save, setSave] = useState<SaveState>({ status: "idle" });
  const [lockedAs, setLockedAs] = useState<string>();
  const saved = useRef(0);
  const server = useRef(initial);
  const queue = useRef(Promise.resolve(true));
  const loadPreview = useCallback((signal: AbortSignal) => layoutDraftPreview(id, signal), [id]);
  const { result: preview, retry: retryPreview, refresh: refreshPreview } = useResource(loadPreview);
  const committed = draft.committed?.layoutId ?? lockedAs;

  const persist = useCallback(async (snapshot: Work) => {
    if (snapshot.version <= saved.current) return true;
    setSave({ status: "saving" });
    try {
      const next = await saveLayoutDraft(id, { sheet: snapshot.sheet, layout: snapshot.layout, checkboxes: snapshot.checkboxes });
      const before = server.current;
      server.current = next;
      saved.current = snapshot.version;
      setDraft(next);
      setWork((current) => current.version === snapshot.version
        ? { version: current.version, sheet: next.sheet, layout: next.layout, checkboxes: next.checkboxes }
        : current);
      if (next.sheet !== before.sheet || next.layout.map.grid.maxDigitWidthPx !== before.layout.map.grid.maxDigitWidthPx) {
        refreshPreview();
      }
      setSave({ status: "saved" });
      return true;
    } catch (error) {
      setSave({ status: "error", error: errorText(error) });
      return false;
    }
  }, [id, refreshPreview]);

  const enqueue = useCallback((snapshot: Work) => {
    queue.current = queue.current.then(() => persist(snapshot));
    return queue.current;
  }, [persist]);

  useEffect(() => {
    if (committed || work.version <= saved.current) return;
    const timer = setTimeout(() => void enqueue(work), SAVE_DELAY);
    return () => clearTimeout(timer);
  }, [committed, work, enqueue]);

  // 离开页面时防抖还没到点的改动也要存下。
  const latest = useRef({ work, committed, enqueue });
  useEffect(() => {
    latest.current = { work, committed, enqueue };
  });
  useEffect(() => () => {
    const last = latest.current;
    if (!last.committed && last.work.version > saved.current) void last.enqueue(last.work);
  }, []);

  const edit = useCallback((change: (work: Work) => Partial<Omit<Work, "version">>) => {
    setWork((current) => ({ ...current, ...change(current), version: current.version + 1 }));
  }, []);

  /** 换工作表不等防抖，马上保存。 */
  function changeSheet(sheet: string) {
    const next = { ...work, sheet, version: work.version + 1 };
    setWork(next);
    void enqueue(next);
  }

  /** 立刻存下没保存的改动；全部存好时为真。 */
  function flush() {
    return work.version > saved.current ? enqueue(work) : queue.current;
  }

  return {
    draft,
    work,
    save,
    preview,
    retryPreview,
    /** 已写入公司库的版式编号。 */
    committed,
    /** 换了工作表、新表的预览还没读回来。 */
    switching: work.sheet !== draft.sheet || (preview.status === "ready" && preview.data.sheet !== draft.sheet),
    edit,
    changeSheet,
    flush,
    lock: setLockedAs,
  };
}
