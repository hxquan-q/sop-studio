# Spec 01: Monorepo Layout & Web B/S + Tauri v2 Dual-Mode Contract

## 1. Toolchain Baseline
- **Rust**: `1.99.1` (pinned via `rust-toolchain.toml`, matching [tangency-labs/solidcraft](https://github.com/tangency-labs/solidcraft)).
- **Node.js**: `>= 22.19.0` with `pnpm >= 9.12` (required by [`@earendil-works/pi-coding-agent`](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/README.md)).
- **Python**: `>= 3.12` managed via `uv` (`services/sop-compiler/pyproject.toml`).

## 2. Dual-Mode `RuntimeTransport` (`apps/web/src/lib/transport.ts`)
`apps/web` is compiled once (`vite build` -> `apps/web/dist`) and served in two ways:
1. **Web B/S Mode**: Served behind Nginx or Fastify static middleware; API calls hit `/api/v1/*` and WebSocket streams hit `/ws/jobs/:jobId`.
2. **Tauri v2 Offline Mode**: Loaded from `frontendDist: "../../web/dist"` inside [Tauri v2](https://v2.tauri.app/develop/sidecar/). On startup, `apps/desktop-tauri` spawns `sop-orchestrator` on `127.0.0.1:<free_port>` with `--auth-token <random_32b_hex>`, `--solidcraft-bin <sidecar_path>`, `--sop-cli <sidecar_path>` (the PyInstaller-frozen `sop_cli`), `--sop-template <resource>/templates/sop_station.xlsx` and `--work-dir <app_data_dir>/work`, then exposes `{ port, token }` via `@tauri-apps/api/core` `invoke("get_sidecar_endpoint")`. Web mode passes `--compiler-dir services/sop-compiler` instead of `--sop-cli`/`--sop-template` and runs the compiler through `uv`.

```typescript
export interface SidecarBootstrap {
  port: number;
  token: string;
}

export async function createTransport() {
  const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
  if (!isTauri) {
    const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
    return {
      mode: "web-bs" as const,
      httpBase: "/api/v1",
      wsBase: `${proto}//${window.location.host}/ws`,
      headers: {} as Record<string, string>,
    };
  }
  const { invoke } = await import("@tauri-apps/api/core");
  const { port, token } = await invoke<SidecarBootstrap>("get_sidecar_endpoint");
  return {
    mode: "tauri-offline" as const,
    httpBase: `http://127.0.0.1:${port}/api/v1`,
    wsBase: `ws://127.0.0.1:${port}/ws`,
    headers: { Authorization: `Bearer ${token}` },
  };
}
```
