import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "./App";
import type { Comment } from "./model/Comment";
import type { FolderFile } from "./model/FolderFile";
import type { FolderState } from "./model/FolderState";
import type { IngestRecord } from "./model/IngestRecord";
import type { Page } from "./model/Page";
import type { PageWrite } from "./model/PageWrite";
import type { Project } from "./model/Project";
import type { ReviewState } from "./model/ReviewState";
import type { Revision } from "./model/Revision";

const date = "2026-01-01T00:00:00Z";
const project: Project = {
  id: "project", name: "装配项目", model: "", revision: "", folder: "D:/项目/样品", book: [], views: [], datums: [], substitutions: [],
  route: [{ id: "op", code: "01", name: "装配", kind: "assembly", keyStation: false, noNewMaterial: false, state: { kind: "draft" } }],
};
const ingest: IngestRecord = { sources: [], bom: [], bomFields: [], bomSheets: [], matches: { lines: [], unmatchedOccurrences: [] }, allocations: [], findings: [] };

function sheet(id: string, name: string, step: string, n: number): Page {
  return {
    id, operationId: "op", sheetName: name, layoutId: "layout",
    header: { product: "", operationCode: "01", operationName: "装配", hsf: false, esd: false, keyStation: false },
    materials: [], steps: [step], mutualCheck: [], selfCheck: [], notes: [], technicalRequirements: [],
    parameters: [], tools: [], panels: [], callouts: [], overrides: [], signoff: {}, history: [],
    document: { number: "", templateNo: "", page: n, pages: 2 },
  };
}

const first = sheet("first", "首页", "准备部件", 1);
const second = sheet("second", "续页", "复核外观", 2);
const comment: Comment = {
  id: "comment", pageId: "second", projectId: project.id, pageVersion: 1, state: "open",
  target: { kind: "page" }, createdAt: date,
  thread: [{ actor: { kind: "engineer" }, at: date, body: { kind: "note", text: "请复核此页", pages: [] } }],
};

const newRevision = (number: number): Revision => ({
  number, origin: { kind: "generated" }, file: { path: `r/${number}.xlsx`, sha256: "aa", size: 1 }, createdAt: date,
});

function file(path: string, recognized: FolderFile["recognized"], source?: FolderFile["source"]): FolderFile {
  return { path, recognized, source, size: 1, modified: date };
}

const folderSnapshot = (imported: boolean): FolderState => ({
  projectId: project.id, folder: project.folder!, missing: false, outputDir: "输出", truncated: false,
  files: imported ? [
    file("部件.step", ["step"], "current"), file("bom.xlsx", ["bom"], "current"), file("路线.xlsx", ["route"], "current"),
  ] : [file("部件.step", ["step"])],
  import: imported ? { kind: "imported", changed: [] } : { kind: "waiting", missing: ["bom", "route"], duplicated: [], ambiguous: [] },
});

