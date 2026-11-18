from __future__ import annotations

from ecn_diff.diff_engine import (
    BodyFingerprint,
    compute_ecn_incremental_diff,
)
from product_graph.models import OperationSlice, PartNode, ProductGraph


def test_ecn_diff_marks_only_affected_slices_stale_and_keeps_100pct_unaffected_cache():
    p_housing = PartNode(
        part_code="ZX110934002170",
        bom_name="开模腔体",
        step_product_name="SGR80355958",
        material_tier="exact",
        bom_qty=1,
        unit="PCS",
        occurrences=["Body_Housing"],
    )
    p_cover = PartNode(
        part_code="ZX210206000139",
        bom_name="盖板一",
        step_product_name="SGR80409779",
        material_tier="exact",
        bom_qty=1,
        unit="PCS",
        occurrences=["Body_Cover"],
    )
    p_resonator = PartNode(
        part_code="ZX110903005500",
        bom_name="机加谐振柱",
        step_product_name="SGR80391252",
        material_tier="exact",
        bom_qty=4,
        unit="PCS",
        occurrences=["Body_Res1", "Body_Res2"],
    )

    op_p01 = OperationSlice(
        op_code="P01",
        sheet_name="P01 预制盖板",
        is_critical_star=False,
        channel="cad_3d",
        active_parts=[p_cover],
    )
    op_a01 = OperationSlice(
        op_code="A01",
        sheet_name="A01 腔体底座装配",
        is_critical_star=False,
        channel="cad_3d",
        active_parts=[p_housing],
    )
    op_a07 = OperationSlice(
        op_code="A07★",
        sheet_name="A07★ 锁紧谐振柱",
        is_critical_star=True,
        channel="cad_3d",
        active_parts=[p_resonator],
    )

    base_graph = ProductGraph(
        product_code="ZX-1149KM",
        bom_version="V1.00",
        parts=[p_housing, p_cover, p_resonator],
        operations=[op_p01, op_a01, op_a07],
    )
    rev_graph = base_graph.model_copy(deep=True)
    rev_graph.bom_version = "V1.01"
    rev_graph.ecn_code = "N01180"

    base_fp = {
        "Body_Housing": BodyFingerprint(
            body_name="Body_Housing",
            volume_mm3=125000.0,
            area_mm2=98000.0,
            bbox_min=[-180.0, -280.0, 0.0],
            bbox_max=[180.0, 250.0, 48.5],
        ),
        "Body_Cover": BodyFingerprint(
            body_name="Body_Cover",
            volume_mm3=18000.0,
            area_mm2=42000.0,
            bbox_min=[-170.0, -270.0, 48.5],
            bbox_max=[170.0, 240.0, 50.5],
        ),
        "Body_Res1": BodyFingerprint(
            body_name="Body_Res1",
            volume_mm3=2400.0,
            area_mm2=1500.0,
            bbox_min=[10.0, 10.0, 5.0],
            bbox_max=[30.0, 30.0, 40.0],
        ),
    }

    # N01180 ECN: chamfer added ONLY on Body_Res1 (volume changed by > 1e-4); Housing & Cover untouched!
    rev_fp = {
        "Body_Housing": base_fp["Body_Housing"].model_copy(deep=True),
        "Body_Cover": base_fp["Body_Cover"].model_copy(deep=True),
        "Body_Res1": BodyFingerprint(
            body_name="Body_Res1",
            volume_mm3=2365.0,  # > 1e-4 relative delta
            area_mm2=1512.0,
            bbox_min=[10.0, 10.0, 5.0],
            bbox_max=[30.0, 30.0, 40.0],
        ),
    }

    signed_ops = {"P01": "张建华", "A01": "张建华", "A07★": "张建华"}
    report = compute_ecn_incremental_diff(
        baseline_graph=base_graph,
        revised_graph=rev_graph,
        baseline_fingerprints=base_fp,
        revised_fingerprints=rev_fp,
        signed_operations=signed_ops,
    )

    assert report.changed_part_codes == ["ZX110903005500"]
    assert report.stale_op_codes == ["A07★"]
    assert set(report.preserved_op_codes) == {"P01", "A01"}
    assert report.unaffected_cache_hit_rate == 1.0
    assert report.preserved_signoffs == {"P01": "张建华", "A01": "张建华"}
    assert "A07★" not in report.preserved_signoffs
    assert "N01180" in report.revision_summary_line
