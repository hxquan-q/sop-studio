//! 验证路线、BOM、实例路径和候选报告；运行 `cargo test -p sop-ingest --test synthetic`。

use std::{error::Error, fs, io::Write, path::Path};

use serde_json::json;
use sop_ingest::{
    Alias, MatchBasis, Occurrence, ProjectMeta, import_project, investigate_project, match_bom,
    read_bom, read_defined_occurrences, read_occurrences, read_route, read_workbook_declarations,
    reference_directory,
};
use sop_model::{
    DeclaredVariantComparison, FieldRef, OperationKind, Quantity, Source, SourceKind, WorkState,
};
use zip::{ZipWriter, write::SimpleFileOptions};

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn placement_index_binds_the_name_chain_but_not_the_candidate_order() -> TestResult {
    let left = ["左座".to_owned(), "销".to_owned()];
    let right = ["右座".to_owned(), "销".to_owned()];
    let a = ("1/2", "销", left.as_slice());
    let b = ("3/4", "销", right.as_slice());
    let hash = sop_ingest::placement_index_sha256([a, b])?;
    assert_eq!(hash, sop_ingest::placement_index_sha256([b, a, b])?);
    assert_ne!(
        hash,
        sop_ingest::placement_index_sha256([(a.0, a.1, b.2), b])?
    );
    Ok(())
}

#[test]
fn equal_component_labels_cannot_hide_a_swapped_pair_of_placements() -> TestResult {
    let placement = |id: u64, x: i32| {
        json!({
            "id": id, "component": 2, "name": "销",
            "transform": [[1,0,0,0],[0,1,0,0],[0,0,1,0],[x,0,0,1]]
        })
    };
    let digest = |children: serde_json::Value| {
        sop_ingest::placement_transforms_sha256(&json!({
            "components": [{"id": 1, "children": children}, {"id": 2}]
        }))
    };
    let original = digest(json!([placement(4, -5), placement(5, 5)]))?;
    assert_eq!(
        original,
        digest(json!([placement(5, 5), placement(4, -5)]))?
    );
    assert_ne!(
        original,
        digest(json!([placement(4, 5), placement(5, -5)]))?
    );
    assert!(digest(json!([placement(4, 5), placement(4, -5)])).is_err());
    Ok(())
}

fn workbook(path: &Path, sheet: &str, sheet_data: &str) -> TestResult {
    workbook_sheets(path, &[(sheet, sheet_data)])
}