function serve({ initiallyImported = true, revisions = [], comments = [], draft, generationError, scanError, uploadError }: {
  initiallyImported?: boolean; revisions?: Revision[]; comments?: Comment[]; draft?: PageWrite; generationError?: string;
  scanError?: string; uploadError?: string;
} = {}) {
  // 这些流程从项目设置里的资料页开始；需要别的落点的用例随后自行改地址。
  window.history.replaceState(null, "", "/#/project");
  let imported = initiallyImported;
  const renderedPage: Page = draft && draft.target.kind === "panel" ? {
    ...second, panels: [{ id: draft.target.id, viewId: "detail", image: draft.after, rect: { x: 0, y: 0, cx: 100, cy: 100 } }],
  } : second;
  const history: ReviewState["history"] = {
    subject: project.id, revisions: [...revisions], diffs: [], audits: [], confirmations: [], signatures: [],
  };
  const mock = vi.fn(async (url: string, init?: RequestInit) => {
    const selected = imported ? project : { ...project, route: [] };
    if (url === "/api/projects") return Response.json([selected]);
    if (url === "/api/projects/project") return Response.json(selected);
    if (url === "/api/projects/project/pages") return Response.json(imported ? [first, renderedPage] : []);
    if (url === "/api/projects/project/ingest" && imported) return Response.json(ingest);
    if (url === "/api/projects/project/folder") {
      if (scanError) {
        const error = scanError;
        scanError = undefined;
        return Response.json({ error }, { status: 503 });
      }
      return Response.json(folderSnapshot(imported));
    }
    if (url === "/api/projects/project/folder/files" && init?.method === "POST") {
      if (uploadError) {
        const error = uploadError;
        uploadError = undefined;
        return Response.json({ error }, { status: 409 });
      }
      imported = true;
      return Response.json(folderSnapshot(imported));
    }
    if (url === "/api/projects/project/review") return Response.json({
      history, gates: history.revisions.map((r) => ({ revision: r.number, gate: comments.length ? "openComments" : "ready", unchecked: [] })),
    } satisfies ReviewState);
    if (url === "/api/projects/project/generate" && init?.method === "POST") {
      if (generationError) {
        const error = generationError;
        generationError = undefined;
        return Response.json({ error }, { status: 409 });
      }
      const next = Math.max(0, ...history.revisions.map((r) => r.number)) + 1;
      const revision = { ...newRevision(next), outputSkipped: "输出文件已存在" };
      history.revisions.push(revision);
      return Response.json(revision);
    }
    if (url.startsWith("/api/projects/project/revisions?") && init?.method === "POST") {
      const revision: Revision = { ...newRevision(2), origin: { kind: "excelReturn", fileName: "修改.xlsx" }, parent: 1 };
      history.revisions.push(revision);
      return Response.json(revision);
    }
    if (url === "/api/projects/project/comments") return Response.json(comments);
    if (url === "/api/projects/project/proposals" || url.endsWith("/drafts")) return Response.json(url.includes("/second/") && draft ? [draft] : []);
    if (url === "/api/render?projectId=project") return Response.json({ available: false });
    const sheetPage = [first, renderedPage].find((page) => url === `/api/projects/project/pages/${page.id}/worksheet`);
    if (sheetPage) return Response.json({ sheet: sheetPage.sheetName, area: "A1:A1", orientation: "landscape", merges: [],
      shapes: sheetPage.panels.map(({ id, rect }) => ({ id, name: id, kind: "picture", rect, text: "" })),
      grid: { columnsEmu: [900000], rowsEmu: [300000], maxDigitWidthPx: 7 }, cells: [{ cell: "A1", text: sheetPage.steps[0] }] });
    return new Response(null, { status: 404 });
  });
  vi.stubGlobal("fetch", mock);
  return mock;
}

afterEach(() => {
  cleanup();
  localStorage.clear();
  window.history.replaceState(null, "", "/");
  vi.unstubAllGlobals();
});

it("从资料页补齐原件，导入成功后直接进入工序编制", async () => {
  const fetch = serve({ initiallyImported: false });
  render(<App />);
  const sources = await screen.findByRole("region", { name: "受控原件" });
  await within(sources).findByText("缺少原件 · 2 项");
  expect(within(sources).getAllByText("缺少")).toHaveLength(2);
  expect(within(sources).getByText("部件.step")).toBeVisible();
  expect(screen.queryByRole("link", { name: "进入工序" })).not.toBeInTheDocument();
  fireEvent.change(within(sources).getByLabelText("添加受控原件"), {
    target: { files: [new File(["bom"], "bom.xlsx"), new File(["route"], "路线.xlsx")] },
  });
  expect(fetch).not.toHaveBeenCalledWith("/api/projects/project/folder/files", expect.anything());
  fireEvent.click(within(sources).getByRole("button", { name: "上传这批原件" }));
  expect(await within(sources).findByText("已导入")).toBeVisible();
  expect(fetch).toHaveBeenCalledWith("/api/projects/project/folder/files", expect.objectContaining({ method: "POST" }));
  fireEvent.click(await screen.findByRole("link", { name: "进入工序" }));
  expect(await screen.findByRole("button", { name: "编制工序" })).toBeEnabled();
  expect(screen.getByText("工序图不可用")).toBeVisible();
  await waitFor(() => expect(screen.getByLabelText("编辑栏")).toHaveTextContent("准备部件"));
});

