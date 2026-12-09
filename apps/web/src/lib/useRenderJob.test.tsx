import { act, renderHook } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { RenderJob } from "../model/RenderJob";
import { useRenderJob } from "./useRenderJob";

const pending: RenderJob = {
  id: "render-12", projectId: "p & left", pageId: "second",
  state: { kind: "running", stage: "drawing" },
};
const done: RenderJob = { ...pending, state: { kind: "done", findings: [] } };

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("discovers Agent jobs launched after mount, then refreshes published drawings exactly once", async () => {
  vi.useFakeTimers();
  const foreign = { ...pending, id: "render-13", projectId: "another project" };
  const fetch = vi.fn<(url: string) => Promise<Response>>()
    .mockImplementationOnce(async () => Response.json([foreign]))
    .mockImplementationOnce(async () => Response.json([foreign, pending]))
    .mockImplementation(async () => Response.json([foreign, done]));
  vi.stubGlobal("fetch", fetch);
  const refresh = vi.fn();
  const hook = renderHook(() => useRenderJob(pending.projectId, true, refresh));

  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
  expect(fetch.mock.calls[0]?.[0]).toBe("/api/renders?projectId=p+%26+left");
  expect(hook.result.current.busy).toBe(false);
  expect(hook.result.current.job).toBeUndefined();

  await act(async () => { await vi.advanceTimersByTimeAsync(3500); });
  expect(hook.result.current.busy).toBe(true);
  expect(hook.result.current.job?.id).toBe(pending.id);
  expect(hook.result.current.jobForPage(pending.pageId)?.id).toBe(pending.id);
  expect(hook.result.current.jobForPage("other-page")).toBeUndefined();

  await act(async () => { await vi.advanceTimersByTimeAsync(1250); });
  expect(hook.result.current.busy).toBe(false);
  expect(hook.result.current.job?.state.kind).toBe("done");
  expect(refresh).toHaveBeenCalledTimes(1);

  await act(async () => { await vi.advanceTimersByTimeAsync(3500); });
  expect(refresh).toHaveBeenCalledTimes(1);
  hook.unmount();
  const beforeUnmount = fetch.mock.calls.length;
  await vi.advanceTimersByTimeAsync(10000);
  expect(fetch).toHaveBeenCalledTimes(beforeUnmount);
});

it("refreshes once if the first job snapshot already contains a publication", async () => {
  vi.useFakeTimers();
  vi.stubGlobal("fetch", vi.fn(async () => Response.json([done])));
  const refresh = vi.fn();
  renderHook(() => useRenderJob(done.projectId, true, refresh));
  await act(async () => { await vi.advanceTimersByTimeAsync(3500); });
  expect(refresh).toHaveBeenCalledTimes(1);
});

it("retains known running jobs on a transient failure and retries on demand", async () => {
  vi.useFakeTimers();
  const fetch = vi.fn()
    .mockImplementationOnce(async () => Response.json([pending]))
    .mockImplementationOnce(async () => Response.json({ error: "unavailable" }, { status: 503 }))
    .mockImplementation(async () => Response.json([done]));
  vi.stubGlobal("fetch", fetch);
  const refresh = vi.fn();
  const { result } = renderHook(() => useRenderJob(pending.projectId, true, refresh));

  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
  await act(async () => { await vi.advanceTimersByTimeAsync(1250); });
  expect(result.current.busy).toBe(true);
  expect(result.current.pollError).toBe("unavailable");
  await act(async () => { result.current.resume(); });
  expect(result.current.pollError).toBe("");
  expect(result.current.busy).toBe(false);
  expect(refresh).toHaveBeenCalledTimes(1);
});
