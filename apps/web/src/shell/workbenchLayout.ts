/** 宽屏按需展开并排画布；窄屏一次只显示一栏。 */
export type PaneMode = "split" | "agent" | "canvas";
export type CompactPane = Exclude<PaneMode, "split">;

const MODE_KEY = "sop-studio.workbench-mode";
const SPLIT_KEY = "sop-studio.workbench-split";
const LEGACY_CANVAS_KEY = "sop-studio.canvas-open";
// 画布是主产物，默认略宽于对话；拖动后的比例记在本地。
const DEFAULT_SPLIT = 44;

export function preferredPane(storage: Storage): CompactPane | undefined {
  const mode = storage.getItem(MODE_KEY);
  if (mode === "agent" || mode === "canvas") return mode;
  if (mode === "split") return "canvas";
  const legacy = storage.getItem(LEGACY_CANVAS_KEY);
  return legacy === "0" ? "agent" : legacy === "1" ? "canvas" : undefined;
}

export function savePane(storage: Storage, pane: CompactPane) {
  storage.setItem(MODE_KEY, pane);
}

export function prepareProjectWorkspace(storage: Storage) {
  storage.setItem(LEGACY_CANVAS_KEY, "1");
  if (storage.getItem(MODE_KEY) === "agent") storage.removeItem(MODE_KEY);
}

export function savedSplit(storage: Storage) {
  const percentage = Number(storage.getItem(SPLIT_KEY));
  return Number.isFinite(percentage) && percentage > 0 && percentage < 100 ? percentage : DEFAULT_SPLIT;
}

export function saveSplit(storage: Storage, percentage: number) {
  if (Number.isFinite(percentage) && percentage > 0 && percentage < 100) {
    storage.setItem(SPLIT_KEY, String(percentage));
  }
}

export function paneLayout(mode: PaneMode, split: number) {
  const agent = mode === "split" ? split : mode === "agent" ? 100 : 0;
  return { agent, canvas: 100 - agent };
}
