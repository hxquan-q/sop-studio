import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { ConversationOverview } from "../lib/chat";
import { applyTheme } from "../lib/preferences";
import { ProjectSearch } from "./ProjectSearch";

const scrollMethod = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollIntoView");

beforeEach(() => {
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", { configurable: true, value: vi.fn() });
});

const sampleOverview: ConversationOverview = {
  conversation: {
    id: "c1",
    title: "力矩核对",
    projectId: "p1",
    mode: "dispatch",
    model: { providerId: "p", model: "m" },
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
  },
  running: false,
  pendingQuestions: 0,
  runningSubAgents: 0,
  tasksTotal: 0,
  tasksDone: 0,
  tasksActive: 0,
  tasksBlocked: 0,
  tasksAwaitingAnswer: 0,
  activeTasks: [],
};

afterEach(() => {
  cleanup();
  if (scrollMethod) Object.defineProperty(HTMLElement.prototype, "scrollIntoView", scrollMethod);
  else Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
  vi.unstubAllGlobals();
  localStorage.clear();
  applyTheme("system");
});

it("命令面板支持跳转设置分区、切换主题和防抖搜索消息正文", async () => {
  const onOpenSettingsSection = vi.fn();
  const onOpenConversation = vi.fn();
  const onOpenShortcuts = vi.fn();
  const fetchSpy = vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url.startsWith("/api/conversations/search")) {
      return Response.json([
        {
          conversationId: "c1",
          title: "力矩核对",
          projectId: "p1",
          archived: false,
          updatedAt: "2026-01-01T00:00:00Z",
          matchedIn: "assistant",
          snippet: "螺栓紧固扭矩为 12 N·m",
          eventSeq: 4,
        },
      ]);
    }
    return Response.json([]);
  });
  vi.stubGlobal("fetch", fetchSpy);

  render(
    <TooltipProvider>
      <ProjectSearch
        overviews={[sampleOverview]}
        onOperation={vi.fn()}
        onRevision={vi.fn()}
        onOpenConversation={onOpenConversation}
        onOpenSettingsSection={onOpenSettingsSection}
        onOpenShortcuts={onOpenShortcuts}
      />
    </TooltipProvider>,
  );

  fireEvent.click(screen.getByRole("button", { name: "查找工序或修订" }));
  const dialog = await screen.findByRole("dialog");
  fireEvent.click(within(dialog).getByText("用量统计"));
  expect(onOpenSettingsSection).toHaveBeenCalledWith("settings-usage");

  fireEvent.click(screen.getByRole("button", { name: "查找工序或修订" }));
  const dialog2 = await screen.findByRole("dialog");
  fireEvent.click(within(dialog2).getByText("切换主题"));
  expect(localStorage.getItem("sop-studio.theme")).toBe("light");

  fireEvent.click(screen.getByRole("button", { name: "查找工序或修订" }));
  const dialog3 = await screen.findByRole("dialog");
  fireEvent.change(within(dialog3).getByPlaceholderText("工序、修订、消息或设置"), { target: { value: "紧固扭矩" } });
  const snippet = await within(dialog3).findByText("螺栓紧固扭矩为 12 N·m");
  fireEvent.click(snippet);
  await waitFor(() => expect(onOpenConversation).toHaveBeenCalledWith(sampleOverview));
});
