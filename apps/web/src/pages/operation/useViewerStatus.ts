import { useEffect, useRef, useState } from "react";
import { errorText } from "../../lib/api";
import { getViewer, getViewerJob, prepareViewer } from "../../lib/viewer";
import type { ViewerStatus } from "../../model/ViewerStatus";

export function useViewerStatus(projectId: string) {
  const [status, setStatus] = useState<ViewerStatus>();
  const [error, setError] = useState("");
  const [version, setVersion] = useState(0);
  const [preparing, setPreparing] = useState(false);
  const [explicitlyOpened, setExplicitlyOpened] = useState(false);
  const preparingNow = useRef(false);
  const running = status?.job?.state.kind === "running" ? status.job.id : undefined;

  useEffect(() => {
    const controller = new AbortController();
    getViewer(projectId, controller.signal).then(
      (next) => { if (!controller.signal.aborted) setStatus(next); },
      (failure: unknown) => { if (!controller.signal.aborted) setError(errorText(failure)); },
    );
    return () => controller.abort();
  }, [projectId, version]);

  useEffect(() => {
    if (!running) return;
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const job = await getViewerJob(running, controller.signal);
        if (controller.signal.aborted) return;
        if (job.state.kind === "running") {
          setStatus((current) => current && { ...current, job });
          timer = setTimeout(poll, 1500);
        } else {
          setVersion((value) => value + 1);
        }
      } catch (failure) {
        if (!controller.signal.aborted) setError(errorText(failure));
      }
    };
    timer = setTimeout(poll, 1500);
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, [running]);

  // 会话被出图占着时隔一会儿再查，出图结束后自动变为可拾取或待打开。
  const busy = !running && status?.session === "busy";
  useEffect(() => {
    if (!busy) return;
    const timer = setTimeout(() => setVersion((value) => value + 1), 3000);
    return () => clearTimeout(timer);
  }, [busy, version]);

  async function prepare() {
    if (!status || busy || running || preparingNow.current) return;
    preparingNow.current = true;
    setPreparing(true);
    setExplicitlyOpened(true);
    setError("");
    try {
      const job = await prepareViewer(projectId);
      setStatus((current) => current && { ...current, job });
      if (job.state.kind === "done") setVersion((value) => value + 1);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      preparingNow.current = false;
      setPreparing(false);
    }
  }

  function reload() {
    setError("");
    setVersion((value) => value + 1);
  }

  return { status, error, running: Boolean(running), busy, preparing, explicitlyOpened, prepare, reload };
}
