"""Builds services/sop-compiler/templates/sop_station.xlsx from a released SOP workbook.

Keeps only the A02 station sheet of the V1.01 作业指导书, drops its drawing (photos and tick
shapes are per-station content) and rewrites the variable cells as xltpl Jinja tags. Pure
zipfile + lxml, so the source workbook's styles, merges and page setup survive byte-for-byte.

Usage: python scripts/build_sop_template.py <V1.01 作业指导书.xlsx> [out.xlsx]
"""
from __future__ import annotations

import posixpath
import re
import sys
import zipfile
from pathlib import Path

from lxml import etree

M = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PR = "http://schemas.openxmlformats.org/package/2006/relationships"
CT = "http://schemas.openxmlformats.org/package/2006/content-types"
SOURCE_SHEET = "A02"
TEMPLATE_SHEET = "SOP"
STEP_ROWS = range(11, 33)

MATERIAL_SLOTS = [(4 + i, "P", "Q", "S", "W") for i in range(5)] + [
    (4 + i, "X", "Y", "AA", "AD") for i in range(5)
]
TOOL_SLOTS = [(40 - i, seq, name, qty) for seq, name, qty in (("P", "Q", "T"), ("U", "V", "Y"), ("Z", "AA", "AD")) for i in range(4)]


def col_index(col: str) -> int:
    n = 0
    for ch in col:
        n = n * 26 + ord(ch) - 64
    return n


def split_ref(ref: str) -> tuple[str, int]:
    m = re.fullmatch(r"([A-Z]+)(\d+)", ref)
    assert m, ref
    return m.group(1), int(m.group(2))


def template_cells() -> dict[str, str]:
    cells = {
        "D4": "{{ product }}",
        "D6": "{{ op_name }}",
        "I6": "{{ op_code }}",
        "J6": "{{ hsf_yes }}",
        "K6": "{{ hsf_no }}",
        "L6": "{{ esd_yes }}",
        "M6": "{{ esd_no }}",
        "N6": "{{ key_yes }}",
        "O6": "{{ key_no }}",
        "A9": "工序标准：{{ std }}",
        "M38": "{{ params }}",
        "P44": "{{ doc_no }}",
        "S44": "{{ author }}",
        "V44": "{{ reviewer }}",
        "Y44": "{{ checker }}",
        "AB44": "{{ approver }}",
        "A45": "{{ version }}",
        "C45": "{{ change_note }}",
        "M45": "{{ change_date }}",
        "A43": "",
        "C43": "",
        "M43": "",
        "A44": "",
        "C44": "",
        "M44": "",
    }
    for i, (row, seq, code, name, qty) in enumerate(MATERIAL_SLOTS):
        cells[f"{seq}{row}"] = f"{{{{ mats[{i}].seq }}}}"
        cells[f"{code}{row}"] = f"{{{{ mats[{i}].code }}}}"
        cells[f"{name}{row}"] = f"{{{{ mats[{i}].name }}}}"
        cells[f"{qty}{row}"] = f"{{{{ mats[{i}].qty }}}}"
    for i, (row, seq, name, qty) in enumerate(TOOL_SLOTS):
        cells[f"{seq}{row}"] = f"{{{{ tools[{i}].seq }}}}"
        cells[f"{name}{row}"] = f"{{{{ tools[{i}].name }}}}"
        cells[f"{qty}{row}"] = f"{{{{ tools[{i}].qty }}}}"
    for i, row in enumerate(STEP_ROWS):
        cells[f"A{row}"] = f"{{{{ steps[{i}].no }}}}"
        cells[f"B{row}"] = f"{{{{ steps[{i}].text }}}}"
    for i, row in enumerate(range(34, 37)):
        cells[f"A{row}"] = f"{{{{ mutual_checks[{i}] }}}}"
        cells[f"I{row}"] = f"{{{{ self_checks[{i}] }}}}"
    for i, row in enumerate(range(38, 42)):
        cells[f"A{row}"] = f"{{{{ notes[{i}] }}}}"
    return cells


