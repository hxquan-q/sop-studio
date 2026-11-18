#!/usr/bin/env python3
"""Verifies R7_ZERO_CROSSING and zero lost DrawingML template shapes on compiled .xlsx SOP files."""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "services" / "sop-compiler" / "src"))

from ooxml_compiler.ooxml_injector import verify_workbook_ooxml_integrity  # noqa: E402


def main() -> int:
    parser = argparse.ArgumentParser(description="Verify OOXML DrawingML preservation and 0 leader crossings")
    parser.add_argument("output_xlsx", nargs="?", help="Compiled .xlsx path (optional; runs self-check if omitted)")
    parser.add_argument("--baseline", help="Baseline template .xlsx path", default=None)
    args = parser.parse_args()

    if not args.output_xlsx:
        # Self-check mode using a synthetic workbook test
        import subprocess

        proc = subprocess.run(
            ["uv", "run", "--project", "services/sop-compiler", "pytest", "-k", "ooxml"],
            cwd=ROOT,
            check=False,
        )
        return proc.returncode

    report = verify_workbook_ooxml_integrity(
        output_xlsx=args.output_xlsx,
        baseline_xlsx=args.baseline,
    )
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
