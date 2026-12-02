# Baseline Gate Verification Report (t1)

Date: 2026-11-25 · Executor: verifier (attempt 1) · Mode: read-only

## Verdict: ALL GREEN — 5/5 pass, 0 gap

| # | Gate | Command | Result | Evidence |
|---|------|---------|--------|----------|
| 1 | Harness | `python scripts/check_harness.py` | PASS | `ALL HARNESS CHECKS PASSED: AGENTS.md=4031 chars, 5 skills verified, 7 milestones wired.` |
| 2 | Typecheck | `pnpm -r typecheck` | PASS | 3 pkgs tsc --noEmit, 0 errors: apps/desktop-tauri, apps/web, services/orchestrator |
| 3 | Vitest | `pnpm -r test` | PASS | apps/web 9/9, services/orchestrator 10/10, apps/desktop-tauri passWithNoTests(0 files) |
| 4 | Pytest | `uv run --project services/sop-compiler pytest` | PASS | 9 passed in 17.97s (test_ecn_diff 1, test_ooxml_compiler 3, test_reconcile_conservation 5) |
| 5 | WASM | `cargo check -p sop-viewport-web --target wasm32-unknown-unknown` | PASS | Finished dev profile 5m33s; target installed |

## Non-blocking warnings (not failures, no action required)

1. `Cargo.toml` patch 未入图：`vendor/solidcraft/vendor/egui-wgpu v0.37.0`、`winit v0.30.13` reported "not used in the crate graph" (likely optional features off) — cargo warning only.
2. Vendor dead-code/unused-import warnings in `vendor/solidcraft` crates (kernel `validate_image_profiles` host.rs:29, engine `unused import Arc` cmd/interference.rs:11) — third-party vendor code, out of gap scope.
3. Pytest: 1 DeprecationWarning `Image.Image.getdata` (Pillow 14 移除) — `services/sop-compiler/tests/test_ooxml_compiler.py:56`.

## Env

python3=3.14.10, pnpm=12.21.0, uv=0.12.3, cargo=1.96.0, wasm32 target installed.

## Gap list for downstream fix

无 fail 项。下游可直接进入增量开发/复核门禁阶段。

Logs: `_gate1_harness.log`, `_gate2_typecheck.log`, `_gate3_test.log`, `_gate4_pytest.log`, `_gate5_wasm.log` (workspace root).
