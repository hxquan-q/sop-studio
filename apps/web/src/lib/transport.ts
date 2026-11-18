export interface SidecarBootstrap {
  port: number;
  token: string;
}

export interface WindowLike {
  location: {
    protocol: string;
    host: string;
  };
  __TAURI_INTERNALS__?: unknown;
}

export interface RuntimeEndpoint {
  mode: "web-bs" | "tauri-offline";
  httpBase: string;
  httpBaseUrl: string;
  wsBase: string;
  wsUrl: string;
  headers: Record<string, string>;
  authHeader: Record<string, string>;
}

export type TauriInvokeFn = (cmd: "get_sidecar_endpoint") => Promise<SidecarBootstrap>;

const ALLOWED_SIDECARS = new Set(["solidcraft-cli", "sop-orchestrator"]);

/**
 * Enforces Tauri v2 Sidecar Path Rule (Hard Ratchet #10):
 * - JS `Command.sidecar("binaries/<name>")` uses full configured path
 * - Rust `app.shell().sidecar("<name>")` uses bare filename without prefix
 */
export function resolveSidecarCommandTarget(
  binaryBaseName: string,
  caller: "js" | "rust",
): string {
  if (!ALLOWED_SIDECARS.has(binaryBaseName)) {
    throw new Error(
      `Disallowed sidecar binary '${binaryBaseName}'. Expected bare 'solidcraft-cli' or 'sop-orchestrator'.`,
    );
  }
  return caller === "js" ? `binaries/${binaryBaseName}` : binaryBaseName;
}

export async function createTransport(
  win?: WindowLike,
  customInvoke?: TauriInvokeFn,
): Promise<RuntimeEndpoint> {
  const targetWin: WindowLike | undefined =
    win ?? (typeof window !== "undefined" ? (window as unknown as WindowLike) : undefined);

  const isTauri = Boolean(targetWin && "__TAURI_INTERNALS__" in targetWin);
  if (!isTauri) {
    const protocol = targetWin?.location.protocol === "https:" ? "wss:" : "ws:";
    const host = targetWin?.location.host || "127.0.0.1:3000";
    const httpBase = "/api/v1";
    const wsBase = `${protocol}//${host}/ws`;
    return {
      mode: "web-bs",
      httpBase,
      httpBaseUrl: httpBase,
      wsBase,
      wsUrl: wsBase,
      headers: {},
      authHeader: {},
    };
  }

  const invokeFn: TauriInvokeFn =
    customInvoke ??
    (async (cmd): Promise<SidecarBootstrap> => {
      const { invoke } = await import("@tauri-apps/api/core");
      return invoke<SidecarBootstrap>(cmd);
    });

  const { port, token } = await invokeFn("get_sidecar_endpoint");
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    throw new Error(`Invalid sidecar port '${String(port)}': expected integer in 1..65535`);
  }
  const trimmedToken = typeof token === "string" ? token.trim() : "";
  if (trimmedToken.length < 8 || /[\r\n\s]/.test(trimmedToken)) {
    throw new Error("Invalid sidecar auth token returned from Tauri host");
  }

  const httpBase = `http://127.0.0.1:${port}/api/v1`;
  const wsBase = `ws://127.0.0.1:${port}/ws`;
  const headers: Record<string, string> = {
    Authorization: `Bearer ${trimmedToken}`,
  };
  return {
    mode: "tauri-offline",
    httpBase,
    httpBaseUrl: httpBase,
    wsBase,
    wsUrl: wsBase,
    headers,
    authHeader: headers,
  };
}

export async function resolveRuntimeEndpoint(
  win?: WindowLike,
  customInvoke?: TauriInvokeFn,
): Promise<RuntimeEndpoint> {
  return createTransport(win, customInvoke);
}
