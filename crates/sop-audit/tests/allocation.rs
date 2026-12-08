//! 跨工序 BOM 用量对账：各工序页文件里的本工序用量按料号加总，对照受控 BOM 的整机用量。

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
type Line = (u32, &'static str, Option<Quantity>, Source);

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

fn bom_source(row: u32) -> Source {
    Source {
        kind: SourceKind::Bom,
        reference: format!("第{row}行"),
        note: None,
    }
}

/// M-002 分在两行共 8 件；胶按克计量，M-010 未定额，都不对账。
fn bom() -> Vec<Line> {
    [
        (6, "M-002", Some(Quantity::Count { value: 4 })),
        (
            7,
            "C-003",
            Some(Quantity::Measured {
                value: 1.0,
                unit: "g".into(),
            }),
        ),
        (9, "M-002", Some(Quantity::Count { value: 4 })),
        (10, "M-010", None),
    ]
    .into_iter()
    .map(|(row, part, qty)| (row, part, qty, bom_source(row)))
    .collect()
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
        .map(|(row, part_no, qty, source)| BomRow {
            row: *row,
            part_no,
            qty_product: qty.as_ref(),
            source,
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

#[test]
fn usage_short_of_bom_total_needs_review() -> TestResult {
    let mut bom = bom();
    bom.push((
        11,
        "M-011",
        Some(Quantity::Count { value: 2 }),
        bom_source(11),
    ));
    let result = audit(&pages(None)?, &bom)?;
    let got: Vec<_> = result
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
        .collect();
    assert_eq!(
        got,
        [
            ("bom:6:allocation", Severity::Review, Some("8"), Some("4")),
            ("bom:11:allocation", Severity::Review, Some("2"), Some("0")),
        ]
    );
    assert_eq!(result.verdict, Verdict::NeedsReview);
    Ok(())
}
