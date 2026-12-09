use std::error::Error;

use sop_audit::cellref::CellRef;
use sop_audit::workbook::{Grid as AuditGrid, ShapeKind};
use sop_audit::{Workbook, read};
use sop_model::{CompanyLibrary, FieldRef, Layout, Page, Quantity, Severity, Verdict};
use sop_writer::grid::Grid;
use sop_writer::{BookSheetInput, MediaSource, Template, WriteError, builtin_layout, write_book};

#[allow(dead_code)]
#[path = "../../sop-writer/tests/support/mod.rs"]
mod support;

type TestResult = Result<(), Box<dyn Error>>;
const FIRST_SLOT: &str = "O4:V26";
const SECOND_SLOT: &str = "W4:AD26";
const FIRST_IMAGE: &str = "media/fixture-alpha-r1.png";
const SECOND_IMAGE: &str = "media/fixture-beta-r2.png";

struct FixtureImages;

impl MediaSource for FixtureImages {
    fn load(&self, path: &str) -> sop_writer::Result<Vec<u8>> {
        match path {
            FIRST_IMAGE => Ok(FIRST_PNG.to_vec()),
            SECOND_IMAGE => Ok(SECOND_PNG.to_vec()),
            _ => Err(WriteError::InvalidPage(format!(
                "Unknown fixture image {path}"
            ))),
        }
    }
}

fn fixture() -> Result<(Layout, Template, [Page; 2]), Box<dyn Error>> {
    let (mut layout, master) = builtin_layout("Fixture instruction template")?;
    layout.map.panel_slots = vec![FIRST_SLOT.to_owned(), SECOND_SLOT.to_owned()];
    let grid = Grid::new(&layout.map.grid)?;
    let template = Template::open(&master)?;
    let mut first = support::page("OP-01", "Fixture setup", 1, support::tools())?;
    let mut second = support::page("OP-02", "Fixture check", 2, support::tools())?;
    for (page, name, step, part, route_index, image, slot) in [
        (
            &mut first,
            "Prepare fixture",
            "CHECK FIXTURE ALIGNMENT",
            "FIX-ALPHA",
            1,
            FIRST_IMAGE,
            FIRST_SLOT,
        ),
        (
            &mut second,
            "Inspect fixture",
            "VERIFY CLAMP POSITION",
            "FIX-BETA",
            3,
            SECOND_IMAGE,
            SECOND_SLOT,
        ),
    ] {
        page.layout_id.clone_from(&layout.id);
        page.document.template_no.clone_from(&layout.template_no);
        page.header.operation_name = name.to_owned();
        page.steps = vec![step.to_owned()];
        let mut material = page.materials.remove(1);
        material.seq = route_index;
        material.part_no = part.to_owned();
        material.name = name.to_owned();
        material.qty_page = Quantity::Count { value: route_index };
        page.materials = vec![material];
        page.panels[0].image = image.to_owned();
        page.panels[0].rect = grid.area(slot)?;
        page.callouts.clear();
    }
    Ok((layout, template, [first, second]))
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
    Ok(write_book(template, layout, &sheets, &FixtureImages)?.to_bytes()?)
}

