import pytest

from product_graph.reconciler import BomConservationError
from sop_cli.compile_cmd import _allocations, compile_graph
from sop_cli.export_cmd import _material_rows


PART_CODE = "110202050358"


def _routing_steps(*materials_by_station: tuple[str, float | None]) -> list[dict[str, object]]:
    steps = []
    for op_code, qty in materials_by_station:
        material = {"code": PART_CODE}
        if qty is not None:
            material["qty"] = qty
        steps.append(
            {
                "op_code": op_code,
                "op_name": op_code,
                "materials": [material],
                "steps": ["装配"],
            }
        )
    return steps


def _bom_rows(qty: float) -> list[dict[str, object]]:
    return [{"part_code": PART_CODE, "bom_name": "M2.5×8 螺钉", "qty": qty, "unit": "PCS"}]


def test_bom_allocations_conserve_and_station_quantities_are_preserved():
    routing_steps = _routing_steps(("A10-1", 2), ("A17", 19))
    allocations, stated_quantities, discrepancies = _allocations(_bom_rows(19), routing_steps)

    assert allocations == [{PART_CODE: 9.5}, {PART_CODE: 9.5}]
    assert stated_quantities == [{PART_CODE: 2}, {PART_CODE: 19}]
    assert [item.model_dump() for item in discrepancies] == [
        {
            "part_code": PART_CODE,
            "bom_qty": 19,
            "allocated_qty": 21,
            "op_codes": ["A10-1", "A17"],
        }
    ]

    graph = compile_graph(
        {
            "product_code": "SYN",
            "bom_version": "V1",
            "bom_rows": _bom_rows(19),
            "routing_steps": routing_steps,
        }
    )
    active_qtys = {
        operation.op_code: (
            next(part.bom_qty for part in operation.active_parts if part.part_code == PART_CODE),
            next(part.station_qty for part in operation.active_parts if part.part_code == PART_CODE),
        )
        for operation in graph.operations
    }
    assert active_qtys == {"A10-1": (9.5, 2), "A17": (9.5, 19)}
    assert sum(part.bom_qty for operation in graph.operations for part in operation.active_parts) == 19
    assert graph.qty_discrepancies == discrepancies


def test_unstated_quantities_are_evenly_split_as_before():
    allocations, stated_quantities, discrepancies = _allocations(
        _bom_rows(19),
        _routing_steps(("A10-1", None), ("A17", None)),
    )

    assert allocations == [{PART_CODE: 9.5}, {PART_CODE: 9.5}]
    assert stated_quantities == [{}, {}]
    assert discrepancies == []


def test_stated_quantities_that_sum_to_bom_have_no_discrepancy():
    allocations, stated_quantities, discrepancies = _allocations(
        _bom_rows(19),
        _routing_steps(("A10-1", 2), ("A17", 17)),
    )

    assert allocations == [{PART_CODE: 2}, {PART_CODE: 17}]
    assert stated_quantities == [{PART_CODE: 2}, {PART_CODE: 17}]
    assert discrepancies == []


def test_partial_stated_quantities_fall_back_to_even_bom_split_but_keep_station_display_value():
    allocations, stated_quantities, discrepancies = _allocations(
        _bom_rows(10),
        _routing_steps(("A10-1", 2), ("A17", None)),
    )

    assert allocations == [{PART_CODE: 5}, {PART_CODE: 5}]
    assert stated_quantities == [{PART_CODE: 2}, {}]
    assert [(item.bom_qty, item.allocated_qty) for item in discrepancies] == [(10, 2)]


def test_bom_item_without_any_station_reference_still_raises():
    with pytest.raises(BomConservationError, match="is not allocated to any operation"):
        compile_graph(
            {
                "product_code": "SYN",
                "bom_version": "V1",
                "bom_rows": _bom_rows(19),
                "routing_steps": [
                    {
                        "op_code": "A01",
                        "op_name": "未引用物料",
                        "materials": [],
                        "steps": ["装配"],
                    }
                ],
            }
        )


def test_export_material_rows_prefer_station_quantity_and_fall_back_to_bom():
    rows = _material_rows(
        [
            {"part_code": "P1", "bom_name": "螺钉", "bom_qty": 9.5, "station_qty": 2},
            {"part_code": "P2", "bom_name": "垫片", "bom_qty": 3.25, "station_qty": None},
        ]
    )

    assert [row["qty"] for row in rows] == [2, 3.25]
