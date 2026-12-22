//! 内置通用版式：生成母版和版式，再用它写一页读回核对。
//!
//! 运行：`cargo test -p sop-writer --test builtin`

#[allow(dead_code, reason = "共用辅助里的最小版式和旧工序表这里用不到")]
mod support;

use std::error::Error;

use sop_model::{Layout, Orientation, Page, Paper, SheetField};
use sop_writer::{BookSheetInput, BookView, Template, WriteError, builtin_layout, write_book};
use support::{FixedMedia, page, tools};

type TestResult = Result<(), Box<dyn Error>>;

const SHEET: &str = "模板";

/// 共用的页面样例，改用内置版式。
fn sample(layout: &Layout) -> Result<Page, Box<dyn Error>> {
    let mut page = page("OP2", "工序二", 1, tools())?;
    page.layout_id = layout.id.clone();
    Ok(page)
}

#[test]
fn builtin_layout_registers_the_sheet_it_draws() -> TestResult {
    let (layout, bytes) = builtin_layout(SHEET)?;
    assert_eq!(
        (
            layout.id.as_str(),
            layout.name.as_str(),
            layout.template_no.as_str()
        ),
        ("a3-landscape", "通用 A3 横版", "A3-L-01")
    );
    assert_eq!(
        (layout.paper, layout.orientation),
        (Paper::A3, Orientation::Landscape)
    );
    assert!(layout.template_file.is_empty(), "母版位置由调用方填");
    let map = &layout.map;
    assert_eq!(map.print_area, "A1:AD39");
    assert_eq!(map.panel_slots, ["O4:AD26"]);
    assert_eq!(
        (
            map.grid.max_digit_width_px,
            map.grid.columns_emu.len(),
            map.grid.rows_emu.len()
        ),
        (7, 30, 39)
    );
    assert!(map.fields.iter().all(|f| f.field != SheetField::TemplateNo));
    assert_eq!(
        (
            map.materials.first_row,
            map.materials.rows,
            map.materials.groups.len()
        ),
        (28, 12, 2)
    );
    assert_eq!((map.tools.rows, map.history.rows), (12, 4));
    let shapes: Vec<&str> = map.checkboxes.iter().map(|c| c.shape.as_str()).collect();
    assert_eq!(shapes, ["Chk_hsf_yes", "Chk_esd_yes", "Chk_keyStation_yes"]);

    Template::open(&bytes)?;
    let master = BookView::open(&bytes)?;
    assert_eq!(master.sheet_names(), [SHEET]);
    let sheet = master.sheet(SHEET)?;
    assert_eq!(sheet.text("A1")?.as_deref(), Some("作业指导书"));
    assert_eq!(sheet.text("A39")?.as_deref(), Some("12"), "静态序号");
    assert_eq!(sheet.text("I1")?, None, "受管格留空");

    let (again, same) = builtin_layout(SHEET)?;
    assert_eq!(again, layout);
    assert_eq!(same, bytes, "母版按内容命名，两次生成要得到同样的字节");
    Ok(())
}

#[test]
fn builtin_template_writes_a_page_that_reads_back() -> TestResult {
    let (layout, bytes) = builtin_layout(SHEET)?;
    let template = Template::open(&bytes)?;
    let page = sample(&layout)?;
    let pkg = write_book(
        &template,
        &layout,
        &[BookSheetInput {
            page: &page,
            hidden: false,
        }],
        &FixedMedia,
    )?;

    let book = BookView::open(&pkg.to_bytes()?)?;
    let s = book.sheet("工序二")?;
    let cell = |field: SheetField| {
        layout
            .map
            .fields
            .iter()
            .find(|f| f.field == field)
            .map(|f| f.cell.as_str())
            .ok_or("版式没有登记这个字段")
    };
    assert_eq!(cell(SheetField::Product)?, "I1");
    assert_eq!(s.text("I1")?.as_deref(), Some("示例产品"));
    assert_eq!(cell(SheetField::OperationName)?, "I2");
    assert_eq!(s.text("I2")?.as_deref(), Some("装配支架"));
    assert_eq!(s.text("S1")?.as_deref(), Some("OP2"));
    assert_eq!(s.text("S2")?.as_deref(), Some("第1页 共2页"));
    assert_eq!(s.text("A5")?.as_deref(), Some("1、拧紧螺钉\n2、检查间隙"));
    assert_eq!(s.text("G1")?.as_deref(), Some("产品"), "母版的标签原样保留");

    assert_eq!(s.text("B28")?.as_deref(), Some("【OP1】"));
    assert_eq!(s.text("E28")?.as_deref(), Some("预制组件"));
    assert_eq!(s.text("I28")?.as_deref(), Some("2"));
    assert_eq!(s.text("B29")?.as_deref(), Some("M-002"));
    assert_eq!(s.text("T28")?.as_deref(), Some("电批"));
    assert_eq!(s.text("Y29")?.as_deref(), Some("适量"));
    assert_eq!(s.text("Z28")?.as_deref(), Some("V1.00"));
    assert_eq!(s.text("AB32")?.as_deref(), Some("编制人"));

    let fill = |name: &str| s.shape(name).and_then(|x| x.fill.clone());
    assert_eq!(fill("Chk_hsf_yes").as_deref(), Some("000000"), "HSF 为真");
    assert_eq!(fill("Chk_esd_yes").as_deref(), Some("FFFFFF"));
    assert_eq!(fill("Chk_keyStation_yes").as_deref(), Some("FFFFFF"));
    assert!(s.shape("Panel_OP2_0").is_some(), "工序图");
    assert_eq!(
        s.shape("Callout_OP2_0").map(|x| x.text.as_str()),
        Some("支架×2\n(M3螺钉)")
    );
    Ok(())
}

