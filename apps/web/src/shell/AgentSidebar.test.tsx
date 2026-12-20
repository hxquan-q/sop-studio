import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { ConversationOverview } from "../lib/chat";
import type { Project } from "../model/Project";
import { AgentSidebar } from "./AgentSidebar";

const project = (id: string, name: string): Project => ({
  id, name, model: "", revision: "", views: [], datums: [], substitutions: [], book: [], route: [],
});

const overview = (id: string, title: string, projectId: string, change: Partial<ConversationOverview> = {}): ConversationOverview => ({
  conversation: {
    id, title, projectId, mode: "dispatch", model: { providerId: "p", model: "m" },
    createdAt: "2026-01-01T00:00:00Z", updatedAt: "2026-01-01T00:00:00Z",
  },
  running: false, pendingQuestions: 0, runningSubAgents: 0,
  tasksTotal: 0, tasksDone: 0, tasksActive: 0, tasksBlocked: 0, tasksAwaitingAnswer: 0, activeTasks: [],
  ...change,
});

function renderSidebar(overrides: Partial<Parameters<typeof AgentSidebar>[0]> = {}) {
  const props = {
    projects: [project("p1", "装配项目"), project("p2", "第二项目")],
    activeProjectId: "p1",
    activeConversationId: "c1",
    overviews: [
      overview("c1", "检查尺寸", "p1", { running: true, tasksTotal: 3, tasksDone: 1 }),
      overview("c2", "整理清单", "p1"),
      overview("c3", "等待回答", "p2", { pendingQuestions: 2 }),
    ],
    defaultModelLabel: "本地服务 · model",
    onOpenConversation: vi.fn(),
    onNewConversation: vi.fn(),
    onRenameConversation: vi.fn(async () => {}),
    onDeleteConversation: vi.fn(async () => {}),
    ...overrides,
  };
  const view = render(<TooltipProvider><AgentSidebar {...props} /></TooltipProvider>);
  return { ...view, props };
}

afterEach(cleanup);

it("按项目分组显示会话状态，底部显示活动计数和默认模型", () => {
  renderSidebar();
  const sidebar = screen.getByRole("complementary", { name: "会话侧栏" });
  expect(within(sidebar).getByRole("button", { name: "检查尺寸 执行中" })).toHaveAttribute("aria-current", "true");
  expect(within(sidebar).getByText("整理清单")).toBeVisible();
  expect(within(sidebar).getByRole("button", { name: /等待回答 待回答 2/ })).toBeVisible();
  expect(within(sidebar).getByRole("button", { name: "运行中的对话 2" })).toBeVisible();
  expect(within(sidebar).getByLabelText("当前默认模型")).toHaveTextContent("本地服务 · model");
});

it("搜索和运行中筛选只保留匹配的会话", () => {
  const { props } = renderSidebar();
  fireEvent.change(screen.getByLabelText("搜索对话"), { target: { value: "尺寸" } });
  expect(screen.getByText("检查尺寸")).toBeVisible();
  expect(screen.queryByText("整理清单")).not.toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("搜索对话"), { target: { value: "" } });

  fireEvent.click(screen.getByRole("button", { name: "运行中" }));
  expect(screen.getByRole("button", { name: "运行中" })).toHaveAttribute("aria-pressed", "true");
  expect(screen.getByText("检查尺寸")).toBeVisible();
  expect(screen.getByText("等待回答")).toBeVisible();
  expect(screen.queryByText("整理清单")).not.toBeInTheDocument();

  fireEvent.click(screen.getByText("等待回答").closest("button")!);
  expect(props.onOpenConversation).toHaveBeenCalledWith(expect.objectContaining({
    conversation: expect.objectContaining({ id: "c3" }),
  }));

  fireEvent.click(screen.getByRole("button", { name: "全部" }));
  expect(screen.getByText("整理清单")).toBeVisible();
});

it("新建、重命名和删除会话按项目或会话编号回调", async () => {
  const { props } = renderSidebar();
  fireEvent.click(screen.getByRole("button", { name: "在 装配项目 新建会话" }));
  expect(props.onNewConversation).toHaveBeenCalledWith("p1");

  fireEvent.click(screen.getByRole("button", { name: "重命名对话 整理清单" }));
  const input = screen.getByLabelText("重命名对话");
  fireEvent.change(input, { target: { value: "新名字" } });
  fireEvent.submit(input.closest("form")!);
  await waitFor(() => expect(props.onRenameConversation).toHaveBeenCalledWith("c2", "新名字"));
  expect(await screen.findByText("新名字")).toBeVisible();

  fireEvent.click(screen.getByRole("button", { name: "删除对话 新名字" }));
  await waitFor(() => expect(props.onDeleteConversation).toHaveBeenCalledWith("c2"));
  await waitFor(() => expect(screen.queryByText("新名字")).not.toBeInTheDocument());
});

