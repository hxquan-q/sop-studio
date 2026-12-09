//! 在代码里拼一份成品 SOP：一张封面，一张填好的工序表。工序表有合并区、打印区域、
//! 一张工序图、一个标注、一个页脚标志和两个没按 `Chk_` 命名的勾选框。

use sop_model::{CellField, ColumnMap, DraftCheckbox, HeaderFlag, Layout, SheetField, TableColumn};
use sop_writer::{Package, Result};

const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG_REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

/// 工序表名。
pub const SHEET: &str = "OP10";
/// 列宽 10.7109375 字符、数字宽 7 像素时是 75 像素。
pub const COL_EMU: i32 = 75 * 9525;
/// 默认行高 15 磅；第 3 行 30 磅。
const ROW_EMU: i64 = 190_500;

/// 第 `row` 行（从 0 起）的上边界。
fn row_top(row: u32) -> i64 {
    i64::from(row) * ROW_EMU + if row >= 3 { ROW_EMU } else { 0 }
}

fn col_left(col: u32) -> i64 {
    i64::from(col) * i64::from(COL_EMU)
}

/// 两格锚点，形状自带与锚点一致的绝对位置。
fn anchor(from: (u32, u32), to: (u32, u32), body: impl Fn(&str) -> String) -> String {
    let xfrm = format!(
        "<a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm>",
        col_left(from.0),
        row_top(from.1),
        col_left(to.0) - col_left(from.0),
        row_top(to.1) - row_top(from.1)
    );
    format!(
        "<xdr:twoCellAnchor><xdr:from><xdr:col>{}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>\
         <xdr:to><xdr:col>{}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>{}<xdr:clientData/></xdr:twoCellAnchor>",
        from.0,
        from.1,
        to.0,
        to.1,
        body(&xfrm)
    )
}

fn pic(id: u32, name: &str, rid: &str, xfrm: &str) -> String {
    format!(
        "<xdr:pic><xdr:nvPicPr><xdr:cNvPr id=\"{id}\" name=\"{name}\"/><xdr:cNvPicPr/></xdr:nvPicPr>\
         <xdr:blipFill><a:blip r:embed=\"{rid}\"/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill>\
         <xdr:spPr>{xfrm}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></xdr:spPr></xdr:pic>"
    )
}

fn shape(id: u32, name: &str, fill: &str, xfrm: &str) -> String {
    format!(
        "<xdr:sp macro=\"\" textlink=\"\"><xdr:nvSpPr><xdr:cNvPr id=\"{id}\" name=\"{name}\"/><xdr:cNvSpPr/></xdr:nvSpPr>\
         <xdr:spPr>{xfrm}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val=\"{fill}\"/></a:solidFill></xdr:spPr></xdr:sp>"
    )
}

fn callout(id: u32, name: &str, xfrm: &str) -> String {
    format!(
        "<xdr:sp macro=\"\" textlink=\"\"><xdr:nvSpPr><xdr:cNvPr id=\"{id}\" name=\"{name}\"/><xdr:cNvSpPr/></xdr:nvSpPr>\
         <xdr:spPr>{xfrm}<a:prstGeom prst=\"wedgeRectCallout\"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val=\"FFFF00\"/></a:solidFill>\
         <a:ln w=\"19050\"><a:solidFill><a:srgbClr val=\"FF0000\"/></a:solidFill></a:ln></xdr:spPr>\
         <xdr:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang=\"zh-CN\" sz=\"1000\" b=\"1\"><a:solidFill><a:srgbClr val=\"0000FF\"/></a:solidFill>\
         <a:latin typeface=\"Arial\"/><a:ea typeface=\"黑体\"/></a:rPr><a:t>螺钉×4</a:t></a:r></a:p></xdr:txBody></xdr:sp>"
    )
}

fn inline(cell: &str, text: &str) -> String {
    format!("<c r=\"{cell}\" t=\"inlineStr\"><is><t>{text}</t></is></c>")
}

