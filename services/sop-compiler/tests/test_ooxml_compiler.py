from __future__ import annotations

from pathlib import Path
import shutil
import ezdxf
from PIL import Image, ImageDraw
from ooxml_compiler.callout_solver import (
    AnchorSpec,
    compute_callout_adj,
    count_leader_crossings,
    solve_four_quadrant_callouts,
)
from ooxml_compiler.compositor import composite_shaded_and_dxf
from ooxml_compiler.ooxml_injector import (
    EMU_PER_PX,
    CalloutGroup,
    count_workbook_drawing_shapes,
    inject_editable_callout_groups,
    verify_workbook_ooxml_integrity,
)


def test_dual_pass_300dpi_ezdxf_vector_compositor(tmp_path: Path):
    shaded_path = tmp_path / "shaded_300dpi.png"
    img = Image.new("RGBA", (1200, 900), (255, 255, 255, 255))
    draw = ImageDraw.Draw(img)
    draw.rectangle([250, 200, 950, 700], fill=(203, 213, 225, 255))
    img.save(shaded_path)

    dxf_path = tmp_path / "contours.dxf"
    doc = ezdxf.new("R2010")
    doc.layers.add("VISIBLE", color=7)
    doc.layers.add("HIDDEN", color=8)
    msp = doc.modelspace()
    msp.add_line((-50.0, -30.0), (50.0, -30.0), dxfattribs={"layer": "VISIBLE"})
    msp.add_line((50.0, -30.0), (50.0, 30.0), dxfattribs={"layer": "VISIBLE"})
    msp.add_circle((0.0, 0.0), radius=12.0, dxfattribs={"layer": "VISIBLE"})
    msp.add_line((-50.0, 0.0), (50.0, 0.0), dxfattribs={"layer": "HIDDEN"})
    doc.saveas(dxf_path)

    out_png = tmp_path / "composite_300dpi.png"
    stats = composite_shaded_and_dxf(
        shaded_png_path=shaded_path,
        view_dxf_path=dxf_path,
        out_png_path=out_png,
        dpi=300,
    )
    assert out_png.exists()
    assert stats["visible_primitives"] >= 3
    assert stats["hidden_primitives_skipped"] == 1

    comp_img = Image.open(out_png).convert("RGB")
    assert comp_img.size == (1200, 900)
    pixels = list(comp_img.getdata())
    dark_contour_px = sum(1 for (r, g, b) in pixels if r < 80 and g < 90 and b < 110)
    assert dark_contour_px > 50


def test_four_quadrant_monotonic_rail_solver_guarantees_zero_crossings():
    raw_coords = [
        (310, 220), (295, 640), (330, 410), (280, 260), (340, 580),
        (880, 250), (910, 620), (860, 390), (895, 310), (870, 520),
        (520, 195), (680, 205), (440, 210), (610, 190),
        (460, 690), (640, 705), (550, 680), (720, 695),
    ]
    anchors = [
        AnchorSpec(
            anchor_id=f"A{idx + 1:02d}",
            label=f"M4螺钉#{idx + 1:02d} (26±1)",
            tip_px=(float(x), float(y)),
            ring_bbox_px=(float(x - 14), float(y - 14), float(x + 14), float(y + 14)),
        )
        for idx, (x, y) in enumerate(raw_coords)
    ]
    active_part_boxes = [(380.0, 260.0, 820.0, 640.0)]

    placed = solve_four_quadrant_callouts(
        canvas_size_px=(1200, 900),
        anchors=anchors,
        active_part_bboxes_px=active_part_boxes,
    )
    assert len(placed) == len(anchors)
    assert count_leader_crossings(placed) == 0

    for c in placed:
        bx1, by1, bx2, by2 = c.box_rect_px
        for ax1, ay1, ax2, ay2 in active_part_boxes:
            overlaps = bx1 < ax2 and bx2 > ax1 and by1 < ay2 and by2 > ay1
            assert not overlaps, f"Callout {c.anchor_id} overlaps active part bbox"

        exp_adj1, exp_adj2 = compute_callout_adj(c.tip_px, c.box_rect_px)
        assert c.adj1 == exp_adj1
        assert c.adj2 == exp_adj2


def test_four_quadrant_solver_keeps_seven_top_rail_boxes_separate():
    anchors = [
        AnchorSpec(
            anchor_id=f"T{idx + 1}",
            label=f"Part {idx + 1}",
            tip_px=(float(200 + idx * 60), 50.0),
            ring_bbox_px=(float(186 + idx * 60), 36.0, float(214 + idx * 60), 64.0),
        )
        for idx in range(7)
    ]

    placed = solve_four_quadrant_callouts(canvas_size_px=(800, 600), anchors=anchors)

    assert len(placed) == 7
    for i, callout in enumerate(placed):
        for other in placed[i + 1 :]:
            x1, y1, x2, y2 = callout.box_rect_px
            ox1, oy1, ox2, oy2 = other.box_rect_px
            assert not (x1 < ox2 and x2 > ox1 and y1 < oy2 and y2 > oy1)


def test_zip_ooxml_preserves_all_existing_template_shapes_and_injects_grp_sp(tmp_path: Path):
    import xlsxwriter

    source_xlsx = tmp_path / "synthetic_shape_reference.xlsx"
    workbook = xlsxwriter.Workbook(source_xlsx)
    worksheet = workbook.add_worksheet("A06")
    for idx in range(6):
        worksheet.insert_textbox(
            idx * 3,
            1,
            f"合成既有形状 {idx + 1}",
            {"width": 120, "height": 32},
        )
    workbook.close()

    work_xlsx = tmp_path / "injected_v107.xlsx"
    shutil.copy2(source_xlsx, work_xlsx)

    before_counts = count_workbook_drawing_shapes(work_xlsx)
    total_before = sum(before_counts.values())
    assert total_before == 6

    comp_png = tmp_path / "step_a06.png"
    Image.new("RGB", (1200, 900), (255, 255, 255)).save(comp_png)

    anchors = [
        AnchorSpec("S1", "焊点1 (430±20℃)", (360.0, 280.0), (344.0, 264.0, 376.0, 296.0)),
        AnchorSpec("S2", "焊点2 (3–5s)", (380.0, 520.0), (364.0, 504.0, 396.0, 536.0)),
        AnchorSpec("S3", "M2.5×4 (T8)", (840.0, 340.0), (824.0, 324.0, 856.0, 356.0)),
    ]
    placed = solve_four_quadrant_callouts(
        canvas_size_px=(1200, 900),
        anchors=anchors,
        active_part_bboxes_px=[(420.0, 260.0, 780.0, 620.0)],
    )

    out_xlsx = tmp_path / "output_preserved.xlsx"
    inject_editable_callout_groups(
        work_xlsx,
        out_xlsx,
        [CalloutGroup("A06", comp_png, (1200, 900), placed, anchor_col_row=(15, 18))],
    )

    after_counts = count_workbook_drawing_shapes(out_xlsx)
    for drawing_part, before_n in before_counts.items():
        assert after_counts[drawing_part] >= before_n

    audit = verify_workbook_ooxml_integrity(
        output_xlsx=out_xlsx,
        baseline_xlsx=work_xlsx,
        expected_injected_groups=1,
        expected_callout_count=3,
    )
    assert audit["passed"] is True
    assert audit["lost_template_shapes"] == 0
    assert audit["leader_crossings"] == 0
    assert audit["injected_ellipses"] == 3
    assert audit["injected_callouts"] == 3
    assert EMU_PER_PX == 9525
