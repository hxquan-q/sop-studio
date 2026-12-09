use std::error::Error;

use sop_model::{Layout, Page};
use sop_writer::{
    BookSheetInput, BookView, Package, Template, WriteError, builtin_layout, write_book,
};

#[allow(dead_code)]
#[path = "support/mod.rs"]
mod support;

type TestResult = Result<(), Box<dyn Error>>;
const CELL_LIMIT: usize = 32_767;

fn fixture() -> Result<(Layout, Template, Page), Box<dyn Error>> {
    let (layout, master) = builtin_layout("作业文本边界测试")?;
    let template = Template::open(&master)?;
    let mut page = support::page("OP-31", "工序一·检验", 1, support::tools())?;
    page.layout_id.clone_from(&layout.id);
    page.document.template_no.clone_from(&layout.template_no);
    page.panels.clear();
    page.callouts.clear();
    Ok((layout, template, page))
}

fn instructions(size: usize) -> String {
    "核对工装状态并记录检验结果。"
        .chars()
        .cycle()
        .take(size)
        .collect()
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
fn overlong_numbered_step_is_not_exported_as_an_excel_cell() -> TestResult {
    let (layout, template, mut page) = fixture()?;
    // 工序文本写入时还会追加 1、这一编号前缀。
    page.steps = vec![instructions(CELL_LIMIT - 1)];
    let printed = format!("1、{}", page.steps[0]);
    assert_eq!(printed.chars().count(), CELL_LIMIT + 1);
    let mut other = rust_xlsxwriter::Workbook::new();
    assert!(matches!(
        other.add_worksheet().write_string(4, 0, &printed),
        Err(rust_xlsxwriter::XlsxError::MaxStringLengthExceeded)
    ));
    match workbook(&layout, &template, &page) {
        Err(WriteError::CellTextTooLong {
            page_id,
            cell,
            limit,
        }) => {
            assert_eq!(page_id, "OP-31");
            assert_eq!(cell.to_string(), "A5");
            assert_eq!(limit, CELL_LIMIT);
        }
        Err(error) => return Err(error.into()),
        Ok(book) => {
            let bytes = book.to_bytes()?;
            if let Some(out) = std::env::var_os("SOP_CELL_CAPACITY_TEST_EXPORT") {
                std::fs::write(
                    std::path::PathBuf::from(out).join("over-limit.xlsx"),
                    &bytes,
                )?;
            }
            let reloaded = BookView::open(&bytes)?;
            let cell = reloaded
                .sheet(&page.sheet_name)?
                .text("A5")?
                .ok_or("missing A5")?;
            return Err(format!(
                "Writer accepted {} characters in {}!A5; the other XLSX writer rejected the same content",
                cell.chars().count(),
                page.sheet_name,
            ).into());
        }
    }
    Ok(())
}

#[test]
fn exact_character_limit_keeps_numbered_text_without_byte_counting() -> TestResult {
    let (layout, template, mut page) = fixture()?;
    page.steps = vec![instructions(CELL_LIMIT - 2)];
    let printed = format!("1、{}", page.steps[0]);
    let bytes = workbook(&layout, &template, &page)?.to_bytes()?;
    if let Some(out) = std::env::var_os("SOP_CELL_CAPACITY_TEST_EXPORT") {
        std::fs::write(std::path::PathBuf::from(out).join("at-limit.xlsx"), &bytes)?;
    }
    let book = BookView::open(&bytes)?;
    let sheet = book.sheet(&page.sheet_name)?;
    assert_eq!(sheet.text("A5")?.as_deref(), Some(printed.as_str()));
    assert_eq!(printed.chars().count(), CELL_LIMIT);
    assert!(printed.len() > CELL_LIMIT);
    Ok(())
}
