import fs from "node:fs";
import path from "node:path";

/// SOP Studio 自己的应用级设置；Pi 的全局配置（~/.pi/agent）不在这里改。
export interface AppSettings {
  defaultProvider?: string;
  defaultModel?: string;
}

export function appSettingsPath(dataRoot: string): string {
  return path.join(dataRoot, "settings.json");
}

export function readAppSettings(dataRoot: string): AppSettings {
  let raw: unknown;
  try {
    raw = JSON.parse(fs.readFileSync(appSettingsPath(dataRoot), "utf8"));
  } catch {
    // 首次运行还没有 settings.json。
    return {};
  }
  if (!raw || typeof raw !== "object") return {};
  const { defaultProvider, defaultModel } = raw as Record<string, unknown>;
  return {
    defaultProvider: typeof defaultProvider === "string" ? defaultProvider : undefined,
    defaultModel: typeof defaultModel === "string" ? defaultModel : undefined,
  };
}

export function writeAppSettings(dataRoot: string, next: AppSettings): AppSettings {
  fs.mkdirSync(dataRoot, { recursive: true });
  const file = appSettingsPath(dataRoot);
  const tmp = `${file}.${process.pid}.tmp`;
  fs.writeFileSync(tmp, `${JSON.stringify(next, null, 2)}\n`, "utf8");
  fs.renameSync(tmp, file);
  return next;
}
