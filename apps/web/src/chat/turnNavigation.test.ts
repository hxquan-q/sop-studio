import { expect, it } from "vitest";
import type { ChatEvent } from "../model/ChatEvent";
import type { EventBody } from "../model/EventBody";
import type { Page } from "../model/Page";
import type { Workspace } from "./labels";
import { replay } from "./replay";
import { blockAnchorId, blockedCadQuestionDestination, questionDestination, readDirectory, toolAnchorId, turnGroups } from "./turnNavigation";

const model = { providerId: "local", model: "demo" };
const date = "2026-12-08T02:30:00Z";
const hash = "f".repeat(64);
const ws: Workspace = {
  projectId: "p",
  project: { id: "p", name: "装配", model: "", revision: "", route: [], book: [], views: [], datums: [], substitutions: [] },
  pages: [],
  revisions: [{ number: 2, origin: { kind: "generated" }, createdAt: date, file: { path: "r/2.xlsx", sha256: hash, size: 10 } }],
};
const start: EventBody = { kind: "turnStarted", mode: "dispatch", model, message: { text: "定位第十工序", mentions: [], attachments: [] } };
const complete: EventBody = { kind: "turnFinished", outcome: { kind: "completed" }, pages: [], cells: 0 };
const ask: EventBody = { kind: "ask", questionId: "q", prompt: "选择并核对图位", options: [], findings: [] };
const tool: EventBody = { kind: "toolCall", callId: "g", tool: "generate", title: "生成工作簿", input: "{}" };
const book: EventBody = { kind: "toolResult", callId: "g", outcome: { kind: "ok" }, pages: [], output: "",
  workbook: { projectId: "p", revision: 2, sha256: hash } };
const replayOf = (...bodies: Array<[EventBody, string]>) => replay(bodies.map(([body, turnId], i): ChatEvent => ({
  body, turnId, conversationId: "c", seq: i + 1, at: date, actor: { kind: "agent", model },
})));

it("Agent 尚未开始或刚收到第一个片段时，轮次/插话的容器标识都不变", () => {
  const initial = replayOf([start, "t"]).running!;
  const first = replayOf([start,"t"], [tool,"t"]).running!;
  expect(turnGroups(initial).at(-1)?.key).toBe(turnGroups(first).at(-1)?.key);
  const steer: EventBody = { kind: "steer", message: { ...start.message, text: "修改待核对项" } };
  const waiting = replayOf([start,"t"], [tool,"t"], [steer,"t"]).running!;
  const following = replayOf([start,"t"], [tool,"t"], [steer,"t"], [ask,"t"]).running!;
  expect(turnGroups(waiting).at(-1)?.key).toBe(turnGroups(following).at(-1)?.key);
  expect(turnGroups(following).at(-1)?.key).not.toBe(turnGroups(initial).at(-1)?.key);
});

it("目录只索引当前待处理、真实执行中和同项目可核验的产物；目标为单个事件", () => {
  const old: EventBody = { ...ask, questionId: "older", prompt: "失效的提问" };
  const running: EventBody = { ...tool, callId: "running", title: "检查零件" };
  const done: EventBody = { ...book, workbook: undefined };
  const stale: EventBody = { ...book, callId: "stale", workbook: { projectId: "p", revision: 2, sha256: "e".repeat(64) } };
  const state = replayOf([start,"old"], [old,"old"], [tool,"old"], [book,"old"], [complete,"old"],
    [start,"now"], [tool,"now"], [done,"now"], [{ ...tool, callId: "stale" },"now"], [stale,"now"], [running,"now"], [ask,"now"]);
  const ctx = { state, feedAvailable: true, stopping: false, cid: "c", conversationProject: "p", ws };
  const entries = readDirectory(ctx);
  expect(entries.filter((entry) => entry.group === "artifact").map(({ title }) => title)).toEqual(["SOP 工作簿 · R2"]);
  expect(entries.filter((entry) => entry.group === "active").map(({ title }) => title)).toEqual(["检查零件"]);
  expect(entries.filter((entry) => entry.group === "decision").map(({ title }) => title)).toEqual(["选择并核对图位"]);
  const liveTarget = entries.find((entry) => entry.group === "active");
  const toolGroup = state.running?.parts.find((part) => part.kind === "tools" && part.calls.some((call) => call.callId === "running"));
  expect(liveTarget?.focusId).toBe(toolAnchorId(blockAnchorId("now", toolGroup!.key), 0));
  expect(questionDestination(state, "q")).toEqual(expect.objectContaining({ focusId: "ask-q" }));
  expect(questionDestination(state, "older")).toBeUndefined();
  expect(readDirectory({ ...ctx, feedAvailable: false }).filter((entry) => entry.group === "active" || entry.group === "decision")).toEqual([]);
  expect(readDirectory({ ...ctx, conversationProject: "any-other" }).filter((entry) => entry.group === "artifact")).toEqual([]);
});