def rewrite_sheet(sheet_xml: bytes) -> bytes:
    root = etree.fromstring(sheet_xml)
    q = lambda tag: f"{{{M}}}{tag}"
    sheet_data = root.find(q("sheetData"))
    rows = {int(r.get("r")): r for r in sheet_data.findall(q("row"))}
    a_style = rows[11].find(f"{q('c')}[@r='A11']").get("s")
    b_style = rows[11].find(f"{q('c')}[@r='B11']").get("s")

    for row_no in STEP_ROWS:
        for cell in rows[row_no].findall(q("c")):
            col, _ = split_ref(cell.get("r"))
            if col_index(col) <= col_index("O"):
                for child in list(cell):
                    cell.remove(child)
                cell.attrib.pop("t", None)
                if col == "A":
                    cell.set("s", a_style)
                elif col == "B":
                    cell.set("s", b_style)

    for ref, text in template_cells().items():
        col, row_no = split_ref(ref)
        row = rows[row_no]
        cell = row.find(f"{q('c')}[@r='{ref}']")
        if cell is None:
            cell = etree.Element(q("c"), r=ref)
            after = [c for c in row.findall(q("c")) if col_index(split_ref(c.get("r"))[0]) < col_index(col)]
            if after:
                after[-1].addnext(cell)
            else:
                row.insert(0, cell)
            if col in ("A", "B") and row_no in STEP_ROWS:
                cell.set("s", a_style if col == "A" else b_style)
        for child in list(cell):
            cell.remove(child)
        cell.attrib.pop("t", None)
        if text:
            cell.set("t", "inlineStr")
            is_el = etree.SubElement(cell, q("is"))
            etree.SubElement(is_el, q("t")).text = text

    merges = root.find(q("mergeCells"))
    for merge in list(merges):
        start, end = merge.get("ref").split(":")
        (c0, r0), (c1, r1) = split_ref(start), split_ref(end)
        if r1 >= STEP_ROWS.start and r0 < STEP_ROWS.stop and col_index(c0) <= col_index("O"):
            merges.remove(merge)
    for row_no in STEP_ROWS:
        etree.SubElement(merges, q("mergeCell"), ref=f"B{row_no}:O{row_no}")
    merges.set("count", str(len(merges)))

    for tag in ("drawing", "legacyDrawing"):
        el = root.find(q(tag))
        if el is not None:
            root.remove(el)
    page_setup = root.find(q("pageSetup"))
    page_setup.attrib.pop(f"{{{R}}}id", None)
    for view in root.iter(q("sheetView")):
        view.attrib.pop("tabSelected", None)
        view.set("tabSelected", "1")
    return etree.tostring(root, xml_declaration=True, encoding="UTF-8", standalone=True)


