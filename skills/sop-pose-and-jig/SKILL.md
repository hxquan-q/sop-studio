---
name: sop-pose-and-jig
description: Orient 3D CAD subassemblies upright, align assembly jigs, apply ghosting/explodes, and verify anchor line-of-sight over SolidCraft MCP. Load when rendering 3D SOP steps.
---
# SOP 3D Pose Orientation & Jig Alignment Skill

1. **Inspect**: Query `body_topology {body, faces: "cylinders"}` on active bores/fasteners and check `stand_up::estimate` / `up: "y"` orientation.
2. **Specify**: Compute orthographic camera (`fov: 0`, `grid: false`, `axes: false`, `distance = 1.45 * region_span_mm`) facing opposite the primary insertion axis `-n` with base housing grounded downward. If `OperationSlice.jig_codes` is non-empty, load jig STEP and match datum plane + locating bore axes.
3. **Build**: `plugin.inspect {path}` for the approval hash, then `plugin.run {path, approval, entry: "isolate-step", params: {historical_occurrences, active_occurrences: [{path, color, explode_vec_mm}], hidden_occurrences}}` — historical bodies ghost to `#CBD5E1` at `0.28` opacity, active bodies go opaque in their step colour. Its reply carries `explode_skipped` when the design has fewer than two occurrences and `visibility: {hide, show}`: apply that with `browser.visibility` afterwards, because the host keeps view state across a run and only document state (appearance) survives. Then `plugin.run {entry: "align-jig", params: {jig_body, product_body, matrix, min_clearance_mm, max_gap_mm}}`: an out-of-tolerance datum distance fails the entry and rolls its move back.
4. **Validate**:
   - Call `inspect.project_points` / headless `view.pick {rays, all: true}` to verify `>= 80%` of target anchors have `visible == true`.
   - Take one `screenshot {source: "model", grid: false, axes: false}` and check for inverted locating pins or clamp occlusion (max 2 `solid.move` / `view.apply` correction turns).
5. **Deliver**: Export final camera JSON, projected 2D pixel bboxes, 300 DPI `render.export` PNG, and `file.export_view_dxf` contours.
