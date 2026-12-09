import { expect, it } from "vitest";
import type { ChatEvent } from "../model/ChatEvent";
import type { EventBody } from "../model/EventBody";
import type { Workspace } from "./labels";
import { replay } from "./replay";
import { blockAnchorId, questionDestination, readDirectory, toolAnchorId, turnGroups } from "./turnNavigation";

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
