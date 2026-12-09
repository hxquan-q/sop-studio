import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { ChatSettings } from "../model/ChatSettings";
import { ChatPanel } from "./ChatPanel";

const limits = { maxRework: 2, subAgentsMin: 1, subAgentsMax: 4, subAgentsDefault: 2 };
const empty: ChatSettings = { providers: [], limits, subAgents: 1 };
const ready: ChatSettings = { ...empty, providers: [
  { id: "p", name: "合成模型服务", baseUrl: "", keySet: true,
    models: [{ id: "synthetic", contextWindow: 8192, maxOutputTokens: 1024, vision: false }] },
] };

function harness() {
  vi.stubGlobal("fetch", vi.fn(async () => Response.json([])));
  const navigate = vi.fn();
  const element = (active = false, settings = empty) => (
    <TooltipProvider>
      <button type="button">外部控件</button>
      <ChatPanel settingsActive={active} settings={{ status: "ready", settings }}
        visible={!active} projectNames={new Map()} onNavigate={navigate} />
      {active && <main id="workbench-canvas" tabIndex={-1} aria-label="模型设置" />}
    </TooltipProvider>
  );
  const view = render(element());
  return { ...view, show: (active: boolean, settings?: ChatSettings) => view.rerender(element(active, settings)), navigate };
}
afterEach(() => { cleanup(); localStorage.clear(); vi.unstubAllGlobals(); });

it("显式去模型设置会先聚焦设置，返回时等待模型刷新并回到同对话输入框", async () => {
  const { show, navigate } = harness();
  fireEvent.click(await screen.findByRole("button", { name: "打开模型设置" }));
  expect(navigate).toHaveBeenCalledExactlyOnceWith({ page: "settings" });
  show(true);
  expect(screen.getByRole("main", { name: "模型设置" })).toHaveFocus();
  show(false);
  expect(screen.getByRole("region", { name: "对话" })).toHaveFocus();
  show(false, ready);
  expect(screen.getByRole("combobox", { name: "消息" })).toHaveFocus();
});

it("用其它设置入口或回到工作区前主动移焦时，不把焦点抢回 Agent", async () => {
  const { show } = harness();
  const outside = screen.getByRole("button", { name: "外部控件" });
  act(() => outside.focus());
  show(true);
  expect(outside).toHaveFocus();
  show(false);
  fireEvent.click(await screen.findByRole("button", { name: "打开模型设置" }));
  show(true);
  act(() => outside.focus());
  show(false, ready);
  expect(outside).toHaveFocus();
});
