//! Word/Excel 编解码：中文与特殊字符、原生回读、表格、非法输入。
//!
//! 运行：`cargo test -p sop-writer --test office`

use std::collections::BTreeMap;
use std::error::Error;

use quick_xml::Reader;
use quick_xml::events::Event;
use sop_writer::office::{Cell, Sheet, read_docx, write_docx, write_xlsx};
use sop_writer::{Package, xml};

type TestResult = Result<(), Box<dyn Error>>;

const DOCX_CT: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
    r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
    r#"<Default Extension="xml" ContentType="application/xml"/>"#,
    r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
    "</Types>"
);

const DOCX_RELS: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>"#,
    "</Relationships>"
);

const DOCX_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn invalid(message: &str) -> Box<dyn Error> {
    Box::new(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        message,
    ))
}

fn docx_package(document_xml: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    docx_package_with(document_xml, DOCX_CT, DOCX_RELS)
}

fn docx_package_with(
    document_xml: &str,
    content_types: &str,
    root_rels: &str,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut package = Package::new();
    package.set("[Content_Types].xml", content_types.as_bytes().to_vec());
    package.set("_rels/.rels", root_rels.as_bytes().to_vec());
    package.set("word/document.xml", document_xml.as_bytes().to_vec());
    Ok(package.to_bytes()?)
}

fn zip_names(bytes: &[u8]) -> Result<Vec<String>, Box<dyn Error>> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    let mut names = Vec::new();
    for index in 0..archive.len() {
        let file = archive.by_index(index)?;
        names.push(file.name()?.into_owned());
    }
    Ok(names)
}

fn assert_err<T>(result: sop_writer::Result<T>) -> TestResult {
    assert!(result.is_err(), "预期返回错误，实际成功");
    Ok(())
}

#[test]
fn docx_roundtrip_keeps_chinese_special_chars_and_tables() -> TestResult {
    let title = "装配作业指导书 <草稿测试>";
    let paragraphs = vec![
        "第一段：确认 <零件> & \"工具\" 到位。".to_owned(),
        "多行第一行\n第二行\t带制表".to_owned(),
        String::new(),
    ];
    let tables = vec![vec![
        vec!["序号".to_owned(), "名称".to_owned(), "备注".to_owned()],
        vec![
            "1".to_owned(),
            "螺钉 M3×8".to_owned(),
            "含 & < >".to_owned(),
        ],
        vec!["2".to_owned(), "垫片".to_owned()],
    ]];
    let bytes = write_docx(title, &paragraphs, &tables)?;
    let rows = read_docx(&bytes)?;

    assert!(
        rows.iter().flatten().any(|cell| cell.contains("草稿")),
        "缺少草稿标记"
    );
    assert!(rows.contains(&vec![title.to_owned()]));
    for paragraph in &paragraphs {
        assert!(
            rows.iter()
                .any(|row| row.len() == 1 && row.first() == Some(paragraph)),
            "缺少段落：{paragraph:?}"
        );
    }
    assert!(rows.contains(&vec![
        "序号".to_owned(),
        "名称".to_owned(),
        "备注".to_owned()
    ]));
    assert!(rows.contains(&vec![
        "1".to_owned(),
        "螺钉 M3×8".to_owned(),
        "含 & < >".to_owned()
    ]));
    assert!(rows.contains(&vec!["2".to_owned(), "垫片".to_owned(), String::new()]));

    let names = zip_names(&bytes)?;
    assert!(names.iter().any(|name| name == "word/document.xml"));
    assert!(names.iter().any(|name| name == "word/styles.xml"));
    assert!(
        !names
            .iter()
            .any(|name| name.to_lowercase().contains("vbaproject"))
    );
    let package = Package::from_bytes(&bytes)?;
    let rels = package.text("_rels/.rels")?;
    assert!(!rels.contains("TargetMode=\"External\""));
    assert!(
        !package
            .text("[Content_Types].xml")?
            .to_lowercase()
            .contains("macro")
    );
    let styles = package.text("word/styles.xml")?;
    assert!(styles.contains("eastAsia=\"宋体\""));
    assert!(styles.contains("eastAsia=\"黑体\""));
    let document = package.text("word/document.xml")?;
    assert!(document.contains("草稿"));
    Ok(())
}

