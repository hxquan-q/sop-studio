from __future__ import annotations

from pathlib import Path
import pytest

from product_graph.models import (
    ConstraintEdge,
    OperationSlice,
    PartNode,
    ProductGraph,
)
from product_graph.persistence import ProductGraphStore
from product_graph.reconciler import (
    BomConservationError,
    _load_xls_bom_rows,
    reconcile_bom_step_routing,
    reconcile_zx1149_real_dataset,
)
from product_graph.topo_sorter import (
    CyclicPrecedenceError,
    build_operation_slices_kahn,
    classify_render_channel,
)


def test_four_tier_classification_and_virtual_screw_anchor_synthesis():
    bom_items = [
        {"part_code": "ZX110934002170", "bom_name": "开模腔体 SGR8.035.5958", "qty": 1, "unit": "PCS"},
        {"part_code": "GG110305000227", "bom_name": "GB6170-M4螺母", "qty": 4, "unit": "PCS"},
        {"part_code": "GG110905006498", "bom_name": "耦合杆 Ø5x21", "qty": 2, "unit": "PCS"},
        {"part_code": "110203000009A", "bom_name": "UV胶 3314E", "qty": 0.5, "unit": "G"},
        {"part_code": "ZX110908001100", "bom_name": "M4调谐螺杆(无3D模型)", "qty": 4, "unit": "PCS"},
    ]
    step_bodies = [
        {
            "name": "SGR80355958-B_V101",
            "bbox": {"min": [-100.0, -80.0, 0.0], "max": [100.0, 80.0, 50.0]},
            "cylinders": [],
        },
        *[
            {
                "name": f"GB6170_M4_NUT_{i + 1}",
                "bbox": {"min": [10.0 * i - 3.5, -3.5, 50.0], "max": [10.0 * i + 3.5, 3.5, 53.2]},
                "cylinders": [{"center": [10.0 * i, 0.0, 51.6], "axis": [0.0, 0.0, 1.0], "radius": 2.0}],
            }
            for i in range(4)
        ],
        {
            "name": "OUHEGAN_5X21_1",
            "bbox": {"min": [-12.5, -2.5, 10.0], "max": [-7.5, 2.5, 31.0]},
            "cylinders": [{"center": [-10.0, 0.0, 20.5], "axis": [0.0, 0.0, 1.0], "radius": 2.5}],
        },
        {
            "name": "OUHEGAN_5X21_2",
            "bbox": {"min": [7.5, -2.5, 10.0], "max": [12.5, 2.5, 31.0]},
            "cylinders": [{"center": [10.0, 0.0, 20.5], "axis": [0.0, 0.0, 1.0], "radius": 2.5}],
        },
    ]
    routing = [
        {"op_code": "P01", "sheet_name": "P01 腔体预装螺母", "part_codes": ["ZX110934002170", "GG110305000227"]},
        {"op_code": "A03", "sheet_name": "A03 装耦合杆", "part_codes": ["GG110905006498"], "depends_on": ["P01"]},
        {"op_code": "T01★", "sheet_name": "T01★ 装调谐螺杆并初调", "part_codes": ["ZX110908001100", "110203000009A"], "depends_on": ["A03"]},
        {"op_code": "Q01", "sheet_name": "Q01 高温老化与外观终检", "part_codes": [], "depends_on": ["T01★"]},
    ]

    graph = reconcile_bom_step_routing(
        product_code="ZX-TEST",
        bom_version="V1.0",
        bom_items=bom_items,
        step_bodies=step_bodies,
        routing_steps=routing,
    )
    assert isinstance(graph, ProductGraph)
    assert graph.conservation_delta == 0.0

    tiers = {p.part_code: p.material_tier for p in graph.parts}
    assert tiers["ZX110934002170"] == "exact"
    assert tiers["GG110305000227"] == "gb_fastener"
    assert tiers["GG110905006498"] == "pinyin_semantic"
    assert tiers["110203000009A"] == "virtual_consumable"

    screw_part = next(p for p in graph.parts if p.part_code == "ZX110908001100")
    assert len(screw_part.synthesized_anchors_mm) == 4
    # Projected +12.0 mm along +Z away from housing centroid (z=25 -> nut at z=51.6 -> anchor at z=63.6)
    for idx, anchor in enumerate(screw_part.synthesized_anchors_mm):
        assert abs(anchor[0] - 10.0 * idx) < 1e-4
        assert abs(anchor[2] - (51.6 + 12.0)) < 1e-4

    channels = {op.op_code: op.channel for op in graph.operations}
    assert channels["P01"] == "cad_3d"
    assert channels["A03"] == "cad_3d"
    assert channels["T01★"] == "hybrid_port_diagram"
    assert channels["Q01"] == "asset_photo_qa"

    t01 = next(op for op in graph.operations if op.op_code == "T01★")
    assert t01.is_critical_star is True
    for op in graph.operations:
        assert all(c.kind != "ordering_only" for c in op.authorized_constraints)
        assert len(op.slice_sha256) == 64


