export const CURRENT_JOB_STORAGE_KEY = "sop-studio.current-job";

function storageOrNull(): Storage | null {
  return typeof sessionStorage === "undefined" ? null : sessionStorage;
}

export function readCurrentJobId(): string | null {
  const value = storageOrNull()?.getItem(CURRENT_JOB_STORAGE_KEY)?.trim();
  return value ? value : null;
}

export function writeCurrentJobId(jobId: string): void {
  const storage = storageOrNull();
  if (!storage) return;
  const value = jobId.trim();
  if (value) storage.setItem(CURRENT_JOB_STORAGE_KEY, value);
}

export function clearCurrentJobId(): void {
  storageOrNull()?.removeItem(CURRENT_JOB_STORAGE_KEY);
}
