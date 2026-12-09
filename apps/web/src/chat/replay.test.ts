import { expect, it } from "vitest";
import type { Actor } from "../model/Actor";
import type { ChatEvent } from "../model/ChatEvent";
import type { EventBody } from "../model/EventBody";
import type { LedgerTask } from "../model/LedgerTask";
import type { PageWrite } from "../model/PageWrite";
import { changedPages, questionCanBeAnswered, replay, runningTurnActivity, thoughtSeconds, waitingQuestionIds } from "./replay";

const model = { providerId: "p1", model: "qwen3" };
const agent: Actor = { kind: "agent", model };
const studio: Actor = { kind: "studio" };
const engineer: Actor = { kind: "engineer" };

function events(...list: [Actor, EventBody, string?][]): ChatEvent[] {
  return list.map(([actor, body, turnId], i) => ({
    conversationId: "c1",
    seq: i + 1,
    turnId: turnId === "" ? undefined : turnId ?? "t1",
    actor,
    at: new Date(Date.UTC(2026, 11, 4, 8, 0, i * 2)).toISOString(),
    body,
  }));
}

const message = (text: string) => ({ text, mentions: [], attachments: [] });
const started: [Actor, EventBody] = [engineer, { kind: "turnStarted", message: message("改 A05"), mode: "dispatch", model }];

function write(pageId: string, partNo: string): PageWrite {
  return {
    id: `${pageId}-${partNo}`,
    projectId: "p",
    pageId,
    turnId: "t1",
    actor: agent,
    target: { kind: "material", partNo, attr: "qtyPage" },
    before: "1",
    after: "2",
    rationale: "",
    sources: [],
    baseVersion: 1,
    at: "",
    state: { kind: "draft" },
  };
}

function task(id: string, state: LedgerTask["state"]): LedgerTask {
  return { id, conversationId: "c1", title: id, doneWhen: "", step: "draft", dependsOn: [], state, rework: 0, operationIds: [] };
}

it("连续回复拼接，旧 thought 事件只保留阶段和用时，不保留私有正文", () => {
  const r = replay(events(
    started,
    [agent, { kind: "thought", text: "nonpublic-marker-one" }],
    [agent, { kind: "thought", text: "nonpublic-marker-two" }],
    [agent, { kind: "reply", text: "改成" }],
    [agent, { kind: "reply", text: " 2 件" }],
  ));
  const turn = r.items[0]?.kind === "turn" ? r.items[0].turn : undefined;
  expect(turn?.parts.map((p) => p.kind)).toEqual(["thought", "reply"]);
  const [thought, reply] = turn?.parts ?? [];
  expect(JSON.stringify(r)).not.toMatch(/nonpublic-marker/);
  expect(thought?.kind === "thought" && thoughtSeconds(thought)).toBe(4);
  expect(thought?.kind === "thought" && thought.endedAt).toBe("2026-12-04T08:00:06.000Z");
  expect(reply?.kind === "reply" && reply.text).toBe("改成 2 件");
  expect(r.running?.id).toBe("t1");
});

it("连续的工具调用归成一组，结果按调用编号回填，插话把回答分开", () => {
  const r = replay(events(
    started,
    [agent, { kind: "toolCall", callId: "a", tool: "page", title: "读取 A05", input: "{}" }],
    [agent, { kind: "toolCall", callId: "b", tool: "write_page", title: "写 A05 的草稿", input: "{}" }],
    [studio, { kind: "toolResult", callId: "b", outcome: { kind: "blocked", reason: "已签" }, output: "", pages: [] }],
    [engineer, { kind: "steer", message: message("顺便看 A06") }],
    [agent, { kind: "toolCall", callId: "c", tool: "page", title: "读取 A06", input: "{}" }],
  ));
  const turn = r.items[0]?.kind === "turn" ? r.items[0].turn : undefined;
  expect(turn?.parts.map((p) => p.kind)).toEqual(["tools", "steer", "tools"]);
  const group = turn?.parts[0];
  expect(group?.kind === "tools" && group.calls.map((c) => c.outcome?.kind)).toEqual([undefined, "blocked"]);
});

it("子 Agent 的话归在它名下，派出它的那一步只留一行", () => {
  const sub = (state: "running" | "done") => ({
    id: "s1",
    turnId: "t1",
    taskId: "k1",
    scope: { kind: "draft" as const, operationIds: ["op-a05"] },
    brief: "起草 A05",
    state: state === "running" ? { kind: "running" as const } : { kind: "completed" as const, summary: "好了", pages: ["A05"], cells: 3 },
  });
  const r = replay(events(
    started,
    [studio, { kind: "subAgent", agent: sub("running") }],
    [{ kind: "subAgent", agentId: "s1" }, { kind: "reply", text: "在改" }],
    [studio, { kind: "subAgent", agent: sub("done") }],
  ));
  const turn = r.items[0]?.kind === "turn" ? r.items[0].turn : undefined;
  expect(turn?.parts).toEqual([{ kind: "agents", key: "2", ids: ["s1"] }]);
  expect(r.agents.s1?.blocks).toEqual([{ kind: "reply", key: "3", text: "在改" }]);
  expect(r.agents.s1?.info.state.kind).toBe("completed");
});