#[test]
fn garbled_cell_and_callout_are_reported_before_export() -> TestResult {
    let (layout, bytes) = builtin_layout(SHEET)?;
    let template = Template::open(&bytes)?;
    let baseline = sample(&layout)?;
    for (field, page) in [
        (
            "单元格 A5",
            Page {
                steps: vec!["检查螺\u{fffd}".into()],
                ..baseline.clone()
            },
        ),
        ("标注 Callout_OP2_0", {
            let mut page = baseline;
            page.callouts[0].text = "M4×12\u{fffd}\u{fffd}钉".into();
            page
        }),
    ] {
        let check = sop_writer::book::check_page(&page, &layout);
        assert!(
            matches!(check, Err(WriteError::InvalidText { location, .. }) if location == field)
        );
        let written = write_book(
            &template,
            &layout,
            &[BookSheetInput {
                page: &page,
                hidden: false,
            }],
            &FixedMedia,
        );
        assert!(
            matches!(written, Err(WriteError::InvalidText { location, .. }) if location == field)
        );
    }
    Ok(())
}

#[test]
fn builtin_materials_spill_only_after_the_twenty_fourth_row() -> TestResult {
    let (layout, bytes) = builtin_layout(SHEET)?;
    let template = Template::open(&bytes)?;
    let mut page = sample(&layout)?;
    let line = page.materials[1].clone();
    let fill = |count: u32| {
        (1..=count)
            .map(|seq| {
                let mut m = line.clone();
                m.seq = seq;
                m.part_no = format!("MAT-{seq:03}");
                m
            })
            .collect::<Vec<_>>()
    };
    let write = |page: &Page| {
        write_book(
            &template,
            &layout,
            &[BookSheetInput {
                page,
                hidden: false,
            }],
            &FixedMedia,
        )
    };

    page.materials = fill(24);
    let book = BookView::open(&write(&page)?.to_bytes()?)?;
    assert_eq!(book.sheet_names(), ["工序二"]);
    assert_eq!(
        book.sheet("工序二")?.text("S2")?.as_deref(),
        Some("第1页 共2页")
    );
    assert_eq!(
        book.sheet("工序二")?.text("K39")?.as_deref(),
        Some("MAT-024"),
        "第 24 行在第二组最后一行"
    );

    page.materials = fill(49);
    sop_writer::book::check_page(&page, &layout)?;
    let out = write(&page)?.to_bytes()?;
    assert_eq!(out, write(&page)?.to_bytes()?);
    let book = BookView::open(&out)?;
    assert_eq!(book.sheet_names(), ["工序二", "工序二~M2", "工序二~M3"]);
    let first = book.sheet("工序二")?;
    assert_eq!(first.text("K39")?.as_deref(), Some("MAT-024"));
    assert_eq!(first.text("S2")?.as_deref(), Some("第1页 共4页"));
    assert_eq!(first.text("AB32")?.as_deref(), Some("编制人"));
    assert!(first.shape("Panel_OP2_0").is_some());
    let continuation = book.sheet("工序二~M2")?;
    assert_eq!(continuation.text("S1")?.as_deref(), Some("OP2"));
    assert_eq!(continuation.text("S2")?.as_deref(), Some("第2页 共4页"));
    assert_eq!(continuation.text("B28")?.as_deref(), Some("MAT-025"));
    assert_eq!(continuation.text("K39")?.as_deref(), Some("MAT-048"));
    for cell in ["A5", "T28", "AB32", "Z28"] {
        assert_eq!(continuation.text(cell)?, None, "{cell}");
    }
    assert_eq!(
        continuation
            .shape("Chk_hsf_yes")
            .and_then(|s| s.fill.as_deref()),
        Some("000000")
    );
    for shape in ["Panel_OP2_0", "Callout_OP2_0"] {
        assert!(continuation.shape(shape).is_none(), "{shape}");
    }
    let last = book.sheet("工序二~M3")?;
    assert_eq!(last.text("B28")?.as_deref(), Some("MAT-049"));
    assert_eq!(last.text("S2")?.as_deref(), Some("第3页 共4页"));

    let mut empty = layout.clone();
    empty.map.materials.groups.clear();
    assert!(matches!(
        sop_writer::book::check_page(&page, &empty),
        Err(WriteError::TableOverflow { page, table: "物料", seq: 1, capacity: 0 }) if page == "OP2"
    ));
    Ok(())
}

