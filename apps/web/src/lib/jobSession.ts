export const CURRENT_JOB_STORAGE_KEY = "sop-studio.current-job";

function storageOrNull(): Storage | null {
  return typeof sessionStorage === "undefined" ? null : sessionStorage;
}

export function readCurrentJobId(): string | null {
  try {
    const value = storageOrNull()?.getItem(CURRENT_JOB_STORAGE_KEY)?.trim();
    let legacy: string | null = null;
    if (typeof localStorage !== "undefined") {
      try {
        legacy = localStorage.getItem(CURRENT_JOB_STORAGE_KEY)?.trim() || null;
        if (legacy) localStorage.removeItem(CURRENT_JOB_STORAGE_KEY);
      } catch {
      }
    }
    if (value) return value;
    if (!legacy) return null;
    try {
      storageOrNull()?.setItem(CURRENT_JOB_STORAGE_KEY, legacy);
    } catch {
    }
    return legacy;
  } catch {
    return null;
  }
}

export function writeCurrentJobId(jobId: string): void {
  try {
    const value = jobId.trim();
    if (!value) return;
    storageOrNull()?.setItem(CURRENT_JOB_STORAGE_KEY, value);
    if (typeof localStorage !== "undefined") localStorage.removeItem(CURRENT_JOB_STORAGE_KEY);
  } catch {
  }
}

export function clearCurrentJobId(): void {
  try {
    storageOrNull()?.removeItem(CURRENT_JOB_STORAGE_KEY);
    if (typeof localStorage !== "undefined") localStorage.removeItem(CURRENT_JOB_STORAGE_KEY);
  } catch {
  }
}
