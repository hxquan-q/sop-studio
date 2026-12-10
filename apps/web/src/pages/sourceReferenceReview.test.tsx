import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../App";
import type { FolderState } from "../model/FolderState";
import type { OmitReference } from "../model/OmitReference";
import type { Project } from "../model/Project";
import type { ReferenceReview } from "../model/ReferenceReview";

const base: Project = { id: "alpha", folder: "D:/合成/甲", name: "变体核对甲", model: "", revision: "",
  route: [], book: [], views: [], datums: [], substitutions: [] };
const other: Project = { ...base, id: "beta", folder: "D:/合成/乙", name: "变体核对乙" };
const first: ReferenceReview = {
  jobId: "import-17", reviewId: "review-17", comparison: "different", decision: "notUsed",
  bom: { path: "物料/生产.xlsx", sha256: "a".repeat(64), declarations: {
    revision: { value: "R01", sheet: "声明", cell: "B2" },
    processVariant: { value: "装配甲", sheet: "声明", cell: "B3" },
  } },
  reference: { path: "样例/参考.xlsx", sha256: "b".repeat(64), declarations: {
    revision: { value: "R01", sheet: "说明", cell: "C2" },
    processVariant: { value: "装配乙", sheet: "说明", cell: "C3" },
  } },
};
const second: ReferenceReview = { ...first, jobId: "import-18", reviewId: "review-18",
  reference: { ...first.reference, sha256: "c".repeat(64), declarations: { ...first.reference.declarations,
    processVariant: { value: "装配丙", sheet: "说明", cell: "C3" },
  } },
};
const approval = (review: ReferenceReview): OmitReference => ({
  jobId: review.jobId, reviewId: review.reviewId, bomSha256: review.bom.sha256, referenceSha256: review.reference.sha256,
});

