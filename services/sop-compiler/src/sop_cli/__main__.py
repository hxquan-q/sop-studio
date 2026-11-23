"""python -m sop_cli <bom|routing-text|compile|export> ...; results go to --out files, not stdout."""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys


def _write_json(path: str, data: object) -> None:
    Path(path).write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="sop_cli")
    sub = parser.add_subparsers(dest="command", required=True)

    p_bom = sub.add_parser("bom", help="parse a production BOM .xls into rows JSON")
    p_bom.add_argument("--xls", required=True)
    p_bom.add_argument("--out", required=True)

    p_text = sub.add_parser("routing-text", help="flatten a routing file into tab-separated text")
    p_text.add_argument("--file", required=True)
    p_text.add_argument("--out", required=True)

    p_compile = sub.add_parser("compile", help="reconcile BOM + routing into OperationSlices JSON")
    p_compile.add_argument("--input", required=True)
    p_compile.add_argument("--out", required=True)

    p_export = sub.add_parser("export", help="render a released job into an SOP workbook")
    p_export.add_argument("--input", required=True)
    p_export.add_argument("--template", required=True)
    p_export.add_argument("--out", required=True)

    args = parser.parse_args(argv)

    if args.command == "bom":
        from product_graph.reconciler import _load_xls_bom_rows

        _write_json(args.out, _load_xls_bom_rows(Path(args.xls)))
    elif args.command == "routing-text":
        from .routing_text import routing_file_to_text

        Path(args.out).write_text(routing_file_to_text(Path(args.file)), encoding="utf-8")
    elif args.command == "compile":
        from product_graph.reconciler import BomConservationError
        from .compile_cmd import compile_request

        request = json.loads(Path(args.input).read_text(encoding="utf-8"))
        try:
            _write_json(args.out, compile_request(request))
        except BomConservationError as exc:
            print(json.dumps({"error": "BOM_CONSERVATION", "message": str(exc)}, ensure_ascii=False), file=sys.stderr)
            return 3
    else:
        from .export_cmd import export_job

        request = json.loads(Path(args.input).read_text(encoding="utf-8"))
        export_job(request, Path(args.template), Path(args.out))
    return 0


if __name__ == "__main__":
    sys.exit(main())
