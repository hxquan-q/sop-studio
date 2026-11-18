# Spec 03: Typed `ProductGraph` IR & 4-Tier BOM-STEP-Routing Reconciler

## 1. Architectural Factorization
Implement the 6-stage pipeline from [arXiv:2610.11896](https://arxiv.org/html/2610.11896v1) enhanced with DfA disassembly ordering from [arXiv:2610.09781](https://arxiv.org/abs/2610.09781) and [ISA-95 B2MML](https://v5ultimate.com/glossary/b2mml-message) segment mapping:
`D = Gamma_H o Gamma_Q o Gamma_V o Gamma_L o Gamma_O o Gamma_S(S)`

## 2. Four-Tier BOM-to-STEP Reconciliation (`Gamma_S`)
1. **Tier 1 (`exact`)**: Normalized part number match stripping `_ASM`, `-B_V101`, revision suffixes.
2. **Tier 2 (`gb_fastener`)**: Standard fastener family + thread metric radius/length match (`GB6170-M4`, `PAN-HEAD-M3X10`, `LUOMU-M8`) cross-checked against `body_topology {faces: "cylinders"}`.
3. **Tier 3 (`pinyin_semantic`)**: Pinyin initials/romanization + aspect-ratio match (e.g., `OUHEGAN_5X21` <-> silver-plated coupling rod `Ø5x21`; `RESUOTAOGUAN6_4` <-> heat-shrink sleeve).
4. **Tier 4 (`virtual_consumable`)**: Unmodeled process materials (solder wire, threadlocker glue, thermal grease, dry-ice clean) registered as `virtual_components` (aligned with [SolidCraft Issue #3874 W24](https://github.com/tangency-labs/solidcraft/issues/3874)).
5. **Missing Tuning Screw Anchor Synthesis**: When BOM specifies tuning screws whose geometry is omitted from STEP while mating nuts exist, synthesize virtual 3D anchors along each nut's cylindrical `+Z` outward axis.

## 3. Deterministic Precedence & Routing (`Gamma_O`)
- Run Kahn's algorithm weighted by collision-free disassembly rays along principal + cylindrical axes.
- Mark simultaneous zero-indegree candidates not disambiguated by routing sheets with `ambiguity_flag = true`.
- Strip `ordering_only` edges before serializing per-step `OperationSlice` JSON and compute `slice_sha256`.
