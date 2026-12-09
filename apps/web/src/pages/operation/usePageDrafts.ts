import { useEffect, useMemo, useState } from "react";
import type { PageWrite } from "../../model/PageWrite";
import { errorText } from "../../lib/api";
import { onWrites, pageDrafts } from "../../lib/chat";
import { draftCells } from "./drafts";

/** 在线项目提供；Demo 没有 Agent 写入。 */
export type DraftSource = { projectId: string; refresh: () => void };

/** 本页的 Agent 草稿：对话面板宣布写到本页（或不确定哪页）时重读草稿和项目。 */
export function usePageDrafts(source: DraftSource | undefined, pageId: string | undefined) {
  const projectId = source?.projectId;
  const refresh = source?.refresh;
  const [loaded, setLoaded] = useState<{ projectId: string; pageId: string; attempt: number; writes: PageWrite[]; error: string }>();
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    setLoaded((prior) => prior?.projectId === projectId && prior?.pageId === pageId ? prior : undefined);
    if (!projectId || !pageId) return;
    const controller = new AbortController();
    pageDrafts(projectId, pageId, controller.signal).then(
      (writes) => {
        if (!controller.signal.aborted) setLoaded({ projectId, pageId, attempt, writes, error: "" });
      },
      (failure: unknown) => {
        if (!controller.signal.aborted) setLoaded({ projectId, pageId, attempt, writes: [], error: errorText(failure) });
      },
    );
    return () => controller.abort();
  }, [projectId, pageId, attempt]);

  useEffect(() => {
    if (!projectId || !pageId || !refresh) return;
    return onWrites((pageIds) => {
      if (pageIds.length > 0 && !pageIds.includes(pageId)) return;
      setAttempt((value) => value + 1);
      refresh();
    });
  }, [projectId, pageId, refresh]);

  const current = loaded?.projectId === projectId && loaded?.pageId === pageId ? loaded : undefined;
  const cells = useMemo(() => draftCells(current?.writes ?? []), [current]);
  const loading = Boolean(projectId && pageId && current?.attempt !== attempt);
  return { cells, error: current?.error ?? "", loading, reload: () => setAttempt((value) => value + 1) };
}