function serve(options: { read?: (id: string) => Promise<Response>; submit?: () => Response; referenceListed?: () => boolean } = {}) {
  // 核对卡在项目设置的资料页；工作台默认落在工作簿。
  window.history.replaceState(null, "", "/#/project");
  const posted: { id: string; body: OmitReference }[] = [];
  const reads: string[] = [];
  let running = false;
  const fetch = vi.fn(async (url: string, init?: RequestInit) => {
    if (url === "/api/projects") return Response.json([base, other]);
    if (url.startsWith("/api/render?")) return Response.json({ available: false });
    const [, id, endpoint] = url.match(/^\/api\/projects\/(alpha|beta)(?:\/(.*))?$/) ?? [];
    if (!id) return new Response(null, { status: 404 });
    const project = id === "alpha" ? base : other;
    if (!endpoint) return Response.json(project);
    const folder: FolderState = {
      projectId: id, folder: project.folder!, missing: false, truncated: false, outputDir: "输出",
      files: [first.bom.path, ...(options.referenceListed?.() === false ? [] : [first.reference.path])].map((path, i) => ({
        path, size: 8, modified: "2026-01-01T00:00:00Z", recognized: i ? ["finishedSop"] : ["bom"],
      })),
      import: id !== "alpha" ? { kind: "waiting", missing: ["step"], ambiguous: [], duplicated: [] }
        : running ? { kind: "running", jobId: "import-19", stage: "正在核对暂存原件" }
          : { kind: "failed", reason: "导入已暂停，请核对工艺变体" },
    };
    if (endpoint === "folder") return Response.json(folder);
    if (endpoint === "folder/reference-review") {
      if (init?.method !== "POST") {
        reads.push(id);
        return options.read ? options.read(id) : Response.json(first);
      }
      posted.push({ id, body: JSON.parse(String(init.body)) });
      if (options.submit) return options.submit();
      running = true;
      return Response.json({ ...folder, import: { kind: "running", jobId: "import-19", stage: "正在核对暂存原件" } });
    }
    if (endpoint === "pages" || endpoint === "comments") return Response.json([]);
    if (endpoint === "review") return Response.json({ history: {
      subject: id, revisions: [], diffs: [], audits: [], confirmations: [], signatures: [],
    }, gates: [] });
    return new Response(null, { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  return { posted, reads };
}

async function displayed() {
  return within(await screen.findByRole("region", { name: "工艺变体核对" }));
}

async function openReview() {
  fireEvent.click((await displayed()).getByRole("button", { name: "核对并选择下一步" }));
  return within(await screen.findByRole("alertdialog", { name: "排除参考 SOP 后继续导入？" }));
}

afterEach(() => {
  cleanup();
  localStorage.clear();
  window.history.replaceState(null, "", "/");
  vi.unstubAllGlobals();
});

it("shows both located claims, hides the digest by default, and only posts explicit consent", async () => {
  const { posted } = serve();
  render(<App />);
  const card = await displayed();
  const section = screen.getByRole("region", { name: "受控原件" });
  expect(within(section).getByText("待核对原件")).toBeVisible();
  expect(within(section).queryByText("导入失败")).not.toBeInTheDocument();
  expect(screen.getByRole("region", { name: "工艺变体核对" }).compareDocumentPosition(
    within(section).getByRole("list", { name: "所需原件" })
  ) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(card.getByText(first.bom.path)).toBeVisible();
  expect(card.getByText(first.reference.path)).toBeVisible();
  for (const coordinate of ["声明!B2", "声明!B3", "说明!C2", "说明!C3"]) expect(card.getByText(coordinate)).toBeVisible();
  expect(card.getAllByText("R01")).toHaveLength(2);
  expect(card.queryByText(first.bom.sha256)).not.toBeInTheDocument();
  fireEvent.click(card.getByRole("button", { name: "查看原件 SHA-256" }));
  expect(card.getByText(first.bom.sha256)).toBeVisible();
  expect(card.getByText(first.reference.sha256)).toBeVisible();
  const dismissed = await openReview();
  expect(dismissed.getByText(/使用内置版式继续导入/)).toBeVisible();
  fireEvent.click(dismissed.getByRole("button", { name: "取消" }));
  expect(posted).toEqual([]);

  fireEvent.click((await openReview()).getByRole("button", { name: "排除参考并继续" }));
  await waitFor(() => expect(posted).toEqual([{ id: base.id, body: approval(first) }]));
  expect(await screen.findByText("正在核对暂存原件")).toBeVisible();
  expect(screen.queryByRole("region", { name: "工艺变体核对" })).not.toBeInTheDocument();
});

it("withholds both import actions until the current review read confirms there is no pending item", async () => {
  let finish!: (response: Response) => void;
  const { reads, posted } = serve({ read: () => new Promise((complete) => { finish = complete; }) });
  render(<App />);
  const source = within(await screen.findByRole("region", { name: "受控原件" }));
  expect((await source.findByText("正在读取来源核对状态…")).closest("[role=status]")).not.toBeNull();
  expect(source.getByText(/读完后再显示适用的导入操作/)).toBeVisible();
  expect(source.queryByRole("button", { name: "重新导入" })).not.toBeInTheDocument();
  expect(source.queryByRole("button", { name: "重新读取核对事项" })).not.toBeInTheDocument();
  expect(source.queryByRole("button", { name: "核对并选择下一步" })).not.toBeInTheDocument();
  await waitFor(() => expect(reads).toEqual([base.id]));
  const add = source.getByRole("button", { name: "添加原件" });
  add.focus();
  finish(Response.json({ error: "没有待核对的参考工作簿" }, { status: 404 }));
  expect(await source.findByRole("button", { name: "重新导入" })).toBeEnabled();
  expect(source.getByText("导入已暂停，请核对工艺变体")).toBeVisible();
  expect(add).toHaveFocus();
  expect(posted).toEqual([]);
});

it("keeps generic retry hidden when a failed read is retried or current originals do not match the record", async () => {
  let count = 0;
  let finish!: (response: Response) => void;
  const { posted } = serve({ read: () => count++ ? new Promise((complete) => { finish = complete; })
    : Promise.resolve(Response.json({ error: "暂不可达" }, { status: 503 })) });
  render(<App />);
  const source = within(await screen.findByRole("region", { name: "受控原件" }));
  const read = await source.findByRole("button", { name: "重新读取核对事项" });
  expect(source.queryByRole("button", { name: "重新导入" })).not.toBeInTheDocument();
  read.focus();
  fireEvent.click(read);
  expect(read).toHaveFocus();
  expect(read).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(read);
  expect(count).toBe(2);
  finish(Response.json({ ...first, reference: { ...first.reference, path: "已改名的参考文件.xlsx" } }));
  expect(await source.findByText(/核对记录与当前原件不一致/)).toBeVisible();
  expect(read).toHaveFocus();
  expect(source.queryByRole("button", { name: "重新导入" })).not.toBeInTheDocument();
  expect(source.queryByRole("button", { name: "核对并选择下一步" })).not.toBeInTheDocument();
  expect(posted).toEqual([]);
});

it("handles 404 and forbidden reads without fabricating a current confirmable review", async () => {
  let status = 404;
  const { reads, posted } = serve({ read: async () => Response.json({ error: "synthetic" }, { status }) });
  render(<App />);
  expect(await screen.findByText("导入已暂停，请核对工艺变体")).toBeVisible();
  await waitFor(() => expect(reads).toEqual([base.id]));
  expect(screen.queryByRole("region", { name: "工艺变体核对" })).not.toBeInTheDocument();
  status = 403;
  fireEvent(window, new Event("focus"));
  expect(await screen.findByText(/当前无法查看这项工程的来源核对/)).toBeVisible();
  expect(screen.queryByRole("button", { name: "核对并选择下一步" })).not.toBeInTheDocument();
  expect(posted).toEqual([]);
});

it("invalidates a 409 result and requires a new click to send the newly read identifiers", async () => {
  let record = first;
  const { posted } = serve({ read: async () => Response.json(record), submit: () => Response.json({ error: "stale" }, { status: 409 }) });
  render(<App />);
  fireEvent.click((await openReview()).getByRole("button", { name: "排除参考并继续" }));
  expect(await screen.findByText(/原件或核对记录已变更/)).toBeVisible();
  expect(screen.queryByRole("region", { name: "工艺变体核对" })).not.toBeInTheDocument();
  const reload = screen.getByRole("button", { name: "重新读取核对事项" });
  reload.focus();
  fireEvent.click(reload);
  expect(await screen.findByText(/这项核对已失效/)).toBeVisible();
  expect(reload).toHaveFocus();
  record = second;
  fireEvent.click(reload);
  const card = await displayed();
  expect(card.getByText("装配丙")).toBeVisible();
  expect(card.getByRole("button", { name: "核对并选择下一步" })).toHaveFocus();
  expect(posted).toEqual([{ id: base.id, body: approval(first) }]);
  fireEvent.click((await openReview()).getByRole("button", { name: "排除参考并继续" }));
  await waitFor(() => expect(posted).toEqual([
    { id: base.id, body: approval(first) }, { id: base.id, body: approval(second) },
  ]));
});

it("ignores an older review read that finishes after entering another project", async () => {
  let finish!: (response: Response) => void;
  const { reads, posted } = serve({ read: () => new Promise((complete) => { finish = complete; }) });
  render(<App />);
  await waitFor(() => expect(reads).toEqual([base.id]));
  const switcher = screen.getByRole("button", { name: "切换项目" });
  fireEvent.keyDown(switcher, { key: "Enter" });
  fireEvent.click(within(await screen.findByRole("menu")).getByRole("menuitem", { name: other.name }));
  await screen.findByRole("heading", { name: other.name });
  finish(Response.json(first));
  expect(screen.queryByRole("region", { name: "工艺变体核对" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "核对并选择下一步" })).not.toBeInTheDocument();
  expect(posted).toEqual([]);
});


it("withdraws a previously opened decision when a new folder snapshot no longer lists both originals", async () => {
  let listed = true;
  const { posted, reads } = serve({ referenceListed: () => listed });
  render(<App />);
  await openReview();
  listed = false;
  fireEvent(window, new Event("focus"));
  await waitFor(() => expect(reads.length).toBeGreaterThan(1));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument());
  expect(screen.queryByRole("region", { name: "工艺变体核对" })).not.toBeInTheDocument();
  expect(posted).toEqual([]);
});

it("keeps focus through a delayed read and announces when no new review exists", async () => {
  let nextRead: (response: Response) => void = () => {};
  let reads = 0;
  const { posted } = serve({ read: () => {
    if (reads++ === 0) return Promise.resolve(Response.json({ error: "暂时不可读" }, { status: 503 }));
    return new Promise((complete) => { nextRead = complete; });
  } });
  render(<App />);
  const reload = await screen.findByRole("button", { name: "重新读取核对事项" });
  reload.focus();
  fireEvent.click(reload);
  expect((await screen.findByText("正在读取最新的核对事项…")).closest("[role=status]")).not.toBeNull();
  expect(reload).toHaveAttribute("aria-disabled", "true");
  expect(reload).toHaveFocus();
  fireEvent.click(reload);
  expect(reads).toBe(2);
  nextRead(Response.json({ error: "没有待核对的参考工作簿" }, { status: 404 }));
  const done = await screen.findByText("当前没有待核对的参考工作簿。");
  expect(done).toHaveFocus();
  expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  expect(posted).toEqual([]);
});