#[test]
fn read_docx_merges_runs_and_reads_tables_with_prefixes_and_entities() -> TestResult {
    let document = format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            r#"<w2:document xmlns:w2="{ns}"><w2:body>"#,
            r#"<w2:p><w2:pPr><w2:tabs><w2:tab w2:val="left" w2:pos="720"/></w2:tabs></w2:pPr>"#,
            r#"<w2:r><w2:rPr><w2:b/></w2:rPr><w2:t>中文</w2:t></w2:r>"#,
            r#"<w2:r><w2:t xml:space="preserve"> A&amp;B &lt;C&gt; &quot;D&quot; &#x4E2D;</w2:t>"#,
            r#"<w2:tab/><w2:t>后</w2:t><w2:br/><w2:t>行2</w2:t></w2:r>"#,
            r#"<w2:del><w2:r><w2:delText>删除</w2:delText></w2:r></w2:del>"#,
            r#"<w2:ins><w2:r><w2:t>插入</w2:t></w2:r></w2:ins>"#,
            r#"</w2:p>"#,
            r#"<w2:sdt><w2:sdtContent><w2:p><w2:r><w2:t>内容控件</w2:t></w2:r></w2:p></w2:sdtContent></w2:sdt>"#,
            r#"<w2:tbl><w2:tblPr/><w2:tr>"#,
            r#"<w2:tc><w2:tcPr/><w2:p><w2:r><w2:t>甲</w2:t></w2:r></w2:p></w2:tc>"#,
            r#"<w2:tc><w2:p/><w2:p><w2:r><w2:t>第二段</w2:t></w2:r></w2:p></w2:tc>"#,
            r#"</w2:tr><w2:tr><w2:tc><w2:p><w2:r><w2:t>a</w2:t></w2:r></w2:p></w2:tc></w2:tr>"#,
            r#"</w2:tbl></w2:body></w2:document>"#
        ),
        ns = DOCX_NS
    );
    let bytes = docx_package(&document)?;
    let rows = read_docx(&bytes)?;
    assert_eq!(
        rows,
        vec![
            vec!["中文 A&B <C> \"D\" 中\t后\n行2插入".to_owned()],
            vec!["内容控件".to_owned()],
            vec!["甲".to_owned(), "\n第二段".to_owned()],
            vec!["a".to_owned(), String::new()],
        ]
    );
    Ok(())
}

#[test]
fn read_docx_rejects_corrupt_spoofed_and_dangerous_packages() -> TestResult {
    assert_err(read_docx(b"not a zip"))?;

    let xlsx = write_xlsx(&[Sheet {
        name: "表".to_owned(),
        rows: vec![vec![Cell::Text("x".to_owned())]],
    }])?;
    assert_err(read_docx(&xlsx))?;

    let dtd = format!(
        concat!(
            r#"<!DOCTYPE document [<!ENTITY xxe SYSTEM "file:///C:/Windows/win.ini">]>"#,
            r#"<w:document xmlns:w="{}"><w:body><w:p><w:r><w:t>&xxe;</w:t></w:r></w:p></w:body></w:document>"#
        ),
        DOCX_NS
    );
    assert_err(read_docx(&docx_package(&dtd)?))?;

    let unclosed = format!(
        r#"<w:document xmlns:w="{}"><w:body><w:p></w:body></w:document>"#,
        DOCX_NS
    );
    assert_err(read_docx(&docx_package(&unclosed)?))?;

    let wrong_type = DOCX_CT.replace(
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
    );
    let simple = format!(
        r#"<w:document xmlns:w="{}"><w:body><w:p><w:r><w:t>ok</w:t></w:r></w:p></w:body></w:document>"#,
        DOCX_NS
    );
    assert_err(read_docx(&docx_package_with(
        &simple,
        &wrong_type,
        DOCX_RELS,
    )?))?;

    let external_rels = DOCX_RELS.replace(
        r#"Target="word/document.xml"/>"#,
        r#"Target="http://127.0.0.1/document.xml" TargetMode="External"/>"#,
    );
    assert_err(read_docx(&docx_package_with(
        &simple,
        DOCX_CT,
        &external_rels,
    )?))?;

    let mut traversal = Package::new();
    traversal.set("[Content_Types].xml", DOCX_CT.as_bytes().to_vec());
    traversal.set("_rels/.rels", DOCX_RELS.as_bytes().to_vec());
    traversal.set("word/document.xml", simple.as_bytes().to_vec());
    traversal.set("../outside.txt", b"x".to_vec());
    assert_err(read_docx(&traversal.to_bytes()?))?;

    let mut oversized = Package::new();
    oversized.set("[Content_Types].xml", DOCX_CT.as_bytes().to_vec());
    oversized.set("_rels/.rels", DOCX_RELS.as_bytes().to_vec());
    oversized.set("word/document.xml", simple.as_bytes().to_vec());
    oversized.set("word/junk.bin", vec![0u8; 17 * 1024 * 1024]);
    assert_err(read_docx(&oversized.to_bytes()?))?;

    let invalid_utf8 = {
        let mut package = Package::new();
        package.set("[Content_Types].xml", DOCX_CT.as_bytes().to_vec());
        package.set("_rels/.rels", DOCX_RELS.as_bytes().to_vec());
        package.set("word/document.xml", vec![0xFF, 0xFE, 0x00]);
        package.to_bytes()?
    };
    assert_err(read_docx(&invalid_utf8))?;
    Ok(())
}