/// 成品 SOP 工作簿的字节。
pub fn book() -> Result<Vec<u8>> {
    let mut pkg = Package::new();
    pkg.set(
        "[Content_Types].xml",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/></Types>"#
            .as_bytes()
            .to_vec(),
    );
    pkg.set(
        "_rels/.rels",
        format!(r#"<Relationships xmlns="{PKG_REL_NS}"><Relationship Id="rId1" Type="{REL_NS}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#).into_bytes(),
    );
    pkg.set(
        "xl/workbook.xml",
        format!(
            r#"<workbook xmlns="{MAIN_NS}" xmlns:r="{REL_NS}"><sheets><sheet name="封面" sheetId="1" r:id="rId1"/><sheet name="{SHEET}" sheetId="2" r:id="rId2"/></sheets><definedNames><definedName name="_xlnm.Print_Area" localSheetId="1">'{SHEET}'!$A$1:$H$12</definedName></definedNames></workbook>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "xl/_rels/workbook.xml.rels",
        format!(
            r#"<Relationships xmlns="{PKG_REL_NS}"><Relationship Id="rId1" Type="{REL_NS}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="{REL_NS}/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="{REL_NS}/styles" Target="styles.xml"/><Relationship Id="rId4" Type="{REL_NS}/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#
        )
        .into_bytes(),
    );
    // 默认字体是宋体：按字体估的数字宽是 8 像素，实际按形状位置应校准为 7。
    pkg.set(
        "xl/styles.xml",
        format!(r#"<styleSheet xmlns="{MAIN_NS}"><fonts count="1"><font><sz val="11"/><name val="宋体"/></font></fonts><cellXfs count="2"><xf/><xf/></cellXfs></styleSheet>"#).into_bytes(),
    );
    pkg.set(
        "xl/sharedStrings.xml",
        format!(r#"<sst xmlns="{MAIN_NS}" count="2" uniqueCount="2"><si><t>示例产品</t></si><si><t>作业指导书</t></si></sst>"#).into_bytes(),
    );
    pkg.set(
        "xl/worksheets/sheet1.xml",
        format!(
            r#"<worksheet xmlns="{MAIN_NS}"><sheetData><row r="1">{}</row></sheetData></worksheet>"#,
            inline("A1", "封面")
        )
        .into_bytes(),
    );
    let rows = [
        r#"<row r="1"><c r="B1" s="1" t="s"><v>0</v></c><c r="H1" s="1" t="s"><v>1</v></c></row>"#
            .to_owned(),
        format!(r#"<row r="2">{}</row>"#, inline("B2", "装配")),
        format!(
            r#"<row r="3" ht="30" customHeight="1">{}</row>"#,
            inline("A3", "1、拧紧螺钉")
        ),
        format!(
            r#"<row r="5">{}{}<c r="C5"><v>4</v></c></row>"#,
            inline("A5", "P-001"),
            inline("B5", "螺钉")
        ),
        format!(r#"<row r="12">{}</row>"#, inline("A12", "DOC-9")),
    ];
    pkg.set(
        "xl/worksheets/sheet2.xml",
        format!(
            r#"<worksheet xmlns="{MAIN_NS}" xmlns:r="{REL_NS}"><dimension ref="A1:H12"/><sheetViews><sheetView workbookViewId="0"/></sheetViews><sheetFormatPr defaultRowHeight="15"/><cols><col min="1" max="8" width="10.7109375" customWidth="1"/></cols><sheetData>{}</sheetData><mergeCells count="2"><mergeCell ref="B1:D1"/><mergeCell ref="A3:D3"/></mergeCells><pageMargins left="0.2" right="0.2" top="0.2" bottom="0.2" header="0" footer="0"/><pageSetup paperSize="8" orientation="landscape"/><drawing r:id="rId1"/></worksheet>"#,
            rows.concat()
        )
        .into_bytes(),
    );
    pkg.set(
        "xl/worksheets/_rels/sheet2.xml.rels",
        format!(
            r#"<Relationships xmlns="{PKG_REL_NS}"><Relationship Id="rId1" Type="{REL_NS}/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#
        )
        .into_bytes(),
    );
    let anchors = [
        anchor((0, 5), (4, 8), |x| pic(2, "图片 1", "rId1", x)),
        anchor((7, 11), (8, 12), |x| pic(3, "图片 2", "rId2", x)),
        anchor((3, 4), (5, 6), |x| callout(4, "标注 3", x)),
        anchor((6, 0), (7, 1), |x| shape(5, "矩形 4", "FFFFFF", x)),
        anchor((6, 1), (7, 2), |x| shape(6, "矩形 5", "000000", x)),
    ];
    pkg.set(
        "xl/drawings/drawing1.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="{REL_NS}">{}</xdr:wsDr>"#,
            anchors.concat()
        )
        .into_bytes(),
    );
    pkg.set(
        "xl/drawings/_rels/drawing1.xml.rels",
        format!(
            r#"<Relationships xmlns="{PKG_REL_NS}"><Relationship Id="rId1" Type="{REL_NS}/image" Target="../media/image1.png"/><Relationship Id="rId2" Type="{REL_NS}/image" Target="../media/image2.png"/></Relationships>"#
        )
        .into_bytes(),
    );
    pkg.set("xl/media/image1.png", b"panel".to_vec());
    pkg.set("xl/media/image2.png", b"logo".to_vec());
    pkg.to_bytes()
}

/// 几个角色可有完全相同的合并区、图片和打印区域；唯一的用途证据是工作表范围内的声明。
pub fn mixed_reference(sheets: &[(&str, Option<&str>)]) -> Result<Vec<u8>> {
    let mut pkg = Package::from_bytes(&book()?)?;
    let sheet = pkg.text("xl/worksheets/sheet2.xml")?;
    let rels = pkg.text("xl/worksheets/_rels/sheet2.xml.rels")?;
    let mut workbook_sheets = String::new();
    let mut workbook_rels = String::new();
    let mut names = String::new();
    for (i, (title, role)) in sheets.iter().enumerate() {
        let n = i + 10;
        pkg.set(
            format!("xl/worksheets/sheet{n}.xml"),
            sheet.as_bytes().to_vec(),
        );
        pkg.set(
            format!("xl/worksheets/_rels/sheet{n}.xml.rels"),
            rels.as_bytes().to_vec(),
        );
        workbook_sheets.push_str(&format!(
            r#"<sheet name="{title}" sheetId="{n}" r:id="rId{n}"/>"#
        ));
        workbook_rels.push_str(&format!(r#"<Relationship Id="rId{n}" Type="{REL_NS}/worksheet" Target="worksheets/sheet{n}.xml"/>"#));
        names.push_str(&format!(r#"<definedName name="_xlnm.Print_Area" localSheetId="{i}">'{title}'!$A$1:$H$12</definedName>"#));
        if let Some(role) = role {
            names.push_str(&format!(
                r#"<definedName name="SOP_SheetRole" localSheetId="{i}">"{role}"</definedName>"#
            ));
        }
    }
    pkg.set(
        "xl/workbook.xml",
        format!(r#"<workbook xmlns="{MAIN_NS}" xmlns:r="{REL_NS}"><sheets>{workbook_sheets}</sheets><definedNames>{names}</definedNames></workbook>"#).into_bytes(),
    );
    pkg.set(
        "xl/_rels/workbook.xml.rels",
        format!(r#"<Relationships xmlns="{PKG_REL_NS}">{workbook_rels}<Relationship Id="rIdStyles" Type="{REL_NS}/styles" Target="styles.xml"/><Relationship Id="rIdStrings" Type="{REL_NS}/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#).into_bytes(),
    );
    pkg.to_bytes()
}

fn column(attr: TableColumn, column: &str) -> ColumnMap {
    ColumnMap {
        attr,
        column: column.to_owned(),
    }
}

/// 工程师在预填版式上补齐的指认：编号、名称、字段格和物料表。
pub fn assign(layout: &mut Layout) {
    layout.id = "new-a3".into();
    layout.name = "新版式".into();
    layout.template_no = "T-9".into();
    layout.map.fields = [
        (SheetField::Product, "B1"),
        (SheetField::OperationName, "B2"),
        (SheetField::Steps, "A3"),
        (SheetField::DocumentNumber, "A12"),
    ]
    .into_iter()
    .map(|(field, cell)| CellField {
        field,
        cell: cell.into(),
    })
    .collect();
    layout.map.materials.first_row = 5;
    layout.map.materials.rows = 1;
    layout.map.materials.groups = vec![vec![
        column(TableColumn::PartNo, "A"),
        column(TableColumn::Name, "B"),
        column(TableColumn::Qty, "C"),
    ]];
}

/// 两个勾选框：形状 5 是 HSF「是」，形状 6 是 HSF「否」。
pub fn checkboxes() -> Vec<DraftCheckbox> {
    [(5, true), (6, false)]
        .into_iter()
        .map(|(shape_id, value)| DraftCheckbox {
            shape_id,
            flag: HeaderFlag::Hsf,
            value,
            checked_fill: "000000".into(),
            unchecked_fill: "FFFFFF".into(),
        })
        .collect()
}