def test_cyclic_precedence_raises_diagnostic_error():
    ops = [
        {"op_code": "A01", "sheet_name": "A01", "active_parts": [], "jig_codes": []},
        {"op_code": "A02", "sheet_name": "A02", "active_parts": [], "jig_codes": []},
        {"op_code": "A03", "sheet_name": "A03", "active_parts": [], "jig_codes": []},
    ]
    edges = [
        ConstraintEdge(source_id="A01", target_id="A02", kind="ordering_only"),
        ConstraintEdge(source_id="A02", target_id="A03", kind="ordering_only"),
        ConstraintEdge(source_id="A03", target_id="A01", kind="ordering_only"),
    ]
    with pytest.raises(CyclicPrecedenceError) as exc_info:
        build_operation_slices_kahn(ops, edges)
    assert "A01" in exc_info.value.cycle_path
    assert "A02" in exc_info.value.cycle_path


def test_ambiguous_parallel_operations_flagged_and_ordering_only_stripped():
    ops = [
        {"op_code": "P01", "sheet_name": "P01 底座", "active_parts": [], "jig_codes": []},
        {"op_code": "A01", "sheet_name": "A01 左支路", "active_parts": [], "jig_codes": []},
        {"op_code": "A02", "sheet_name": "A02 右支路", "active_parts": [], "jig_codes": []},
    ]
    edges = [
        ConstraintEdge(source_id="P01", target_id="A01", kind="ordering_only"),
        ConstraintEdge(source_id="P01", target_id="A02", kind="ordering_only"),
        ConstraintEdge(
            source_id="P01",
            target_id="A01",
            kind="thread_mate",
            axis_mm=[0.0, 0.0, 1.0],
            torque_spec="7±0.5 kgf.cm",
            driver_bit="T8",
        ),
    ]
    slices = build_operation_slices_kahn(ops, edges)
    by_code = {s.op_code: s for s in slices}
    assert by_code["P01"].ambiguity_flag is False
    # A01 and A02 become zero-indegree simultaneously without tie-breaker -> ambiguity_flag == True
    assert by_code["A01"].ambiguity_flag is True
    assert by_code["A02"].ambiguity_flag is True
    assert all(c.kind != "ordering_only" for s in slices for c in s.authorized_constraints)
    assert len(by_code["A01"].authorized_constraints) == 1
    assert by_code["A01"].authorized_constraints[0].kind == "thread_mate"


def test_bom_multiset_drift_rejected():
    bom_items = [
        {"part_code": "P-100", "bom_name": "腔体", "qty": 2, "unit": "PCS"},
    ]
    routing = [
        {"op_code": "P01", "sheet_name": "P01", "part_allocations": {"P-100": 1}},
    ]
    with pytest.raises(BomConservationError):
        reconcile_bom_step_routing(
            product_code="BAD",
            bom_version="V1",
            bom_items=bom_items,
            step_bodies=[],
            routing_steps=routing,
        )


