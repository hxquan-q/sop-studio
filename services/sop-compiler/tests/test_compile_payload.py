import json
from pathlib import Path
import subprocess
import sys

from sop_cli.compile_cmd import compile_payload


def _minimal_compile_request() -> dict[str, object]:
    return {
        "product_code": "SYN",
        "bom_version": "V1",
        "bom_rows": [{"part_code": "P1", "bom_name": "零件", "qty": 1, "unit": "PCS"}],
        "routing_steps": [
            {
                "op_code": "A01",
                "op_name": "装配",
                "is_key": False,
                "materials": [{"code": "P1", "qty": 1}],
                "steps": ["装配"],
            }
        ],
    }


def test_compile_payload_exposes_graph_and_exact_body_fingerprints(tmp_path: Path):
    eval_path = tmp_path / "eval.json"
    eval_path.write_text(
        json.dumps(
            {
                "bodies": [
                    {
                        "name": "SYN1001",
                        "volume_mm3": 1250.5,
                        "area_mm2": 820.25,
                        "bbox": {"min": [0, 0, 0], "max": [10, 20, 30]},
                    }
                ]
            }
        ),
        encoding="utf-8",
    )
    payload = compile_payload(
        {
            "product_code": "SYN-001",
            "bom_version": "V1",
            "ecn_code": "ECN-T",
            "step_eval_path": str(eval_path),
            "bom_rows": [{"part_code": "SYN1001", "bom_name": "合成腔体", "qty": 2, "unit": "PCS"}],
            "routing_steps": [
                {
                    "op_code": "A01",
                    "op_name": "装配",
                    "is_key": True,
                    "materials": [{"code": "SYN1001", "qty": 1}],
                    "steps": ["装入腔体"],
                },
                {
                    "op_code": "A02",
                    "op_name": "检验",
                    "is_key": False,
                    "materials": [{"code": "SYN1001", "qty": 1}],
                    "steps": ["检验腔体"],
                },
            ],
        }
    )

    assert payload["graph"]["product_code"] == "SYN-001"
    assert payload["graph"]["ecn_code"] == "ECN-T"
    assert len(payload["operations"]) == 2
    assert [op["op_code"] for op in payload["operations"]] == ["A01", "A02"]
    assert payload["body_fingerprints"]["SYN1001"]["volume_mm3"] == 1250.5
    assert payload["body_fingerprints"]["SYN1001"]["bbox_max"] == [10.0, 20.0, 30.0]


def test_sop_cli_compile_graph_out_and_ecn_diff_roundtrip(tmp_path: Path):
    compile_req = tmp_path / "compile.json"
    compile_req.write_text(json.dumps(_minimal_compile_request()), encoding="utf-8")
    ops_out = tmp_path / "ops.json"
    graph_out = tmp_path / "graph.json"
    subprocess.run(
        [sys.executable, "-m", "sop_cli", "compile", "--input", str(compile_req), "--out", str(ops_out), "--graph-out", str(graph_out)],
        check=True,
    )
    graph_payload = json.loads(graph_out.read_text(encoding="utf-8"))
    assert len(json.loads(ops_out.read_text(encoding="utf-8"))) == 1

    ecn_req = tmp_path / "ecn.json"
    ecn_req.write_text(
        json.dumps(
            {
                "baseline_graph": graph_payload["graph"],
                "revised_graph": graph_payload["graph"],
                "baseline_fingerprints": graph_payload["body_fingerprints"],
                "revised_fingerprints": graph_payload["body_fingerprints"],
                "signed_operations": {"A01": "张工"},
            }
        ),
        encoding="utf-8",
    )
    report_out = tmp_path / "report.json"
    subprocess.run(
        [sys.executable, "-m", "sop_cli", "ecn-diff", "--input", str(ecn_req), "--out", str(report_out)],
        check=True,
    )
    report = json.loads(report_out.read_text(encoding="utf-8"))
    assert report["preserved_op_codes"] == ["A01"]
    assert report["stale_op_codes"] == []
    assert report["unaffected_cache_hit_rate"] == 1.0