const attachment = (name: string, id = name) => ({ id, name, bytes: 1, mediaType: "application/octet-stream" });
const withFiles = (text: string, ...names: string[]) => ({
  text, mentions: [], attachments: names.map((name) => attachment(name)),
});

it("搜索同对话已发送的首轮和补充附件；同名目标保持各自精确的消息 ID", () => {
  const first: EventBody = { ...start, message: withFiles("", "路线表.csv", "装配清单.xlsx") };
  const supplement: EventBody = { kind: "steer", message: withFiles("", "路线表.csv", "补充证据.stp") };
  const later: EventBody = { ...start, message: withFiles("核对回传", "最终文件.xlsx") };
  const state = replayOf([first, "first"], [supplement, "first"], [complete, "first"], [later, "later"]);
  const ctx = { state, feedAvailable: true, stopping: false, cid: "c", conversationLoaded: true, conversationProject: "p", activeProjectId: "p" };
  const rows = readDirectory(ctx);
  expect(rows.map(({ title, focusId, messageId, search }) => ({ title, focusId, messageId, search }))).toEqual([
    { title: "核对回传", focusId: "turn:later:user", messageId: "turn:later:user", search: "核对回传 最终文件.xlsx" },
    { title: "路线表.csv", focusId: "turn:first:user", messageId: "turn:first:user", search: " 路线表.csv 装配清单.xlsx" },
    { title: "路线表.csv", focusId: "2", messageId: "2", search: " 路线表.csv 补充证据.stp" },
  ]);
});

it("未核实会话或项目不匹配时，不索引附件；只接受安全文件名", () => {
  const state = replayOf([{ ...start, message: withFiles("", "..", "../私有目录.stp", "C:\\路径.csv", "名称\u202E.txt", "同轮附件.csv") }, "t"]);
  const ctx = { state, feedAvailable: false, stopping: false, cid: "c", conversationLoaded: true, conversationProject: "p", activeProjectId: "p" };
  const visible = readDirectory(ctx);
  expect(visible).toEqual([expect.objectContaining({ title: "同轮附件.csv", search: " 同轮附件.csv" })]);
  for (const blocked of [{ conversationLoaded: false }, { cid: undefined }, { activeProjectId: "another" }, { activeProjectId: undefined }]) {
    expect(readDirectory({ ...ctx, ...blocked })).toEqual([expect.objectContaining({ title: "附件请求", search: "" })]);
  }
  expect(readDirectory({ ...ctx, conversationProject: undefined, activeProjectId: undefined })).toEqual(visible);
});

it("目录附注只公开其它安全文件的数量和真实消息来源", () => {
  const first: EventBody = { ...start, message: withFiles("核对本轮", "首件路线.csv", "次要文件.txt", "C:\\不应展示.stp") };
  const follow: EventBody = { kind: "steer", message: withFiles("", "补充文件.xlsx") };
  const state = replayOf([first, "t"], [follow, "t"]);
  const ctx = { state, feedAvailable: true, stopping: false, cid: "c", conversationLoaded: true, conversationProject: "p", activeProjectId: "p" };
  expect(readDirectory(ctx).map(({ attachments }) => attachments)).toEqual([
    { names: ["首件路线.csv", "次要文件.txt"], only: false, source: "opening" },
    { names: ["补充文件.xlsx"], only: true, source: "follow-up" },
  ]);
  expect(readDirectory({ ...ctx, activeProjectId: "another" }).map(({ attachments }) => attachments)).toEqual([undefined]);
});

