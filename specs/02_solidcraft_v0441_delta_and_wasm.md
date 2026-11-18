# Spec 02: SolidCraft v0.44.1 Clean-Room Adaptation, WIT Plugin & WASM Viewport

## 1. Upstream Submodule Rules
- Checkout [tangency-labs/solidcraft `v0.44.1` (`e151d5e`)](https://github.com/tangency-labs/solidcraft/releases) at `vendor/solidcraft`.
- Respect [SolidCraft `AGENTS.md`](https://github.com/tangency-labs/solidcraft/blob/main/AGENTS.md):
  - Never use `unwrap()`, `expect()`, `panic!()`, or `unsafe` in non-test Rust code.
  - Never link or read GPL/LGPL/AGPL libraries.
  - Keep `crates/ui-kit`, `crates/look`, `crates/theme`, and `assets/branding` (`LICENSE-BRAND` per [NOTICE](https://github.com/tangency-labs/solidcraft/blob/main/NOTICE)) completely out of `apps/sop-viewport-web`.

## 2. Read-Only Engine Command: `inspect.project_points`
Add a single self-contained module wired into L4 `solidcraft_engine`:
- **Command ID**: `"inspect.project_points"` (read-only, typed JSON Schema 2020-12 input/output).
- **Behavior**:
  1. Construct exact camera projection matrix matching [SolidCraft `docs/mcp.md`](https://github.com/tangency-labs/solidcraft/blob/main/docs/mcp.md) (`{target, yaw, pitch, distance, fov}`; when `fov` is `0` or omitted, orthographic half-height = `0.4 * distance`).
  2. Project each 3D world point (in `mm`) to `[u_px, v_px]` in `[0..width, 0..height]`.
  3. Cast an exact B-Rep ray from camera eye to `world_point` using the same kernel intersection path as `view.pick` (never triangle meshes!) to populate `visible: bool` and `occluding_body: Option<String>`.

## 3. Sandboxed WIT Plugin: `plugins/sop-authoring`
Follow [SolidCraft `docs/plugins.md` (`craft:plugin@0.1.0`)](https://github.com/tangency-labs/solidcraft/blob/main/docs/plugins.md):
- Build target: `wasm32-unknown-unknown` -> `wasm-tools component new` (zero WASI imports, zero network imports).
- `plugin.json`:
```json
{
  "id": "sop-authoring",
  "name": "SOP Step Isolation and Jig Alignment",
  "version": "0.1.0",
  "description": "Applies historical ghosting, active fastener explode vectors, and datum jig alignment in one atomic transaction.",
  "capabilities": ["commands@0.1"],
  "runtime": {
    "module": "sop_authoring.wasm",
    "entries": ["isolate_step", "align_jig"],
    "commands": [
      "browser.visibility",
      "appearance.assign",
      "explode.create",
      "solid.move",
      "view.apply",
      "document.inspect",
      "inspect.measure"
    ],
    "limits": { "fuel": 50000000, "memory_mib": 128, "deadline_ms": 10000 }
  }
}
```

## 4. Clean-Room Browser Viewport: `apps/sop-viewport-web`
- Links only `solidcraft_geom`, `solidcraft_doc`, `solidcraft_io`, `solidcraft_engine`, `solidcraft_viewport`, `solidcraft_viewport_gpu`, `solidcraft_control`.
- Force `sample_count = 1` on WebGPU surface creation ([Issue #11622](https://github.com/tangency-labs/solidcraft/issues/11622)) and route all asset loads through `solidcraft_io::vfs` ([Issue #7643](https://github.com/tangency-labs/solidcraft/issues/7643)).
