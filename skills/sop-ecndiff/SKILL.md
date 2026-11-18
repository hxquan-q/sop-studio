---
name: sop-ecndiff
description: Compute incremental Engineering Change Notice (ECN) diffs across revised STEP assemblies and BOMs so only affected SOP sheets rebuild. Load when handling ECN revisions.
---
# ECN Incremental Geometry & BOM Diff Skill

1. **Inspect**: Compare baseline and revised `ProductGraph` records alongside SolidCraft `measure {summary: true}` per-body `{volume_mm3, area_mm2, bbox}` fingerprints.
2. **Specify**: Identify added, removed, or geometrically modified `part_code`s (relative volume/area delta `> 1e-4` or bbox shift `> 0.05 mm`).
3. **Build**: Mark ONLY `OperationSlice`s referencing modified parts or downstream shifted bounding boxes as `stale`; preserve `slice_sha256` and human sign-off stamps on all unaffected sheets.
4. **Validate**: Assert unaffected signed sheets have byte-identical `OperationSlice` hashes and require re-approval ONLY on regenerated sheets.
5. **Deliver**: Emit an ECN Revision Summary row for the SOP Revision Sheet (`BOM修订页` / `修改记录`) and trigger selective Pi Worker execution.
