export type AllowedSidecarBinary = "solidcraft-cli" | "sop-orchestrator";

/**
 * Enforces Tauri v2 Sidecar Path Distinction (Hard Ratchet #10):
 * - JS frontend Command.sidecar() MUST pass "binaries/<name>"
 * - Rust backend app.shell().sidecar() MUST pass bare "<name>" without prefix
 */
export function formatSidecarBinaryPath(
  binary: AllowedSidecarBinary,
  layer: "js" | "rust",
): string {
  if (binary !== "solidcraft-cli" && binary !== "sop-orchestrator") {
    throw new Error(`Disallowed sidecar binary: ${String(binary)}`);
  }
  return layer === "js" ? `binaries/${binary}` : binary;
}
