---
name: sop-callout-layout
description: Solve 4-quadrant zero-crossing callout positions and inject natively editable DrawingML groups into Excel SOP workbooks. Load when compiling illustrations or .xlsx outputs.
---
# Zero-Crossing Callout Layout & Native OOXML Injection Skill

1. **Inspect**: Read 300 DPI composite image dimensions `(W, H)` and `projected` 2D anchor bounding boxes from `inspect.project_points`.
2. **Specify**: Assign each anchor to its nearest outer margin rail (`Top`, `Bottom`, `Left`, `Right` 14% border gutter). Sort Left/Right slots monotonically by anchor `y` and Top/Bottom slots monotonically by anchor `x`.
3. **Build**:
   - Render cell text first via `xltpl` (NEVER call `openpyxl` `.save()`).
   - Patch `xl/drawings/drawingN.xml` via `zipfile + lxml`, injecting `<xdr:grpSp>` with `<xdr:pic>` + `<xdr:sp prst="ellipse">` + `<xdr:sp prst="wedgeRoundRectCallout">` (`1 px = 9,525 EMU`; compute `adj1` and `adj2` per `references/ooxml_emu_math.md`).
4. **Validate**: Run `verify_ooxml_shapes.py` to assert `0` leader-line segment intersections, `0` lost template shapes, and clean LibreOffice headless PDF export.
5. **Deliver**: Write verified `.xlsx` and `.pdf` artifacts to the job output directory.
