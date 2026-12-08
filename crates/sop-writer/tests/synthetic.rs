//! 不依赖真实资料的写出器检查：在代码里拼一个最小模板，抽模板、写两页、再读回核对。

mod support;

use std::error::Error;

use serde_json::json;
use sop_writer::{
    BookSheetInput, BookView, SourceBook, Template, WriteError, extract_template, write_book,
};
use support::{FixedMedia, layout, page, source_book, template, tools};

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn writes_pages_from_template() -> TestResult {
    let layout = layout()?;
    let template = template(&layout)?;
    let first = page("OP2", "工序二", 1, tools())?;
    let second = page("OP3", "工序三", 2, tools())?;
    let pkg = write_book(
        &template,
        &layout,
        &[
            BookSheetInput {
                page: &first,
                hidden: false,
            },
            BookSheetInput {
                page: &second,
                hidden: true,
            },
        ],
        &FixedMedia,
    )?;
    let media: Vec<&str> = pkg.names().filter(|n| n.starts_with("xl/media/")).collect();
    assert_eq!(
        media.len(),
        2,
        "页脚标志一张、两页共用的工序图一张：{media:?}"
    );
    assert!(pkg.get("xl/printerSettings/printerSettings1.bin").is_none());

    let book = BookView::open(&pkg.to_bytes()?)?;
    assert_eq!(book.sheet_names(), ["工序二", "工序三"]);
    assert_eq!(book.hidden("工序三"), Some(true));
    let s = book.sheet("工序二")?;
    let text = |cell: &str| s.text(cell);
    assert_eq!(text("B1")?.as_deref(), Some("示例产品"));
    assert_eq!(text("H1")?.as_deref(), Some("固定标题"), "非受管格原样保留");
    assert_eq!(text("D2")?.as_deref(), Some("OP2"));
    assert_eq!(text("A3")?.as_deref(), Some("1、拧紧螺钉\n2、检查间隙"));
    assert_eq!(
        text("E3")?.as_deref(),
        Some("螺钉M3：\n1.2N·m\n间隙：\n≤0.1")
    );
    assert_eq!(text("A4")?, None, "没有工序标准时留空");
    assert_eq!(text("A5")?.as_deref(), Some("【OP1】"));
    assert_eq!(text("C5")?.as_deref(), Some("2"));
    assert_eq!(text("A6")?.as_deref(), Some("M-002"));
    assert_eq!(text("E5")?.as_deref(), Some("C-003"));
    assert_eq!(text("G5")?.as_deref(), Some("0.5g"));
    assert_eq!(text("A10")?.as_deref(), Some("电批"), "工具表自下而上");
    assert_eq!(text("A9")?.as_deref(), Some("扳手"));
    assert_eq!(text("B9")?.as_deref(), Some("若干"));
    assert_eq!(text("A11")?.as_deref(), Some("V1.00"));
    assert_eq!(text("C12")?.as_deref(), Some("编制人"));
    assert_eq!(text("E12")?.as_deref(), Some("模板号：T-01"));
    assert_eq!(text("G12")?.as_deref(), Some("第1页 共2页"));
    assert_eq!(s.style("A3")?, Some(2));

    let names: Vec<&str> = s.shapes().iter().map(|x| x.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Footer_Logo",
            "Chk_1",
            "Chk_2",
            "Panel_OP2_0",
            "Callout_OP2_0"
        ]
    );
    assert_eq!(
        s.shape("Chk_1").and_then(|x| x.fill.clone()).as_deref(),
        Some("0F172A")
    );
    assert_eq!(
        s.shape("Chk_2").and_then(|x| x.fill.clone()).as_deref(),
        Some("FFFFFF")
    );
    let panel = s.shape("Panel_OP2_0").ok_or("缺工序图")?;
    let from = panel.from.as_ref().ok_or("工序图没有起点")?;
    let to = panel.to.as_ref().ok_or("工序图没有终点")?;
    assert_eq!(
        (from.col, from.col_off, from.row, from.row_off),
        (1, 0, 5, 0)
    );
    assert_eq!((to.col, to.col_off, to.row, to.row_off), (3, 0, 7, 0));
    let callout = s.shape("Callout_OP2_0").ok_or("缺标注")?;
    assert_eq!(callout.text, "支架×2\n(M3螺钉)");
    let ids: std::collections::BTreeSet<u32> = s.shapes().iter().map(|x| x.id).collect();
    assert_eq!(ids.len(), s.shapes().len(), "形状 ID 不重复");
    Ok(())
}

