# OOXML DrawingML EMU & Callout Tip Formulas
- `EMU_PER_PX = 9525` (at 96 DPI).
- `adj1 = round(((tip_x_px - (box_x_px + box_w_px / 2.0)) / box_w_px) * 100000)`
- `adj2 = round(((tip_y_px - (box_y_px + box_h_px / 2.0)) / box_h_px) * 100000)`
