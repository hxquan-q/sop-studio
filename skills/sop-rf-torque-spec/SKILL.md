---
name: sop-rf-torque-spec
description: Generate controlled manufacturing instruction sentences from an OperationSlice and enforce RF torque, soldering, pressure, and PIM guardrails. Load when authoring or checking step text.
---
# Controlled RF Process & Torque Authoring Skill

1. **Inspect**: Read ONLY the current `OperationSlice` JSON (`active_parts`, `authorized_constraints`, `jig_codes`, `allowed_warnings`). Never invent facts outside the slice.
2. **Specify**: Map every fastener, soldering, pneumatic, baking, or RF tuning operation to exact parameters in `references/rf_torque_dictionary.md`.
3. **Build**: Write concise imperative Chinese operational clauses naming exact `[Part Name] ([Part Code]) × [Qty]`, `[Jig Code]`, `[Driver Bit]`, `[Torque / Temp / Time]`, and tightening sequence (e.g. diagonal cross sequence).
4. **Validate**:
   - Reject any sentence containing banned vague terms: `适量`, `拧紧即可`, `大概`, `左右`, `视情况`, `适当`.
   - Verify every numeric quantity and torque string matches `OperationSlice` character-for-character.
5. **Deliver**: Output structured step rows ready for `xltpl` cell rendering and short callout labels (`<= 18` chars per bubble) for DrawingML injection.
