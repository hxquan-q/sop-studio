# Spec 05: Dual-Pass HLR Compositor & ZIP-Level Native Editable OOXML Compiler

## 1. Dual-Pass 300 DPI Illustration Synthesis
1. **Shaded Pass**: `render.start` + `render.export` at `2400 x 1800` px (`#FFFFFF` background, historical bodies at `0.28` opacity `#CBD5E1`, active bodies at `1.0` opacity).
2. **Vector Edge Pass**: `file.export_view_dxf {camera, hidden: "omit", tolerance: 0.01, zero: "target"}` ([SolidCraft `view-dxf`](https://github.com/tangency-labs/solidcraft/blob/main/docs/view-dxf.md)), parsed via [`mozman/ezdxf`](https://github.com/mozman/ezdxf) and composited over the shaded pass so fine pins, chamfers, and O-ring grooves stay razor-sharp.

## 2. Four-Quadrant Monotonic Rail Solver (Zero-Crossing Proof)
- Partition anchors into Top, Bottom, Left, and Right margin rails (`14%` outer gutter).
- Sort Left/Right rail callout slots strictly by anchor `y_px` ascending (`y_1 <= y_2 <= ... <= y_k`); sort Top/Bottom rail slots strictly by anchor `x_px` ascending.
- Enforce minimum vertical/horizontal slot pitch `h_box + 12 px` via single-pass quadratic slack projection. Two segments on the same monotonic rail cannot intersect (`crossings == 0`).
- Process-only orchestrator callouts use fixed rail slots and a minimum-total-leader-length assignment (`munkres`) with a crossing-reducing safety pass to produce zero crossings. The compiler's monotonic slack-projection solver is unchanged.

## 3. `xltpl` + ZIP-Level `xl/drawings/drawingN.xml` Injection
- **Step 1**: Render merged-cell text fields into template `XCP-RD-RF-25-01(V1.07).xlsx` using [`zhangyu836/xltpl`](https://github.com/zhangyu836/xltpl). **NEVER open and save the workbook with [`openpyxl`](https://openpyxl.readthedocs.io/)**.
- **Step 2**: Open the `.xlsx` archive with Python `zipfile` + `lxml.etree`. Locate each operational sheet's drawing XML via `xl/worksheets/_rels/sheetN.xml.rels`.
- **Step 3**: Convert pixel coordinates using `1 px = 9,525 EMU` (`96 DPI`) and append `<xdr:twoCellAnchor editAs="oneCell"><xdr:grpSp>` containing:
  - `<xdr:pic>`: 300 DPI composite PNG stored in `xl/media/`.
  - `<xdr:sp>` (`prst="ellipse"`): hollow `2.25 pt` (`28575 EMU`) `#E11D48` ring over each target anchor bbox.
  - `<xdr:sp>` (`prst="wedgeRoundRectCallout"`): white fill `#FFFFFF`, `#0F172A` text, `1.25 pt` `#E11D48` border, with tip adjustments:
    - `adj1 = round(((tip_x_px - box_center_x_px) / box_width_px) * 100000)`
    - `adj2 = round(((tip_y_px - box_center_y_px) / box_height_px) * 100000)`
