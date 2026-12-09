use std::error::Error;

use sop_model::{Layout, Page, Quantity, TableColumn};
use sop_writer::{
    BookSheetInput, BookView, Package, Template, WriteError, builtin_layout, write_book,
};

#[allow(dead_code)]
#[path = "support/mod.rs"]
mod support;

type TestResult = Result<(), Box<dyn Error>>;

fn fixture() -> Result<(Layout, Template, Page), Box<dyn Error>> {
    let (layout, master) = builtin_layout("Quantity fixture template")?;
    let template = Template::open(&master)?;
    let mut page = support::page("OP-07", "Fixture quantities", 1, support::tools())?;
    page.layout_id.clone_from(&layout.id);
    page.document.template_no.clone_from(&layout.template_no);
    page.steps = vec!["CHECK MATERIAL QUANTITY".into()];
    page.panels.clear();
    page.callouts.clear();
    page.materials.remove(0);
    page.materials[0].seq = 1;
    page.materials[0].part_no = "FIX-01".into();
    page.materials[0].name = "Fixture component".into();
    page.materials[0].qty_page = Quantity::Count { value: 2 };
    page.materials[1].seq = 13;
    page.materials[1].part_no = "FIX-13".into();
    page.materials[1].name = "Fixture adhesive".into();
    page.materials[1].qty_page = Quantity::Measured {
        value: 0.75,
        unit: "g".into(),
    };
    Ok((layout, template, page))
}

fn workbook(layout: &Layout, template: &Template, page: &Page) -> sop_writer::Result<Package> {
    write_book(
        template,
        layout,
        &[BookSheetInput {
            page,
            hidden: false,
        }],
        &support::FixedMedia,
    )
}

#[test]
fn sparse_bom_row_requires_quantity_mapping_in_its_own_group() -> TestResult {
    let (mut layout, template, page) = fixture()?;
    layout.map.materials.groups[1].retain(|column| column.attr != TableColumn::Qty);
    match workbook(&layout, &template, &page) {
        Err(WriteError::InvalidPage(message)) => {
            assert!(message.contains("OP-07"), "{message}");
            assert!(message.contains("物料序号 13"), "{message}");
            assert!(message.contains("第 2 组"), "{message}");
            assert!(message.contains("数量"), "{message}");
        }
        Err(error) => return Err(error.into()),
        Ok(book) => {
            let loaded = BookView::open(&book.to_bytes()?)?;
            let sheet = loaded.sheet(&page.sheet_name)?;
            return Err(format!(
                "Writer succeeded without the used material quantity: B28={:?}, I28={:?}, K28={:?}, R28={:?}",
                sheet.text("B28")?,
                sheet.text("I28")?,
                sheet.text("K28")?,
                sheet.text("R28")?
            )
            .into());
        }
    }
    Ok(())
}

#[test]
fn mapped_sparse_material_and_unused_group_remain_valid() -> TestResult {
    let (mut layout, template, mut page) = fixture()?;
    let complete = workbook(&layout, &template, &page)?;
    let loaded = BookView::open(&complete.to_bytes()?)?;
    let sheet = loaded.sheet(&page.sheet_name)?;
    assert_eq!(sheet.text("B28")?.as_deref(), Some("FIX-01"));
    assert_eq!(sheet.text("I28")?.as_deref(), Some("2"));
    assert_eq!(sheet.text("K28")?.as_deref(), Some("FIX-13"));
    assert_eq!(sheet.text("R28")?.as_deref(), Some("0.75g"));
    assert!(sheet.text("B29")?.is_none());
    assert!(
        sheet
            .text("A5")?
            .is_some_and(|step| step.contains("CHECK MATERIAL QUANTITY"))
    );

    page.materials.truncate(1);
    layout.map.materials.groups[1].retain(|column| column.attr != TableColumn::Qty);
    let shorter = workbook(&layout, &template, &page)?;
    let loaded = BookView::open(&shorter.to_bytes()?)?;
    let sheet = loaded.sheet(&page.sheet_name)?;
    assert_eq!(sheet.text("I28")?.as_deref(), Some("2"));
    assert!(sheet.text("K28")?.is_none());
    Ok(())
}
