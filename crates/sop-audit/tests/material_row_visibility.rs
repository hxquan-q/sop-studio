use std::error::Error;

use sop_audit::cellref::CellRef;
use sop_audit::{Workbook, audit, read};
use sop_model::{
    CompanyLibrary, FieldRef, Layout, MaterialAttr, Page, Quantity, Source, SourceKind, Verdict,
};
use sop_writer::{BookSheetInput, Package, Template, builtin_layout, write_book, xml};

#[allow(dead_code)]
#[path = "../../sop-writer/tests/support/mod.rs"]
mod support;

type TestResult = Result<(), Box<dyn Error>>;
const SHARED: &str = "FIX-SHARED";
const SECOND_BOM_LINE: &str = "合成物料表!第 17 行";
const SECOND_SHEET: &str = "xl/worksheets/sheet2.xml";

fn fixture() -> Result<(Layout, Template, [Page; 2]), Box<dyn Error>> {
    let (layout, template) = builtin_layout("合成作业版式")?;
    let mut setup = support::page("OP-21", "工序一·准备", 1, support::tools())?;
    let mut check = support::page("OP-22", "工序二·检查", 2, support::tools())?;
    for page in [&mut setup, &mut check] {
        page.layout_id.clone_from(&layout.id);
        page.document.template_no.clone_from(&layout.template_no);
        page.panels.clear();
        page.callouts.clear();
        page.materials.remove(0);
    }
    setup.header.operation_name = "准备".into();
    setup.steps = vec!["核对标识。".into(), "清点配套件。".into()];
    setup.materials[0].seq = 1;
    setup.materials[0].part_no = SHARED.to_owned();
    setup.materials[0].qty_page = Quantity::Count { value: 2 };
    setup.materials[1].seq = 3;

    check.header.operation_name = "检查".into();
    check.steps = vec!["核对包装标识。".into(), "确认检测完成。".into()];
    check.materials[0].seq = 15;
    check.materials[0].part_no = SHARED.to_owned();
    check.materials[0].qty_page = Quantity::Count { value: 3 };
    check.materials[0].sources = vec![Source {
        kind: SourceKind::Bom,
        reference: SECOND_BOM_LINE.to_owned(),
        note: None,
    }];
    check.materials[1].seq = 1;
    Ok((layout, Template::open(&template)?, [setup, check]))
}

fn library(layout: &Layout) -> CompanyLibrary {
    CompanyLibrary {
        layouts: vec![layout.clone()],
        standards: Vec::new(),
        tools: Vec::new(),
        step_phrases: Vec::new(),
        standard_parts: Vec::new(),
        consumables: Vec::new(),
    }
}

fn write(
    layout: &Layout,
    template: &Template,
    pages: &[Page],
    hide_second: bool,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let sheets: Vec<_> = pages
        .iter()
        .enumerate()
        .map(|(index, page)| BookSheetInput {
            page,
            hidden: hide_second && index == 1,
        })
        .collect();
    Ok(write_book(template, layout, &sheets, &support::FixedMedia)?.to_bytes()?)
}

fn set_row_hidden(book: &[u8], row: u32, flag: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut pack = Package::from_bytes(book)?;
    let mut sheet = pack.text(SECOND_SHEET)?;
    let data = xml::child(
        &sheet,
        xml::root(&sheet)?.inner.ok_or("worksheet body")?,
        "sheetData",
    )?
    .and_then(|part| part.inner)
    .ok_or("worksheet data")?;
    let row_number = row.to_string();
    let row = xml::children(&sheet, data)?
        .into_iter()
        .find(|el| el.local() == "row" && el.attr("r").as_deref() == Some(row_number.as_str()))
        .ok_or("fixture row")?;
    let mut attrs = row.attrs.clone();
    attrs.retain(|(name, _)| xml::local(name) != "hidden");
    attrs.push(("hidden".to_owned(), flag.to_owned()));
    sheet.replace_range(
        row.start_tag.clone(),
        &xml::start_tag(&row.name, &attrs, row.inner.is_none()),
    );
    pack.set(SECOND_SHEET, sheet.into_bytes());
    Ok(pack.to_bytes()?)
}

