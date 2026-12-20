import type { Block, Replay, ToolCall, TurnView } from "./replay";
import type { UserMessage } from "../model/UserMessage";

/** 导出文件名：去掉路径分隔符并截断。 */
export function exportFileName(title: string) {
  const base = title.trim().replace(/[\\/:*?"<>|\u0000-\u001f]+/g, "_").replace(/^\.+/, "").slice(0, 80).trim();
  return `${base || "对话"}.md`;
}

function messageLines(message: UserMessage) {
  const lines: string[] = [];
  if (message.text.trim()) lines.push(message.text.trim());
  if (message.attachments.length) lines.push(`附件：${message.attachments.map((file) => file.name).join("、")}`);
  return lines;
}

function callStatus(call: ToolCall) {
  if (!call.outcome) return "未完成";
  if (call.outcome.kind === "ok") return "完成";
  if (call.outcome.kind === "blocked") return "已退回";
  return "失败";
}

function stateLabel(kind: "running" | "stopped" | "failed") {
  return kind === "running" ? "进行中" : kind === "stopped" ? "已停止" : "执行失败";
}

function blockLines(block: Block, state: Replay): string[] {
  switch (block.kind) {
    case "reply":
      return block.text.trim() ? [block.text.trim()] : [];
    case "tools":
      return block.calls.map((call) => `- 工具：${call.title}（${callStatus(call)}）`);
    case "agents":
      return block.ids.flatMap((id) => {
        const agent = state.agents[id];
        if (!agent) return [];
        const { info } = agent;
        const name = info.brief.split(/\r?\n/)[0]?.trim() || id;
        if (info.state.kind === "completed") {
          const summary = info.state.summary.trim() || name;
          const pages = info.state.pages.length;
          return [`- 子 Agent：${summary}${pages ? `（${pages} 页）` : ""}`];
        }
        return [`- 子 Agent：${name}（${stateLabel(info.state.kind)}）`];
      });
    case "job": {
      const job = state.jobs[block.jobKey];
      return job ? [`- 作业：${job.title}${job.state.kind === "completed" ? "（完成）" : ""}`] : [];
    }
    case "plan":
      return [`- 计划：${block.taskIds.length} 项${block.approved ? "（已批准）" : ""}`];
    case "ask": {
      const ask = state.asks[block.questionId];
      return ask ? [`- 提问：${ask.prompt}`] : [];
    }
    case "artifact":
      return block.artifact.kind === "workbook"
        ? [`- 产物：修订 R${block.artifact.workbook.revision}`]
        : ["- 产物：工序页草稿"];
    case "files":
      return block.files.length ? [`- 文件：${block.files.map((file) => file.title).join("、")}`] : [];
    case "stall":
      return ["- 暂停：长时间没有进展"];
    case "error":
      return [`- 错误：${block.message}`];
    case "permissionDenied":
      return ["- 权限请求被 Studio 拒绝"];
    case "thought":
      return [];
    default:
      return [];
  }
}

function turnLines(turn: TurnView, state: Replay) {
  const lines: string[] = [];
  let assistant: string[] = [];
  const flush = () => {
    if (!assistant.length) return;
    lines.push("## 助手", "", ...assistant, "");
    assistant = [];
  };
  const pushUser = (message: UserMessage) => {
    flush();
    const content = messageLines(message);
    lines.push("## 用户", "", ...(content.length ? content : ["（无文字）"]), "");
  };
  pushUser(turn.message);
  for (const part of turn.parts) {
    if (part.kind === "steer") {
      pushUser(part.message);
      continue;
    }
    if (part.kind === "compacted") continue;
    assistant.push(...blockLines(part, state));
  }
  if (turn.writes.length) {
    const pages = new Set(turn.writes.map((write) => write.pageId)).size;
    assistant.push(`- 改动：${pages} 页`);
  }
  if (turn.outcome && turn.outcome.kind !== "completed") {
    assistant.push(`- 结果：${turn.outcome.kind === "stopped" ? "本轮已停止" : "本轮失败"}`);
  }
  flush();
  return lines;
}

/** 把一段对话的公开内容导出为 Markdown。 */
export function exportConversationMarkdown(title: string, state: Replay): string {
  const lines: string[] = [`# ${title.trim() || "对话"}`, ""];
  for (const item of state.items) {
    if (item.kind === "turn") lines.push(...turnLines(item.turn, state));
    else {
      const block = blockLines(item.block, state);
      if (block.length) lines.push(...block, "");
    }
  }
  return `${lines.join("\n").trimEnd()}\n`;
}
