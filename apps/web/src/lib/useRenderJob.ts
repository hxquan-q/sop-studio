import { useEffect, useState } from "react";
import { errorText, getRender, listRenders, renderView } from "./api";
import type { RenderJob } from "../model/RenderJob";
import type { ViewOrder } from "../model/ViewOrder";

export function useRenderJob(projectId: string, available: boolean, refreshPage: () => void) {
  const [job, setJob] = useState<RenderJob>();
  const [submitting, setSubmitting] = useState(false);
  const [pollError, setPollError] = useState("");
  const [restoreAttempt, setRestoreAttempt] = useState(0);
  const running = job?.state.kind === "running" ? job.id : undefined;

  useEffect(() => {
    if (!available) return;
    const controller = new AbortController();
    void listRenders(controller.signal).then((jobs) => {
      if (!controller.signal.aborted) {
        const projectJobs = jobs.filter((item) => item.projectId === projectId);
        setJob((current) => current ?? projectJobs.find((item) => item.state.kind === "running") ?? projectJobs[0]);
      }
    }).catch((error: unknown) => {
      if (!controller.signal.aborted) setPollError(errorText(error));
    });
    return () => controller.abort();
  }, [projectId, available, restoreAttempt]);

  useEffect(() => {
    if (!running || pollError) return;
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const next = await getRender(running, controller.signal);
        if (controller.signal.aborted) return;
        setJob(next);
        if (next.state.kind === "running") {
          timer = setTimeout(poll, 1250);
        } else {
          // 双面作业逐面挂图；背面失败时也要读回已挂上的正面。
          refreshPage();
        }
      } catch (error) {
        if (!controller.signal.aborted) setPollError(errorText(error));
      }
    };
    timer = setTimeout(poll, 1250);
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, [running, pollError, refreshPage]);

  async function start(pageId: string, order: ViewOrder) {
    setSubmitting(true);
    setPollError("");
    try {
      const next = await renderView(projectId, pageId, order);
      setJob(next);
      if (next.state.kind !== "running") refreshPage();
    } finally {
      setSubmitting(false);
    }
  }

  function resume() {
    setPollError("");
    if (!running) setRestoreAttempt((value) => value + 1);
  }

  return { job, busy: submitting || Boolean(running), pollError, resume, start };
}
