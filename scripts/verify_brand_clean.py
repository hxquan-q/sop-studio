#!/usr/bin/env python3
"""Verifies R3_CLEAN_LICENSE: zero LICENSE-BRAND crates in sop-viewport-web and zero GPL/LGPL/AGPL anywhere."""
from __future__ import annotations

import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent

FORBIDDEN_BRAND_CRATES = {
    "solidcraft-ui-kit",
    "solidcraft-look",
    "solidcraft-theme",
    "solidcraft-ui-egui",
    "solidcraft-viewport-egui",
}
FORBIDDEN_LICENSE_TOKENS = ("GPL", "LGPL", "AGPL")


def main() -> int:
    errors: list[str] = []

    # 1. Inspect cargo tree for sop-viewport-web (both host and wasm32-unknown-unknown)
    for extra_args in ([], ["--target", "wasm32-unknown-unknown"]):
        cmd = ["cargo", "tree", "-p", "sop-viewport-web", "--prefix", "none", *extra_args]
        proc = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, check=False)
        if proc.returncode != 0:
            errors.append(f"{' '.join(cmd)} failed:\n{proc.stderr}")
            continue
        for line in proc.stdout.splitlines():
            parts = line.strip().split()
            if not parts:
                continue
            crate_name = parts[0]
            if crate_name in FORBIDDEN_BRAND_CRATES:
                errors.append(
                    f"R3_CLEAN_LICENSE violated: forbidden brand crate '{crate_name}' found in {' '.join(cmd)}"
                )

    # 2. Inspect cargo metadata licenses across entire workspace dependency graph
    meta_proc = subprocess.run(
        ["cargo", "metadata", "--format-version", "1"],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=False,
    )
    if meta_proc.returncode != 0:
        errors.append(f"cargo metadata failed:\n{meta_proc.stderr}")
    else:
        meta = json.loads(meta_proc.stdout)
        for pkg in meta.get("packages", []):
            lic = (pkg.get("license") or "").upper()
            # Note: dual-licensed crates like "MIT OR Apache-2.0" or "MPL-2.0 OR MIT" are permissive;
            # reject pure copyleft where every alternative contains GPL/LGPL/AGPL.
            if any(tok in lic for tok in FORBIDDEN_LICENSE_TOKENS):
                alternatives = [alt.strip() for alt in lic.replace("(", "").replace(")", "").split(" OR ")]
                if all(any(tok in alt for tok in FORBIDDEN_LICENSE_TOKENS) for alt in alternatives):
                    errors.append(
                        f"R3_CLEAN_LICENSE violated: package {pkg['name']}@{pkg['version']} has copyleft license '{pkg.get('license')}'"
                    )

    if errors:
        print("BRAND & LICENSE VERIFICATION FAILED:", file=sys.stderr)
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    print("BRAND & LICENSE CLEAN: zero LICENSE-BRAND crates in sop-viewport-web and zero GPL/LGPL/AGPL dependencies.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