it("扫描失败可以重读；批次移除、切画布和重试不产生额外上传", async () => {
  const fetch = serve({ initiallyImported: false, scanError: "文件夹尚不可读", uploadError: "项目文件暂时冲突" });
  render(<App />);
  const sources = await screen.findByRole("region", { name: "受控原件" });
  expect(await within(sources).findByRole("alert")).toHaveTextContent("文件夹尚不可读");
  fireEvent.click(within(sources).getByRole("button", { name: "重新读取" }));
  await within(sources).findByText("缺少原件 · 2 项");

  const bom = new File(["bom"], "bom.xlsx");
  const repeated = new File(["different"], "BOM.xlsx");
  const route = new File(["route"], "路线.xlsx");
  fireEvent.drop(sources, { dataTransfer: { files: [bom, repeated, route] } });
  const send = within(sources).getByRole("button", { name: "上传这批原件" });
  expect(send).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(send);
  const posts = () => fetch.mock.calls.filter(([url]) => url.endsWith("/folder/files"));
  expect(posts()).toHaveLength(0);
  fireEvent.click(within(sources).getByRole("button", { name: "移除待上传文件 2：BOM.xlsx" }));
  expect(within(sources).getByRole("button", { name: "移除待上传文件 2：路线.xlsx" })).toHaveFocus();
  expect(send).toHaveAttribute("aria-disabled", "false");

  fireEvent.click(screen.getByRole("link", { name: "生成与复审" }));
  await screen.findByRole("button", { name: "生成 SOP" });
  fireEvent.click(screen.getByRole("link", { name: /^资料/ }));
  const restored = await screen.findByRole("region", { name: "受控原件" });
  expect(within(restored).getByRole("list", { name: "待上传文件" })).toHaveTextContent("bom.xlsx");
  const firstSend = within(restored).getByRole("button", { name: "上传这批原件" });
  firstSend.focus();
  fireEvent.click(firstSend);
  expect(await within(restored).findByRole("alert")).toHaveTextContent("项目文件暂时冲突");
  expect(within(within(restored).getByRole("list", { name: "待上传文件" })).getAllByRole("listitem")).toHaveLength(2);
  expect(posts()).toHaveLength(1);
  expect(within(restored).getByRole("button", { name: "重试上传" })).toHaveFocus();
  expect(within(restored).getByText("上传结果未确认 · 待上传文件已保留")).toBeVisible();
  fireEvent.click(within(restored).getByRole("button", { name: "核对项目文件" }));
  await waitFor(() => expect(within(restored).getByRole("button", { name: "重试上传" })).toHaveAttribute("aria-disabled", "false"));
  expect(within(restored).getByRole("textbox", { name: "按文件名或路径查找" })).toHaveFocus();
  expect(posts()).toHaveLength(1);

  const retry = within(restored).getByRole("button", { name: "重试上传" });
  retry.focus();
  fireEvent.click(retry);
  expect(await within(restored).findByText("已放入项目文件夹 2 个原件")).toBeVisible();
  expect(within(restored).getByRole("button", { name: "添加原件" })).toHaveFocus();
  expect(posts()).toHaveLength(2);
  for (const [, init] of posts()) {
    expect((init?.body as FormData).getAll("file").map((part) => (part as File).name)).toEqual(["bom.xlsx", "路线.xlsx"]);
  }
});

it("重新定位后立即读取新目录，忽略仍在路上的旧扫描", async () => {
  const fetch = serve({ initiallyImported: false });
  const fallback = fetch.getMockImplementation()!;
  const moved = "D:/项目/已定位";
  let currentFolder = project.folder!;
  let reads = 0;
  let finishOld!: (result: Response) => void;
  const oldScan = new Promise<Response>((resolve) => { finishOld = resolve; });
  fetch.mockImplementation(async (url, init) => {
    if (url === "/api/projects/project") {
      if (init?.method === "PATCH") currentFolder = moved;
      return Response.json({ ...project, route: [], folder: currentFolder });
    }
    if (url === "/api/projects/project/folder") {
      reads += 1;
      if (reads === 1) return Response.json({ ...folderSnapshot(false), files: [], missing: true });
      if (reads === 2) return Response.json({ error: "旧目录暂时不可读" }, { status: 503 });
      if (reads === 3) return oldScan;
      return Response.json({
        ...folderSnapshot(false), folder: currentFolder, files: [file("新目录.step", ["step"])],
      });
    }
    return fallback(url, init);
  });

  render(<App />);
  const sources = await screen.findByRole("region", { name: "受控原件" });
  await within(sources).findByRole("button", { name: "重新定位" });
  fireEvent(window, new Event("focus"));
  const retry = await within(sources).findByRole("button", { name: "重新读取" });
  fireEvent.click(retry);
  await waitFor(() => expect(reads).toBe(3));

  fireEvent.click(within(sources).getByRole("button", { name: "重新定位" }));
  const dialog = await screen.findByRole("dialog", { name: "重新定位项目文件夹" });
  fireEvent.change(within(dialog).getByLabelText("文件夹"), { target: { value: moved } });
  fireEvent.click(within(dialog).getByRole("button", { name: "定位" }));

  await waitFor(() => expect(currentFolder).toBe(moved));
  await waitFor(() => expect(within(screen.getByRole("region", { name: "受控原件" })).getByText("新目录.step")).toBeVisible());
  const relocated = within(screen.getByRole("region", { name: "受控原件" }));
  await act(async () => {
    finishOld(Response.json({
      ...folderSnapshot(true), files: [file("旧目录.step", ["step"])],
    }));
  });
  expect(relocated.getByText("新目录.step")).toBeVisible();
  expect(relocated.queryByText("旧目录.step")).not.toBeInTheDocument();
  expect(relocated.queryByText("已导入")).not.toBeInTheDocument();
});

