import { useEffect, useSyncExternalStore } from "react";

export type ThemeMode = "system" | "light" | "dark";
export type NotificationPrefs = { desktop: boolean; sound: boolean };
export type UiDensity = "compact" | "comfortable";
export type FontScale = "sm" | "md" | "lg";
export type SendKey = "enter" | "ctrl-enter";
export type PromptTemplate = { id: string; label: string; prompt: string };

export const DEFAULT_PROMPT_TEMPLATES: readonly PromptTemplate[] = [
  {
    id: "bom-diff",
    label: "核对 BOM 与图纸差异",
    prompt: "对照当前项目的生产 BOM 和受控图纸、STEP 资料，逐项列出料号、用量、规格和装配位置的差异，标明出处和待确认项，不修改草稿或生成修订。",
  },
  {
    id: "route-gaps",
    label: "检查工序漏项与安全要点",
    prompt: "按当前工艺路线逐道检查工序页的步骤、自检、互检、工具和参数，列出漏项、顺序问题和安全要点缺失项，只核对不改稿。",
  },
  {
    id: "handoff-notes",
    label: "生成交接工作笔记",
    prompt: "汇总本轮已完成的内容、待确认项、缺少的原件和下一步建议，整理成可以直接交接给同事的工作笔记。",
  },
];

const THEME_KEY = "sop-studio.theme";
const NOTIFICATIONS_KEY = "sop-studio.notifications";
const PINNED_KEY = "sop-studio.pinned-conversations";
const DENSITY_KEY = "sop-studio.density";
const FONT_SCALE_KEY = "sop-studio.font-scale";
const SEND_KEY = "sop-studio.send-key";
const PROMPT_TEMPLATES_KEY = "sop-studio.prompt-templates";
const DEFAULT_NOTIFICATIONS: NotificationPrefs = { desktop: true, sound: false };
const CHAT_FONT_SIZES: Record<FontScale, string> = { sm: "13px", md: "14px", lg: "15px" };

const listeners = new Set<() => void>();

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

function notify() {
  for (const listener of listeners) listener();
}

function readTheme(): ThemeMode {
  try {
    const value = typeof localStorage === "undefined" ? null : localStorage.getItem(THEME_KEY);
    return value === "light" || value === "dark" || value === "system" ? value : "system";
  } catch {
    return "system";
  }
}

function readNotificationPrefs(): NotificationPrefs {
  try {
    const raw = typeof localStorage === "undefined" ? null : localStorage.getItem(NOTIFICATIONS_KEY);
    if (!raw) return { ...DEFAULT_NOTIFICATIONS };
    const parsed = JSON.parse(raw) as Partial<NotificationPrefs> | null;
    return {
      desktop: typeof parsed?.desktop === "boolean" ? parsed.desktop : DEFAULT_NOTIFICATIONS.desktop,
      sound: typeof parsed?.sound === "boolean" ? parsed.sound : DEFAULT_NOTIFICATIONS.sound,
    };
  } catch {
    return { ...DEFAULT_NOTIFICATIONS };
  }
}

