export type PaneMode = "canvas" | "split" | "agent";

const MODE_KEY = "sop-studio.workbench-mode";
const SPLIT_KEY = "sop-studio.workbench-split";
const LEGACY_CANVAS_KEY = "sop-studio.canvas-open";

export function preferredMode(storage: Storage): PaneMode | null {
  const mode = storage.getItem(MODE_KEY);
  if (mode === "canvas" || mode === "split" || mode === "agent") return mode;
  return storage.getItem(LEGACY_CANVAS_KEY) === "0" ? "agent" : null;
}

export function saveMode(storage: Storage, mode: PaneMode) {
  storage.setItem(MODE_KEY, mode);
}

export function prepareProjectWorkspace(storage: Storage) {
  storage.setItem(LEGACY_CANVAS_KEY, "1");
  if (storage.getItem(MODE_KEY) === "agent") storage.removeItem(MODE_KEY);
}

export function savedSplit(storage: Storage) {
  const percentage = Number(storage.getItem(SPLIT_KEY));
  return Number.isFinite(percentage) && percentage > 0 && percentage < 100 ? percentage : 31;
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
