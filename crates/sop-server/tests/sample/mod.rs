//! 新建项目用的合成原件和上传表单：两道工序的路线、一行料的 BOM 工作簿和对上这行料的实例清单。

use std::error::Error;
use std::io::Write;

use axum::body::Body;
use axum::http::{Request, header};
use serde_json::{Value, json};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

#[allow(dead_code, reason = "仅真实 CAD 验收需要仓库固定版本")]
pub fn assert_solidcraft_pin(exe: &std::path::Path) -> Result<(), Box<dyn Error>> {
    let version = sop_ingest::SolidCraft::new(exe).version()?;
    let manifest: Value = serde_json::from_str(include_str!("../../../../scripts/sidecars.json"))?;
    let pin = manifest["x86_64-pc-windows-msvc"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["name"] == "solidcraft-cli"))
        .and_then(|item| item["version"].as_str())
        .ok_or("缺少当前 SolidCraft 固定版本")?;
    assert_eq!(version, pin);
    Ok(())
}

#[allow(dead_code, reason = "仅公开双圆柱样件的 HTTP 验收需要")]
pub fn assert_public_cylinders(
    first: &sop_ingest::MatchCandidate,
    second: &sop_ingest::MatchCandidate,
) {
    for (candidate, path, name) in [
        (first, "2/4", "cylinder_twice"),
        (second, "2/5", "cylinder_twice (2)"),
    ] {
        assert_eq!(candidate.occurrence_id, path);
        assert_eq!(candidate.path.last().map(String::as_str), Some(name));
        assert!(candidate.body_count > 0);
    }
}

/// 两道工序的工艺路线。
pub const ROUTE: &str = "工序路线表
工序号,工序名称,关键工序
A01,装配支架,是
A02,检验,否
";

/// SolidCraft 实例清单：根装配下一个对上 BOM 料号的实例。
pub fn assembly() -> Value {
    json!([{"components": [
        {"id": 0, "parent": null, "name": "Root", "bodies": [], "children": [
            {"id": 2, "component": 90, "name": "PART-1:1"}
        ]},
        {"id": 90, "parent": 0, "name": "PART-1", "bodies": ["solid"], "children": []}
    ]}, {"rows": []}])
}

/// 只有表头和一行料的 BOM 工作簿。
pub fn bom_xlsx() -> Result<Vec<u8>, Box<dyn Error>> {
    bom_xlsx_with_drawing(None)
}

pub fn bom_xlsx_with_drawing(drawing: Option<&str>) -> Result<Vec<u8>, Box<dyn Error>> {
    bom_xlsx_rows(&[["PART-1", "1", "支架", "2", "PC"]], drawing)
}

pub fn bom_xlsx_rows(
    lines: &[[&str; 5]],
    drawing: Option<&str>,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let cell = |r: &str, v: &str| format!(r#"<c r="{r}" t="inlineStr"><is><t>{v}</t></is></c>"#);
    let mut header = vec![
        "SAP新物料编码",
        "序号",
        "物料描述（名称＋规格）",
        "数量",
        "单位",
    ];
    if drawing.is_some() {
        header.push("图号");
    }
    let row = |n: usize, values: &[&str]| {
        let cells: String = values
            .iter()
            .zip(["B", "C", "D", "E", "F", "G"])
            .map(|(v, col)| cell(&format!("{col}{n}"), v))
            .collect();
        format!(r#"<row r="{n}">{cells}</row>"#)
    };
    let rows: String = lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let values: Vec<_> = line.iter().copied().chain(drawing).collect();
            row(index + 2, &values)
        })
        .collect();
    let sheet = format!(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{}{}</sheetData></worksheet>"#,
        row(1, &header),
        rows
    );
    let parts = [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#.to_owned(),
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_owned(),
        ),
        (
            "xl/workbook.xml",
            r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="生产物料清单" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_owned(),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#.to_owned(),
        ),
        ("xl/worksheets/sheet1.xml", sheet),
    ];
    let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, content) in parts {
        zip.start_file(name, SimpleFileOptions::default())?;
        zip.write_all(content.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}

/// 发往 `uri` 的上传表单：`(字段, 文件名, 内容)`，文件名为空的是普通字段。
pub fn form(
    uri: &str,
    parts: &[(&str, Option<&str>, Vec<u8>)],
) -> Result<Request<Body>, Box<dyn Error>> {
    const BOUNDARY: &str = "sop-test-boundary";
    let mut body = Vec::new();
    for (name, file, content) in parts {
        let disposition = match file {
            Some(file) => format!(r#"form-data; name="{name}"; filename="{file}""#),
            None => format!(r#"form-data; name="{name}""#),
        };
        body.extend_from_slice(
            format!("--{BOUNDARY}\r\nContent-Disposition: {disposition}\r\n\r\n").as_bytes(),
        );
        body.extend_from_slice(content);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    Ok(Request::post(uri)
        .header(header::HOST, "127.0.0.1:5180")
        .header(header::ORIGIN, "http://localhost:5179")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(body))?)
}