#[test]
fn write_docx_rejects_invalid_and_oversized_input() -> TestResult {
    assert_err(write_docx("标题", &["带\u{0}空字符".to_owned()], &[]))?;
    assert_err(write_docx("标题", &["x".repeat(32_768)], &[]))?;
    let wide_table = vec![vec![vec![String::new(); 64]]];
    assert_err(write_docx("标题", &[], &wide_table))?;
    Ok(())
}

fn shared_strings(package: &Package) -> Result<Vec<String>, Box<dyn Error>> {
    let Some(_) = package.get("xl/sharedStrings.xml") else {
        return Ok(Vec::new());
    };
    let text = package.text("xl/sharedStrings.xml")?;
    let root = xml::root(&text)?;
    let root_inner = root.inner.ok_or_else(|| invalid("sst 缺少内容"))?;
    let mut out = Vec::new();
    for element in xml::children(&text, root_inner)? {
        if element.local() != "si" {
            continue;
        }
        let inner = element.inner.ok_or_else(|| invalid("si 缺少内容"))?;
        out.push(xml::rich_text(&text, inner)?);
    }
    Ok(out)
}

fn parse_cell_ref(reference: &str) -> Result<(u32, u16), Box<dyn Error>> {
    let letters: String = reference
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect();
    let digits: String = reference
        .chars()
        .skip_while(|c| c.is_ascii_alphabetic())
        .collect();
    if letters.is_empty() || digits.is_empty() {
        return Err(invalid("单元格引用无效"));
    }
    let mut col = 0u16;
    for ch in letters.chars() {
        let value = ch.to_ascii_uppercase() as u16;
        if !(b'A' as u16..=b'Z' as u16).contains(&value) {
            return Err(invalid("单元格列无效"));
        }
        col = col
            .checked_mul(26)
            .and_then(|v| v.checked_add(value - b'A' as u16 + 1))
            .ok_or_else(|| invalid("列溢出"))?;
    }
    let row = digits.parse::<u32>()?;
    Ok((row, col))
}

type SheetCells = BTreeMap<(u32, u16), (Cell, Option<String>)>;