def test_synthetic_xls_bom_parser_skips_obsolete_and_nonpositive_rows(tmp_path: Path):
    import xlwt

    xls_path = tmp_path / "synthetic_bom.xls"
    book = xlwt.Workbook()
    sheet = book.add_sheet("生产物料清单")
    struck_font = xlwt.Font()
    struck_font.struck_out = True
    struck_style = xlwt.XFStyle()
    struck_style.font = struck_font

    def write_row(row: int, values: list[object], struck: bool = False) -> None:
        for col, value in enumerate(values):
            sheet.write(row, col, value, struck_style if struck else xlwt.Style.default_style)

    write_row(3, ["序号", "物料编码", "物料名称", "", "数量", "单位"])
    write_row(4, ["1", "SYN1001", "合成腔体 SGR8.000.0001", "", 1, "PC"])
    write_row(5, ["2", "SYN2001", "合成螺钉 M2.5x6", "", 4, "PCS"])
    write_row(6, ["3", "SYN9000", "ECN 作废物料", "", 9, "PCS"], struck=True)
    write_row(7, ["4", "SYN9001", "零数量物料", "", 0, "PCS"])
    book.save(str(xls_path))

    rows = _load_xls_bom_rows(xls_path)
    assert rows == [
        {"part_code": "SYN1001", "bom_name": "合成腔体 SGR8.000.0001", "qty": 1.0, "unit": "PC", "bom_sheet": "生产物料清单"},
        {"part_code": "SYN2001", "bom_name": "合成螺钉 M2.5x6", "qty": 4.0, "unit": "PCS", "bom_sheet": "生产物料清单"},
    ]


def test_sqlite_persistence_and_real_zx1149_dataset(tmp_path: Path):
    import os

    xls_path = Path(os.environ.get("SOP_ZX1149_BOM_XLS", r"D:\stp\bom\ZX-1149KM生产物料清单_V1.01.xls"))
    eval_path = Path(os.environ.get("SOP_ZX1149_EVAL_JSON", r"D:\stp\stp\ZX-1149_eval.json"))
    proc_path = Path(os.environ.get("SOP_ZX1149_PROCESS_JSON", r"D:\stp\stp\process_1149.json"))
    if not (xls_path.exists() and eval_path.exists() and proc_path.exists()):
        pytest.skip("Optional real ZX-1149 dataset paths are not configured")

    graph = reconcile_zx1149_real_dataset(
        bom_xls_path=xls_path,
        step_eval_json_path=eval_path,
        process_json_path=proc_path,
    )
    assert graph.conservation_delta == 0.0
    assert len(graph.operations) >= 40

    # Verify multiset conservation: sum of active_parts across all OperationSlices == graph.parts bom_qty
    expected_totals: dict[str, float] = {}
    for p in graph.parts:
        expected_totals[p.part_code] = expected_totals.get(p.part_code, 0.0) + p.bom_qty

    actual_totals: dict[str, float] = {}
    channels_seen: set[str] = set()
    for op in graph.operations:
        channels_seen.add(op.channel)
        assert op.channel in ("cad_3d", "hybrid_port_diagram", "asset_photo_qa")
        assert all(c.kind != "ordering_only" for c in op.authorized_constraints)
        assert len(op.slice_sha256) == 64
        for ap in op.active_parts:
            actual_totals[ap.part_code] = actual_totals.get(ap.part_code, 0.0) + ap.bom_qty

    for code, exp_qty in expected_totals.items():
        assert abs(actual_totals.get(code, 0.0) - exp_qty) < 1e-6, f"BOM drift on {code}"

    assert {"cad_3d", "hybrid_port_diagram", "asset_photo_qa"}.issubset(channels_seen)

    # Verify SQLite persistence round-trip
    db_file = tmp_path / "product_graph.sqlite3"
    store = ProductGraphStore(db_file)
    store.save_graph("job-1149", graph)
    loaded = store.load_graph("job-1149")
    assert loaded is not None
    assert loaded.product_code == graph.product_code
    assert len(loaded.operations) == len(graph.operations)
    first_slice = store.get_slice_by_hash(graph.operations[0].slice_sha256)
    assert isinstance(first_slice, OperationSlice)
    assert first_slice.op_code == graph.operations[0].op_code