def build(source: Path, out: Path) -> None:
    with zipfile.ZipFile(source) as zin:
        wb = etree.fromstring(zin.read("xl/workbook.xml"))
        wb_rels = etree.fromstring(zin.read("xl/_rels/workbook.xml.rels"))
        rel_target = {r.get("Id"): r.get("Target") for r in wb_rels}
        rel_type = {r.get("Target"): r.get("Type") for r in wb_rels}
        sheets = wb.find(f"{{{M}}}sheets")
        src_sheet = next(s for s in sheets if s.get("name") == SOURCE_SHEET)
        sheet_part = posixpath.join("xl", rel_target[src_sheet.get(f"{{{R}}}id")])

        for child in list(wb):
            if child.tag not in {f"{{{M}}}{t}" for t in ("fileVersion", "workbookPr", "bookViews", "sheets", "definedNames", "calcPr")}:
                wb.remove(child)
        for view in wb.find(f"{{{M}}}bookViews"):
            view.attrib.pop("activeTab", None)
            view.attrib.pop("firstSheet", None)
        for s in list(sheets):
            sheets.remove(s)
        etree.SubElement(sheets, f"{{{M}}}sheet", name=TEMPLATE_SHEET, sheetId="1", attrib={f"{{{R}}}id": "rId1"})
        names = wb.find(f"{{{M}}}definedNames")
        for dn in list(names):
            names.remove(dn)
        etree.SubElement(names, f"{{{M}}}definedName", name="_xlnm.Print_Area", localSheetId="0").text = f"{TEMPLATE_SHEET}!$A$1:$AD$47"

        keep_types = {"styles": None, "sharedStrings": None, "theme": None}
        for target, typ in rel_type.items():
            kind = typ.rsplit("/", 1)[1]
            if kind in keep_types:
                keep_types[kind] = target
        new_rels = etree.Element(f"{{{PR}}}Relationships", nsmap={None: PR})
        etree.SubElement(new_rels, f"{{{PR}}}Relationship", Id="rId1", Type=f"{R}/worksheet", Target="worksheets/sheet1.xml")
        for i, (kind, target) in enumerate(keep_types.items(), start=2):
            etree.SubElement(new_rels, f"{{{PR}}}Relationship", Id=f"rId{i}", Type=f"{R}/{kind}", Target=target)

        root_rels = etree.Element(f"{{{PR}}}Relationships", nsmap={None: PR})
        etree.SubElement(root_rels, f"{{{PR}}}Relationship", Id="rId1", Type=f"{R}/officeDocument", Target="xl/workbook.xml")
        etree.SubElement(
            root_rels, f"{{{PR}}}Relationship", Id="rId2",
            Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties",
            Target="docProps/core.xml",
        )

        sheet_ct = "application/vnd.openxmlformats-officedocument.spreadsheetml"
        types = etree.Element(f"{{{CT}}}Types", nsmap={None: CT})
        etree.SubElement(types, f"{{{CT}}}Default", Extension="rels", ContentType="application/vnd.openxmlformats-package.relationships+xml")
        etree.SubElement(types, f"{{{CT}}}Default", Extension="xml", ContentType="application/xml")
        overrides = {
            "/xl/workbook.xml": f"{sheet_ct}.sheet.main+xml",
            "/xl/worksheets/sheet1.xml": f"{sheet_ct}.worksheet+xml",
            "/xl/" + keep_types["styles"]: f"{sheet_ct}.styles+xml",
            "/xl/" + keep_types["sharedStrings"]: f"{sheet_ct}.sharedStrings+xml",
            "/xl/" + keep_types["theme"]: "application/vnd.openxmlformats-officedocument.theme+xml",
            "/docProps/core.xml": "application/vnd.openxmlformats-package.core-properties+xml",
        }
        for part, ctype in overrides.items():
            etree.SubElement(types, f"{{{CT}}}Override", PartName=part, ContentType=ctype)

        dump = lambda el: etree.tostring(el, xml_declaration=True, encoding="UTF-8", standalone=True)
        parts = {
            "[Content_Types].xml": dump(types),
            "_rels/.rels": dump(root_rels),
            "docProps/core.xml": zin.read("docProps/core.xml"),
            "xl/workbook.xml": dump(wb),
            "xl/_rels/workbook.xml.rels": dump(new_rels),
            "xl/worksheets/sheet1.xml": rewrite_sheet(zin.read(sheet_part)),
        }
        for target in keep_types.values():
            parts["xl/" + target] = zin.read("xl/" + target)

    out.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(out, "w", compression=zipfile.ZIP_DEFLATED) as zout:
        for name, data in parts.items():
            zout.writestr(name, data)


if __name__ == "__main__":
    repo = Path(__file__).resolve().parent.parent
    default_out = repo / "services" / "sop-compiler" / "templates" / "sop_station.xlsx"
    build(Path(sys.argv[1]), Path(sys.argv[2]) if len(sys.argv) > 2 else default_out)
    print("template written")
