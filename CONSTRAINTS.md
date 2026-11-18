# Deterministic Engineering Ratchets (`CONSTRAINTS.md`)

Every pull request and agent milestone completion MUST satisfy all 8 ratchets below. Violations block merge and mark the milestone failed.

| Ratchet ID | Invariant | Automated Check | Allowed Threshold |
| :--- | :--- | :--- | :--- |
| `R1_ROUTER_BUDGET` | `AGENTS.md` character count stays compact | `scripts/check_harness.py` | `< 5000` chars |
| `R2_SKILL_BUDGET` | Every `skills/*/SKILL.md` navigation file stays concise | `scripts/check_harness.py` | `<= 100` lines |
| `R3_CLEAN_LICENSE` | Zero `LICENSE-BRAND` crates in `sop-viewport-web` & zero `GPL/LGPL/AGPL` anywhere | `cargo tree` + `cargo xtask licences --check` | `0` violations |
| `R4_NO_OPENPYXL_SAVE` | Never invoke `openpyxl` `.save()` on SOP template workbooks | Static AST check in `scripts/check_harness.py` | `0` occurrences |
| `R5_PI_PACKAGE_LOCK` | Forbid deprecated `@mariozechner/pi-coding-agent` across all `package.json` files | `scripts/check_harness.py` | `0` occurrences |
| `R6_BOM_CONSERVATION` | Sum of part quantities across generated `OperationSlice`s equals production BOM | `pytest tests/test_reconcile_conservation.py` | `0` delta |
| `R7_ZERO_CROSSING` | Pairwise segment intersections among callout leader lines per sheet | `verify_ooxml_shapes.py` | `== 0` crossings |
| `R8_RELEASE_GATE` | Export endpoint rejects jobs with unresolved flags or unsigned `★` operations | `pytest` / `vitest` E2E gate test | `100%` HTTP 409 block |
