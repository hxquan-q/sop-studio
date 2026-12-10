//! 跨工序 BOM 用量对账：各工序页文件里的本工序用量按料号加总，对照受控 BOM 的整机用量；
//! 分层 BOM 里被整件装入的组件之下、或由子件预制的组件本身不报缺料。

#[path = "../../sop-writer/tests/support/mod.rs"]
mod support;

use std::error::Error;

use serde_json::{Value, json};
use sop_audit::BomRow;
use sop_model::{
    AuditResult, CompanyLibrary, FieldOverride, FieldRef, HeaderField, MaterialAttr, Page, Project,
    Quantity, Severity, Source, SourceKind, Verdict,
};
use sop_writer::{BookSheetInput, write_book};
use support::{FixedMedia, layout, page, template, tools};

type TestResult = Result<(), Box<dyn Error>>;

struct Line {
    row: u32,
    sequence: &'static str,
    parent: Option<&'static str>,
    part_no: &'static str,
    qty: Option<Quantity>,
    source: Source,
}

fn line(
    row: u32,
    sequence: &'static str,
    parent: Option<&'static str>,
    part_no: &'static str,
    qty: Option<u32>,
) -> Line {
    Line {
        row,
        sequence,
        parent,
        part_no,
        qty: qty.map(|value| Quantity::Count { value }),
        source: bom_source(row),
    }
}

fn library() -> Result<CompanyLibrary, Box<dyn Error>> {
    let mut lib: CompanyLibrary = serde_json::from_value(json!({
        "layouts": [], "standards": [], "tools": [], "stepPhrases": [],
        "standardParts": [], "consumables": []
    }))?;
    lib.layouts.push(layout()?);
    Ok(lib)
}

fn project() -> Result<Project, Box<dyn Error>> {
    let op = |id: &str, kind: &str| {
        json!({"id": id, "code": id, "name": "装配支架", "kind": kind, "keyStation": false,
               "noNewMaterial": false, "state": {"kind": "draft"}})
    };
    Ok(serde_json::from_value(json!({
        "id": "demo", "name": "示例产品", "model": "M-1", "revision": "V1.00",
        "route": [op("OP1", "prefabrication"), op("OP2", "assembly")],
        "book": [], "views": [], "datums": [], "substitutions": []
    }))?)
}

fn material(seq: u32, part_no: &str, qty: Value, role: Value) -> Value {
    json!({"seq": seq, "partNo": part_no, "name": "物料", "qtyPage": qty,
           "occurrences": [], "sources": [], "role": role})
}

fn count(value: u32) -> Value {
    json!({"kind": "count", "value": value})
}

fn glue() -> Value {
    json!({"kind": "measured", "value": 0.5, "unit": "g"})
}

fn direct() -> Value {
    json!({"kind": "direct"})
}

/// 防护要求已由工程师裁定、可以放行的导入页面。
fn op_page(id: &str, sheet: &str, materials: Vec<Value>) -> Result<Page, Box<dyn Error>> {
    let mut p = page(id, sheet, 1, tools())?;
    p.materials = serde_json::from_value(Value::Array(materials))?;
    for (field, on) in [
        (HeaderField::Hsf, p.header.hsf),
        (HeaderField::Esd, p.header.esd),
    ] {
        p.overrides.push(FieldOverride {
            field: FieldRef::Header { field },
            before: String::new(),
            after: if on { "勾选" } else { "未勾选" }.into(),
            basis: Source {
                kind: SourceKind::Engineer,
                reference: "工艺裁定".into(),
                note: None,
            },
            revision: 1,
        });
    }
    Ok(p)
}

/// 预制工序 OP1 装 4 件 M-002；OP2 整件装入 OP1 的预制件，再装 `op2_m002` 件 M-002。
fn pages(op2_m002: Option<u32>) -> Result<Vec<Page>, Box<dyn Error>> {
    let mut op2 = vec![material(
        1,
        "OP1",
        count(2),
        json!({"kind": "restated", "fromOperation": "OP1"}),
    )];
    if let Some(n) = op2_m002 {
        op2.push(material(2, "M-002", count(n), direct()));
    }
    op2.push(material(3, "C-003", glue(), json!({"kind": "consumable"})));
    Ok(vec![
        op_page(
            "OP1",
            "工序一",
            vec![
                material(1, "M-002", count(4), direct()),
                material(2, "C-003", glue(), json!({"kind": "consumable"})),
            ],
        )?,
        op_page("OP2", "工序二", op2)?,
    ])
}

/// 在第 `index` 页末尾加一行直接用料。
fn with_part(
    mut pages: Vec<Page>,
    index: usize,
    part_no: &str,
    qty: u32,
) -> Result<Vec<Page>, Box<dyn Error>> {
    let seq = pages[index]
        .materials
        .iter()
        .map(|m| m.seq)
        .max()
        .unwrap_or(0)
        + 1;
    pages[index].materials.push(serde_json::from_value(material(
        seq,
        part_no,
        count(qty),
        direct(),
    ))?);
    Ok(pages)
}