fn read_sheet(package: &Package, sheet_part: &str) -> Result<SheetCells, Box<dyn Error>> {
    let strings = shared_strings(package)?;
    let sheet_xml = package.text(sheet_part)?;
    let root = xml::root(&sheet_xml)?;
    let root_inner = root.inner.ok_or_else(|| invalid("worksheet 缺少内容"))?;
    let sheet_data = xml::child(&sheet_xml, root_inner, "sheetData")?
        .ok_or_else(|| invalid("缺少 sheetData"))?;
    let sheet_data_inner = sheet_data
        .inner
        .ok_or_else(|| invalid("sheetData 缺少内容"))?;
    let mut cells = BTreeMap::new();
    for row in xml::children(&sheet_xml, sheet_data_inner)? {
        if row.local() != "row" {
            continue;
        }
        let row_inner = row.inner.ok_or_else(|| invalid("row 缺少内容"))?;
        for element in xml::children(&sheet_xml, row_inner)? {
            if element.local() != "c" {
                continue;
            }
            let reference = element.attr("r").ok_or_else(|| invalid("单元格缺少 r"))?;
            let position = parse_cell_ref(&reference)?;
            let kind = element.attr("t").unwrap_or_default();
            let style = element.attr("s");
            let inner = element.inner.clone().unwrap_or(0..0);
            let value = match kind.as_str() {
                "s" => {
                    let v = xml::child(&sheet_xml, inner, "v")?
                        .and_then(|node| node.inner)
                        .ok_or_else(|| invalid("共享字符串单元格缺少 v"))?;
                    let raw = sheet_xml.get(v).unwrap_or("");
                    let unescaped = xml::unescape(raw)?;
                    let index = unescaped.parse::<usize>()?;
                    Cell::Text(
                        strings
                            .get(index)
                            .ok_or_else(|| invalid("共享字符串索引越界"))?
                            .clone(),
                    )
                }
                "b" => {
                    let v = xml::child(&sheet_xml, inner, "v")?
                        .and_then(|node| node.inner)
                        .ok_or_else(|| invalid("布尔单元格缺少 v"))?;
                    let raw = sheet_xml.get(v).unwrap_or("");
                    Cell::Boolean(raw.trim() == "1")
                }
                "inlineStr" => {
                    let text = match xml::child(&sheet_xml, inner, "is")? {
                        Some(is_node) => {
                            let is_inner = is_node.inner.unwrap_or(0..0);
                            xml::rich_text(&sheet_xml, is_inner)?
                        }
                        None => String::new(),
                    };
                    Cell::Text(text)
                }
                _ => {
                    let Some(v) = xml::child(&sheet_xml, inner, "v")? else {
                        cells.insert(position, (Cell::Empty, style));
                        continue;
                    };
                    let inner = v.inner.ok_or_else(|| invalid("数字单元格缺少内容"))?;
                    let raw = sheet_xml.get(inner).unwrap_or("");
                    let unescaped = xml::unescape(raw)?;
                    Cell::Number(unescaped.parse::<f64>()?)
                }
            };
            cells.insert(position, (value, style));
        }
    }
    Ok(cells)
}

