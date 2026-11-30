"""xltpl cell renderer + ZIP-level editable DrawingML (<xdr:grpSp>) OOXML injector.
Strictly obeys R4_NO_OPENPYXL_SAVE: never invokes openpyxl Workbook.save() on SOP templates.
"""
from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path
import posixpath
import shutil
from typing import Any
import zipfile
from lxml import etree

from .callout_solver import PlacedCallout, compute_callout_adj, segments_intersect

EMU_PER_PX = 9525  # 1 px @ 96 DPI = 9,525 EMU
ELLIPSE_STROKE_EMU = 28575  # 2.25 pt = 28,575 EMU
CALLOUT_STROKE_EMU = 15875  # 1.25 pt = 15,875 EMU

NS = {
    "main": "http://schemas.openxmlformats.org/spreadsheetml/2006/main",
    "r": "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "pr": "http://schemas.openxmlformats.org/package/2006/relationships",
    "xdr": "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing",
    "a": "http://schemas.openxmlformats.org/drawingml/2006/main",
}
CT_NS = "http://schemas.openxmlformats.org/package/2006/content-types"
REL_DRAWING = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing"
REL_IMAGE = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image"
DRAWING_CONTENT_TYPE = "application/vnd.openxmlformats-officedocument.drawing+xml"
SHEET_TAGS_AFTER_DRAWING = (
    "legacyDrawing",
    "legacyDrawingHF",
    "drawingHF",
    "picture",
    "oleObjects",
    "controls",
    "webPublishItems",
    "tableParts",
    "extLst",
)


@dataclass(frozen=True)
class CalloutGroup:
    sheet_name: str
    composite_png_path: str | Path
    canvas_size_px: tuple[int, int]
    callouts: list[PlacedCallout]
    anchor_col_row: tuple[int, int] = (15, 18)
    anchor_span: tuple[int, int] = (13, 20)


def render_template_with_xltpl_and_inject(
    template_xlsx: str | Path,
    output_xlsx: str | Path,
    xltpl_payloads: list[dict[str, Any]] | None,
    groups: list[CalloutGroup],
) -> Path:
    """Stage 1: fill Jinja template cells via xltpl (if payloads provided); Stage 2-3: ZIP DrawingML inject."""
    stage1_path = Path(output_xlsx).with_suffix(".stage1.xlsx")
    if xltpl_payloads:
        from xltpl.writerx import BookWriter

        writer = BookWriter(str(template_xlsx))
        writer.render_book(xltpl_payloads)
        writer.save(str(stage1_path))
    else:
        shutil.copy2(template_xlsx, stage1_path)

    try:
        inject_editable_callout_groups(stage1_path, output_xlsx, groups)
    finally:
        stage1_path.unlink(missing_ok=True)
    return Path(output_xlsx)


def _resolve_rel_target(base_part: str, target: str) -> str:
    if target.startswith("/"):
        return target.lstrip("/")
    base_dir = posixpath.dirname(base_part)
    return posixpath.normpath(posixpath.join(base_dir, target))


def _rels_part_of(part: str) -> str:
    return posixpath.join(posixpath.dirname(part), "_rels", f"{posixpath.basename(part)}.rels")


def _find_sheet_part(wb_xml: etree._Element, wb_rels: etree._Element, sheet_name: str) -> str:
    rel_map = {
        rel.attrib["Id"]: rel.attrib["Target"]
        for rel in wb_rels.findall("pr:Relationship", namespaces=NS)
    }
    for sh in wb_xml.findall(".//main:sheet", namespaces=NS):
        name = sh.attrib.get("name", "")
        if name == sheet_name or name.rstrip("★*") == sheet_name.rstrip("★*"):
            rid = sh.attrib.get(f"{{{NS['r']}}}id")
            if rid and rid in rel_map:
                return _resolve_rel_target("xl/workbook.xml", rel_map[rid])
    raise KeyError(f"Worksheet '{sheet_name}' not found in xl/workbook.xml")


def _next_rid(rels_root: etree._Element) -> str:
    used = set()
    for rel in rels_root.findall("pr:Relationship", namespaces=NS):
        rid = rel.attrib.get("Id", "")
        if rid.startswith("rId") and rid[3:].isdigit():
            used.add(int(rid[3:]))
    nxt = (max(used) + 1) if used else 1
    return f"rId{nxt}"


