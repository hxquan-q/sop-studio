//! 合成测试共用的最小版式、页面和旧工序表；写出器与复审器的测试都用它。

use std::error::Error;

use serde_json::json;
use sop_model::{Layout, Page};
use sop_writer::{
    MediaSource, Package, Result as WriteResult, SourceBook, Template, extract_template,
};

const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG_REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

pub fn layout() -> Result<Layout, Box<dyn Error>> {
    Ok(serde_json::from_value(json!({
        "id": "test-a4",
        "name": "测试版式",
        "templateFile": "templates/test.xlsx",
        "templateNo": "T-01",
        "paper": "a4",
        "orientation": "landscape",
        "map": {
            "grid": {
                "maxDigitWidthPx": 7,
                "columnsEmu": [600000, 600000, 600000, 600000, 600000, 600000, 600000, 600000],
                "rowsEmu": [200000, 200000, 200000, 200000, 200000, 200000,
                            200000, 200000, 200000, 200000, 200000, 200000]
            },
            "printArea": "A1:H12",
            "fields": [
                {"field": "product", "cell": "B1"},
                {"field": "operationName", "cell": "B2"},
                {"field": "operationCode", "cell": "D2"},
                {"field": "steps", "cell": "A3"},
                {"field": "parameters", "cell": "E3"},
                {"field": "standard", "cell": "A4"},
                {"field": "documentNumber", "cell": "A12"},
                {"field": "drafter", "cell": "C12"},
                {"field": "templateNo", "cell": "E12"},
                {"field": "pageOf", "cell": "G12"}
            ],
            "materials": {"firstRow": 5, "rows": 2, "bottomUp": false, "groups": [
                [{"attr": "partNo", "column": "A"}, {"attr": "name", "column": "B"}, {"attr": "qty", "column": "C"}],
                [{"attr": "partNo", "column": "E"}, {"attr": "name", "column": "F"}, {"attr": "qty", "column": "G"}]
            ]},
            "tools": {"firstRow": 9, "rows": 2, "bottomUp": true, "groups": [
                [{"attr": "name", "column": "A"}, {"attr": "qty", "column": "B"}]
            ]},
            "history": {"firstRow": 11, "rows": 1, "bottomUp": false, "groups": [
                [{"attr": "version", "column": "A"}, {"attr": "description", "column": "B"}, {"attr": "date", "column": "C"}]
            ]},
            "checkboxes": [
                {"shape": "Chk_1", "flag": "hsf", "value": true, "checkedFill": "0F172A", "uncheckedFill": "FFFFFF"},
                {"shape": "Chk_2", "flag": "hsf", "value": false, "checkedFill": "0F172A", "uncheckedFill": "FFFFFF"}
            ],
            "panelSlots": ["A6:D8"],
            "formats": {
                "item": "{n}、{text}",
                "parameter": "{name}：\n{value}{unit}",
                "standard": "工序标准：{standard}",
                "templateNo": "模板号：{templateNo}",
                "pageOf": "第{page}页 共{pages}页",
                "restatedPartNo": "【{fromOperation}】",
                "asNeeded": "若干"
            },
            "calloutStyle": {
                "fill": "FEF08A", "line": "DC2626", "lineWidth": 17145, "textColor": "0F172A",
                "fontSize": 800, "bold": true, "eastAsianFont": "宋体", "latinFont": "Arial"
            }
        }
    }))?)
}

pub fn page(
    id: &str,
    sheet: &str,
    page_no: u32,
    tools: serde_json::Value,
) -> Result<Page, Box<dyn Error>> {
    Ok(serde_json::from_value(json!({
        "id": id,
        "operationId": id,
        "sheetName": sheet,
        "layoutId": "test-a4",
        "header": {
            "product": "示例产品", "operationCode": id, "operationName": "装配支架",
            "hsf": true, "esd": false, "keyStation": false
        },
        "materials": [
            {"seq": 1, "partNo": "OP1", "name": "预制组件", "qtyPage": {"kind": "count", "value": 2},
             "occurrences": [], "sources": [], "role": {"kind": "restated", "fromOperation": "OP1"}},
            {"seq": 2, "partNo": "M-002", "name": "螺钉", "qtyPage": {"kind": "count", "value": 4},
             "occurrences": [], "sources": [], "role": {"kind": "direct"}},
            {"seq": 3, "partNo": "C-003", "name": "胶水", "qtyPage": {"kind": "measured", "value": 0.5, "unit": "g"},
             "occurrences": [], "sources": [], "role": {"kind": "consumable"}}
        ],
        "steps": ["拧紧螺钉", "检查间隙"],
        "mutualCheck": [],
        "selfCheck": [],
        "notes": [],
        "technicalRequirements": [],
        "parameters": [
            {"name": "螺钉M3", "value": "1.2", "unit": "N·m", "sources": []},
            {"name": "间隙", "value": "≤0.1", "sources": []}
        ],
        "tools": tools,
        "panels": [
            {"id": format!("Panel_{id}_0"), "viewId": "v0", "image": "media/a.png",
             "rect": {"x": 600000, "y": 1000000, "cx": 1200000, "cy": 400000}}
        ],
        "callouts": [
            {"id": format!("Callout_{id}_0"), "panelId": format!("Panel_{id}_0"), "text": "支架×2\n(M3螺钉)",
             "rect": {"x": 2000000, "y": 1000000, "cx": 600000, "cy": 200000},
             "tip": {"x": 1200000, "y": 1200000}}
        ],
        "overrides": [],
        "document": {"number": "DOC-1", "templateNo": "T-01", "page": page_no, "pages": 2},
        "signoff": {"drafter": "编制人"},
        "history": [{"version": "V1.00", "description": "首版", "date": "2026/12/03"}]
    }))?)
}

