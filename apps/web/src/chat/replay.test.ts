import { expect, it } from "vitest";
import type { Actor } from "../model/Actor";
import type { ChatEvent } from "../model/ChatEvent";
import type { EventBody } from "../model/EventBody";
import type { LedgerTask } from "../model/LedgerTask";
import type { PageWrite } from "../model/PageWrite";
import { changedPages, replay, thoughtSeconds } from "./replay";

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

it("连续回复正常拼接，旧模型处理事件仅留阶段和用时", () => {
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