fn bom_source(row: u32) -> Source {
    Source {
        kind: SourceKind::Bom,
        reference: format!("第{row}行"),
        note: None,
    }
}

/// M-002 分在两行共 8 件；胶按克计量，M-010 未定额，都不对账。
fn bom() -> Vec<Line> {
    vec![
        line(6, "1", None, "M-002", Some(4)),
        Line {
            qty: Some(Quantity::Measured {
                value: 1.0,
                unit: "g".into(),
            }),
            ..line(7, "2", None, "C-003", None)
        },
        line(9, "3", None, "M-002", Some(4)),
        line(10, "4", None, "M-010", None),
    ]
}

fn audit(pages: &[Page], bom: &[Line]) -> Result<AuditResult, Box<dyn Error>> {
    let layout = layout()?;
    let sheets: Vec<BookSheetInput<'_>> = pages
        .iter()
        .map(|page| BookSheetInput {
            page,
            hidden: false,
        })
        .collect();
    let bytes = write_book(&template(&layout)?, &layout, &sheets, &FixedMedia)?.to_bytes()?;
    let rows: Vec<BomRow<'_>> = bom
        .iter()
        .map(|l| BomRow {
            sheet: None,
            row: l.row,
            sequence: l.sequence,
            parent_sequence: l.parent,
            part_no: l.part_no,
            qty_product: l.qty.as_ref(),
            source: &l.source,
        })
        .collect();
    Ok(sop_audit::audit_ingested(
        &library()?,
        &project()?,
        pages,
        &[],
        &rows,
        1,
        &bytes,
    )?)
}

fn summary(result: &AuditResult) -> Vec<(&str, Severity, Option<&str>, Option<&str>)> {
    result
        .findings
        .iter()
        .map(|f| {
            (
                f.id.as_str(),
                f.severity,
                f.expected.as_deref(),
                f.actual.as_deref(),
            )
        })
        .collect()
}

fn sheet_cell(at: &str) -> Source {
    Source {
        kind: SourceKind::ControlledSop,
        reference: at.into(),
        note: None,
    }
}

#[test]
fn usage_split_across_operations_matching_bom_passes() -> TestResult {
    let result = audit(&pages(Some(4))?, &bom())?;
    assert!(result.findings.is_empty(), "{:#?}", result.findings);
    assert_eq!(result.verdict, Verdict::Pass);
    Ok(())
}

#[test]
fn usage_over_bom_total_is_blocked() -> TestResult {
    let result = audit(&pages(Some(5))?, &bom())?;
    let ids: Vec<_> = result.findings.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(ids, ["bom:6:allocation"], "{:#?}", result.findings);
    let f = &result.findings[0];
    assert_eq!(f.severity, Severity::Blocking);
    assert_eq!(
        f.target,
        FieldRef::Material {
            part_no: "M-002".into(),
            attr: MaterialAttr::QtyProduct
        }
    );
    assert_eq!(
        (f.expected.as_deref(), f.actual.as_deref()),
        (Some("8"), Some("9"))
    );
    assert_eq!(
        f.sources,
        [
            bom_source(6),
            bom_source(9),
            sheet_cell("工序一!C5"),
            sheet_cell("工序二!C6"),
        ]
    );
    assert_eq!(result.verdict, Verdict::Blocked);
    Ok(())
}

/// 同料号的用量按 BOM 行序先分给前面的行，缺口记在第一条没分足的行上。
#[test]
fn usage_short_of_bom_total_needs_review() -> TestResult {
    let mut bom = bom();
    bom.push(line(11, "5", None, "M-011", Some(2)));
    let result = audit(&pages(None)?, &bom)?;
    assert_eq!(
        summary(&result),
        [
            ("bom:9:allocation", Severity::Review, Some("8"), Some("4")),
            ("bom:11:allocation", Severity::Review, Some("2"), Some("0")),
        ]
    );
    assert_eq!(result.verdict, Verdict::NeedsReview);
    Ok(())
}

/// 包材按 1/52 台分摊：单位与 BOM 相同的用量计入，漏分时按原单位报缺。
#[test]
fn measured_usage_is_reconciled_in_its_own_unit() -> TestResult {
    let share = 1.0 / 52.0;
    let mut bom = bom();
    bom.push(Line {
        qty: Some(Quantity::Measured {
            value: share,
            unit: "PC".into(),
        }),
        ..line(12, "6", None, "B-005", None)
    });
    let mut packed = pages(Some(4))?;
    packed[1].materials.push(serde_json::from_value(material(
        4,
        "B-005",
        json!({"kind": "measured", "value": share, "unit": "PC"}),
        direct(),
    ))?);
    let result = audit(&packed, &bom)?;
    assert!(result.findings.is_empty(), "{:#?}", result.findings);

    let result = audit(&pages(Some(4))?, &bom)?;
    assert_eq!(
        summary(&result),
        [(
            "bom:12:allocation",
            Severity::Review,
            Some("0.019230769230769232PC"),
            Some("0PC")
        )]
    );
    Ok(())
}

