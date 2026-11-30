# SOP Studio: Instructions for Coding Agents

SOP Studio is an automated industrial SOP Work Instruction system built on a clean-room Web B/S architecture (same-source compatible with Tauri v2 offline desktop), powered by [tangency-labs/solidcraft](https://github.com/tangency-labs/solidcraft) `v0.44.1` and [`@earendil-works/pi-coding-agent`](https://github.com/earendil-works/pi) `>=1.0.0`.
This file is a router: read the hard rules first, then load ONLY the spec and skill matching your active milestone in `feature_list.json`.

## Hard Rules (Enforced by `scripts/check_harness.py` & `CONSTRAINTS.md`)

1. **Zero GPL/LGPL/AGPL**: Never add, link, or read OpenCASCADE, FreeCAD, CadQuery, SolveSpace, or LibreCAD inside Rust/WASM crates (`cargo xtask licences --check`).
2. **Clean-Room UI Split**: `apps/sop-viewport-web` must NEVER depend on `LICENSE-BRAND` crates (`ui-kit`, `look`, `theme`, `assets/branding`); link only `MIT OR Apache-2.0` core crates.
3. **Minimal SolidCraft Delta**: Pin `vendor/solidcraft` at `v0.44.1` (`e151d5e`, `Rust 1.99.1`). Only add read-only `inspect.project_points` (`crates/solidcraft-sop-bridge`) and `apps/sop-viewport-web`; package step isolation and jig alignment as a sandboxed `craft:plugin@0.1.0` WASM plugin (`plugins/sop-authoring`).
4. **Exact B-Rep Decisions**: Hole axes, mating planes, and camera ray occlusion MUST use exact B-Rep primitives (`body_topology` and `view.pick`), never display triangle meshes.
5. **Verified Pi 1.0 Package**: Require `Node.js >= 22.19.0` and install `@earendil-works/pi-coding-agent` (`>=1.0.0`); NEVER install deprecated `@mariozechner/pi-coding-agent` (`0.73.1`).
6. **Zero Arbitrary Shell in Runtime Workers**: Disable `bash`/`exec` tools on all runtime SOP workers; expose only allowlisted MCP tools (`--compact --param-check strict`) and embedded `skill_reference`.
7. **Zero-History Step Slices**: LLM workers never read full BOMs or full STEP trees; spawn ephemeral 0-history workers conditioned solely on a validated `OperationSlice` (`< 6,000` input tokens) from `ProductGraph`.
8. **Never Save Templates with `openpyxl`**: `openpyxl` strips all DrawingML shapes. Fill cells via `xltpl` and inject editable `<xdr:grpSp>` (`ellipse` + `wedgeRoundRectCallout`) into `xl/drawings/drawingN.xml` via `zipfile + lxml` with `0` leader-line crossings.
9. **Same-Source Web + Tauri v2**: `apps/web` owns 100% of UI code via `RuntimeTransport`. In Tauri v2 (`apps/desktop-tauri`), JS uses `Command.sidecar("binaries/...")` while Rust uses bare filename `app.shell().sidecar("...")`.
10. **Mandatory Human Release Gate**: Block final XLSX release (`HTTP 409`) whenever `quality_flags` is non-empty, `ambiguity_flag` is true, or any `★` critical station lacks engineer sign-off.
11. **No Explanatory UI Scaffolding**: Do not add Alert/Modal/Tooltip-style explanatory components or browser `title` tooltips unless explicitly requested; functional errors/status use plain semantic elements.
12. **Comment Discipline**: Code comments only explain complex algorithms or non-obvious correctness constraints; never narrate obvious code.
13. **Field Metadata in Types**: Field notes belong in TypeScript interfaces or JSDoc, not statically rendered helper text in the UI.

## Task Routing Table (Read Before Coding)

| Working On | Spec Contract to Read | Skill to Load |
| :--- | :--- | :--- |
| Monorepo, `RuntimeTransport`, workspace setup | `specs/01_monorepo_and_dual_mode.md` | — |
| SolidCraft `v0.44.1`, `inspect.project_points`, WIT plugin, WASM viewport | `specs/02_solidcraft_v0441_delta_and_wasm.md` | `skills/sop-pose-and-jig/SKILL.md` |
| BOM + Routing + AP242 STEP reconciliation, `ProductGraph`, Kahn+DfA sort | `specs/03_product_graph_and_bom_reconciler.md` | `skills/sop-bom-reconcile/SKILL.md` |
| Pi 1.0 orchestrator, MCP pool, 6-view pose check, 4-gate guardrails | `specs/04_pi_sdk_orchestrator_and_guardrails.md` | `skills/sop-rf-torque-spec/SKILL.md` |
| Dual-pass GPU+DXF render, 4-quadrant zero-crossing rails, OOXML ZIP injection | `specs/05_ooxml_compiler_and_callout_math.md` | `skills/sop-callout-layout/SKILL.md` |
| React 19 + Univer + Konva 5-view UI, Tauri v2 sidecars, ECN diff rebuild | `specs/06_web_workbench_and_tauri_shell.md` | `skills/sop-ecndiff/SKILL.md` |
| Rust SOP TUI agent-led pipeline, human acceptance, and headless scripts | `specs/07_tui_agent_led_pipeline.md` | — |

## Execution Loop
Pick the first `"pending"` milestone in `feature_list.json` -> read its routed spec & skill -> write tests first -> implement -> run `verify_cmd` + `python3 scripts/check_harness.py` -> mark `"passed"` -> commit atomically.
