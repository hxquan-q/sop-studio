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
fn builtin_material_table_holds_twenty_four_rows() -> TestResult {
    let (layout, bytes) = builtin_layout(SHEET)?;
    let template = Template::open(&bytes)?;
    let mut page = sample(&layout)?;
    let line = page.materials[1].clone();
    let fill = |count: u32| {
        (1..=count)
            .map(|seq| {
                let mut m = line.clone();
                m.seq = seq;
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
    assert_eq!(
        book.sheet("工序二")?.text("K39")?.as_deref(),
        Some("M-002"),
        "第 24 行在第二组最后一行"
    );

    page.materials = fill(25);
    let err = write(&page).err().ok_or("应当报表格容量不足")?;
    assert!(
        matches!(
            err,
            WriteError::TableOverflow {
                seq: 25,
                capacity: 24,
                ..
            }
        ),
        "{err}"
    );
    assert!(
        err.to_string().contains(&page.id),
        "报错要指出是哪一页：{err}"
    );
    Ok(())
}
