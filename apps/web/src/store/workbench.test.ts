// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CURRENT_JOB_STORAGE_KEY, readCurrentJobId } from "../lib/jobSession";
import { useWorkbenchStore } from "./workbench";

const jobPayload = {
  job_id: "ZX-1149-V1.01",
  product_code: "ZX-1149",
  bom_version: "V1.01",
  operations: [],
  blockers: [],
  audit: [],
  has_backdrop: false,
};

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function resetStore() {
  useWorkbenchStore.setState({
    endpoint: null,
    api: null,
    jobId: null,
    job: null,
    jobs: [],
    loading: false,
    error: null,
    lastRelease: null,
    models: null,
    modelsLoading: false,
    generationDrafts: {},
    generationStreaming: false,
    chatStream: null,
  });
}

function mockFetch(jobStatus = 200) {
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url.endsWith("/api/v1/jobs")) return jsonResponse({ jobs: [] });
    if (url.includes("/api/v1/jobs/")) {
      return jobStatus === 200 ? jsonResponse(jobPayload) : jsonResponse({ error: "JOB_NOT_FOUND" }, jobStatus);
    }
    throw new Error(`unexpected fetch: ${url}`);
  });
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

describe("workbench job session persistence", () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    resetStore();
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("restores the current job after browser refresh", async () => {
    sessionStorage.setItem(CURRENT_JOB_STORAGE_KEY, jobPayload.job_id);
    const fetchMock = mockFetch();

    await useWorkbenchStore.getState().boot();

    await vi.waitFor(() => expect(useWorkbenchStore.getState().jobId).toBe(jobPayload.job_id));
    expect(useWorkbenchStore.getState().job?.job_id).toBe(jobPayload.job_id);
    expect(fetchMock).toHaveBeenCalledWith(
      `/api/v1/jobs/${encodeURIComponent(jobPayload.job_id)}`,
      expect.objectContaining({ headers: expect.objectContaining({ "content-type": "application/json" }) }),
    );
  });

  it("migrates the previous cross-tab storage key once", async () => {
    localStorage.setItem(CURRENT_JOB_STORAGE_KEY, jobPayload.job_id);
    mockFetch();

    await useWorkbenchStore.getState().boot();

    await vi.waitFor(() => expect(useWorkbenchStore.getState().jobId).toBe(jobPayload.job_id));
    expect(sessionStorage.getItem(CURRENT_JOB_STORAGE_KEY)).toBe(jobPayload.job_id);
    expect(localStorage.getItem(CURRENT_JOB_STORAGE_KEY)).toBeNull();
  });

  it("drops the obsolete cross-tab key even when this tab already has a job", () => {
    sessionStorage.setItem(CURRENT_JOB_STORAGE_KEY, "CURRENT-JOB");
    localStorage.setItem(CURRENT_JOB_STORAGE_KEY, "OBSOLETE-JOB");

    expect(readCurrentJobId()).toBe("CURRENT-JOB");
    expect(localStorage.getItem(CURRENT_JOB_STORAGE_KEY)).toBeNull();
  });

  it("keeps the tab selection when legacy storage access fails", () => {
    sessionStorage.setItem(CURRENT_JOB_STORAGE_KEY, "CURRENT-JOB");
    vi.stubGlobal("localStorage", undefined);

    expect(readCurrentJobId()).toBe("CURRENT-JOB");
  });

  it("persists a successfully opened job in tab-scoped storage", async () => {
    mockFetch();
    await useWorkbenchStore.getState().boot();

    await useWorkbenchStore.getState().loadJob(jobPayload.job_id);

    expect(readCurrentJobId()).toBe(jobPayload.job_id);
    expect(sessionStorage.getItem(CURRENT_JOB_STORAGE_KEY)).toBe(jobPayload.job_id);
    expect(localStorage.getItem(CURRENT_JOB_STORAGE_KEY)).toBeNull();
  });

  it("opens the job even when storage rejects the write", async () => {
    mockFetch();
    await useWorkbenchStore.getState().boot();
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new DOMException("quota exceeded", "QuotaExceededError");
    });

    await useWorkbenchStore.getState().loadJob(jobPayload.job_id);

    expect(useWorkbenchStore.getState().job?.job_id).toBe(jobPayload.job_id);
    expect(useWorkbenchStore.getState().error).toBeNull();
  });

  it("clears a prior release on a job switch but keeps it on same-job refresh", async () => {
    mockFetch();
    await useWorkbenchStore.getState().boot();
    const released = {
      status: "released" as const,
      package: { status: "released" as const, job_id: jobPayload.job_id, xlsx_filename: "release.xlsx" },
    };
    useWorkbenchStore.setState({ jobId: jobPayload.job_id, lastRelease: released });
    await useWorkbenchStore.getState().loadJob(jobPayload.job_id);
    expect(useWorkbenchStore.getState().lastRelease).toEqual(released);

    useWorkbenchStore.setState({ jobId: "OTHER-JOB", lastRelease: released });
    await useWorkbenchStore.getState().loadJob(jobPayload.job_id);
    expect(useWorkbenchStore.getState().lastRelease).toBeNull();
  });

  it("forgets the saved job when the server no longer has it", async () => {
    sessionStorage.setItem(CURRENT_JOB_STORAGE_KEY, jobPayload.job_id);
    mockFetch(404);

    await useWorkbenchStore.getState().boot();

    await vi.waitFor(() => expect(useWorkbenchStore.getState().error).toContain("JOB_NOT_FOUND"));
    expect(readCurrentJobId()).toBeNull();
  });
});