it("同轮多个真正可答提问均按公开顺序定位，完成轮仍可去精确卡片", () => {
  const cad = (questionId: string, id: string, bomRow = 4, projectId = "p"): EventBody => ({
    kind: "ask", questionId, prompt: "同名选件", options: [], findings: [],
    cadSelection: { projectId, operationId: "op", pageId: id, materialSeq: 3,
      bomRow, bomEvidenceSha256: hash, stepSha256: hash, occurrences: ["2/4", "2/5"] },
  });
  // Emit an authoritative Studio actor for structured CAD asks, not a model-authored label.
  const entries = [
    [start, "prior"], [cad("previous", "page-a"), "prior"], [complete, "prior"],
    [start, "now"], [cad("superseded", "page-a"), "now"], [cad("99", "page-b"), "now"], [cad("1", "page-a", 6), "now"],
    [cad("answered", "page-c"), "now"], [{ kind: "answer", questionId: "answered", answer: { kind: "choice", index: 0 } }, "now"],
    [cad("foreign", "page-d", 4, "other"), "now"], [complete, "now"],
  ] satisfies [EventBody, string][];
  const state = replay(entries.map(([body, turnId], i): ChatEvent => ({
    body, turnId, conversationId: "c", seq: i + 1, at: date,
    actor: body.kind === "ask" ? { kind: "studio" } : body.kind === "answer" ? { kind: "engineer" } : { kind: "agent", model },
  })));
  const unavailableQuestion = (id: string) => id === "foreign";
  const page = (id: string, sheetName: string): Page => ({ id, sheetName, operationId: "op", layoutId: "synthetic",
    header: { product: "", operationCode: "010", operationName: "", hsf: false, esd: false, keyStation: false },
    document: { number: "", templateNo: "", page: 1, pages: 2 }, materials: [], steps: [], notes: [], mutualCheck: [], selfCheck: [],
    technicalRequirements: [], parameters: [], tools: [], overrides: [], panels: [], signoff: {}, callouts: [], history: [] });
  const directory = { state, feedAvailable: true, stopping: false, unavailableQuestion, cid: "c", conversationLoaded: true,
    conversationProject: "p", ws: { ...ws, pages: [page("page-a", "合成主表"), page("page-b", "合成续表")] } };
  expect(state.running).toBeUndefined();
  expect(readDirectory(directory).filter((item) => item.group === "decision").map(({ questionId, detail }) => [questionId, detail]))
    .toEqual([["1", "待回答 · 合成主表"], ["99", "待回答 · 合成续表"]]);
  expect(questionDestination(state, "99", [], unavailableQuestion)).toEqual({
    messageId: "turn:now:segment:initial", focusId: "ask-99",
  });
  for (const id of ["previous", "superseded", "answered", "foreign"]) {
    expect(questionDestination(state, id, [], unavailableQuestion)).toBeUndefined();
  }
  expect(readDirectory({ ...directory, feedAvailable: false }).filter((entry) => entry.group === "decision")).toEqual([]);
  expect(readDirectory({ ...directory, conversationLoaded: false }).filter((entry) => entry.group === "decision")).toEqual([]);
  expect(readDirectory({ ...directory, turns: [
    { id: "now", conversationId: "c", seq: 2, startedAt: date, mode: "dispatch", model },
    { id: "not-yet-replayed", conversationId: "c", seq: 3, startedAt: date, mode: "dispatch", model },
  ] }).filter((entry) => entry.group === "decision")).toEqual([]);
});

it("出图回执只能定位此前已存在、范围相同并且仍可答的 Studio 选件题", () => {
  const cad = { projectId: "p", operationId: "op", pageId: "sheet", materialSeq: 3, bomRow: 4,
    bomEvidenceSha256: hash, stepSha256: hash, occurrences: ["2/4", "2/5"] };
  const target = { questionId: "q", projectId: "p", operationId: "op", pageId: "sheet", materialSeq: 3 };
  const typed: EventBody = { ...ask, cadSelection: cad };
  const render: EventBody = { kind: "toolCall", callId: "r", tool: "render", title: "出图", input: "" };
  const receipt: EventBody = { kind: "toolResult", callId: "r", output: "", pages: [], cadQuestion: target,
    outcome: { kind: "blocked", reason: "安全提示", code: "cadSelectionRequired" } };
  const answer: EventBody = { kind: "answer", questionId: "q", answer: { kind: "choice", index: 0 } };
  const base = [[start, false], [typed, true], [render, false], [receipt, false], [complete, false]] satisfies [EventBody, boolean][];
  const read = (bodies: [EventBody, boolean][]) => {
    const state = replay(bodies.map(([body, studio], i): ChatEvent => ({
      body, turnId: "t", conversationId: "c", at: date, seq: i + 1, actor: studio ? { kind: "studio" } : { kind: "agent", model },
    })));
    const item = state.items.find((entry) => entry.kind === "turn");
    const tools = item?.kind === "turn" && item.turn.parts.find((entry) => entry.kind === "tools");
    if (!tools || tools.kind !== "tools" || !tools.calls[0]) throw Error("缺合成出图回执");
    return { call: tools.calls[0], ctx: { state, feedAvailable: true, stopping: false, conversationLoaded: true, cid: "c",
      conversationProject: "p", activeProjectId: "p" } };
  };
  const real = read(base);
  expect(blockedCadQuestionDestination(real.ctx, real.call)?.focusId).toBe("ask-q");
  for (const guard of [{ feedAvailable: false }, { stopping: true }, { cid: "other" },
    { activeProjectId: "other" }, { conversationLoaded: false }, { unavailableQuestion: () => true }, { cadReplyPending: () => true }]) {
    expect(blockedCadQuestionDestination({ ...real.ctx, ...guard }, real.call)).toBeUndefined();
  }
  for (const queued of [
    [[start, false], [render, false], [receipt, false], [typed, true], [complete, false]],
    [[start, false], [typed, false], [render, false], [receipt, false], [complete, false]],
    [[start, false], [typed, true], [render, false], [{ ...receipt, cadQuestion: { ...target, pageId: "elsewhere" } }, false], [complete, false]],
    [...base, [answer, false]],
    [...base, [{ ...typed, questionId: "replacement" }, true]],
  ] satisfies [EventBody, boolean][][]) {
    const stale = read(queued);
    expect(blockedCadQuestionDestination(stale.ctx, stale.call)).toBeUndefined();
  }
});
