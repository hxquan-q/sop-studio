/** 宽屏始终并排；窄屏一次只显示一栏。 */
export type PaneMode = "split" | "agent" | "canvas";
export type CompactPane = Exclude<PaneMode, "split">;

const MODE_KEY = "sop-studio.workbench-mode";
const SPLIT_KEY = "sop-studio.workbench-split";
const LEGACY_CANVAS_KEY = "sop-studio.canvas-open";
const DEFAULT_SPLIT = 35;

export function preferredPane(storage: Storage): CompactPane {
  const mode = storage.getItem(MODE_KEY);
  if (mode === "agent" || mode === "canvas") return mode;
  return !mode && storage.getItem(LEGACY_CANVAS_KEY) === "0" ? "agent" : "canvas";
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