fn workbook_sheets(path: &Path, sheets: &[(&str, &str)]) -> TestResult {
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
    const DOCUMENT: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const WORKBOOK: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let mut sheet_parts = String::new();
    let mut sheet_tags = String::new();
    let mut relationships = String::new();
    for (i, (sheet, _)) in sheets.iter().enumerate() {
        let n = i + 1;
        sheet_parts.push_str(&format!(r#"<Override PartName="/xl/worksheets/sheet{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#));
        sheet_tags.push_str(&format!(
            r#"<sheet name="{sheet}" sheetId="{n}" r:id="rId{n}"/>"#
        ));
        relationships.push_str(&format!(r#"<Relationship Id="rId{n}" Type="{DOCUMENT}/worksheet" Target="worksheets/sheet{n}.xml"/>"#));
    }
    let parts = format!(
        r#"<Types xmlns="{PACKAGE}/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>{sheet_parts}</Types>"#
    );
    let root = format!(
        r#"<Relationships xmlns="{PACKAGE}/relationships"><Relationship Id="rId1" Type="{DOCUMENT}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
    );
    let book = format!(
        r#"<workbook xmlns="{WORKBOOK}" xmlns:r="{DOCUMENT}"><sheets>{sheet_tags}</sheets></workbook>"#
    );
    let relationships = format!(
        r#"<Relationships xmlns="{PACKAGE}/relationships">{relationships}</Relationships>"#
    );
    let mut zip = ZipWriter::new(fs::File::create(path)?);
    for (name, content) in [
        ("[Content_Types].xml", parts),
        ("_rels/.rels", root),
        ("xl/workbook.xml", book),
        ("xl/_rels/workbook.xml.rels", relationships),
    ] {
        zip.start_file(name, SimpleFileOptions::default())?;
        zip.write_all(content.as_bytes())?;
    }
    for (i, (_, data)) in sheets.iter().enumerate() {
        zip.start_file(
            format!("xl/worksheets/sheet{}.xml", i + 1),
            SimpleFileOptions::default(),
        )?;
        write!(
            zip,
            r#"<worksheet xmlns="{WORKBOOK}"><sheetData>{data}</sheetData></worksheet>"#
        )?;
    }
    zip.finish()?;
    Ok(())
}

fn text(cell: &str, value: &str) -> String {
    format!(r#"<c r="{cell}" t="inlineStr"><is><t>{value}</t></is></c>"#)
}

fn number(cell: &str, value: &str) -> String {
    format!(r#"<c r="{cell}"><v>{value}</v></c>"#)
}

fn row(n: u32, values: &[String]) -> String {
    format!("<row r=\"{n}\">{}</row>", values.concat())
}

#[test]
fn chinese_header_aliases_and_piece_units_survive_snapshot_reads() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("bom.xlsx");
    let cells = |n, values: [&str; 10]| {
        let fields = ('A'..='J')
            .zip(values)
            .map(|(col, value)| text(&format!("{col}{n}"), value))
            .collect::<Vec<_>>();
        row(n, &fields)
    };
    for (part, name, spec, drawing, unit) in [
        (
            "SAP 新物料编码",
            "物料描述（名称＋规格）",
            "规格",
            "图号",
            "件",
        ),
        ("SAP物料编码", "物料描述", "规格型号", "图纸编号", "pcs"),
        ("物料编码", "名称规格", "物料规格", "图号", "EA"),
        ("物料编号", "物料名称", "规格", "图纸编号", "台"),
        ("料号", "物料描述", "规格", "图号", "个"),
    ] {
        let header = [
            "\u{feff}层级序号",
            part,
            name,
            spec,
            drawing,
            "数量",
            "单位",
            "位号",
            "关键物料",
            "备注",
        ];
        let parent = ["1", "A", "底座", "", "", "2", "块", "", "", ""];
        let child = [
            "1.1", "B", "压板", "薄", "图甲", "3", unit, "左", "是", "配对",
        ];
        let sheet = [cells(1, header), cells(2, parent), cells(3, child)].concat();
        workbook(&path, "生产物料清单", &sheet)?;
        let (book, digest) = sop_ingest::read_bom_snapshot(&path)?;
        assert_eq!(book, read_bom(&path)?);
        assert_eq!(digest, sop_ingest::file_sha256(&path)?);
        let [parent, line] = &book.lines[..] else {
            return Err("应读出两行物料".into());
        };
        assert_eq!(parent.sequence, "1");
        assert_eq!(line.sequence, "1.1");
        assert_eq!(line.parent_sequence.as_deref(), Some("1"));
        assert_eq!(line.part_no, "B");
        assert_eq!(line.name, "压板");
        assert_eq!(line.specification.as_deref(), Some("薄"));
        assert_eq!(line.drawing_no.as_deref(), Some("图甲"));
        assert_eq!(line.qty_product, Some(Quantity::Count { value: 6 }));
        assert_eq!(line.position.as_deref(), Some("左"));
        assert!(line.key_material);
        assert_eq!(line.remark.as_deref(), Some("配对"));
    }
    Ok(())
}

#[test]
fn snapshot_reads_legacy_xls_and_bounds_the_file_before_parsing() -> TestResult {
    let legacy = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/fixtures/legacy-production-bom.xls");
    let (book, digest) = sop_ingest::read_bom_snapshot(&legacy)?;
    assert_eq!(book, read_bom(&legacy)?);
    assert_eq!(digest, sop_ingest::file_sha256(&legacy)?);

    let dir = tempfile::tempdir()?;
    let oversized = dir.path().join("oversized.xlsx");
    fs::File::create(&oversized)?.set_len((64 << 20) + 1)?;
    assert!(matches!(sop_ingest::read_bom_snapshot(&oversized),
        Err(sop_ingest::IngestError::Invalid(message)) if message.contains("64 MB")));
    Ok(())
}

#[test]
fn secondary_bom_parent_comes_from_the_explicit_part_not_revision_metadata() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("secondary-bom.xlsx");
    let header = |n| {
        row(
            n,
            &[
                text(&format!("A{n}"), "序号"),
                text(&format!("B{n}"), "料号"),
                text(&format!("C{n}"), "物料描述"),
                text(&format!("D{n}"), "数量"),
                text(&format!("E{n}"), "单位"),
            ],
        )
    };
    let material = |n, seq, part, qty| {
        row(
            n,
            &[
                text(&format!("A{n}"), seq),
                text(&format!("B{n}"), part),
                text(&format!("C{n}"), "合成物料"),
                number(&format!("D{n}"), qty),
                text(&format!("E{n}"), "件"),
            ],
        )
    };
    let main = [
        header(1),
        material(2, "1", "PART-A", "1"),
        material(3, "2", "PART-B", "1"),
    ]
    .concat();
    let version = || row(1, &[text("A1", "版本: PART-B")]);
    let cases = [
        (
            "同格料号",
            [version(), row(2, &[text("A2", "料号：PART-A")])].concat(),
            Some(2),
        ),
        (
            "分格料号",
            [
                version(),
                row(2, &[text("A2", "料 号:"), text("C2", "part-a")]),
            ]
            .concat(),
            Some(2),
        ),
        (
            "无冒号标签",
            [
                version(),
                row(2, &[text("A2", "SAP 物料编码"), text("B2", "PART-A")]),
            ]
            .concat(),
            Some(2),
        ),
        (
            "空料号",
            [
                version(),
                row(2, &[text("A2", "料号：")]),
                row(3, &[text("A3", "PART-B")]),
            ]
            .concat(),
            None,
        ),
        (
            "找不到明示料号",
            [version(), row(2, &[text("A2", "料号：MISSING")])].concat(),
            None,
        ),
        (
            "冲突料号",
            [
                row(1, &[text("A1", "料号:PART-A")]),
                row(2, &[text("A2", "物料编号:PART-B")]),
            ]
            .concat(),
            None,
        ),
        (
            "无标签旧表",
            [version(), row(2, &[text("A2", "PART-A")])].concat(),
            Some(2),
        ),
        (
            "旧表多候选",
            row(1, &[text("A1", "PART-A"), text("B1", "PART-B")]),
            None,
        ),
        ("只有版本", version(), None),
        (
            "空模板键与真实声明",
            [
                row(1, &[text("A1", "料号:")]),
                row(2, &[text("A2", "物料编号:PART-A")]),
                row(3, &[text("A3", "物料编码:part-a")]),
            ]
            .concat(),
            Some(2),
        ),
    ];
    for (name, metadata, expected) in cases {
        let secondary = metadata + &header(4) + &material(5, "1", "SCREW-C", "2");
        workbook_sheets(&path, &[("生产物料清单", &main), (name, &secondary)])?;
        let book = read_bom(&path)?;
        let (snapshot, digest) = sop_ingest::read_bom_snapshot(&path)?;
        assert_eq!(snapshot, book);
        assert_eq!(digest, sop_ingest::file_sha256(&path)?);
        assert_eq!(book.lines.len(), 2);
        let [sheet] = &book.sheets[..] else {
            return Err("应保留一张副表".into());
        };
        assert_eq!(sheet.parent_row, expected, "{name}: {:?}", sheet.fields);
        assert_eq!(sheet.error, None);
        assert!(sheet.fields.iter().all(|field| !field.value.is_empty()));
        if name == "分格料号" {
            assert!(
                sheet
                    .fields
                    .iter()
                    .any(|field| field.label.as_deref() == Some("料号")
                        && field.value == "part-a"
                        && field.cell == "C2")
            );
        }
        assert_eq!(sheet.lines.len(), 1);
        assert_eq!(sheet.lines[0].part_no, "SCREW-C");
        assert_eq!(
            sheet.lines[0].qty_product,
            Some(Quantity::Count { value: 2 })
        );
        assert_eq!(sheet.lines[0].source.reference, format!("{name}第5行"));
    }

    let repeated = main + &material(4, "3", "PART-A", "1");
    let secondary =
        row(1, &[text("A1", "料号:PART-A")]) + &header(4) + &material(5, "1", "SCREW-C", "2");
    workbook_sheets(
        &path,
        &[("生产物料清单", &repeated), ("同料号不同主行", &secondary)],
    )?;
    let book = read_bom(&path)?;
    assert_eq!(book.sheets[0].parent_row, None, "重复主行不可随意选择其一");
    assert_eq!(book.sheets[0].lines.len(), 1);
    Ok(())
}

#[test]
fn equal_revisions_do_not_mask_explicit_workbook_variant_differences() -> TestResult {
    let dir = tempfile::tempdir()?;
    let bom = dir.path().join("bom.xlsx");
    let reference = dir.path().join("reference.xlsx");
    let cover = |variant: &str| {
        [
            row(3, &[text("A3", "修订号"), text("B3", "R01")]),
            row(5, &[text("A5", "工艺变体"), text("B5", variant)]),
        ]
        .concat()
    };
    workbook(&bom, "封面", &cover("表面处理甲"))?;
    workbook(&reference, "来源信息", &cover("表面处理乙"))?;
    let bom = read_workbook_declarations(&bom)?;
    let sop = read_workbook_declarations(&reference)?;
    assert_eq!(bom.revision.as_ref().ok_or("BOM revision")?.value, "R01");
    assert_eq!(sop.revision.as_ref().ok_or("SOP revision")?.value, "R01");
    assert_eq!(
        bom.compare_variant(&sop),
        DeclaredVariantComparison::Different
    );
    let src = sop.process_variant.as_ref().ok_or("variant evidence")?;
    assert_eq!(
        (src.value.as_str(), src.sheet.as_str(), src.cell.as_str()),
        ("表面处理乙", "来源信息", "B5")
    );
    assert_eq!(
        bom.compare_variant(&bom),
        DeclaredVariantComparison::SameDeclaration
    );
    Ok(())
}

#[test]
fn variant_declarations_do_not_guess_from_titles_inline_specs_or_formula_results() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("表面处理甲-R01.xlsx");
    workbook(
        &path,
        "来源信息",
        &[
            row(1, &[text("A1", "修订"), text("B1", "R01")]),
            row(2, &[text("A2", "工艺变体"), text("B2", "表面处理甲")]),
        ]
        .concat(),
    )?;
    let known = read_workbook_declarations(&path)?;
    let one_label = |value: String| row(2, &[text("A2", "工艺变体"), value]);
    let formula = r#"<c r="B2" t="str"><f>"表面处理甲"</f><v>表面处理甲</v></c>"#;
    for (sheet, sample) in [
        ("A01", one_label(text("B2", "表面处理甲"))),
        ("封面", row(2, &[text("A2", "表面处理"), text("B2", "甲")])),
        ("封面", one_label(text("B2", "N/A"))),
        ("封面", one_label(number("B2", "2"))),
        ("封面", one_label(formula.into())),
        (
            "封面",
            [
                one_label(text("B2", "表面处理甲")),
                row(3, &[text("A3", "工艺变体"), text("B3", "表面处理乙")]),
            ]
            .concat(),
        ),
        (
            "封面",
            row(35, &[text("A35", "工艺变体"), text("B35", "表面处理甲")]),
        ),
    ] {
        workbook(&path, sheet, &sample)?;
        let other = read_workbook_declarations(&path)?;
        assert_eq!(other.process_variant, None, "{sheet}: {sample}");
        assert_eq!(
            known.compare_variant(&other),
            DeclaredVariantComparison::Unknown
        );
    }
    Ok(())
}

fn bom_fixture(path: &Path) -> TestResult {
    workbook(
        path,
        "生产物料清单",
        &[
            row(3, &[text("A3", "受控物料")]),
            row(
                5,
                &[
                    text("B5", "SAP新物料编码"),
                    text("C5", "序号"),
                    text("D5", "物料描述（名称＋规格）"),
                    text("E5", "数量"),
                    text("F5", "单位"),
                    text("G5", "位号"),
                    text("H5", "关键物料"),
                    text("I5", "替换物料"),
                ],
            ),
            row(
                6,
                &[
                    text("B6", "GROUP"),
                    number("C6", "1"),
                    text("D6", "子装配"),
                    number("E6", "2"),
                    text("F6", "PC"),
                ],
            ),
            row(
                7,
                &[
                    text("B7", "BACKUP"),
                    text("C7", "1.B"),
                    text("D7", "外壳"),
                    number("E7", "3"),
                    text("F7", "PC"),
                ],
            ),
            row(
                8,
                &[
                    number("B8", "9000"),
                    text("C8", "1B.1"),
                    text("D8", "固定环\\prt7.321-A Ro"),
                    number("E8", "1"),
                    text("F8", "PC"),
                    text("G8", "J5"),
                    text("H8", "★"),
                    text("I8", "DO_NOT_IMPORT"),
                ],
            ),
            row(
                9,
                &[
                    text("B9", "GLUE"),
                    number("C9", "2"),
                    text("D9", "胶"),
                    text("E9", "1/4"),
                    text("F9", "m"),
                ],
            ),
            row(
                10,
                &[
                    text("B10", "FITTING"),
                    number("C10", "3"),
                    text("D10", "附件"),
                    text("E10", "\\"),
                    text("F10", "PC"),
                ],
            ),
            row(
                11,
                &[
                    text("B11", "ALIAS"),
                    number("C11", "4"),
                    text("D11", "连接体"),
                    number("E11", "1"),
                    text("F11", "PC"),
                ],
            ),
            row(
                12,
                &[
                    text("B12", "ALT"),
                    number("C12", "5"),
                    text("D12", "替换环\\PRT.7321-A"),
                    number("E12", "2"),
                    text("F12", "PC"),
                ],
            ),
            row(
                13,
                &[
                    text("B13", "BARE"),
                    number("C13", "6"),
                    text("D13", "固定件\\PRT.7321"),
                    number("E13", "3"),
                    text("F13", "PC"),
                ],
            ),
            row(15, &[text("C15", "注：结构件须填写图纸号")]),
        ]
        .concat(),
    )
}

fn assembly() -> serde_json::Value {
    json!([{
        "components": [
            {"id": 0, "parent": null, "name": "Root", "bodies": [], "children": [
                {"id": 2, "component": 80, "name": "Group:1"},
                {"id": 3, "component": 80, "name": "Group:2"},
                {"id": 4, "component": 90, "name": "connector:1"},
                {"id": 5, "component": 91, "name": "PRT7321-B:1"}
            ]},
            {"id": 80, "parent": 0, "name": "Group", "bodies": [], "children": [
                {"id": 6, "component": 89, "name": "PRT7321-A_V100:1"}
            ]},
            {"id": 89, "parent": 80, "name": "PRT7321-A_V100", "bodies": ["solid", "skin"], "children": []},
            {"id": 90, "parent": 0, "name": "connector", "bodies": ["metal"], "children": []},
            {"id": 91, "parent": 0, "name": "PRT7321-B", "bodies": ["ring"], "children": []}
        ]
    }, {"rows": []}])
}

#[test]
fn defined_occurrences_preserve_repeated_paths_and_the_original_payload() -> TestResult {
    let bytes = serde_json::to_vec(&assembly())?;
    let defined = read_defined_occurrences(&bytes)?;
    let paths: Vec<_> = defined
        .iter()
        .map(|(id, o)| (*id, o.occurrence_id.as_str()))
        .collect();
    assert_eq!(
        paths,
        [
            (80, "2"),
            (89, "2/6"),
            (80, "3"),
            (89, "3/6"),
            (90, "4"),
            (91, "5")
        ]
    );
    let original = read_occurrences(&bytes)?;
    assert!(defined.iter().map(|(_, o)| o).eq(&original));
    assert_eq!(
        serde_json::to_value(&original[1])?,
        json!({"occurrenceId":"2/6", "path":["Group:1", "PRT7321-A_V100:1"],
               "componentName":"PRT7321-A_V100", "bodies":["solid", "skin"], "subtreeBodyCount":2})
    );
    Ok(())
}

#[test]
fn export_version_allows_one_final_dash_without_losing_the_drawing_revision() -> TestResult {
    let dir = tempfile::tempdir()?;
    let bom = dir.path().join("bom.xlsx");
    bom_fixture(&bom)?;
    let lines: Vec<_> = read_bom(&bom)?
        .lines
        .into_iter()
        .filter(|line| matches!(line.row, 12 | 13))
        .collect();
    for (label, revision_a, bare) in [
        ("PRT7321-A_V100-:1", Some(1), Some(3)),
        ("PRT7321-B_V100-", Some(3), Some(3)),
        ("PRT7321_V2-", Some(3), Some(1)),
        ("PRT7321_V2--", None, None),
        ("PRT7321_V2-_copy", None, None),
        ("PRT7321_V2-A", None, None),
        ("PRT7321_V2.", None, None),
        ("PRT7321_12-", None, None),
        ("PRT7321_V2-15", None, None),
    ] {
        let occurrence = Occurrence {
            occurrence_id: "1".into(),
            path: vec![label.into()],
            component_name: label.into(),
            bodies: vec![],
            subtree_body_count: 0,
        };
        let (report, _) = match_bom(&lines, &[occurrence], &[]);
        let ranks: Vec<_> = report
            .lines
            .iter()
            .map(|line| line.candidates.first().map(|candidate| candidate.rank))
            .collect();
        assert_eq!(ranks, [revision_a, bare], "{label}");
    }
    Ok(())
}

#[test]
fn separate_specification_and_inline_dimensions_are_not_inferred_drawings() -> TestResult {
    let dir = tempfile::tempdir()?;
    let bom = dir.path().join("bom.xlsx");
    let cells = |n, values: [&str; 7]| {
        let cells = ["A", "B", "C", "D", "E", "F", "G"]
            .into_iter()
            .zip(values)
            .map(|(col, value)| text(&format!("{col}{n}"), value))
            .collect::<Vec<_>>();
        row(n, &cells)
    };
    let sheet = [
        cells(
            1,
            [
                "序号",
                "料号",
                "物料名称",
                "规格型号",
                "数量",
                "单位",
                "图号",
            ],
        ),
        cells(2, ["1", "A", "螺钉", "M10x20", "1", "PC", ""]),
        cells(3, ["2", "B", "螺钉\\M2.5X20", "", "1", "PC", ""]),
        cells(4, ["3", "C", "螺钉\\M10x20\\PT-8562", "", "1", "PC", ""]),
        cells(5, ["4", "D", "垫片", "", "1", "PC", "M10x20"]),
    ]
    .concat();
    workbook(&bom, "生产物料清单", &sheet)?;
    let lines = read_bom(&bom)?.lines;
    assert_eq!(lines[0].specification.as_deref(), Some("M10x20"));
    assert_eq!(lines[1].specification.as_deref(), Some("M2.5X20"));
    assert!(lines[0].drawing_no.is_none() && lines[1].drawing_no.is_none());
    assert_eq!(lines[2].drawing_no.as_deref(), Some("PT-8562"));
    assert_eq!(lines[3].drawing_no.as_deref(), Some("M10x20"));
    Ok(())
}

#[test]
fn investigation_keeps_bom_and_matching_without_inventing_a_route() -> TestResult {
    let dir = tempfile::tempdir()?;
    let bom = dir.path().join("bom.xlsx");
    let route = dir.path().join("route.csv");
    let cells = |n, values: [&str; 5]| {
        let cells = ["A", "B", "C", "D", "E"]
            .into_iter()
            .zip(values)
            .map(|(col, value)| text(&format!("{col}{n}"), value))
            .collect::<Vec<_>>();
        row(n, &cells)
    };
    let sheet = |part: &str| {
        [
            row(1, &[text("A1", "版本：R1")]),
            cells(2, ["序号", "料号", "物料描述", "数量", "单位"]),
            cells(3, ["1", part, "连接体", "2", "PC"]),
        ]
        .concat()
    };
    let main = sheet("MAIN");
    let aux = sheet("AUX");
    workbook_sheets(&bom, &[("生产物料清单", &main), ("调试物料单", &aux)])?;
    let meta = ProjectMeta {
        id: "P".into(),
        name: "试验项目".into(),
        model: String::new(),
        revision: "1".into(),
    };
    let bytes = serde_json::to_vec(&assembly())?;
    let aliases = [Alias {
        from: "connector".into(),
        to: "MAIN".into(),
        source: Source {
            kind: SourceKind::CompanyStandard,
            reference: "别名登记第1条".into(),
            note: None,
        },
    }];
    let draft = investigate_project(meta.clone(), &bom, &bytes, &aliases)?;
    assert!(draft.project.route.is_empty() && draft.project.book.is_empty());
    assert!(draft.allocations.is_empty());
    assert_eq!(draft.bom[0].part_no, "MAIN");
    assert_eq!(draft.bom_fields[0].value, "R1");
    assert_eq!(draft.bom_sheets[0].lines[0].part_no, "AUX");
    assert_eq!(draft.matches.lines.len(), 1);
    assert_eq!(draft.matches.lines[0].candidates[0].occurrence_id, "4");
    assert!(draft.findings.iter().any(|item| item.id == "bom:3:count"));
    assert!(import_project(meta.clone(), &route, &bom, &bytes, &aliases).is_err());
    fs::write(&route, "工序号,工序名称\nA01,\n")?;
    assert!(import_project(meta, &route, &bom, &bytes, &aliases).is_err());
    Ok(())
}

#[test]
fn preserves_bom_quantities_and_does_not_allocate_candidates() -> TestResult {
    let dir = tempfile::tempdir()?;
    let route = dir.path().join("route.csv");
    let bom = dir.path().join("bom.xlsx");
    fs::write(
        &route,
        "工序路线表\n工序名称,物料(编码 名称 数量),工序号,关键工序,工序类别,无新增投料\n\"预制,固定环\",禁止作答案,A001,是,,否\n检验,禁止作答案,A002,否,检验,是\n",
    )?;
    bom_fixture(&bom)?;
    let source = Source {
        kind: SourceKind::CompanyStandard,
        reference: "别名登记第1条".into(),
        note: None,
    };
    let aliases = [Alias {
        from: "Connector".into(),
        to: "alias".into(),
        source: source.clone(),
    }];
    let draft = import_project(
        ProjectMeta {
            id: "P".into(),
            name: "试验项目".into(),
            model: "D70".into(),
            revision: "1".into(),
        },
        &route,
        &bom,
        &serde_json::to_vec(&assembly())?,
        &aliases,
    )?;
    let mut problems = Vec::new();
    let read_again = read_route(&route)?;
    if draft.project.name != "试验项目"
        || draft.project.route != read_again.operations
        || !draft.allocations.is_empty()
        || draft.project.route[0].kind != OperationKind::Other
        || draft.project.route[0].name != "预制,固定环"
        || !draft.project.route[0].key_station
        || !matches!(draft.project.route[1].state, WorkState::Draft)
        || !draft.findings.iter().any(|item| {
            matches!(&item.target, FieldRef::Operation { operation_id } if operation_id == "A001")
                && item.sources[0].reference == "第3行"
        })
    {
        problems.push("路线内容、工序状态、来源或稳定 ID 不正确");
    }
    let ring = draft
        .bom
        .iter()
        .find(|item| item.part_no == "9000")
        .ok_or("找不到数字料号")?;
    if ring.row != 8
        || ring.position.as_deref() != Some("J5")
        || !ring.key_material
        || ring.parent_sequence.as_deref() != Some("1.B")
        || ring.qty_product != Some(Quantity::Count { value: 6 })
        || ring.source.reference != "第8行"
        || draft.bom.iter().any(|item| item.part_no == "DO_NOT_IMPORT")
    {
        problems.push("表格行号、主体料号、位号或分级用量有误");
    }
    let observed = |part: &str| {
        draft
            .bom
            .iter()
            .find(|line| line.part_no == part)
            .map(|line| line.qty_product.clone())
    };
    if observed("GLUE")
        != Some(Some(Quantity::Measured {
            value: 0.25,
            unit: "m".into(),
        }))
        || observed("FITTING") != Some(None)
    {
        problems.push("分数或缺省用量语义有误");
    }
    let candidates = &draft
        .matches
        .lines
        .iter()
        .find(|line| line.row == ring.row)
        .ok_or("未报告固定环")?
        .candidates;
    if candidates.iter().map(|item| item.occurrence_id.as_str()).collect::<Vec<_>>() != ["2/6", "3/6"]
        || candidates.iter().any(|item| item.body_count != 2 || item.rank != 1)
        || !draft.matches.unmatched_occurrences.iter().any(|item| item.occurrence_id == "2")
        || !draft.matches.lines.iter().flat_map(|line| &line.candidates).any(
            |item| matches!(&item.basis, MatchBasis::ControlledAlias { alias } if alias.source == source)
        )
    {
        problems.push("重复子装配没有正确展开，或图号、别名及异版图号处理有误");
    }
    if !draft
        .findings
        .iter()
        .any(|item| item.id == "bom:13:drawing-variant")
        || !draft
            .matches
            .lines
            .iter()
            .find(|line| line.row == 13)
            .is_some_and(|line| {
                line.candidates.len() == 3
                    && line.candidates.iter().all(|candidate| {
                        matches!(
                            candidate.basis,
                            MatchBasis::Drawing {
                                needs_confirmation: true,
                                ..
                            }
                        )
                    })
            })
    {
        problems.push("基础图号没有给出异版候选，或跳过了必要的版次确认");
    }
    if !draft.findings.iter().any(|item| {
        item.id == "bom:8:count"
            && item.expected.as_deref() == Some("6")
            && item.actual.as_deref() == Some("2")
    }) || !draft
        .findings
        .iter()
        .any(|item| item.id == "bom:8:ambiguous")
    {
        problems.push("未报告实物数量差异，或把 2 实例、4 几何体当作相同口径");
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    Ok(())
}

fn directory_book(path: &Path, tail: &[String]) -> TestResult {
    let head = [
        row(
            2,
            &[
                text("B2", "工序号"),
                text("C2", "工序名称"),
                text("D2", "工序号"),
                text("E2", "工序名称"),
            ],
        ),
        row(
            3,
            &[
                text("B3", "A01"),
                text("C3", "装配"),
                text("D3", "A03"),
                text("E3", "检验"),
            ],
        ),
        row(4, &[text("B4", "A02"), text("C4", "紧固")]),
    ];
    workbook(path, "目录", &[head.concat(), tail.concat()].concat())
}

fn small_bom(path: &Path, tail: &[String]) -> TestResult {
    let head = [
        row(
            1,
            &[
                text("A1", "序号"),
                text("B1", "SAP新物料编码"),
                text("C1", "物料描述（名称＋规格）"),
                text("D1", "数量"),
                text("E1", "单位"),
            ],
        ),
        row(
            2,
            &[
                number("A2", "1"),
                text("B2", "P1"),
                text("C2", "外壳"),
                number("D2", "1"),
                text("E2", "PC"),
            ],
        ),
    ];
    workbook(
        path,
        "生产物料清单",
        &[head.concat(), tail.concat()].concat(),
    )
}

#[test]
fn table_notes_end_directory_and_bom_but_bad_rows_still_fail() -> TestResult {
    let dir = tempfile::tempdir()?;
    let sop = dir.path().join("sop.xlsx");
    let bom = dir.path().join("bom.xlsx");
    let note = || row(6, &[text("B6", "注：关键工位加粗")]);
    let mut problems = Vec::new();
    directory_book(
        &sop,
        &[
            note(),
            row(8, &[text("A8", "V1.00"), text("C8", "初始版本")]),
        ],
    )?;
    let codes: Vec<_> = reference_directory(&sop)?
        .operations
        .into_iter()
        .map(|op| op.code)
        .collect();
    if codes != ["A01", "A02", "A03"] {
        problems.push("备注和版本记录之前的工序没有按列组读出");
    }
    for (case, tail) in [
        ("目录末行缺名称却被丢弃", vec![row(5, &[text("B5", "A04")])]),
        (
            "目录末行工序号非法却被丢弃",
            vec![row(5, &[text("B5", "10#"), text("C5", "清洁")])],
        ),
        (
            "目录备注之后的工序被丢弃",
            vec![note(), row(7, &[text("B7", "A04"), text("C7", "包装")])],
        ),
    ] {
        directory_book(&sop, &tail)?;
        if reference_directory(&sop).is_ok() {
            problems.push(case);
        }
    }
    small_bom(&bom, &[row(3, &[text("A3", "注：结构件须填写图纸号")])])?;
    if read_bom(&bom)?.lines.len() != 1 {
        problems.push("BOM 表尾备注没有结束物料表");
    }
    for (case, tail) in [
        (
            "BOM 末行缺料号和描述却被丢弃",
            vec![row(
                3,
                &[number("A3", "2"), number("D3", "1"), text("E3", "PC")],
            )],
        ),
        (
            "BOM 备注之后的物料被丢弃",
            vec![
                row(3, &[text("A3", "注：结构件须填写图纸号")]),
                row(
                    4,
                    &[
                        number("A4", "2"),
                        text("B4", "P2"),
                        text("C4", "盖板"),
                        number("D4", "1"),
                        text("E4", "PC"),
                    ],
                ),
            ],
        ),
    ] {
        small_bom(&bom, &tail)?;
        if read_bom(&bom).is_ok() {
            problems.push(case);
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    Ok(())
}

#[test]
fn reads_excel_route_and_rejects_duplicate_codes() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("route.xlsx");
    workbook(
        &path,
        "工艺路线",
        &[
            row(2, &[text("A2", "作业路线")]),
            row(
                4,
                &[
                    text("B4", "工序名称"),
                    text("C4", "工序号"),
                    text("D4", "关键工序"),
                ],
            ),
            row(
                5,
                &[text("B5", "冲孔"), text("C5", "CUT"), text("D5", "是")],
            ),
        ]
        .concat(),
    )?;
    let route = read_route(&path)?;
    let csv = dir.path().join("route.csv");
    fs::write(&csv, "工序号,工序名称\nX,工序甲\nX,工序乙\n")?;
    let mut problems = Vec::new();
    if route.operations.len() != 1
        || route.operations[0].id != "CUT"
        || !route.operations[0].key_station
    {
        problems.push("未正确读取 Excel 路线");
    }
    if !read_route(&csv).is_err_and(|e| e.to_string().contains("第3行")) {
        problems.push("重复工序号未标明物理行");
    }
    if !read_occurrences(b"{\"components\":[]}").is_err() {
        problems.push("装配树没有根实例却被接受");
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    Ok(())
}