#[test]
fn generated_continuation_does_not_rename_an_existing_manual_sheet() -> TestResult {
    let (layout, bytes) = builtin_layout(SHEET)?;
    let template = Template::open(&bytes)?;
    let mut first = sample(&layout)?;
    first.sheet_name = "装配".into();
    first.document.pages = 3;
    let mut manual = first.clone();
    manual.id = "OP2-manual".into();
    manual.sheet_name = "装配~m2".into();
    manual.document.page = 2;
    manual.steps = vec!["保留手工续页内容".into()];
    let mut other = sample(&layout)?;
    other.id = "OP3".into();
    other.operation_id = other.id.clone();
    other.header.operation_code = other.id.clone();
    other.sheet_name = "verification".into();
    other.document.page = 3;
    other.document.pages = 3;
    let item = first.materials[1].clone();
    first.materials = (1..=25)
        .map(|seq| sop_model::MaterialLine {
            seq,
            ..item.clone()
        })
        .collect();
    let write = |a, b| {
        write_book(
            &template,
            &layout,
            &[
                BookSheetInput {
                    page: a,
                    hidden: false,
                },
                BookSheetInput {
                    page: b,
                    hidden: false,
                },
                BookSheetInput {
                    page: &other,
                    hidden: false,
                },
            ],
            &FixedMedia,
        )
    };
    let book = BookView::open(&write(&first, &manual)?.to_bytes()?)?;
    let names = book.sheet_names();
    let continuation = names.get(1).ok_or("缺少物料续页")?.clone();
    assert_eq!(continuation, "装配~M2-2");
    assert_eq!(
        names,
        [
            first.sheet_name.clone(),
            continuation.clone(),
            manual.sheet_name.clone(),
            other.sheet_name.clone()
        ]
    );
    let reordered = BookView::open(&write(&manual, &first)?.to_bytes()?)?;
    assert_eq!(
        reordered.sheet_names(),
        [
            manual.sheet_name.clone(),
            first.sheet_name.clone(),
            continuation,
            other.sheet_name.clone()
        ]
    );
    for (index, name) in names.iter().enumerate() {
        assert_eq!(
            book.sheet(name)?.text("S2")?,
            Some(format!("第{}页 共4页", index + 1))
        );
    }
    let manual = book.sheet(&manual.sheet_name)?;
    assert_eq!(manual.text("A5")?.as_deref(), Some("1、保留手工续页内容"));
    Ok(())
}

#[test]
fn long_continuation_names_stay_bound_to_their_operation_and_book_pages_are_numbered() -> TestResult
{
    let (layout, bytes) = builtin_layout(SHEET)?;
    let template = Template::open(&bytes)?;
    let mut first = sample(&layout)?;
    first.sheet_name = format!("{}A", "装".repeat(28));
    let mut second = first.clone();
    second.sheet_name = format!("{}B", "装".repeat(28));
    second.id = "OP3".into();
    second.operation_id = "OP3".into();
    second.header.operation_code = "OP3".into();
    second.document.page = 2;
    let line = first.materials[1].clone();
    let lines = (1..=25)
        .map(|seq| sop_model::MaterialLine {
            seq,
            ..line.clone()
        })
        .collect::<Vec<_>>();
    first.materials = lines[..24].to_vec();
    second.materials = lines;
    let write = |first: &Page, second: &Page| {
        write_book(
            &template,
            &layout,
            &[
                BookSheetInput {
                    page: first,
                    hidden: false,
                },
                BookSheetInput {
                    page: second,
                    hidden: false,
                },
            ],
            &FixedMedia,
        )?
        .to_bytes()
    };
    let before = BookView::open(&write(&first, &second)?)?;
    let old_name = before
        .sheet_names()
        .last()
        .ok_or("缺少第二道工序的续页")?
        .clone();
    first.materials = second.materials.clone();
    let after = BookView::open(&write(&first, &second)?)?;
    let names = after.sheet_names();
    assert_eq!(names.len(), 4);
    assert_eq!(names.last(), Some(&old_name));
    assert_eq!(after.sheet(&old_name)?.text("S1")?.as_deref(), Some("OP3"));
    for (index, name) in names.iter().enumerate() {
        assert_eq!(
            after.sheet(name)?.text("S2")?,
            Some(format!("第{}页 共4页", index + 1))
        );
    }
    Ok(())
}
