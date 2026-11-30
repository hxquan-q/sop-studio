#!/usr/bin/env python3
"""Deterministic Harness Linter enforcing CONSTRAINTS.md ratchets."""
from __future__ import annotations

import ast
import json
import os
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parent.parent
SKIP_DIRS = {
    ".git",
    "node_modules",
    "target",
    ".venv",
    "dist",
    "vendor",
    "__pycache__",
    ".pytest_cache",
}
errors: list[str] = []


def iter_repo_files(suffix_or_name: str):
    """Yield repo files excluding third-party / build directories."""
    for dirpath, dirnames, filenames in os.walk(ROOT):
        dirnames[:] = [d for d in dirnames if d not in SKIP_DIRS]
        for fname in filenames:
            if fname == suffix_or_name or fname.endswith(suffix_or_name):
                yield Path(dirpath) / fname


# R1: AGENTS.md < 5000 chars
agents_md = ROOT / "AGENTS.md"
if not agents_md.exists():
    errors.append("Missing AGENTS.md")
else:
    txt = agents_md.read_text(encoding="utf-8")
    if len(txt) >= 5000:
        errors.append(f"R1_ROUTER_BUDGET violated: AGENTS.md has {len(txt)} chars (must be < 5000)")
    for rel in re.findall(r"`((?:specs|skills|scripts)/[^`]+)`", txt):
        if "*" not in rel and not (ROOT / rel).exists():
            errors.append(f"Broken path in AGENTS.md: {rel}")

# R2: Every SKILL.md <= 100 lines and has valid YAML frontmatter with name & description
skill_files = sorted((ROOT / "skills").glob("*/SKILL.md"))
if len(skill_files) < 5:
    errors.append(f"Expected at least 5 SKILL.md files, found {len(skill_files)}")
for sf in skill_files:
    lines = sf.read_text(encoding="utf-8").splitlines()
    if len(lines) > 100:
        errors.append(f"R2_SKILL_BUDGET violated: {sf.relative_to(ROOT)} has {len(lines)} lines (> 100)")
    raw = "\n".join(lines)
    if not raw.startswith("---\n") or "\nname:" not in raw or "\ndescription:" not in raw:
        errors.append(f"Invalid SKILL.md frontmatter in {sf.relative_to(ROOT)}")

# R4: Static AST check forbidding openpyxl .save() on SOP template workbooks
for py_file in iter_repo_files(".py"):
    if py_file.resolve() == Path(__file__).resolve():
        continue
    src = py_file.read_text(encoding="utf-8")
    try:
        tree = ast.parse(src, filename=str(py_file))
    except SyntaxError as exc:
        errors.append(f"SyntaxError in {py_file.relative_to(ROOT)}: {exc}")
        continue
    uses_openpyxl = False
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            if any(alias.name == "openpyxl" or alias.name.startswith("openpyxl.") for alias in node.names):
                uses_openpyxl = True
        elif isinstance(node, ast.ImportFrom):
            if node.module and (node.module == "openpyxl" or node.module.startswith("openpyxl.")):
                uses_openpyxl = True
    if uses_openpyxl:
        for node in ast.walk(tree):
            if isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute) and node.func.attr == "save":
                errors.append(
                    f"R4_NO_OPENPYXL_SAVE violated in {py_file.relative_to(ROOT)}:{node.lineno} "
                    "(never save SOP templates with openpyxl; use xltpl + zipfile/lxml)"
                )

# R5: Forbid deprecated @mariozechner/pi-coding-agent across all package.json files
for pkg in iter_repo_files("package.json"):
    content = pkg.read_text(encoding="utf-8")
    try:
        pkg_json = json.loads(content)
    except json.JSONDecodeError as exc:
        errors.append(f"Invalid JSON in {pkg.relative_to(ROOT)}: {exc}")
        continue
    for section in ("dependencies", "devDependencies", "peerDependencies", "optionalDependencies"):
        deps = pkg_json.get(section) or {}
        if "@mariozechner/pi-coding-agent" in deps:
            errors.append(f"R5_PI_PACKAGE_LOCK violated in {pkg.relative_to(ROOT)}")

# Validate feature_list.json
fl = ROOT / "feature_list.json"
if not fl.exists():
    errors.append("Missing feature_list.json")
else:
    data = json.loads(fl.read_text(encoding="utf-8"))
    ids = [m["id"] for m in data.get("milestones", [])]
    if ids != ["M0", "M1", "M2", "M3", "M4", "M5", "M6", "M7", "M8", "M9"]:
        errors.append(f"Unexpected milestone IDs: {ids}")
    for m in data["milestones"]:
        if not (ROOT / m["spec"]).exists():
            errors.append(f"Milestone {m['id']} references missing spec {m['spec']}")
        if "skill" in m and not (ROOT / m["skill"]).exists():
            errors.append(f"Milestone {m['id']} references missing skill {m['skill']}")

if errors:
    print("HARNESS CHECK FAILED:", file=sys.stderr)
    for e in errors:
        print(f"  - {e}", file=sys.stderr)
    sys.exit(1)

print(
    f"ALL HARNESS CHECKS PASSED: AGENTS.md={len(agents_md.read_text(encoding='utf-8'))} chars, "
    f"{len(skill_files)} skills verified, {len(ids)} milestones wired."
)
