use std::error::Error;

use sop_audit::cellref::CellRef;
use sop_audit::{Workbook, audit, read};
use sop_model::{CompanyLibrary, FieldRef, Layout, MaterialAttr, Page, Quantity, Verdict};
use sop_writer::{BookSheetInput, Package, Template, builtin_layout, write_book, xml};

#[allow(dead_code)]
#[path = "../../sop-writer/tests/support/mod.rs"]
mod support;

type TestResult = Result<(), Box<dyn Error>>;
const SECOND_SHEET: &str = "xl/worksheets/sheet2.xml";

fn fixture() -> Result<(Layout, Template, [Page; 2]), Box<dyn Error>> {
    let (layout, template) = builtin_layout("Material quantity fixture")?;
    let mut first = support::page("OP-11", "Fixture setup", 1, support::tools())?;
    let mut second = support::page("OP-12", "Fixture check", 2, support::tools())?;
    for (page, step, unit, value, suffix) in [
        (&mut first, "CHECK GRAM QUANTITY", "g", 0.075, "A"),
        (&mut second, "CHECK KILOGRAM QUANTITY", "kg", 0.125, "B"),
    ] {
        page.layout_id.clone_from(&layout.id);
        page.document.template_no.clone_from(&layout.template_no);
        page.panels.clear();
        page.callouts.clear();
        page.steps = vec![step.to_owned()];
        page.materials.remove(0);
        page.materials[0].seq = 1;
        page.materials[0].part_no = format!("FIX-COUNT-{suffix}");
        page.materials[0].qty_page = Quantity::Count { value: 1 };
        page.materials[1].seq = 13;
        page.materials[1].part_no = format!("FIX-MEASURE-{suffix}");
        page.materials[1].qty_page = Quantity::Measured {
            value,
            unit: unit.to_owned(),
        };
    }
    Ok((layout, Template::open(&template)?, [first, second]))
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

fn write(layout: &Layout, template: &Template, pages: &[Page]) -> Result<Vec<u8>, Box<dyn Error>> {
    let sheets: Vec<_> = pages
        .iter()
        .map(|page| BookSheetInput {
            page,
            hidden: false,
        })
        .collect();
    Ok(write_book(template, layout, &sheets, &support::FixedMedia)?.to_bytes()?)
}

fn cell(sheet: &str, address: &str) -> Result<xml::Element, Box<dyn Error>> {
    let range = xml::root(sheet)?.inner.ok_or("Missing worksheet body")?;
    let data = xml::child(sheet, range, "sheetData")?
        .and_then(|element| element.inner)
        .ok_or("Missing worksheet cell data")?;
    for row in xml::children(sheet, data)? {
        if let Some(cells) = row.inner
            && let Some(element) = xml::children(sheet, cells)?
                .into_iter()
                .find(|el| el.local() == "c" && el.attr("r").as_deref() == Some(address))
        {
            return Ok(element);
        }
    }
    Err(format!("Material fixture cell {address} not found").into())
}

fn replace_piece(
    xlsx: &[u8],
    address: &str,
    kind: &str,
    formula: Option<&str>,
    value: &str,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut pack = Package::from_bytes(xlsx)?;
    let mut sheet = pack.text(SECOND_SHEET)?.to_owned();
    let current = cell(&sheet, address)?;
    let prefix = current.prefix();
    let mut attrs = current.attrs.clone();
    attrs.retain(|(name, _)| xml::local(name) != "t");
    attrs.push(("t".to_owned(), kind.to_owned()));
    let start = xml::start_tag(&current.name, &attrs, false);
    let formula = formula.map_or_else(String::new, |f| {
        format!("<{prefix}f>{}</{prefix}f>", xml::escape_text(f))
    });
    let replacement = format!(
        "{start}{formula}<{prefix}v>{}</{prefix}v></{}>",
        xml::escape_text(value),
        current.name
    );
    sheet.replace_range(current.span, &replacement);
    pack.set(SECOND_SHEET, sheet.into_bytes());
    Ok(pack.to_bytes()?)
}

#[test]
fn native_sheets_preserve_small_decimals_units_and_sparse_bom_rows() -> TestResult {
    let (layout, template, pages) = fixture()?;
    let bytes = write(&layout, &template, &pages)?;
    let book = Workbook::open(&bytes)?;
    let raw = Package::from_bytes(&bytes)?;
    assert_eq!(book.sheet_names(), ["Fixture setup", "Fixture check"]);
    for (index, page) in pages.iter().enumerate() {
        let sheet = book.sheet(&page.sheet_name)?;
        let part = format!("xl/worksheets/sheet{}.xml", index + 1);
        let part = raw.text(&part)?;
        let count = cell(&part, "I28")?;
        assert!(matches!(count.attr("t").as_deref(), None | Some("n")));
        assert_eq!(cell(&part, "R28")?.attr("t").as_deref(), Some("inlineStr"));
        assert_eq!(read::cell(&sheet, CellRef::parse("I28")?), "1");
        assert_eq!(
            read::cell(&sheet, CellRef::parse("R28")?),
            ["0.075g", "0.125kg"][index]
        );
        assert_eq!(
            read::cell(&sheet, CellRef::parse("K28")?),
            page.materials[1].part_no
        );
        assert_eq!(read::cell(&sheet, CellRef::parse("B29")?), "");
        assert!(read::cell(&sheet, CellRef::parse("A5")?).contains(&page.steps[0]));
    }
    let report = audit(&library(&layout), &pages, 1, &bytes)?;
    assert_eq!(report.verdict, Verdict::Pass, "{report:#?}");
    Ok(())
}

#[test]
fn matching_numeric_formula_passes_but_boolean_is_not_a_bom_count() -> TestResult {
    let (layout, template, pages) = fixture()?;
    let lib = library(&layout);
    let original = write(&layout, &template, &pages)?;
    let numeric = replace_piece(&original, "I28", "n", Some("1+0"), "1")?;
    let boolean = replace_piece(&original, "I28", "b", Some("1=1"), "1")?;
    if let Some(out) = std::env::var_os("SOP_BOM_CELL_TEST_EXPORT") {
        let out = std::path::PathBuf::from(out);
        std::fs::write(out.join("fixture-bom-literal.xlsx"), &original)?;
        std::fs::write(out.join("fixture-bom-number-formula.xlsx"), &numeric)?;
        std::fs::write(out.join("fixture-bom-boolean-formula.xlsx"), &boolean)?;
    }
    assert_eq!(audit(&lib, &pages, 2, &numeric)?.verdict, Verdict::Pass);

    for (bytes, label) in [
        (boolean, "TRUE"),
        (replace_piece(&original, "I28", "b", None, "1")?, "TRUE"),
        (
            replace_piece(&original, "I28", "b", Some("1=0"), "0")?,
            "FALSE",
        ),
    ] {
        let result = audit(&lib, &pages, 3, &bytes)?;
        assert_eq!(result.verdict, Verdict::Blocked, "{result:#?}");
        let [finding] = &result.findings[..] else {
            return Err(format!("One scoped quantity finding expected: {result:#?}").into());
        };
        assert_eq!(finding.page_id.as_deref(), Some("OP-12"));
        assert_eq!(
            finding.target,
            FieldRef::Material {
                part_no: "FIX-COUNT-B".to_owned(),
                attr: MaterialAttr::QtyPage,
            }
        );
        assert_eq!(finding.expected.as_deref(), Some("1"));
        assert_eq!(finding.actual.as_deref(), Some(label));
        assert_eq!(finding.sources[0].reference, "Fixture check!I28");
    }
    Ok(())
}

#[test]
fn changed_unit_and_missing_sparse_row_stay_scoped_to_their_operations() -> TestResult {
    let (layout, template, pages) = fixture()?;
    let mut returned = pages.clone();
    returned[0].materials[1].qty_page = Quantity::Measured {
        value: 0.075,
        unit: "kg".into(),
    };
    returned[1].materials.pop();
    let returned = write(&layout, &template, &returned)?;
    let report = audit(&library(&layout), &pages, 2, &returned)?;
    assert_eq!(report.verdict, Verdict::Blocked);
    assert_eq!(report.findings.len(), 2, "{report:#?}");
    assert_eq!(
        (
            report.findings[0].page_id.as_deref(),
            report.findings[0].expected.as_deref(),
            report.findings[0].actual.as_deref(),
        ),
        (Some("OP-11"), Some("0.075g"), Some("0.075kg"))
    );
    assert_eq!(
        (
            report.findings[1].page_id.as_deref(),
            report.findings[1].expected.as_deref(),
            report.findings[1].actual.as_deref(),
        ),
        (Some("OP-12"), Some("FIX-MEASURE-B"), None)
    );
    Ok(())
}