it("在工作簿页面处理生成失败、定位新修订，并回传 Excel 为另一修订", async () => {
  const fetch = serve({ generationError: "找不到受控版式" });
  render(<App />);
  fireEvent.click(await screen.findByRole("link", { name: "生成与复审" }));
  fireEvent.click(await screen.findByRole("button", { name: "生成 SOP" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("生成 SOP 失败：找不到受控版式");
  await waitFor(() => expect(screen.getByRole("button", { name: "生成 SOP" })).toBeEnabled());
  fireEvent.click(screen.getByRole("button", { name: "生成 SOP" }));
  const revision = await screen.findByRole("region", { name: "当前修订 R1" });
  expect(within(revision).getByRole("link", { name: "下载 XLSX" })).toHaveAttribute("href", "/api/projects/project/revisions/1/file");
  expect(screen.getByText(/未另存至项目文件夹：输出文件已存在/)).toBeVisible();
  const fileInput = screen.getByLabelText("回传工作簿");
  const edited = new File(["xlsx"], "修改.xlsx");
  fireEvent.change(fileInput, { target: { files: [edited] } });
  expect(await screen.findByRole("region", { name: "当前修订 R2" })).toBeVisible();
  expect(window.location.hash).toBe("#/review/2");
  expect(fetch).toHaveBeenCalledWith("/api/projects/project/revisions?fileName=%E4%BF%AE%E6%94%B9.xlsx",
    expect.objectContaining({ method: "POST", body: edited }));
});

it("后台配图与生成竞争时，不把旧 XLSX 冒充新修订，可以等出图后重试", async () => {
  const pending = "工序图仍在生成，完成后再生成 SOP";
  const fetch = serve({ revisions: [newRevision(1)], generationError: pending });
  window.history.replaceState(null, "", "/?project=project#/review/1");
  render(<App />);

  const generate = await screen.findByRole("button", { name: "重新生成 SOP" });
  fireEvent.click(generate);
  expect(await screen.findByText((text) => text.includes(pending))).toBeVisible();
  expect(window.location.hash).toBe("#/review/1");
  expect(within(screen.getByRole("region", { name: "当前修订 R1" })).getByRole("link", { name: "下载 XLSX" }))
    .toHaveAttribute("href", "/api/projects/project/revisions/1/file");
  expect(screen.queryByRole("region", { name: "当前修订 R2" })).not.toBeInTheDocument();

  await waitFor(() => expect(screen.getByRole("button", { name: "重新生成 SOP" })).toBeEnabled());
  fireEvent.click(screen.getByRole("button", { name: "重新生成 SOP" }));
  const newer = await screen.findByRole("region", { name: "当前修订 R2" });
  expect(within(newer).getByRole("link", { name: "下载 XLSX" })).toHaveAttribute("href", "/api/projects/project/revisions/2/file");
  expect(fetch.mock.calls.filter(([url]) => url === "/api/projects/project/generate")).toHaveLength(2);
});

it("从复审评论打开精确的工序续页，切页后后退回到续页", async () => {
  serve({ revisions: [newRevision(1)], comments: [comment] });
  window.history.replaceState(null, "", "/?project=project#/review");
  render(<App />);
  fireEvent.click(await screen.findByRole("link", { name: "续页" }));
  await waitFor(() => expect(screen.getByLabelText("编辑栏")).toHaveTextContent("复核外观"));
  expect(screen.getByRole("link", { name: /续页/ })).toHaveAttribute("aria-current", "page");
  fireEvent.click(screen.getByRole("link", { name: "首页" }));
  await waitFor(() => expect(screen.getByLabelText("编辑栏")).toHaveTextContent("准备部件"));
  window.history.back();
  await waitFor(() => expect(screen.getByLabelText("编辑栏")).toHaveTextContent("复核外观"));
});

it("把 Agent 新图标成草稿，能直接查看改前改后的图以及确认和撤回入口", async () => {
  const draft: PageWrite = {
    id: "draft", projectId: project.id, pageId: second.id, turnId: "chat-t1", actor: { kind: "studio" },
    target: { kind: "panel", id: "Panel_second_0" }, before: "images/old.png", after: "images/new.png",
    rationale: "按工序出图", sources: [], baseVersion: 1, at: date, state: { kind: "draft" },
  };
  serve({ draft });
  localStorage.setItem("sop-studio.canvas-open", "0");
  window.history.replaceState(null, "", "/?project=project#/operation/op/second");
  render(<App />);
  expect(await screen.findByRole("button", { name: "确认草稿" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "撤回本页" })).toBeEnabled();
  fireEvent.click(await screen.findByRole("button", { name: "草稿图 · Panel_second_0" }));
  expect(screen.getByRole("img", { name: "原图" })).toHaveAttribute("src", "/api/projects/project/files/images/old.png");
  expect(screen.getByRole("img", { name: "草稿图" })).toHaveAttribute("src", "/api/projects/project/files/images/new.png");
});

it("失效工作表链接不降级到其他页", async () => {
  serve();
  window.history.replaceState(null, "", "/?project=project#/operation/op/deleted");
  render(<App />);
  expect(await screen.findByText("找不到这张工序页")).toBeVisible();
  expect(screen.queryByText("准备部件")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("link", { name: "查看工序" }));
  await waitFor(() => expect(screen.getByLabelText("编辑栏")).toHaveTextContent("准备部件"));
});

it("上传放入文件不算归档：查询丢失、导入失败、工程师重试并成功后才进入工序", async () => {
  const base = serve({ initiallyImported: true });
  const waiting = folderSnapshot(false);
  const sourceFiles = folderSnapshot(true).files.map(({ source: _, ...rest }) => rest);
  let snapshot = waiting;
  let readFailure = false;
  let importResponse: ((response: Response) => void) | undefined;
  const calls: string[] = [];
  const wrap = vi.fn(async (url: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    calls.push(`${method} ${url}`);
    if (url === "/api/projects/project/folder") {
      return readFailure ? Response.json({ error: "读取暂时中断" }, { status: 503 }) : Response.json(snapshot);
    }
    if (url === "/api/projects/project/folder/files" && method === "POST") {
      snapshot = { ...waiting, files: sourceFiles, import: { kind: "running", stage: "解析 STEP", jobId: "j1" } };
      readFailure = true;
      return Response.json(snapshot);
    }
    if (url === "/api/projects/project/folder/import" && method === "POST") {
      return new Promise<Response>((resolve) => { importResponse = resolve; });
    }
    if (snapshot.import.kind !== "imported") {
      if (url === "/api/projects/project") return Response.json({ ...project, route: [] });
      if (url === "/api/projects/project/pages") return Response.json([]);
      if (url === "/api/projects/project/ingest") return new Response(null, { status: 404 });
    }
    return base(url, init);
  });
  vi.stubGlobal("fetch", wrap);
  render(<App />);
  const source = within(await screen.findByRole("region", { name: "受控原件" }));
  expect(await source.findByText("缺少原件 · 2 项")).toBeVisible();
  fireEvent.change(source.getByLabelText("添加受控原件"), {
    target: { files: [new File(["route"], "路线.xlsx"), new File(["bom"], "bom.xlsx")] },
  });
  fireEvent.click(source.getByRole("button", { name: "上传这批原件" }));
  expect(await source.findByText("已放入项目文件夹 2 个原件")).toBeVisible();
  expect(source.getByText("解析 STEP")).toBeVisible();
  expect(screen.queryByRole("link", { name: "进入工序" })).not.toBeInTheDocument();
  expect(source.queryByText("已导入")).not.toBeInTheDocument();
  expect(source.queryByRole("button", { name: "重试上传" })).not.toBeInTheDocument();
  window.dispatchEvent(new Event("focus"));
  expect(await source.findByRole("alert")).toHaveTextContent("读取暂时中断");
  expect(source.getByText("导入状态待核验")).toBeVisible();
  expect(screen.getByRole("link", { name: "资料 状态未核验" })).toBeVisible();
  const cached = within(source.getByRole("region", { name: "应用观察到的导入状态" }));
  expect(cached.getByText("上次读取的阶段")).toBeVisible();
  expect(cached.getByText("解析 STEP")).toBeVisible();
  expect(cached.queryByRole("status")).not.toBeInTheDocument();
  expect(cached.queryByText("应用记录的阶段")).not.toBeInTheDocument();
  expect(source.queryByRole("button", { name: "重新导入" })).not.toBeInTheDocument();
  const detail = source.getByRole("button", { name: "继续查询" });
  readFailure = false;
  snapshot = { ...snapshot, import: { kind: "failed", reason: "解析 STEP 失败：没有可用几何" } };
  detail.focus();
  fireEvent.click(detail);
  expect(await source.findByText("原件未归档")).toBeVisible();
  expect(source.getByRole("alert")).toHaveTextContent("没有可用几何");
  expect(source.getByText("导入失败").closest("[tabindex]")).toHaveFocus();
  const posts = () => calls.filter((call) => call.startsWith("POST"));
  expect(posts()).toEqual(["POST /api/projects/project/folder/files"]);

  const retry = source.getByRole("button", { name: "重新导入" });
  retry.focus();
  fireEvent.click(retry);
  fireEvent.click(retry);
  expect(await source.findByText("正在处理文件…")).toBeVisible();
  expect(posts()).toEqual(["POST /api/projects/project/folder/files", "POST /api/projects/project/folder/import"]);
  snapshot = { ...snapshot, import: { kind: "running", jobId: "j2", stage: "核对 BOM" } };
  importResponse!(Response.json(snapshot));
  expect(await source.findByText("核对 BOM")).toBeVisible();
  snapshot = folderSnapshot(true);
  window.dispatchEvent(new Event("focus"));
  expect(await source.findByText("已导入")).toBeVisible();
  expect(source.queryByRole("button", { name: "重新导入" })).not.toBeInTheDocument();
  expect(posts()).toHaveLength(2);
  expect(await screen.findByRole("link", { name: "进入工序" })).toBeVisible();
});


it("资料工作台可直接停止导入、处理停止失败并用原资料重新导入", async () => {
  const fetch = serve({ initiallyImported: false });
  const fallback = fetch.getMockImplementation()!;
  let status: FolderState["import"] = { kind: "running", jobId: "import-7", stage: "读取 STEP 装配" };
  let requests = 0;
  let finishStop!: (result: Response) => void;
  const stopping = new Promise<Response>((resolve) => { finishStop = resolve; });
  fetch.mockImplementation(async (url, init) => {
    if (url === "/api/projects/project/folder") return Response.json({ ...folderSnapshot(false), import: status });
    if (url === "/api/imports/import-7" && init?.method === "DELETE") {
      requests += 1;
      if (requests === 1) return Response.json({ error: "暂时无法停止" }, { status: 503 });
      return stopping;
    }
    if (url === "/api/projects/project/folder/import" && init?.method === "POST") {
      status = { kind: "running", jobId: "import-8", stage: "重新读取 STEP 装配" };
      return Response.json({ ...folderSnapshot(false), import: status });
    }
    return fallback(url, init);
  });
  render(<App />);
  const sources = await screen.findByRole("region", { name: "受控原件" });
  const stop = await within(sources).findByRole("button", { name: "停止导入" });
  fireEvent.click(stop);
  expect(await within(sources).findByText("暂时无法停止")).toBeVisible();
  const again = within(sources).getByRole("button", { name: "停止导入" });
  again.focus();
  fireEvent.click(again);
  const pending = within(sources).getByRole("button", { name: "正在停止…" });
  expect(pending).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(pending);
  expect(requests).toBe(2);

  status = { kind: "failed", reason: "已手动取消" };
  finishStop(Response.json({ id: "import-7", projectId: project.id, state: { kind: "cancelled" } }));
  const cancelled = await within(sources).findByText("导入已取消");
  expect(cancelled).toBeVisible();
  expect(cancelled.closest('[tabindex="-1"]')).toHaveFocus();
  expect(screen.queryByText("导入失败")).not.toBeInTheDocument();
  fireEvent.click(within(sources).getByRole("button", { name: "重新导入" }));
  expect(await within(sources).findByText("重新读取 STEP 装配")).toBeVisible();
  expect(fetch).toHaveBeenCalledWith("/api/projects/project/folder/import", expect.objectContaining({ method: "POST" }));
  expect(fetch).not.toHaveBeenCalledWith("/api/projects/project/folder/files", expect.anything());
});