def _build_grp_sp_anchor(
    embed_rid: str,
    canvas_size_px: tuple[int, int],
    callouts: list[PlacedCallout],
    anchor_col_row: tuple[int, int],
    anchor_span: tuple[int, int],
    base_shape_id: int,
) -> etree._Element:
    w_px, h_px = canvas_size_px
    w_emu = int(round(w_px * EMU_PER_PX))
    h_emu = int(round(h_px * EMU_PER_PX))
    col0, row0 = anchor_col_row
    col1 = col0 + anchor_span[0]
    row1 = row0 + anchor_span[1]

    xdr = NS["xdr"]
    a = NS["a"]
    r = NS["r"]

    anchor = etree.Element(f"{{{xdr}}}twoCellAnchor", editAs="oneCell")
    fr = etree.SubElement(anchor, f"{{{xdr}}}from")
    for tag, val in (("col", col0), ("colOff", 0), ("row", row0), ("rowOff", 0)):
        el = etree.SubElement(fr, f"{{{xdr}}}{tag}")
        el.text = str(val)

    to = etree.SubElement(anchor, f"{{{xdr}}}to")
    for tag, val in (("col", col1), ("colOff", 0), ("row", row1), ("rowOff", 0)):
        el = etree.SubElement(to, f"{{{xdr}}}{tag}")
        el.text = str(val)

    grp = etree.SubElement(anchor, f"{{{xdr}}}grpSp")
    nv_grp = etree.SubElement(grp, f"{{{xdr}}}nvGrpSpPr")
    etree.SubElement(
        nv_grp,
        f"{{{xdr}}}cNvPr",
        id=str(base_shape_id),
        name=f"SOP_Step_Group_{base_shape_id}",
    )
    etree.SubElement(nv_grp, f"{{{xdr}}}cNvGrpSpPr")

    grp_pr = etree.SubElement(grp, f"{{{xdr}}}grpSpPr")
    xfrm = etree.SubElement(grp_pr, f"{{{a}}}xfrm")
    etree.SubElement(xfrm, f"{{{a}}}off", x="0", y="0")
    etree.SubElement(xfrm, f"{{{a}}}ext", cx=str(w_emu), cy=str(h_emu))
    etree.SubElement(xfrm, f"{{{a}}}chOff", x="0", y="0")
    etree.SubElement(xfrm, f"{{{a}}}chExt", cx=str(w_emu), cy=str(h_emu))

    next_id = base_shape_id + 1

    # Child 1: <xdr:pic> hosting 300 DPI composite backdrop
    pic = etree.SubElement(grp, f"{{{xdr}}}pic")
    nv_pic = etree.SubElement(pic, f"{{{xdr}}}nvPicPr")
    etree.SubElement(nv_pic, f"{{{xdr}}}cNvPr", id=str(next_id), name="SOP_Composite_300DPI")
    next_id += 1
    c_nv_pic = etree.SubElement(nv_pic, f"{{{xdr}}}cNvPicPr")
    etree.SubElement(c_nv_pic, f"{{{a}}}picLocks", noChangeAspect="1")

    blip_fill = etree.SubElement(pic, f"{{{xdr}}}blipFill")
    etree.SubElement(blip_fill, f"{{{a}}}blip", attrib={f"{{{r}}}embed": embed_rid})
    stretch = etree.SubElement(blip_fill, f"{{{a}}}stretch")
    etree.SubElement(stretch, f"{{{a}}}fillRect")

    sp_pr_pic = etree.SubElement(pic, f"{{{xdr}}}spPr")
    xfrm_pic = etree.SubElement(sp_pr_pic, f"{{{a}}}xfrm")
    etree.SubElement(xfrm_pic, f"{{{a}}}off", x="0", y="0")
    etree.SubElement(xfrm_pic, f"{{{a}}}ext", cx=str(w_emu), cy=str(h_emu))
    prst_pic = etree.SubElement(sp_pr_pic, f"{{{a}}}prstGeom", prst="rect")
    etree.SubElement(prst_pic, f"{{{a}}}avLst")

    # Children 2..M: hollow #E11D48 2.25pt <xdr:sp prst="ellipse"> rings
    for c in callouts:
        rings = [(f"SOP_Ring_{c.anchor_id}", c.ring_bbox_px)]
        rings.extend(
            (
                f"SOP_Member_Ring_{c.anchor_id}_{index + 1}",
                (x - 5.0, y - 5.0, x + 5.0, y + 5.0),
            )
            for index, (x, y) in enumerate(c.member_anchors_px)
        )
        for name, (rx1, ry1, rx2, ry2) in rings:
            rx_emu = int(round(rx1 * EMU_PER_PX))
            ry_emu = int(round(ry1 * EMU_PER_PX))
            rw_emu = max(int(round((rx2 - rx1) * EMU_PER_PX)), EMU_PER_PX * 8)
            rh_emu = max(int(round((ry2 - ry1) * EMU_PER_PX)), EMU_PER_PX * 8)

            sp = etree.SubElement(grp, f"{{{xdr}}}sp", macro="", textlink="")
            nv_sp = etree.SubElement(sp, f"{{{xdr}}}nvSpPr")
            etree.SubElement(nv_sp, f"{{{xdr}}}cNvPr", id=str(next_id), name=name)
            next_id += 1
            etree.SubElement(nv_sp, f"{{{xdr}}}cNvSpPr")

            sp_pr = etree.SubElement(sp, f"{{{xdr}}}spPr")
            s_xfrm = etree.SubElement(sp_pr, f"{{{a}}}xfrm")
            etree.SubElement(s_xfrm, f"{{{a}}}off", x=str(rx_emu), y=str(ry_emu))
            etree.SubElement(s_xfrm, f"{{{a}}}ext", cx=str(rw_emu), cy=str(rh_emu))
            prst = etree.SubElement(sp_pr, f"{{{a}}}prstGeom", prst="ellipse")
            etree.SubElement(prst, f"{{{a}}}avLst")
            etree.SubElement(sp_pr, f"{{{a}}}noFill")
            ln = etree.SubElement(sp_pr, f"{{{a}}}ln", w=str(ELLIPSE_STROKE_EMU))
            sfill = etree.SubElement(ln, f"{{{a}}}solidFill")
            etree.SubElement(sfill, f"{{{a}}}srgbClr", val="E11D48")

    # Children M+1..N: editable <xdr:sp prst="wedgeRoundRectCallout"> bubbles with exact adj1/adj2
    for c in callouts:
        bx1, by1, bx2, by2 = c.box_rect_px
        bx_emu = int(round(bx1 * EMU_PER_PX))
        by_emu = int(round(by1 * EMU_PER_PX))
        bw_emu = max(int(round((bx2 - bx1) * EMU_PER_PX)), EMU_PER_PX * 24)
        bh_emu = max(int(round((by2 - by1) * EMU_PER_PX)), EMU_PER_PX * 16)
        final_box = (
            bx_emu / EMU_PER_PX,
            by_emu / EMU_PER_PX,
            (bx_emu + bw_emu) / EMU_PER_PX,
            (by_emu + bh_emu) / EMU_PER_PX,
        )
        adj1, adj2 = compute_callout_adj(c.tip_px, final_box)

        sp = etree.SubElement(grp, f"{{{xdr}}}sp", macro="", textlink="")
        nv_sp = etree.SubElement(sp, f"{{{xdr}}}nvSpPr")
        etree.SubElement(
            nv_sp,
            f"{{{xdr}}}cNvPr",
            id=str(next_id),
            name=f"SOP_Callout_{c.anchor_id}",
        )
        next_id += 1
        etree.SubElement(nv_sp, f"{{{xdr}}}cNvSpPr")

        sp_pr = etree.SubElement(sp, f"{{{xdr}}}spPr")
        s_xfrm = etree.SubElement(sp_pr, f"{{{a}}}xfrm")
        etree.SubElement(s_xfrm, f"{{{a}}}off", x=str(bx_emu), y=str(by_emu))
        etree.SubElement(s_xfrm, f"{{{a}}}ext", cx=str(bw_emu), cy=str(bh_emu))

        prst = etree.SubElement(sp_pr, f"{{{a}}}prstGeom", prst="wedgeRoundRectCallout")
        av_lst = etree.SubElement(prst, f"{{{a}}}avLst")
        etree.SubElement(av_lst, f"{{{a}}}gd", name="adj1", fmla=f"val {adj1}")
        etree.SubElement(av_lst, f"{{{a}}}gd", name="adj2", fmla=f"val {adj2}")

        fill = etree.SubElement(sp_pr, f"{{{a}}}solidFill")
        etree.SubElement(fill, f"{{{a}}}srgbClr", val="FFFFFF")
        ln = etree.SubElement(sp_pr, f"{{{a}}}ln", w=str(CALLOUT_STROKE_EMU))
        lfill = etree.SubElement(ln, f"{{{a}}}solidFill")
        etree.SubElement(lfill, f"{{{a}}}srgbClr", val="E11D48")

        tx_body = etree.SubElement(sp, f"{{{xdr}}}txBody")
        etree.SubElement(
            tx_body,
            f"{{{a}}}bodyPr",
            vertOverflow="clip",
            horzOverflow="clip",
            wrap="square",
            anchor="ctr",
        )
        etree.SubElement(tx_body, f"{{{a}}}lstStyle")
        p_el = etree.SubElement(tx_body, f"{{{a}}}p")
        etree.SubElement(p_el, f"{{{a}}}pPr", algn="ctr")
        r_el = etree.SubElement(p_el, f"{{{a}}}r")
        r_pr = etree.SubElement(r_el, f"{{{a}}}rPr", lang="zh-CN", sz="900", b="1")
        t_fill = etree.SubElement(r_pr, f"{{{a}}}solidFill")
        etree.SubElement(t_fill, f"{{{a}}}srgbClr", val="0F172A")
        t_el = etree.SubElement(r_el, f"{{{a}}}t")
        t_el.text = c.label

    etree.SubElement(anchor, f"{{{xdr}}}clientData")
    return anchor