it("提问记下回答，计划记下确认，暂停在继续后关闭", () => {
  const r = replay(events(
    started,
    [agent, { kind: "ask", questionId: "q1", prompt: "用几件？", options: [{ label: "2", sources: [] }], findings: [] }],
    [engineer, { kind: "answer", questionId: "q1", answer: { kind: "choice", index: 0 } }, ""],
    [agent, { kind: "plan", taskIds: ["k1"] }],
    [engineer, { kind: "planApproved" }, ""],
    [studio, { kind: "stalled", idleSecs: 300 }],
    [engineer, { kind: "resumed" }],
  ));
  expect(r.asks.q1?.answer).toEqual({ kind: "choice", index: 0 });
  const turn = r.items[0]?.kind === "turn" ? r.items[0].turn : undefined;
  expect(turn?.parts.find((p) => p.kind === "plan")).toMatchObject({ approved: true });
  expect(turn?.parts.find((p) => p.kind === "stall")).toMatchObject({ open: false });
  expect(r.stalled).toBe(false);
});

it("一轮结束记下改动和撤回，账本按第一次出现排序且取最新状态", () => {
  const r = replay(events(
    started,
    [studio, { kind: "task", task: task("k1", { kind: "todo" }) }],
    [studio, { kind: "task", task: task("k2", { kind: "todo" }) }],
    [studio, { kind: "write", write: write("A05", "X1") }],
    [studio, { kind: "write", write: write("A05", "X1") }],
    [studio, { kind: "write", write: write("A06", "X2") }],
    [studio, { kind: "task", task: task("k1", { kind: "done" }) }],
    [studio, { kind: "turnFinished", outcome: { kind: "completed" }, pages: ["A05", "A06"], cells: 2 }],
    [engineer, { kind: "reverted", turnId: "t1", cells: 2 }, ""],
  ));
  const turn = r.items[0]?.kind === "turn" ? r.items[0].turn : undefined;
  expect(changedPages(turn?.writes ?? [])).toEqual([{ pageId: "A05", cells: 1 }, { pageId: "A06", cells: 1 }]);
  expect(turn?.reverted).toBe(2);
  expect(r.tasks.map((t) => [t.id, t.state.kind])).toEqual([["k1", "done"], ["k2", "todo"]]);
  expect(r.running).toBeUndefined();
});

it("重复送到的事件只算一次", () => {
  const list = events(started, [agent, { kind: "reply", text: "好" }]);
  const r = replay([...list, ...list]);
  const turn = r.items[0]?.kind === "turn" ? r.items[0].turn : undefined;
  expect(turn?.parts).toEqual([{ kind: "reply", key: "2", text: "好" }]);
  expect(r.seq).toBe(2);
});


it("工具 ID 按 Agent 分开；终态不可被重复通知覆盖，也不保存原始参数/输出", () => {
  const sub: Actor = { kind: "subAgent", agentId: "s1" };
  const r = replay(events(
    started,
    [studio, { kind: "subAgent", agent: { id: "s1", taskId: "k", turnId: "t1", scope: { kind: "draft", operationIds: [] },
      brief: "配图", state: { kind: "running" } } }],
    [agent, { kind: "toolCall", callId: "same", tool: "bom", title: "读取 BOM", input: "private payload" }],
    [sub, { kind: "toolCall", callId: "same", tool: "render", title: "启动出图", input: "{}" }],
    [agent, { kind: "toolResult", callId: "same", outcome: { kind: "ok" }, output: "private result", pages: ["A05"] }],
    [agent, { kind: "toolResult", callId: "same", outcome: { kind: "failed", message: "重复" }, output: "", pages: [] }],
    [studio, { kind: "turnFinished", outcome: { kind: "stopped" }, pages: [], cells: 0 }],
  ));
  const item = r.items.find((item) => item.kind === "turn");
  const main = item?.turn.parts.find((part) => part.kind === "tools");
  const child = r.agents.s1?.blocks.find((part) => part.kind === "tools");
  expect(main?.calls[0]?.outcome?.kind).toBe("ok");
  expect(main?.calls[0]?.pages).toEqual(["A05"]);
  expect(child?.calls[0]?.outcome).toBeUndefined();
  expect(JSON.stringify(r)).not.toContain("private");
  expect(r.running).toBeUndefined();
});