#[test]
fn xlsx_roundtrip_keeps_coordinates_types_and_draft_markers() -> TestResult {
    let sheets = vec![
        Sheet {
            name: "物料清单".to_owned(),
            rows: vec![
                vec![
                    Cell::Empty,
                    Cell::Text("名称".to_owned()),
                    Cell::Text("数量".to_owned()),
                    Cell::Text("启用".to_owned()),
                ],
                vec![
                    Cell::Empty,
                    Cell::Text("垫片".to_owned()),
                    Cell::Number(42.5),
                    Cell::Boolean(true),
                ],
                vec![
                    Cell::Text("=SUM(A1:A2)".to_owned()),
                    Cell::Empty,
                    Cell::Number(-3.0),
                    Cell::Boolean(false),
                ],
            ],
        },
        Sheet {
            name: "参数".to_owned(),
            rows: vec![vec![Cell::Text(
                "很长很长的中文内容用于测试自然列宽".to_owned(),
            )]],
        },
    ];
    let bytes = write_xlsx(&sheets)?;
    let names = zip_names(&bytes)?;
    assert!(names.iter().any(|name| name == "xl/workbook.xml"));
    assert!(names.iter().any(|name| name == "xl/worksheets/sheet1.xml"));
    assert!(names.iter().any(|name| name == "xl/worksheets/sheet2.xml"));
    assert!(
        names
            .iter()
            .all(|name| !name.to_lowercase().contains("vbaproject"))
    );
    assert!(
        names
            .iter()
            .all(|name| !name.to_lowercase().contains("externallink"))
    );

    let package = Package::from_bytes(&bytes)?;
    for part in package.names() {
        if part.ends_with(".rels") {
            let rels = package.text(part)?;
            assert!(
                !rels.contains("TargetMode=\"External\""),
                "{part} 含外部关系"
            );
        }
        if part.ends_with(".xml") {
            let text = package.text(part)?;
            let mut reader = Reader::from_str(&text);
            loop {
                match reader.read_event() {
                    Ok(Event::Eof) => break,
                    Ok(_) => {}
                    Err(err) => return Err(invalid(&format!("{part} 不是有效 XML：{err}"))),
                }
            }
        }
    }
    let content_types = package.text("[Content_Types].xml")?;
    assert!(!content_types.to_lowercase().contains("macro"));

    let workbook = package.text("xl/workbook.xml")?;
    assert!(workbook.contains("物料清单"));
    assert!(workbook.contains("参数"));

    let cells = read_sheet(&package, "xl/worksheets/sheet1.xml")?;
    assert_eq!(
        cells.get(&(2, 2)).map(|(cell, _)| cell),
        Some(&Cell::Text("垫片".to_owned()))
    );
    assert_eq!(
        cells.get(&(2, 3)).map(|(cell, _)| cell),
        Some(&Cell::Number(42.5))
    );
    assert_eq!(
        cells.get(&(2, 4)).map(|(cell, _)| cell),
        Some(&Cell::Boolean(true))
    );
    assert_eq!(
        cells.get(&(3, 1)).map(|(cell, _)| cell),
        Some(&Cell::Text("=SUM(A1:A2)".to_owned()))
    );
    assert!(!cells.contains_key(&(2, 1)));
    assert!(!cells.contains_key(&(3, 2)));
    assert_eq!(
        cells.get(&(3, 3)).map(|(cell, _)| cell),
        Some(&Cell::Number(-3.0))
    );
    assert_eq!(
        cells.get(&(3, 4)).map(|(cell, _)| cell),
        Some(&Cell::Boolean(false))
    );

    let header_cell = cells
        .get(&(1, 2))
        .ok_or_else(|| invalid("缺少表头单元格"))?;
    assert!(header_cell.1.as_deref().is_some_and(|style| style != "0"));

    let sheet1_xml = package.text("xl/worksheets/sheet1.xml")?;
    assert!(!sheet1_xml.contains("<f>") && !sheet1_xml.contains("<f "));
    assert!(sheet1_xml.contains("草稿"));
    let styles = package.text("xl/styles.xml")?;
    assert!(styles.contains("<b/>"));

    let sheet2_xml = package.text("xl/worksheets/sheet2.xml")?;
    let mut has_wide_column = false;
    for col in xml::elements(&sheet2_xml, "col")? {
        if let Some(width) = col.attr("width")
            && width.parse::<f64>().is_ok_and(|value| value > 10.0)
        {
            has_wide_column = true;
        }
    }
    assert!(has_wide_column, "长中文内容应得到较宽的列");
    Ok(())
}

#[test]
fn write_xlsx_rejects_invalid_and_oversized_input() -> TestResult {
    assert_err(write_xlsx(&[]))?;
    assert_err(write_xlsx(&[Sheet {
        name: "坏/名".to_owned(),
        rows: Vec::new(),
    }]))?;
    assert_err(write_xlsx(&[
        Sheet {
            name: "重复".to_owned(),
            rows: Vec::new(),
        },
        Sheet {
            name: "重复".to_owned(),
            rows: Vec::new(),
        },
    ]))?;
    assert_err(write_xlsx(&[Sheet {
        name: "数字".to_owned(),
        rows: vec![vec![Cell::Number(f64::NAN)]],
    }]))?;
    assert_err(write_xlsx(&[Sheet {
        name: "数字".to_owned(),
        rows: vec![vec![Cell::Number(f64::INFINITY)]],
    }]))?;
    assert_err(write_xlsx(&[Sheet {
        name: "过长".to_owned(),
        rows: vec![vec![Cell::Text("x".repeat(32_768))]],
    }]))?;
    assert_err(write_xlsx(&[Sheet {
        name: "列溢出".to_owned(),
        rows: vec![vec![Cell::Empty; 16_385]],
    }]))?;
    Ok(())
}