def inject_editable_callout_groups(
    source_xlsx: str | Path,
    output_xlsx: str | Path,
    groups: list[CalloutGroup],
) -> None:
    """Appends one editable <xdr:grpSp> per group via pure zipfile + lxml, creating drawing parts when absent."""
    out_path = Path(output_xlsx)
    with zipfile.ZipFile(Path(source_xlsx), "r") as zin:
        existing = set(zin.namelist())
        xml_parts: dict[str, etree._Element] = {}
        binary_parts: dict[str, bytes] = {}

        def load(part: str) -> etree._Element:
            if part not in xml_parts:
                xml_parts[part] = etree.fromstring(zin.read(part))
            return xml_parts[part]

        def is_taken(part: str) -> bool:
            return part in existing or part in xml_parts or part in binary_parts

        def free_part(pattern: str) -> str:
            n = 1
            while is_taken(pattern.format(n)):
                n += 1
            return pattern.format(n)

        wb_xml = load("xl/workbook.xml")
        wb_rels = load("xl/_rels/workbook.xml.rels")
        ct_root = load("[Content_Types].xml")
        media_by_png: dict[Path, str] = {}

        for group in groups:
            sheet_part = _find_sheet_part(wb_xml, wb_rels, group.sheet_name)
            sheet_rels_part = _rels_part_of(sheet_part)
            if is_taken(sheet_rels_part):
                sheet_rels = load(sheet_rels_part)
            else:
                sheet_rels = etree.Element(f"{{{NS['pr']}}}Relationships", nsmap={None: NS["pr"]})
                xml_parts[sheet_rels_part] = sheet_rels

            drawing_part = next(
                (
                    _resolve_rel_target(sheet_part, rel.attrib["Target"])
                    for rel in sheet_rels.findall("pr:Relationship", namespaces=NS)
                    if rel.attrib.get("Type") == REL_DRAWING
                ),
                None,
            )
            if drawing_part is None:
                drawing_part = free_part("xl/drawings/drawing{}.xml")
                xml_parts[drawing_part] = etree.Element(
                    f"{{{NS['xdr']}}}wsDr", nsmap={"xdr": NS["xdr"], "a": NS["a"]}
                )
                drawing_rid = _next_rid(sheet_rels)
                etree.SubElement(
                    sheet_rels,
                    f"{{{NS['pr']}}}Relationship",
                    Id=drawing_rid,
                    Type=REL_DRAWING,
                    Target=posixpath.relpath(drawing_part, posixpath.dirname(sheet_part)),
                )
                sheet_root = load(sheet_part)
                drawing_el = etree.Element(f"{{{NS['main']}}}drawing", attrib={f"{{{NS['r']}}}id": drawing_rid})
                successor = next(
                    (
                        child
                        for child in sheet_root
                        if isinstance(child.tag, str) and etree.QName(child).localname in SHEET_TAGS_AFTER_DRAWING
                    ),
                    None,
                )
                if successor is None:
                    sheet_root.append(drawing_el)
                else:
                    successor.addprevious(drawing_el)
                etree.SubElement(
                    ct_root,
                    f"{{{CT_NS}}}Override",
                    PartName=f"/{drawing_part}",
                    ContentType=DRAWING_CONTENT_TYPE,
                )

            png_key = Path(group.composite_png_path).resolve()
            if png_key not in media_by_png:
                media_part = free_part("xl/media/sop_comp_{}.png")
                binary_parts[media_part] = png_key.read_bytes()
                media_by_png[png_key] = media_part

            drawing_rels_part = _rels_part_of(drawing_part)
            if is_taken(drawing_rels_part):
                drels_root = load(drawing_rels_part)
            else:
                drels_root = etree.Element(f"{{{NS['pr']}}}Relationships", nsmap={None: NS["pr"]})
                xml_parts[drawing_rels_part] = drels_root
            image_rid = _next_rid(drels_root)
            etree.SubElement(
                drels_root,
                f"{{{NS['pr']}}}Relationship",
                Id=image_rid,
                Type=REL_IMAGE,
                Target=posixpath.relpath(media_by_png[png_key], posixpath.dirname(drawing_part)),
            )

            drawing_root = load(drawing_part)
            max_id = 100
            for cnv in drawing_root.findall(".//xdr:cNvPr", namespaces=NS):
                raw_id = cnv.attrib.get("id", "0")
                if raw_id.isdigit():
                    max_id = max(max_id, int(raw_id))
            drawing_root.append(
                _build_grp_sp_anchor(
                    embed_rid=image_rid,
                    canvas_size_px=group.canvas_size_px,
                    callouts=group.callouts,
                    anchor_col_row=group.anchor_col_row,
                    anchor_span=group.anchor_span,
                    base_shape_id=max_id + 10,
                )
            )

        if media_by_png and not any(
            el.attrib.get("Extension", "").lower() == "png" for el in ct_root.findall(f"{{{CT_NS}}}Default")
        ):
            etree.SubElement(ct_root, f"{{{CT_NS}}}Default", Extension="png", ContentType="image/png")

        replaced: dict[str, bytes] = {
            part: etree.tostring(root, xml_declaration=True, encoding="UTF-8", standalone=True)
            for part, root in xml_parts.items()
        }
        replaced.update(binary_parts)

        out_path.parent.mkdir(parents=True, exist_ok=True)
        tmp_out = out_path.with_suffix(".writing.xlsx")
        with zipfile.ZipFile(tmp_out, "w", compression=zipfile.ZIP_DEFLATED) as zout:
            for item in zin.infolist():
                zout.writestr(item, replaced.pop(item.filename, None) or zin.read(item.filename))
            for part_name, data in replaced.items():
                zout.writestr(part_name, data)
    tmp_out.replace(out_path)