#[test]
fn blocks_out_of_range_excel_cell_text_without_truncating() -> TestResult {
    let layout = layout()?;
    let template = template(&layout)?;
    let mut page = page("OP2", "工序二", 1, tools())?;
    page.steps = vec!["焊".repeat(32_765)];
    let render = |page: &sop_model::Page| {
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
    let ok = render(&page)?;
    let book = BookView::open(&ok.to_bytes()?)?;
    let steps = book.sheet("工序二")?.text("A3")?.ok_or("steps cell")?;
    assert_eq!(steps.encode_utf16().count(), 32_767);

    for (text, limit) in [
        ("焊".repeat(32_766), "32767"),
        ("𠮷".repeat(16_383), "32767"),
        ("查\n".repeat(254) + "完", "253"),
    ] {
        page.steps = vec![text];
        let checked = render(&page);
        if let Ok(pkg) = &checked {
            let book = BookView::open(&pkg.to_bytes()?)?;
            let actual = book
                .sheet("工序二")?
                .text("A3")?
                .ok_or("silent missing steps")?;
            assert!(actual.encode_utf16().count() > 32_767 || actual.lines().count() > 254);
        }
        let error = checked
            .err()
            .ok_or("生成器悄悄写入了不符合 Excel 上限的 XLSX")?
            .to_string();
        assert!(
            error.contains("OP2") && error.contains("A3") && error.contains(limit),
            "{error}"
        );
    }
    Ok(())
}

#[test]
fn template_file_round_trips() -> TestResult {
    let layout = layout()?;
    let template = template(&layout)?;
    let file = template.to_package("模板", &layout)?.to_bytes()?;
    let reopened = Template::open(&file)?;
    assert_eq!(reopened.sheet.to_xml(), template.sheet.to_xml());
    let names = |t: &Template| -> Vec<String> {
        t.drawing
            .as_ref()
            .map(|d| d.images.iter().map(|i| i.data.len().to_string()).collect())
            .unwrap_or_default()
    };
    assert_eq!(names(&reopened), names(&template), "只留页脚标志");
    assert_eq!(names(&template).len(), 1);
    Ok(())
}

#[test]
fn rejects_more_tools_than_the_table_holds() -> TestResult {
    let layout = layout()?;
    let template = template(&layout)?;
    let crowded = page(
        "OP2",
        "工序二",
        1,
        json!([
            {"seq": 1, "name": "电批", "qty": {"kind": "count", "value": 1}},
            {"seq": 2, "name": "扳手", "qty": {"kind": "count", "value": 1}},
            {"seq": 3, "name": "锤子", "qty": {"kind": "count", "value": 1}}
        ]),
    )?;
    let err = write_book(
        &template,
        &layout,
        &[BookSheetInput {
            page: &crowded,
            hidden: false,
        }],
        &FixedMedia,
    )
    .err()
    .ok_or("应当报表格容量不足")?;
    assert!(
        matches!(
            err,
            WriteError::TableOverflow {
                seq: 3,
                capacity: 2,
                ..
            }
        ),
        "{err}"
    );
    Ok(())
}

#[test]
fn rejects_unregistered_checkbox_in_template() -> TestResult {
    let mut layout = layout()?;
    layout.map.checkboxes.retain(|cb| cb.shape != "Chk_2");
    let source = SourceBook::open(&source_book()?)?;
    let err = extract_template(&source, "旧表", &layout)
        .err()
        .ok_or("未登记的勾选框应当报错")?;
    assert!(
        matches!(&err, WriteError::Template(m) if m.contains("Chk_2")),
        "{err}"
    );
    Ok(())
}
