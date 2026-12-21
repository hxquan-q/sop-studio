import { afterEach, expect, it } from "vitest";
import {
  DEFAULT_PROMPT_TEMPLATES, addPromptTemplate, applyDensity, applyFontScale, applyTheme, isPinned, removePromptTemplate,
  resetPromptTemplates, setDensity, setFontScale, setNotificationPrefs, setSendKey, setTheme, togglePinConversation,
  updatePromptTemplate,
} from "./preferences";

afterEach(() => {
  applyTheme("system");
  document.documentElement.classList.remove("dark");
  applyDensity("comfortable");
  applyFontScale("md");
  setSendKey("enter");
  resetPromptTemplates();
  setNotificationPrefs({ desktop: true, sound: false });
  for (const id of ["c1", "c2"]) if (isPinned(id)) togglePinConversation(id);
  localStorage.clear();
});

it("按主题模式设置根元素 .dark 类并持久化", () => {
  applyTheme("dark");
  expect(document.documentElement).toHaveClass("dark");
  applyTheme("light");
  expect(document.documentElement).not.toHaveClass("dark");
  applyTheme("system");
  expect(document.documentElement).not.toHaveClass("dark");

  setTheme("dark");
  expect(localStorage.getItem("sop-studio.theme")).toBe("dark");
  expect(document.documentElement).toHaveClass("dark");
});

it("通知偏好写入 localStorage", () => {
  setNotificationPrefs({ desktop: false, sound: true });
  expect(JSON.parse(localStorage.getItem("sop-studio.notifications") ?? "{}")).toEqual({ desktop: false, sound: true });
  setNotificationPrefs({ desktop: true });
  expect(JSON.parse(localStorage.getItem("sop-studio.notifications") ?? "{}")).toEqual({ desktop: true, sound: true });
});

it("置顶会话切换并写入 localStorage", () => {
  expect(isPinned("c1")).toBe(false);
  togglePinConversation("c1");
  expect(isPinned("c1")).toBe(true);
  expect(JSON.parse(localStorage.getItem("sop-studio.pinned-conversations") ?? "[]")).toEqual(["c1"]);
  togglePinConversation("c2");
  togglePinConversation("c1");
  expect(isPinned("c1")).toBe(false);
  expect(isPinned("c2")).toBe(true);
  expect(JSON.parse(localStorage.getItem("sop-studio.pinned-conversations") ?? "[]")).toEqual(["c2"]);
});

it("界面密度、对话字号和发送键写入 localStorage 并应用到根元素", () => {
  setDensity("compact");
  expect(document.documentElement).toHaveAttribute("data-density", "compact");
  expect(localStorage.getItem("sop-studio.density")).toBe("compact");
  setDensity("comfortable");
  expect(document.documentElement).not.toHaveAttribute("data-density");
  expect(localStorage.getItem("sop-studio.density")).toBe("comfortable");

  applyFontScale("lg");
  expect(document.documentElement.style.getPropertyValue("--chat-font-size")).toBe("15px");
  setFontScale("sm");
  expect(document.documentElement.style.getPropertyValue("--chat-font-size")).toBe("13px");
  expect(localStorage.getItem("sop-studio.font-scale")).toBe("sm");
  setFontScale("md");
  expect(document.documentElement.style.getPropertyValue("--chat-font-size")).toBe("14px");

  setSendKey("ctrl-enter");
  expect(localStorage.getItem("sop-studio.send-key")).toBe("ctrl-enter");
  setSendKey("enter");
  expect(localStorage.getItem("sop-studio.send-key")).toBe("enter");
});

it("提示词模板可增删改、恢复默认并写入 localStorage", () => {
  resetPromptTemplates();
  expect(DEFAULT_PROMPT_TEMPLATES).toHaveLength(3);
  const initial = JSON.parse(localStorage.getItem("sop-studio.prompt-templates") ?? "[]") as { id: string }[];
  expect(initial).toHaveLength(3);

  const created = addPromptTemplate({ label: "核对用量", prompt: "逐项核对 BOM 用量" });
  expect(created.id).toBeTruthy();
  const afterAdd = JSON.parse(localStorage.getItem("sop-studio.prompt-templates") ?? "[]") as { id: string; label: string; prompt: string }[];
  expect(afterAdd).toContainEqual(created);

  updatePromptTemplate(created.id, { label: "核对用量表", prompt: "逐项核对 BOM 用量与损耗" });
  const afterUpdate = JSON.parse(localStorage.getItem("sop-studio.prompt-templates") ?? "[]") as { id: string; label: string; prompt: string }[];
  const edited = afterUpdate.find((item) => item.id === created.id);
  expect(edited?.label).toBe("核对用量表");
  expect(edited?.prompt).toBe("逐项核对 BOM 用量与损耗");

  removePromptTemplate(created.id);
  const afterRemove = JSON.parse(localStorage.getItem("sop-studio.prompt-templates") ?? "[]") as { id: string }[];
  expect(afterRemove.some((item) => item.id === created.id)).toBe(false);

  resetPromptTemplates();
  const afterReset = JSON.parse(localStorage.getItem("sop-studio.prompt-templates") ?? "[]") as { id: string }[];
  expect(afterReset).toHaveLength(3);
});
