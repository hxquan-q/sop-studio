import { useEffect, useRef, useState } from "react";
import { errorText, listRenders, renderView } from "./api";
import type { RenderJob } from "../model/RenderJob";
import type { ViewOrder } from "../model/ViewOrder";

const ACTIVE_REFRESH = 1250;
const IDLE_REFRESH = 3500;
const EMPTY_JOBS: RenderJob[] = [];
const running = (job: RenderJob) => job.state.kind === "running";

export function useRenderJob(projectId: string, available: boolean, refreshPage: () => void) {
  const [snapshot, setSnapshot] = useState<{ projectId: string; jobs: RenderJob[] }>();
  const [foreground, setForeground] = useState<{ projectId: string; id: string }>();
  const [submittingProject, setSubmittingProject] = useState<string>();
  const [error, setError] = useState<{ projectId: string; text: string }>();
  const [attempt, setAttempt] = useState(0);
  const generation = useRef(0);
  const latest = useRef<typeof snapshot>(undefined);
  const jobs = snapshot?.projectId === projectId ? snapshot.jobs : EMPTY_JOBS;
  const preferred = foreground?.projectId === projectId ? jobs.find((item) => item.id === foreground.id) : undefined;
  const job = preferred && running(preferred) ? preferred : jobs.find(running) ?? jobs[0];

  useEffect(() => {
    if (!available) return;
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    let checking = false;

    async function check() {
      if (checking || controller.signal.aborted || document.hidden) return;
      checking = true;
      const version = generation.current;
      let delay = IDLE_REFRESH;
      try {
        const next = (await listRenders(projectId, controller.signal)).filter((item) => item.projectId === projectId);
        if (controller.signal.aborted || version !== generation.current) return;
        const previous = latest.current?.projectId === projectId ? latest.current.jobs : undefined;
        delay = next.some(running) ? ACTIVE_REFRESH : IDLE_REFRESH;
        const published = next.some((item) =>
          item.state.kind === "done" && previous?.find((old) => old.id === item.id)?.state.kind !== "done");
        const changed = !previous || JSON.stringify(previous) !== JSON.stringify(next);
        if (changed) {
          const value = { projectId, jobs: next };
          latest.current = value;
          setSnapshot(value);
        }
        setError(undefined);
        if (published) refreshPage();
      } catch (cause) {
        if (!controller.signal.aborted && version === generation.current) {
          setError({ projectId, text: errorText(cause) });
        }
      } finally {
        checking = false;
        if (!controller.signal.aborted && !document.hidden) timer = setTimeout(check, delay);
      }
    }

    function onVisibility() {
      clearTimeout(timer);
      if (!document.hidden) void check();
    }

    document.addEventListener("visibilitychange", onVisibility);
    void check();
    return () => {
      controller.abort();
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [projectId, available, refreshPage, attempt]);

  async function start(pageId: string, order: ViewOrder) {
    ++generation.current;
    setSubmittingProject(projectId);
    setError(undefined);
    try {
      const next = await renderView(projectId, pageId, order);
      ++generation.current;
      const previous = latest.current?.projectId === projectId ? latest.current.jobs : EMPTY_JOBS;
      const value = { projectId, jobs: [next, ...previous.filter((item) => item.id !== next.id)] };
      latest.current = value;
      setSnapshot(value);
      setForeground({ projectId, id: next.id });
      if (next.state.kind === "done") refreshPage();
    } finally {
      setSubmittingProject((current) => current === projectId ? undefined : current);
      setAttempt((value) => value + 1);
    }
  }

  function resume() {
    setError(undefined);
    setAttempt((value) => value + 1);
  }

  function jobForPage(pageId: string) {
    return jobs.find((item) => item.pageId === pageId && running(item)) ?? jobs.find((item) => item.pageId === pageId);
  }

  return {
    job, busy: available && (submittingProject === projectId || jobs.some(running)),
    pollError: error?.projectId === projectId ? error.text : "",
    jobForPage, resume, start,
  };
}