it("置顶会话排到项目内最前，取消置顶恢复原顺序", () => {
  renderSidebar();
  const running = () => screen.getByRole("button", { name: "检查尺寸 执行中" });
  const idle = () => screen.getByRole("button", { name: "整理清单" });
  expect(running().compareDocumentPosition(idle()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

  fireEvent.click(screen.getByRole("button", { name: "置顶对话 整理清单" }));
  expect(screen.getByRole("button", { name: "取消置顶 整理清单" })).toBeInTheDocument();
  expect(idle().compareDocumentPosition(running()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

  fireEvent.click(screen.getByRole("button", { name: "取消置顶 整理清单" }));
  expect(screen.getByRole("button", { name: "置顶对话 整理清单" })).toBeInTheDocument();
  expect(running().compareDocumentPosition(idle()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
});

it("待处理面板跨项目列出需处理会话，点击后打开并关闭", async () => {
  const { props } = renderSidebar({
    overviews: [
      overview("c1", "检查尺寸", "p1", { running: true, tasksTotal: 3, tasksDone: 1 }),
      overview("c2", "整理清单", "p1", { lastOutcome: { kind: "failed", message: "失败" } }),
      overview("c3", "等待回答", "p2", { pendingQuestions: 2 }),
    ],
  });
  fireEvent.click(screen.getByRole("button", { name: "待处理" }));
  const popover = await screen.findByRole("dialog");
  expect(within(popover).getByText("第二项目")).toBeVisible();
  expect(within(popover).getByText("整理清单")).toBeVisible();
  expect(within(popover).getByText("执行失败")).toBeVisible();

  fireEvent.click(within(popover).getByRole("button", { name: /等待回答/ }));
  expect(props.onOpenConversation).toHaveBeenCalledWith(expect.objectContaining({
    conversation: expect.objectContaining({ id: "c3" }),
  }));
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
});

it("已置顶筛选只保留置顶会话", () => {
  renderSidebar();
  fireEvent.click(screen.getByRole("button", { name: "置顶对话 整理清单" }));
  fireEvent.click(screen.getByRole("button", { name: "已置顶" }));
  expect(screen.getByRole("button", { name: "已置顶" })).toHaveAttribute("aria-pressed", "true");
  expect(screen.getByText("整理清单")).toBeVisible();
  expect(screen.queryByText("检查尺寸")).not.toBeInTheDocument();
  expect(screen.queryByText("等待回答")).not.toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "全部" }));
  fireEvent.click(screen.getByRole("button", { name: "取消置顶 整理清单" }));
});

it("归档会话移出默认列表并在已归档筛选中可恢复，运行中禁止归档", async () => {
  const onArchiveConversation = vi.fn(async () => {});
  renderSidebar({ onArchiveConversation });
  const runningItem = screen.getByRole("button", { name: "检查尺寸 执行中" }).closest("li")!;
  expect(within(runningItem).getByRole("button", { name: "归档对话" })).toBeDisabled();

  const idleItem = screen.getByRole("button", { name: "整理清单" }).closest("li")!;
  fireEvent.click(within(idleItem).getByRole("button", { name: "归档对话" }));
  await waitFor(() => expect(onArchiveConversation).toHaveBeenCalledWith("c2", true));
  await waitFor(() => expect(screen.queryByText("整理清单")).not.toBeInTheDocument());

  fireEvent.click(screen.getByRole("button", { name: "已归档" }));
  expect(screen.getByRole("button", { name: "已归档" })).toHaveAttribute("aria-pressed", "true");
  expect(await screen.findByText("整理清单")).toBeVisible();
  expect(screen.queryByText("检查尺寸")).not.toBeInTheDocument();

  const archivedItem = screen.getByText("整理清单").closest("li")!;
  fireEvent.click(within(archivedItem).getByRole("button", { name: "取消归档" }));
  await waitFor(() => expect(onArchiveConversation).toHaveBeenCalledWith("c2", false));
  fireEvent.click(screen.getByRole("button", { name: "全部" }));
  expect(await screen.findByText("整理清单")).toBeVisible();
});

it("搜索对话触发消息内容匹配并可点击打开目标会话", async () => {
  const fetchSpy = vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url.startsWith("/api/conversations/search")) {
      return Response.json([
        {
          conversationId: "c2",
          title: "整理清单",
          projectId: "p1",
          archived: false,
          updatedAt: "2026-01-01T00:00:00Z",
          matchedIn: "assistant",
          snippet: "已完成力矩参数核对",
          eventSeq: 9,
        },
      ]);
    }
    return Response.json([]);
  });
  vi.stubGlobal("fetch", fetchSpy);
  try {
    const { props } = renderSidebar();
    fireEvent.change(screen.getByLabelText("搜索对话"), { target: { value: "力矩参数" } });
    const matches = await screen.findByRole("region", { name: "消息匹配" });
    expect(within(matches).getByText("已完成力矩参数核对")).toBeVisible();
    fireEvent.click(within(matches).getByRole("button", { name: /整理清单/ }));
    expect(props.onOpenConversation).toHaveBeenCalledWith(expect.objectContaining({
      conversation: expect.objectContaining({ id: "c2" }),
    }));
  } finally {
    vi.unstubAllGlobals();
  }
});