function readPinned(): string[] {
  try {
    const raw = typeof localStorage === "undefined" ? null : localStorage.getItem(PINNED_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((item): item is string => typeof item === "string") : [];
  } catch {
    return [];
  }
}

function readChoice<T extends string>(key: string, allowed: readonly T[], fallback: T): T {
  try {
    const value = typeof localStorage === "undefined" ? null : localStorage.getItem(key);
    if (value !== null) for (const option of allowed) if (option === value) return option;
    return fallback;
  } catch {
    return fallback;
  }
}

function readPromptTemplates(): PromptTemplate[] {
  try {
    const raw = typeof localStorage === "undefined" ? null : localStorage.getItem(PROMPT_TEMPLATES_KEY);
    if (raw === null) return DEFAULT_PROMPT_TEMPLATES.map((item) => ({ ...item }));
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return DEFAULT_PROMPT_TEMPLATES.map((item) => ({ ...item }));
    return parsed.flatMap((item): PromptTemplate[] => {
      if (!item || typeof item !== "object") return [];
      const candidate = item as Partial<PromptTemplate>;
      if (typeof candidate.id !== "string" || typeof candidate.label !== "string" || typeof candidate.prompt !== "string") return [];
      return [{ id: candidate.id, label: candidate.label, prompt: candidate.prompt }];
    });
  } catch {
    return DEFAULT_PROMPT_TEMPLATES.map((item) => ({ ...item }));
  }
}

let themeMode: ThemeMode = readTheme();
let notificationPrefs: NotificationPrefs = readNotificationPrefs();
let pinnedIds: string[] = readPinned();
let density: UiDensity = readChoice(DENSITY_KEY, ["compact", "comfortable"] as const, "comfortable");
let fontScale: FontScale = readChoice(FONT_SCALE_KEY, ["sm", "md", "lg"] as const, "md");
let sendKey: SendKey = readChoice(SEND_KEY, ["enter", "ctrl-enter"] as const, "enter");
let promptTemplates: PromptTemplate[] = readPromptTemplates();
let templateCounter = 0;
let themeMedia: MediaQueryList | undefined;

function prefersDark() {
  return typeof window !== "undefined" && typeof window.matchMedia === "function"
    && window.matchMedia("(prefers-color-scheme: dark)").matches;
}

function applyThemeClass(mode: ThemeMode) {
  if (typeof document === "undefined") return;
  document.documentElement.classList.toggle("dark", mode === "dark" || (mode === "system" && prefersDark()));
}

function onSystemThemeChange() {
  applyThemeClass(themeMode);
}

function watchSystemTheme(mode: ThemeMode) {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return;
  themeMedia?.removeEventListener("change", onSystemThemeChange);
  themeMedia = undefined;
  if (mode !== "system") return;
  themeMedia = window.matchMedia("(prefers-color-scheme: dark)");
  themeMedia.addEventListener("change", onSystemThemeChange);
}

export function applyTheme(mode: ThemeMode) {
  themeMode = mode;
  applyThemeClass(mode);
  watchSystemTheme(mode);
}

export function setTheme(mode: ThemeMode) {
  try {
    localStorage.setItem(THEME_KEY, mode);
  } catch {
    // 存储不可用时仅本次生效。
  }
  applyTheme(mode);
  notify();
}

function themeSnapshot() {
  return themeMode;
}

export function useThemePreference() {
  const theme = useSyncExternalStore(subscribe, themeSnapshot, themeSnapshot);
  useEffect(() => {
    applyTheme(theme);
  }, [theme]);
  return { theme, setTheme };
}

function applyDensityClass(value: UiDensity) {
  if (typeof document === "undefined") return;
  if (value === "compact") document.documentElement.setAttribute("data-density", "compact");
  else document.documentElement.removeAttribute("data-density");
}

function applyChatFontSize(value: FontScale) {
  if (typeof document === "undefined") return;
  document.documentElement.style.setProperty("--chat-font-size", CHAT_FONT_SIZES[value]);
}

export function applyDensity(value: UiDensity) {
  density = value;
  applyDensityClass(value);
}

export function setDensity(value: UiDensity) {
  density = value;
  try {
    localStorage.setItem(DENSITY_KEY, value);
  } catch {
    // 存储不可用时仅本次生效。
  }
  applyDensityClass(value);
  notify();
}

function densitySnapshot() {
  return density;
}

export function useDensityPreference() {
  const value = useSyncExternalStore(subscribe, densitySnapshot, densitySnapshot);
  useEffect(() => {
    applyDensityClass(value);
  }, [value]);
  return { density: value, setDensity };
}

export function applyFontScale(value: FontScale) {
  fontScale = value;
  applyChatFontSize(value);
}

export function setFontScale(value: FontScale) {
  fontScale = value;
  try {
    localStorage.setItem(FONT_SCALE_KEY, value);
  } catch {
    // 存储不可用时仅本次生效。
  }
  applyChatFontSize(value);
  notify();
}

function fontScaleSnapshot() {
  return fontScale;
}

export function useFontScalePreference() {
  const value = useSyncExternalStore(subscribe, fontScaleSnapshot, fontScaleSnapshot);
  useEffect(() => {
    applyChatFontSize(value);
  }, [value]);
  return { fontScale: value, setFontScale };
}

export function setSendKey(value: SendKey) {
  sendKey = value;
  try {
    localStorage.setItem(SEND_KEY, value);
  } catch {
    // 存储不可用时仅本次生效。
  }
  notify();
}

function sendKeySnapshot() {
  return sendKey;
}

export function useSendKeyPreference() {
  const value = useSyncExternalStore(subscribe, sendKeySnapshot, sendKeySnapshot);
  return { sendKey: value, setSendKey };
}

function persistPromptTemplates(next: PromptTemplate[]) {
  promptTemplates = next;
  try {
    localStorage.setItem(PROMPT_TEMPLATES_KEY, JSON.stringify(next));
  } catch {
    // 存储不可用时仅本次生效。
  }
  notify();
}

export function addPromptTemplate(input: { label: string; prompt: string }): PromptTemplate {
  const label = input.label.trim();
  const prompt = input.prompt.trim();
  templateCounter += 1;
  const slug = label.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");
  const created: PromptTemplate = {
    id: `tpl-${slug || "custom"}-${Date.now().toString(36)}-${templateCounter}`,
    label,
    prompt,
  };
  persistPromptTemplates([...promptTemplates, created]);
  return created;
}

export function updatePromptTemplate(id: string, change: Partial<Pick<PromptTemplate, "label" | "prompt">>) {
  persistPromptTemplates(promptTemplates.map((item) => item.id === id ? {
    ...item,
    label: change.label !== undefined ? change.label : item.label,
    prompt: change.prompt !== undefined ? change.prompt : item.prompt,
  } : item));
}

export function removePromptTemplate(id: string) {
  persistPromptTemplates(promptTemplates.filter((item) => item.id !== id));
}

export function resetPromptTemplates() {
  persistPromptTemplates(DEFAULT_PROMPT_TEMPLATES.map((item) => ({ ...item })));
}

function promptTemplatesSnapshot() {
  return promptTemplates;
}

export function usePromptTemplates() {
  const templates = useSyncExternalStore(subscribe, promptTemplatesSnapshot, promptTemplatesSnapshot);
  return {
    templates,
    add: addPromptTemplate,
    update: updatePromptTemplate,
    remove: removePromptTemplate,
    reset: resetPromptTemplates,
  };
}

applyDensityClass(density);
applyChatFontSize(fontScale);

export function setNotificationPrefs(patch: Partial<NotificationPrefs>) {
  notificationPrefs = { ...notificationPrefs, ...patch };
  try {
    localStorage.setItem(NOTIFICATIONS_KEY, JSON.stringify(notificationPrefs));
  } catch {
    // 存储不可用时仅本次生效。
  }
  notify();
}

function notificationSnapshot() {
  return notificationPrefs;
}

export function useNotificationPrefs(): NotificationPrefs {
  return useSyncExternalStore(subscribe, notificationSnapshot, notificationSnapshot);
}

export function togglePinConversation(id: string) {
  pinnedIds = pinnedIds.includes(id) ? pinnedIds.filter((item) => item !== id) : [...pinnedIds, id];
  try {
    localStorage.setItem(PINNED_KEY, JSON.stringify(pinnedIds));
  } catch {
    // 存储不可用时仅本次生效。
  }
  notify();
}

export function isPinned(id: string) {
  return pinnedIds.includes(id);
}

function pinnedSnapshot() {
  return pinnedIds;
}

export function usePinnedConversations() {
  const pinned = useSyncExternalStore(subscribe, pinnedSnapshot, pinnedSnapshot);
  return {
    pinned,
    isPinned: (id: string) => pinned.includes(id),
    togglePin: togglePinConversation,
  };
}

export function requestNotificationPermission(): Promise<NotificationPermission | "unsupported"> {
  if (typeof Notification === "undefined") return Promise.resolve("unsupported");
  if (Notification.permission === "granted") return Promise.resolve("granted");
  try {
    return Promise.resolve(Notification.requestPermission()).catch(() => Notification.permission);
  } catch {
    return Promise.resolve(Notification.permission);
  }
}

export function sendDesktopNotification(title: string, body: string, onClick?: () => void) {
  if (typeof Notification === "undefined" || Notification.permission !== "granted") return;
  if (typeof document === "undefined" || !document.hidden) return;
  try {
    const notification = new Notification(title, { body });
    notification.onclick = () => {
      window.focus();
      onClick?.();
      notification.close();
    };
  } catch {
    // 部分浏览器只允许通过 Service Worker 创建通知。
  }
}

export function playChime(kind: "done" | "attention") {
  if (typeof window === "undefined") return;
  const Ctor = window.AudioContext
    ?? (window as typeof window & { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (typeof Ctor !== "function") return;
  try {
    const context = new Ctor();
    const notes = kind === "done" ? [523.25, 659.25] : [783.99, 587.33];
    const start = context.currentTime;
    notes.forEach((frequency, index) => {
      const at = start + index * 0.12;
      const oscillator = context.createOscillator();
      const gain = context.createGain();
      oscillator.type = "sine";
      oscillator.frequency.setValueAtTime(frequency, at);
      gain.gain.setValueAtTime(0.0001, at);
      gain.gain.exponentialRampToValueAtTime(0.08, at + 0.02);
      gain.gain.exponentialRampToValueAtTime(0.0001, at + 0.18);
      oscillator.connect(gain);
      gain.connect(context.destination);
      oscillator.start(at);
      oscillator.stop(at + 0.2);
    });
    window.setTimeout(() => { void context.close().catch(() => {}); }, 500);
  } catch {
    // 音频不可用时跳过提示音。
  }
}