pub fn tools() -> serde_json::Value {
    json!([
        {"seq": 1, "name": "电批", "qty": {"kind": "count", "value": 1}},
        {"seq": 2, "name": "扳手", "qty": {"kind": "asNeeded"}}
    ])
}

fn anchor(col: u32, row: u32, body: &str) -> String {
    format!(
        "<xdr:twoCellAnchor><xdr:from><xdr:col>{col}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{row}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>\
         <xdr:to><xdr:col>{}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>{body}<xdr:clientData/></xdr:twoCellAnchor>",
        col + 1,
        row + 1
    )
}

fn pic(id: u32, name: &str, rid: &str) -> String {
    format!(
        "<xdr:pic><xdr:nvPicPr><xdr:cNvPr id=\"{id}\" name=\"{name}\"/><xdr:cNvPicPr/></xdr:nvPicPr>\
         <xdr:blipFill><a:blip r:embed=\"{rid}\"/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill>\
         <xdr:spPr><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></xdr:spPr></xdr:pic>"
    )
}

fn shape(id: u32, name: &str) -> String {
    format!(
        "<xdr:sp macro=\"\" textlink=\"\"><xdr:nvSpPr><xdr:cNvPr id=\"{id}\" name=\"{name}\"/><xdr:cNvSpPr/></xdr:nvSpPr>\
         <xdr:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"104775\" cy=\"104775\"/></a:xfrm>\
         <a:prstGeom prst=\"roundRect\"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val=\"FFFFFF\"/></a:solidFill></xdr:spPr></xdr:sp>"
    )
}

/// 一张旧工序表：受管格里有旧内容，还有旧工序图、旧标注、页脚标志和两个勾选框。
pub fn source_book() -> WriteResult<Vec<u8>> {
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
        format!(r#"<workbook xmlns="{MAIN_NS}" xmlns:r="{REL_NS}"><sheets><sheet name="旧表" sheetId="1" r:id="rId1"/></sheets></workbook>"#).into_bytes(),
    );
    pkg.set(
        "xl/_rels/workbook.xml.rels",
        format!(
            r#"<Relationships xmlns="{PKG_REL_NS}"><Relationship Id="rId1" Type="{REL_NS}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="{REL_NS}/styles" Target="styles.xml"/><Relationship Id="rId3" Type="{REL_NS}/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "xl/styles.xml",
        format!(r#"<styleSheet xmlns="{MAIN_NS}"><cellXfs count="4"><xf/><xf/><xf/><xf/></cellXfs></styleSheet>"#).into_bytes(),
    );
    pkg.set(
        "xl/sharedStrings.xml",
        format!(r#"<sst xmlns="{MAIN_NS}" count="2" uniqueCount="2"><si><t>旧产品</t></si><si><r><t>固定</t></r><r><t>标题</t></r></si></sst>"#).into_bytes(),
    );
    pkg.set(
        "xl/worksheets/sheet1.xml",
        format!(
            r#"<worksheet xmlns="{MAIN_NS}" xmlns:r="{REL_NS}"><dimension ref="A1:H12"/><sheetViews><sheetView tabSelected="1" workbookViewId="0"/></sheetViews><sheetFormatPr defaultRowHeight="15"/><sheetData><row r="1"><c r="B1" s="1" t="s"><v>0</v></c><c r="H1" s="1" t="s"><v>1</v></c></row><row r="3"><c r="A3" s="2" t="inlineStr"><is><t>旧步骤</t></is></c></row><row r="5"><c r="A5" s="3" t="inlineStr"><is><t>旧料号</t></is></c><c r="E5" s="0"/></row></sheetData><pageMargins left="0.2" right="0.2" top="0.2" bottom="0.2" header="0" footer="0"/><pageSetup paperSize="9" orientation="landscape" r:id="rId2"/><drawing r:id="rId1"/></worksheet>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "xl/worksheets/_rels/sheet1.xml.rels",
        format!(
            r#"<Relationships xmlns="{PKG_REL_NS}"><Relationship Id="rId1" Type="{REL_NS}/drawing" Target="../drawings/drawing1.xml"/><Relationship Id="rId2" Type="{REL_NS}/printerSettings" Target="../printerSettings/printerSettings1.bin"/></Relationships>"#
        )
        .into_bytes(),
    );
    pkg.set("xl/printerSettings/printerSettings1.bin", vec![0u8; 4]);
    let anchors = [
        anchor(7, 11, &pic(2, "Footer_Logo", "rId1")),
        anchor(0, 5, &pic(3, "Panel_old", "rId2")),
        anchor(4, 5, &shape(4, "Callout_old")),
        anchor(6, 0, &shape(5, "Chk_1")),
        anchor(6, 1, &shape(6, "Chk_2")),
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
    pkg.set("xl/media/image1.png", b"logo".to_vec());
    pkg.set("xl/media/image2.png", b"old-panel".to_vec());
    pkg.to_bytes()
}

pub struct FixedMedia;

impl MediaSource for FixedMedia {
    fn load(&self, path: &str) -> WriteResult<Vec<u8>> {
        Ok(format!("image:{path}").into_bytes())
    }
}

pub fn template(layout: &Layout) -> Result<Template, Box<dyn Error>> {
    let source = SourceBook::open(&source_book()?)?;
    Ok(extract_template(&source, "旧表", layout)?)
}