def count_workbook_drawing_shapes(xlsx_path: str | Path) -> dict[str, int]:
    counts: dict[str, int] = {}
    with zipfile.ZipFile(xlsx_path, "r") as zf:
        for name in sorted(zf.namelist()):
            if name.startswith("xl/drawings/drawing") and name.endswith(".xml"):
                root = etree.fromstring(zf.read(name))
                anchors = (
                    root.findall("xdr:twoCellAnchor", namespaces=NS)
                    + root.findall("xdr:oneCellAnchor", namespaces=NS)
                    + root.findall("xdr:absoluteAnchor", namespaces=NS)
                )
                counts[name] = len(anchors)
    return counts


def verify_workbook_ooxml_integrity(
    output_xlsx: str | Path,
    baseline_xlsx: str | Path | None = None,
    expected_injected_groups: int | None = None,
    expected_callout_count: int | None = None,
) -> dict[str, Any]:
    """Audits DrawingML shape preservation and leader-line zero-crossing in EMU space."""
    after_counts = count_workbook_drawing_shapes(output_xlsx)
    lost_shapes = 0
    if baseline_xlsx is not None:
        before_counts = count_workbook_drawing_shapes(baseline_xlsx)
        for part, b_cnt in before_counts.items():
            a_cnt = after_counts.get(part, 0)
            if a_cnt < b_cnt:
                lost_shapes += b_cnt - a_cnt

    injected_groups = 0
    injected_ellipses = 0
    injected_callouts = 0
    total_crossings = 0

    with zipfile.ZipFile(output_xlsx, "r") as zf:
        for name in sorted(zf.namelist()):
            if not (name.startswith("xl/drawings/drawing") and name.endswith(".xml")):
                continue
            root = etree.fromstring(zf.read(name))
            for grp in root.findall(".//xdr:grpSp", namespaces=NS):
                cnv = grp.find("xdr:nvGrpSpPr/xdr:cNvPr", namespaces=NS)
                gname = cnv.attrib.get("name", "") if cnv is not None else ""
                if not gname.startswith("SOP_Step_Group_"):
                    continue
                injected_groups += 1

                group_leaders: list[tuple[tuple[float, float], tuple[float, float]]] = []
                for sp in grp.findall("xdr:sp", namespaces=NS):
                    prst_el = sp.find("xdr:spPr/a:prstGeom", namespaces=NS)
                    if prst_el is None:
                        continue
                    prst = prst_el.attrib.get("prst", "")
                    if prst == "ellipse":
                        injected_ellipses += 1
                    elif prst == "wedgeRoundRectCallout":
                        injected_callouts += 1
                        off = sp.find("xdr:spPr/a:xfrm/a:off", namespaces=NS)
                        ext = sp.find("xdr:spPr/a:xfrm/a:ext", namespaces=NS)
                        if off is None or ext is None:
                            continue
                        bx = float(off.attrib.get("x", "0"))
                        by = float(off.attrib.get("y", "0"))
                        bw = float(ext.attrib.get("cx", "1"))
                        bh = float(ext.attrib.get("cy", "1"))
                        adj1 = 0.0
                        adj2 = 0.0
                        for gd in prst_el.findall("a:avLst/a:gd", namespaces=NS):
                            g_name = gd.attrib.get("name", "")
                            fmla = gd.attrib.get("fmla", "val 0")
                            val_num = float(fmla.replace("val", "").strip() or "0")
                            if g_name == "adj1":
                                adj1 = val_num
                            elif g_name == "adj2":
                                adj2 = val_num
                        cx = bx + bw * 0.5
                        cy = by + bh * 0.5
                        tip_x = cx + (adj1 / 100000.0) * bw
                        tip_y = cy + (adj2 / 100000.0) * bh
                        attach_x = min(max(tip_x, bx), bx + bw)
                        attach_y = min(max(tip_y, by), by + bh)
                        group_leaders.append(((tip_x, tip_y), (attach_x, attach_y)))

                for i in range(len(group_leaders)):
                    for j in range(i + 1, len(group_leaders)):
                        if segments_intersect(
                            group_leaders[i][0],
                            group_leaders[i][1],
                            group_leaders[j][0],
                            group_leaders[j][1],
                        ):
                            total_crossings += 1

    ok = lost_shapes == 0 and total_crossings == 0
    if expected_injected_groups is not None and injected_groups != expected_injected_groups:
        ok = False
    if expected_callout_count is not None and (
        injected_ellipses != expected_callout_count or injected_callouts != expected_callout_count
    ):
        ok = False

    return {
        "passed": ok,
        "lost_template_shapes": lost_shapes,
        "injected_groups": injected_groups,
        "injected_ellipses": injected_ellipses,
        "injected_callouts": injected_callouts,
        "leader_crossings": total_crossings,
    }
