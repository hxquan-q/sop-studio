---
name: sop-bom-reconcile
description: Reconcile ERP BOM, Process Routing, and Creo AP242 STEP assemblies into a conservation-verified ProductGraph IR. Load when ingesting BOM/STEP files or debugging missing/unmatched parts.
---
# SOP BOM-STEP-Routing Reconciliation Skill

Follow the 5-step contract strictly:

1. **Inspect**: Parse BOM rows (excluding strikethrough/obsolete ECN rows), routing station sheets, and STEP `PRODUCT_DEFINITION` / `NAUO` occurrences.
2. **Specify**: Classify every BOM line into one of four deterministic tiers:
   - `exact`: Normalized drawing/part code match.
   - `gb_fastener`: Standard fastener family (`GB6170`, `GB70`, `PAN-HEAD`, `LUOMU`) matched by radius and length via `body_topology {faces: "cylinders"}`.
   - `pinyin_semantic`: Pinyin token + bounding-box aspect ratio match (see `references/pinyin_fastener_rules.md`).
   - `virtual_consumable`: Unmodeled solder, adhesive, grease, or sleeve attached as a virtual component.
3. **Build**: Synthesize virtual screw anchors along mating nut cylinder `+Z` axes when STEP omits tuning screws; construct `ProductGraph` edges and run Kahn+DfA topological sort.
4. **Validate**: Assert multiset equality `sum(slice.active_parts) == production_bom` (`R6_BOM_CONSERVATION`). Flag simultaneous zero-indegree nodes with `ambiguity_flag = true`.
5. **Deliver**: Persist `ProductGraph` JSON + per-step `OperationSlice` records (`ordering_only` edges removed) with `slice_sha256`.