#[test]
fn real_picture_moved_to_another_slot_blocks_only_its_operation() -> TestResult {
    let (layout, template, pages) = fixture()?;
    let lib = library(&layout);
    let original = write(&layout, &template, &pages)?;
    assert_eq!(
        sop_audit::audit(&lib, &pages, 1, &original)?.verdict,
        Verdict::Pass
    );

    let book = Workbook::open(&original)?;
    assert_eq!(book.sheet_names(), ["Fixture setup", "Fixture check"]);
    for (page, step, part_cell, part, qty_cell, qty) in [
        (
            &pages[0],
            "CHECK FIXTURE ALIGNMENT",
            "B28",
            "FIX-ALPHA",
            "I28",
            "1",
        ),
        (
            &pages[1],
            "VERIFY CLAMP POSITION",
            "B30",
            "FIX-BETA",
            "I30",
            "3",
        ),
    ] {
        let sheet = book.sheet(&page.sheet_name)?;
        assert!(!sheet.hidden);
        assert!(read::cell(&sheet, CellRef::parse("A5")?).contains(step));
        assert_eq!(read::cell(&sheet, CellRef::parse(part_cell)?), part);
        assert_eq!(read::cell(&sheet, CellRef::parse(qty_cell)?), qty);
        let pic = read::shape(&sheet, &page.panels[0].id).ok_or("Missing fixture picture")?;
        let ShapeKind::Pic { media: Some(path) } = &pic.kind else {
            return Err("Fixture picture did not embed media".into());
        };
        assert_eq!(
            book.part(path),
            Some(FixtureImages.load(&page.panels[0].image)?.as_slice())
        );
        let actual = pic.bounds(&AuditGrid::new(&layout.map.grid));
        assert_eq!(actual.x, i64::from(page.panels[0].rect.x));
    }

    let mut returned = pages.clone();
    returned[1].panels[0].rect = Grid::new(&layout.map.grid)?.area(FIRST_SLOT)?;
    let moved = write(&layout, &template, &returned)?;
    if let Some(out) = std::env::var_os("SOP_PANEL_SLOT_TEST_EXPORT") {
        let out = std::path::PathBuf::from(out);
        std::fs::write(out.join("fixture-operations.xlsx"), &original)?;
        std::fs::write(out.join("fixture-moved-picture.xlsx"), &moved)?;
    }
    let changed = Workbook::open(&moved)?.sheet("Fixture check")?;
    let pic = read::shape(&changed, &pages[1].panels[0].id).ok_or("Missing moved picture")?;
    assert!(matches!(pic.kind, ShapeKind::Pic { media: Some(_) }));
    let expected_key = format!("{}:panel:{}:slot", pages[1].id, pages[1].panels[0].id);
    let report = sop_audit::audit(&lib, &pages, 2, &moved)?;
    assert_eq!(report.verdict, Verdict::Blocked, "{report:#?}");
    assert_eq!(report.findings.len(), 1, "{report:#?}");
    let finding = &report.findings[0];
    assert_eq!(finding.id, expected_key);
    assert_eq!(finding.page_id.as_deref(), Some(pages[1].id.as_str()));
    assert_eq!(
        finding.target,
        FieldRef::Panel {
            id: pages[1].panels[0].id.clone()
        }
    );
    assert_eq!(finding.severity, Severity::Blocking);
    assert_eq!(finding.expected.as_deref(), Some(SECOND_SLOT));
    assert_eq!(finding.actual.as_deref(), Some(FIRST_SLOT));
    assert_eq!(finding.sources[0].reference, "Fixture check!O4");
    Ok(())
}

#[test]
fn resize_inside_its_own_slot_stays_valid() -> TestResult {
    let (layout, template, pages) = fixture()?;
    let mut revised = pages.clone();
    let panel = &mut revised[1].panels[0].rect;
    panel.x += 19_050;
    panel.y += 19_050;
    panel.cx -= 38_100;
    panel.cy -= 38_100;
    let report = sop_audit::audit(
        &library(&layout),
        &pages,
        2,
        &write(&layout, &template, &revised)?,
    )?;
    assert_eq!(report.verdict, Verdict::Pass, "{report:#?}");
    Ok(())
}

const FIRST_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x08, 0x08, 0x02, 0x00, 0x00, 0x00, 0x4b, 0x6d, 0x29,
    0xdc, 0x00, 0x00, 0x00, 0x1b, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xf5, 0xeb, 0x17,
    0xbf, 0x43, 0x15, 0x26, 0xc9, 0x80, 0x55, 0xf4, 0xd7, 0xaf, 0x5f, 0x0c, 0x83, 0x52, 0x07, 0x00,
    0x65, 0x9a, 0x76, 0xe1, 0xb3, 0xd4, 0x13, 0x1f, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44,
    0xae, 0x42, 0x60, 0x82,
];

const SECOND_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x08, 0x08, 0x02, 0x00, 0x00, 0x00, 0x4b, 0x6d, 0x29,
    0xdc, 0x00, 0x00, 0x00, 0x1b, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xf5, 0xeb, 0x57,
    0xa1, 0x85, 0x00, 0x26, 0xc9, 0x80, 0x55, 0xf4, 0xd7, 0xaf, 0x5f, 0x0c, 0x83, 0x52, 0x07, 0x00,
    0xb7, 0x0b, 0x74, 0xe1, 0x7c, 0x2d, 0x7d, 0x6f, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44,
    0xae, 0x42, 0x60, 0x82,
];