#[test]
fn native_steps_bom_rows_and_visible_reordering_keep_their_own_quantities() -> TestResult {
    let (layout, template, pages) = fixture()?;
    let original = write(&layout, &template, &pages, false)?;
    let book = Workbook::open(&original)?;
    let a = book.sheet("工序一·准备")?;
    let b = book.sheet("工序二·检查")?;
    assert_eq!(
        read::cell(&a, CellRef::parse("A5")?),
        "1、核对标识。\n2、清点配套件。"
    );
    assert_eq!(
        read::cell(&b, CellRef::parse("A5")?),
        "1、核对包装标识。\n2、确认检测完成。"
    );
    assert_eq!(read::cell(&a, CellRef::parse("B28")?), SHARED);
    assert_eq!(read::cell(&a, CellRef::parse("I28")?), "2");
    assert_eq!(read::cell(&b, CellRef::parse("K30")?), SHARED);
    assert_eq!(read::cell(&b, CellRef::parse("R30")?), "3");
    assert!(read::cell(&b, CellRef::parse("K29")?).is_empty());
    assert_eq!(
        audit(&library(&layout), &pages, 1, &original)?.verdict,
        Verdict::Pass
    );

    let mut reordered = pages.clone();
    reordered[1].materials[0].seq = 1;
    reordered[1].materials[1].seq = 15;
    let moved = write(&layout, &template, &reordered, false)?;
    let result = audit(&library(&layout), &pages, 2, &moved)?;
    assert_eq!(result.verdict, Verdict::Pass, "{result:#?}");
    Ok(())
}

#[test]
fn hidden_populated_bom_row_is_not_a_visible_match_after_reordering() -> TestResult {
    let (layout, template, pages) = fixture()?;
    let mut reordered = pages.clone();
    reordered[1].materials[0].seq = 1;
    reordered[1].materials[1].seq = 15;
    let reordered = write(&layout, &template, &reordered, false)?;
    let hidden = set_row_hidden(&reordered, 28, "1")?;
    if let Some(out) = std::env::var_os("SOP_BOM_ROW_TEST_EXPORT") {
        let out = std::path::PathBuf::from(out);
        std::fs::write(out.join("fixture-visible-reordered.xlsx"), &reordered)?;
        std::fs::write(out.join("fixture-hidden-material.xlsx"), &hidden)?;
    }
    let displayed = Workbook::open(&hidden)?.sheet("工序二·检查")?;
    assert_eq!(read::cell(&displayed, CellRef::parse("B28")?), SHARED);
    assert_eq!(read::cell(&displayed, CellRef::parse("I28")?), "3");
    let result = audit(&library(&layout), &pages, 2, &hidden)?;
    assert_eq!(result.verdict, Verdict::Blocked, "{result:#?}");
    let [finding] = &result.findings[..] else {
        return Err(format!("Expected one scoped finding: {result:#?}").into());
    };
    assert_eq!(finding.page_id.as_deref(), Some("OP-22"));
    assert_eq!(
        finding.target,
        FieldRef::Material {
            part_no: SHARED.to_owned(),
            attr: MaterialAttr::PartNo,
        }
    );
    assert_eq!(finding.sources[0].reference, "工序二·检查!B28");
    assert_eq!(finding.sources[1].reference, SECOND_BOM_LINE);
    Ok(())
}

#[test]
fn hidden_spacers_and_intentionally_hidden_worksheets_remain_legal() -> TestResult {
    let (layout, template, pages) = fixture()?;
    let lib = library(&layout);
    let visible = write(&layout, &template, &pages, false)?;
    let with_spacer = set_row_hidden(&visible, 29, "true")?;
    let result = audit(&lib, &pages, 2, &with_spacer)?;
    assert_eq!(result.verdict, Verdict::Pass, "{result:#?}");

    let archived = write(&layout, &template, &pages, true)?;
    let archived = set_row_hidden(&archived, 30, "1")?;
    assert!(Workbook::open(&archived)?.sheet("工序二·检查")?.hidden);
    let result = audit(&lib, &pages, 3, &archived)?;
    assert_eq!(result.verdict, Verdict::Pass, "{result:#?}");
    Ok(())
}
