# Spec 06: Five-View React 19 Workbench & Tauri v2 Offline Sidecar Shell

## 1. Frontend Stack (`apps/web`)
- `React 19` + `TypeScript 5.7` + `Vite 6` + `zustand`.
- Spreadsheet editor: [`@univerjs/presets`](https://docs.univer.ai/guides/sheets/features/core) + `@univerjs/preset-sheets-core` (`createUniver` mounting merged-cell SOP sheets in-place).
- 2D Callout Overlay: `react-konva` rendering interactive `<Circle>` rings and wedge callouts over the 300 DPI composite image, live-updating `adj1/adj2` EMU readouts and highlighting any manual drag crossing in red.
- 3D Viewport: `apps/sop-viewport-web` WASM canvas supporting orbit/section/ray-pick (`«1: …»` context chips sent over WebSocket/RPC to Pi).
- Five Views: `/ingest`, `/graph` (`@xyflow/react`), `/studio/:opCode`, `/review` (`★` sign-off diff & `HTTP 409` release gate unlock), `/assets`.

## 2. Tauri v2 Offline Desktop Shell (`apps/desktop-tauri`)
Follow [Tauri v2 Sidecar documentation](https://v2.tauri.app/develop/sidecar/):
- `src-tauri/tauri.conf.json`:
```json
{
  "$schema": "https://schema.tauri.app/config/2",
  "productName": "SOP Studio",
  "identifier": "io.yourorg.sopstudio",
  "build": {
    "frontendDist": "../../web/dist",
    "devUrl": "http://localhost:5173"
  },
  "bundle": {
    "active": true,
    "externalBin": [
      "binaries/solidcraft-cli",
      "binaries/sop-orchestrator",
      "binaries/sop-cli"
    ],
    "resources": {
      "../../../services/sop-compiler/templates/sop_station.xlsx": "templates/sop_station.xlsx"
    }
  }
}
```
- **Critical Tauri v2 API Rule**:
  - In Rust (`src-tauri/src/lib.rs`), spawn via `app.shell().sidecar("sop-orchestrator")` (bare binary name WITHOUT `"binaries/"`!).
  - If called from JS (`@tauri-apps/plugin-shell`), call `Command.sidecar("binaries/sop-orchestrator")` (WITH `"binaries/"`!).
- Register a `RunEvent::Exit` hook killing the spawned child process group so `solidcraft-cli` never leaks GPU memory after window close.
