# Spec 04: Pi 1.0 Zero-Context Worker Pool & 4-Gate PostGuardrail

## 1. Pi 1.0 Integration Contract (`services/orchestrator`)
- Install [`@earendil-works/pi-coding-agent`](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/README.md) (`>= 1.0.0`) on `Node.js >= 22.19.0`.
- Manage a pool of headless SolidCraft MCP processes:
  `solidcraft-cli --plugin-limits plugin-limits.json mcp --headless --compact --param-check strict --allow-path <job_workspace>`
- For each `OperationSlice`:
  1. Check SQLite cache by `slice_sha256`; return cached artifact immediately on hit.
  2. Spawn a fresh Pi session with **0 prior conversation messages**, **no `bash`/`exec` tool**, and only the scoped SolidCraft MCP connection (`execute`, `batch` with `verbose: false` and `expect`, `body_topology`, `measure`, `screenshot`, `compare_picture`, `skill_reference`).
  3. Optionally route model calls via headless [OpenCode v2](https://winder.ai/deepseek-harness-vs-opencode/) (`DeepSeek-V4.1-Flash` for standard fastener steps; frontier multimodal VLM for `★` critical or multi-jig steps).

## 2. Deterministic-First Pose & Jig Loop
1. Open assembly with `up: "y"` when `stand_up::estimate` detects Y-up export.
2. Query `body_topology {body, faces: "cylinders"}` on active fasteners/bores to align orthographic camera (`fov: 0`, `grid: false`, `axes: false`).
3. Verify anchor line-of-sight with headless `view.pick {rays, all: true}`.
4. Run at most 2 VLM visual inspection turns to detect upside-down subassemblies (e.g., locating pin pointing up) or jig clamp occlusion, applying `solid.move` / `view.apply` as needed.

## 3. Four-Gate `SOPStepPostGuardrail`
- **G1 (Quantity & Identity Conservation)**: Exact match against `OperationSlice.active_parts`.
- **G2 (Controlled RF Process Dictionary)**: Enforce exact torque, driver bit, temperature, pressure, and PIM thresholds; reject banned vague tokens (`适量`, `拧紧即可`, `大概`, `左右`, `视情况`).
- **G3 (Exact B-Rep Visibility)**: Every callout anchor has `visible == true` (or an active `inspect.section` cut).
- **G4 (Zero Crossing & VLM Judge)**: Leader-line intersections `== 0` and callout boxes do not overlap active part bounding boxes.
