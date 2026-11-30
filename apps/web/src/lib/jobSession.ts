export const CURRENT_JOB_STORAGE_KEY = "sop-studio.current-job";

function storageOrNull(): Storage | null {
  return typeof sessionStorage === "undefined" ? null : sessionStorage;
}

export function readCurrentJobId(): string | null {
  try {
    const value = storageOrNull()?.getItem(CURRENT_JOB_STORAGE_KEY)?.trim();
    if (value) return value;
    if (typeof localStorage === "undefined") return null;
    const legacy = localStorage.getItem(CURRENT_JOB_STORAGE_KEY)?.trim();
    if (!legacy) return null;
    try {
      storageOrNull()?.setItem(CURRENT_JOB_STORAGE_KEY, legacy);
      localStorage.removeItem(CURRENT_JOB_STORAGE_KEY);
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
    if (value) storageOrNull()?.setItem(CURRENT_JOB_STORAGE_KEY, value);
  } catch {
  }
}

export function clearCurrentJobId(): void {
  try {
    storageOrNull()?.removeItem(CURRENT_JOB_STORAGE_KEY);
  } catch {
  }
}
