import { expect, it } from "vitest";
import type { ChatEvent } from "../model/ChatEvent";
import type { PageWrite } from "../model/PageWrite";
import { exportConversationMarkdown, exportFileName } from "./exportMarkdown";
import { replay } from "./replay";

const at = "2026-01-01T00:00:00Z";
const agent = { kind: "agent", model: { providerId: "p", model: "m" } } as const;

function event(seq: number, body: ChatEvent["body"], actor: ChatEvent["actor"] = agent): ChatEvent {
  return { conversationId: "c1", seq, turnId: "c1-t1", actor, at, body };
}

const write: PageWrite = {
  id: "w1", projectId: "p", pageId: "sheet-a", turnId: "c1-t1", actor: agent,
  target: { kind: "parameter", name: "扭矩" }, before: "", after: "12 N·m", rationale: "按路线",
  sources: [], baseVersion: 1, at, state: { kind: "draft" },
};

it("导出用户消息、附件、工具摘要、子 Agent 摘要、改动页数和插话", () => {
  const state = replay([
    event(1, {
      kind: "turnStarted", mode: "dispatch", model: agent.model,
      message: { text: "写 A05 工序", mentions: [], attachments: [{ id: "a1", name: "路线.csv", mediaType: "text/csv", bytes: 10 }] },
    }),
    event(2, { kind: "reply", text: "开始处理 A05。" }),
    event(3, { kind: "toolCall", callId: "c1", tool: "generate", title: "生成修订", input: "{}" }),
    event(4, { kind: "toolResult", callId: "c1", outcome: { kind: "ok" }, pages: [], output: "" }),
    event(5, { kind: "subAgent", agent: {
      id: "sa1", turnId: "c1-t1", taskId: "t1", scope: { kind: "draft", operationIds: ["op"] },
      brief: "起草 A05", state: { kind: "completed", summary: "A05 草稿已写好", pages: ["sheet-a"], cells: 2 },
    } }),
    event(6, { kind: "write", write }),
    event(7, { kind: "steer", message: { text: "顺手改下扭矩", mentions: [], attachments: [] } }),
    event(8, { kind: "reply", text: "扭矩已更新。" }),
    event(9, { kind: "turnFinished", outcome: { kind: "completed" }, pages: ["sheet-a"], cells: 2 }),
  ]);

  const markdown = exportConversationMarkdown("检查 A05", state);
  expect(markdown).toContain("# 检查 A05");
  expect(markdown).toContain("## 用户\n\n写 A05 工序\n附件：路线.csv");
  expect(markdown).toContain("开始处理 A05。");
  expect(markdown).toContain("- 工具：生成修订（完成）");
  expect(markdown).toContain("- 子 Agent：A05 草稿已写好（1 页）");
  expect(markdown).toContain("- 改动：1 页");
  expect(markdown).toContain("## 用户\n\n顺手改下扭矩");
  expect(markdown).toContain("扭矩已更新。");
});

it("记录退回工具和未完成轮次的结果", () => {
  const state = replay([
    event(1, { kind: "turnStarted", mode: "plan", model: agent.model, message: { text: "看看资料", mentions: [], attachments: [] } }),
    event(2, { kind: "toolCall", callId: "c1", tool: "bom", title: "读取物料", input: "{}" }),
    event(3, { kind: "toolResult", callId: "c1", outcome: { kind: "blocked", reason: "缺资料" }, pages: [], output: "" }),
    event(4, { kind: "turnFinished", outcome: { kind: "stopped" }, pages: [], cells: 0 }),
  ]);
  const markdown = exportConversationMarkdown("", state);
  expect(markdown).toContain("# 对话");
  expect(markdown).toContain("- 工具：读取物料（已退回）");
  expect(markdown).toContain("- 结果：本轮已停止");
});

it("导出文件名去掉路径字符", () => {
  expect(exportFileName("A/B: 检查")).toBe("A_B_ 检查.md");
  expect(exportFileName("   ")).toBe("对话.md");
});