/// 数量格写成“4个”的行只记位置，不计入加总。
#[test]
fn quantity_cell_that_is_not_an_integer_is_not_counted() -> TestResult {
    let mut pages = pages(Some(4))?;
    for m in &mut pages[1].materials {
        if m.part_no == "M-002" {
            m.qty_page = Quantity::Measured {
                value: 4.0,
                unit: "个".into(),
            };
        }
    }
    let result = audit(&pages, &bom())?;
    assert_eq!(
        summary(&result),
        [("bom:9:allocation", Severity::Review, Some("8"), Some("4"))]
    );
    assert_eq!(
        result.findings[0].sources,
        [
            bom_source(6),
            bom_source(9),
            sheet_cell("工序一!C5"),
            sheet_cell("工序二!C6"),
        ]
    );
    Ok(())
}

/// 外购组件 A-100 在 OP2 整件装入，它下面两层子件都不再单独分料。
#[test]
fn parts_inside_a_purchased_assembly_installed_whole_are_covered() -> TestResult {
    let mut bom = bom();
    bom.extend([
        line(12, "6", None, "A-100", Some(1)),
        line(13, "6.1", Some("6"), "A-101", Some(2)),
        line(14, "6.1.1", Some("6.1"), "A-102", Some(2)),
    ]);
    let result = audit(&with_part(pages(Some(4))?, 1, "A-100", 1)?, &bom)?;
    assert!(result.findings.is_empty(), "{:#?}", result.findings);
    assert_eq!(result.verdict, Verdict::Pass);

    let result = audit(&pages(Some(4))?, &bom)?;
    assert_eq!(
        summary(&result),
        [
            ("bom:12:allocation", Severity::Review, Some("1"), Some("0")),
            ("bom:13:allocation", Severity::Review, Some("2"), Some("0")),
            ("bom:14:allocation", Severity::Review, Some("2"), Some("0")),
        ]
    );
    Ok(())
}

/// 自制组件 P-200 由预制工序 OP1 用子件装成，OP2 以预制件带入；未定额的子行不影响判断。
#[test]
fn assembly_prefabricated_from_its_children_is_covered() -> TestResult {
    let mut bom = bom();
    bom.extend([
        line(12, "6", None, "P-200", Some(2)),
        line(13, "6.1", Some("6"), "P-201", Some(4)),
        line(14, "6.2", Some("6"), "P-202", None),
    ]);
    let result = audit(&with_part(pages(Some(4))?, 0, "P-201", 4)?, &bom)?;
    assert!(result.findings.is_empty(), "{:#?}", result.findings);
    assert_eq!(result.verdict, Verdict::Pass);

    let result = audit(&with_part(pages(Some(4))?, 0, "P-201", 3)?, &bom)?;
    assert_eq!(
        summary(&result),
        [
            ("bom:12:allocation", Severity::Review, Some("2"), Some("0")),
            ("bom:13:allocation", Severity::Review, Some("4"), Some("3")),
        ]
    );
    Ok(())
}

/// 螺钉 S-300 一份在组件第 12 行之下（4 件），另一份是独立的第 14 行（2 件）。
fn shared_screw(assembly: &'static str) -> Vec<Line> {
    let mut bom = bom();
    bom.extend([
        line(12, "6", None, assembly, Some(1)),
        line(13, "6.1", Some("6"), "S-300", Some(4)),
        line(14, "7", None, "S-300", Some(2)),
    ]);
    bom
}

/// 外购组件整件装入后，组件里的螺钉不计入应分用量；独立行多分即重复分料。
#[test]
fn shared_part_under_a_purchased_assembly_counts_only_the_standalone_row() -> TestResult {
    let bom = shared_screw("A-100");
    let installed = |screws| {
        with_part(
            with_part(pages(Some(4))?, 1, "A-100", 1)?,
            0,
            "S-300",
            screws,
        )
    };

    let result = audit(&installed(2)?, &bom)?;
    assert!(result.findings.is_empty(), "{:#?}", result.findings);
    assert_eq!(result.verdict, Verdict::Pass);

    let result = audit(&installed(5)?, &bom)?;
    assert_eq!(
        summary(&result),
        [(
            "bom:14:allocation",
            Severity::Blocking,
            Some("2"),
            Some("5")
        )]
    );
    let excluded = Source {
        note: Some("随第12行整件装入，不计入应分用量".into()),
        ..bom_source(13)
    };
    assert_eq!(
        result.findings[0].sources,
        [excluded, bom_source(14), sheet_cell("工序一!G5")]
    );
    assert_eq!(result.verdict, Verdict::Blocked);
    Ok(())
}

/// 自制组件的螺钉在预制工序分足，组件以预制件带入；独立行缺的 2 件记在第 14 行。
#[test]
fn shared_part_under_a_prefabricated_assembly_reports_the_missing_standalone_row() -> TestResult {
    let bom = shared_screw("P-200");
    let result = audit(&with_part(pages(Some(4))?, 0, "S-300", 4)?, &bom)?;
    assert_eq!(
        summary(&result),
        [("bom:14:allocation", Severity::Review, Some("6"), Some("4"))]
    );
    Ok(())
}