it("仅将当前轮次未回答的提问暴露为待答入口", () => {
  const ask: EventBody = { kind: "ask", questionId: "q1", prompt: "用几件？", options: [], findings: [] };
  const base = [started, [agent, ask]] satisfies [Actor, EventBody, string?][];
  expect(waitingQuestionIds(replay(events(...base)))).toEqual(["q1"]);
  expect(waitingQuestionIds(replay(events(...base, [studio, {
    kind: "turnFinished", outcome: { kind: "stopped" }, pages: [], cells: 0,
  }])))).toEqual([]);
});


it("新 activity 只承认已定义的公开阶段，不把未知新事件显示成正在工作", () => {
  const activity = (stage: string) => ({ kind: "activity", stage }) as unknown as EventBody;
  const r = replay(events(
    started,
    [agent, activity("not-a-public-stage")],
    [agent, activity("modelWorking")],
    [agent, activity("modelWorking")],
    [studio, activity("toolPermissionDenied")],
  ));
  const item = r.items[0];
  expect(item?.kind === "turn" && item.turn.parts.map(({ kind }) => kind)).toEqual(["thought", "permissionDenied"]);
});

it("当前轮仅收到请求、私有 activity 或工程师补充时不宣称执行", () => {
  expect(runningTurnActivity(replay([]))).toBeUndefined();
  const state = replay(events(
    started,
    [agent, { kind: "thought", text: "legacy-note-not-public" }],
    [agent, { kind: "activity", stage: "modelWorking" } as unknown as EventBody],
    [engineer, { kind: "steer", message: message("补充材料") }],
    [agent, { kind: "reply", text: " " }],
    [studio, { kind: "job", jobId: "not-a-current-job", title: "旧工序", done: 0, total: 1, state: { kind: "running" } }, "old"],
  ));
  expect(runningTurnActivity(state)).toBe("accepted");
  expect(JSON.stringify(state)).not.toContain("legacy-note-not-public");
});

it("工具请求未确认不算执行；匹配本轮的结果或真实作业才推进", () => {
  const call: EventBody = { kind: "toolCall", callId: "c", tool: "page", title: "读取工序", input: "{}" };
  const result: EventBody = { kind: "toolResult", callId: "c", outcome: { kind: "ok" }, output: "", pages: [] };
  expect(runningTurnActivity(replay(events(started, [agent, call])))).toBe("toolRequested");
  expect(runningTurnActivity(replay(events(started, [agent, call],
    [agent, { ...result, outcome: { kind: "blocked", reason: "未执行" } }],
  )))).toBe("accepted");
  expect(runningTurnActivity(replay(events(started, [studio, result])))).toBe("accepted");
  expect(runningTurnActivity(replay(events(started, [agent, call], [studio, result])))).toBe("working");
  const job: EventBody = { kind: "job", jobId: "render-synthetic", title: "出图", done: 0, total: 1, state: { kind: "running" } };
  expect(runningTurnActivity(replay(events(started, [studio, job])))).toBe("working");
  expect(runningTurnActivity(replay(events(started, [studio, { ...job, state: { kind: "cancelled" } }])))).toBe("accepted");
  expect(runningTurnActivity(replay(events(started, [agent, { kind: "reply", text: "合成公开回复" }])))).toBe("working");
});

it("只用 Studio 事件替代同工程同工序页同物料的旧选件，历史回答保持原样", () => {
  const scope = { projectId: "p", operationId: "op", pageId: "sheet", materialSeq: 1, bomRow: 2,
    bomEvidenceSha256: "a".repeat(64), stepSha256: "b".repeat(64), occurrences: ["1/2", "1/3"] };
  const ask = (questionId: string, cadSelection = scope): EventBody =>
    ({ kind: "ask", questionId, prompt: questionId, options: [], findings: [], cadSelection });
  const state = replay(events(started,
    [studio, ask("q1")], [studio, ask("q2", { ...scope, pageId: "other" })],
    [engineer, { kind: "answer", questionId: "q1", answer: { kind: "choice", index: 1 } }],
    [studio, ask("q3", { ...scope, bomRow: 3 })], [agent, ask("q4")],
    [studio, { kind: "turnFinished", outcome: { kind: "completed" }, cells: 0, pages: [] }]));
  expect(state.asks.q1).toMatchObject({ superseded: true, answer: { kind: "choice", index: 1 } });
  expect(state.asks.q4?.cadSelection).toBeUndefined();
  expect(questionCanBeAnswered(state, "q1", [])).toBe(false);
  expect(questionCanBeAnswered(state, "q2", [])).toBe(true);
  expect(questionCanBeAnswered(state, "q3", [])).toBe(true);
  expect(waitingQuestionIds(state, [], (id) => id === "q4" || id === "q3")).toEqual(["q2"]);
});
