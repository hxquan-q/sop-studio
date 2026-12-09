//! 从成品 SOP 新建版式：识别、预览、预填、检查和抽母版。成品 SOP 在代码里拼出。
//!
//! 运行：`cargo test -p sop-writer --test layout_draft`

mod finished;

use std::error::Error;

use sop_model::{
    CellField, Orientation, Paper, ReferenceSheetClassification, ShapeKind, SheetField, SheetKind,
    SheetPreview,
};
use sop_writer::{
    BookView, SourceBook, check_layout, default_callout_style, default_formats,
    extract_template_removing, panel_shapes, prefill_layout, recognize, register_checkboxes,
    sheet_preview,
};

type TestResult = Result<(), Box<dyn Error>>;

fn preview(book: &SourceBook) -> Result<SheetPreview, Box<dyn Error>> {
    Ok(sheet_preview(book, finished::SHEET, None, None)?)
}

#[test]
fn preview_reads_grid_merges_text_and_shapes() -> TestResult {
    let book = SourceBook::open(&finished::book()?)?;
    let p = preview(&book)?;
    assert_eq!(p.print_area.as_deref(), Some("A1:H12"));
    assert_eq!(p.area, "A1:H12");
    assert_eq!(p.paper, Some(Paper::A3));
    assert_eq!(p.orientation, Orientation::Landscape);
    assert_eq!(
        p.grid.max_digit_width_px, 7,
        "按形状位置校准，不用宋体估出的 8"
    );
    assert_eq!(p.grid.columns_emu, vec![finished::COL_EMU; 8]);
    let mut rows = vec![190_500; 12];
    rows[2] = 381_000;
    assert_eq!(p.grid.rows_emu, rows);
    assert_eq!(p.merges, ["B1:D1", "A3:D3"]);

    let text = |cell: &str| {
        p.cells
            .iter()
            .find(|c| c.cell == cell)
            .map(|c| c.text.as_str())
    };
    assert_eq!(text("B1"), Some("示例产品"));
    assert_eq!(text("A3"), Some("1、拧紧螺钉"));
    assert_eq!(text("C5"), Some("4"));

    let shape = |id: u32| p.shapes.iter().find(|s| s.id == id).ok_or("缺形状");
    assert_eq!(shape(2)?.kind, ShapeKind::Picture);
    assert_eq!(shape(2)?.range.as_deref(), Some("A6:D8"));
    assert_eq!(shape(3)?.range.as_deref(), Some("H12:H12"));
    assert_eq!(shape(4)?.range.as_deref(), Some("D5:E6"));
    assert_eq!(shape(4)?.text, "螺钉×4");
    assert_eq!(shape(5)?.kind, ShapeKind::Shape);
    assert_eq!(shape(5)?.fill.as_deref(), Some("FFFFFF"));
    Ok(())
}

#[test]
fn recognizes_the_sop_sheet_and_matching_layouts() -> TestResult {
    let book = SourceBook::open(&finished::book()?)?;
    let sheets = recognize(&book, &[])?;
    let sop: Vec<&str> = sheets
        .iter()
        .filter(|s| s.sop)
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(sop, [finished::SHEET], "封面没有图片和合并区");

    let mut layout = prefill_layout(
        &book,
        &preview(&book)?,
        default_formats(),
        default_callout_style(),
    )?;
    finished::assign(&mut layout);
    let sheets = recognize(&book, &[layout])?;
    let matches = |name: &str| {
        sheets
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.matches.clone())
            .ok_or("缺工作表")
    };
    assert_eq!(matches(finished::SHEET)?, ["new-a3"]);
    assert!(matches("封面")?.is_empty());
    Ok(())
}

#[test]
fn reference_roles_use_local_named_constants_not_sheet_titles_or_images() -> TestResult {
    use ReferenceSheetClassification::{Declared, InvalidDeclaration, NotDeclared};
    let fixture = [
        ("工序样式的索引", Some("contents")),
        ("生产流程", Some("productionFlow")),
        ("维修流程", Some("repairFlow")),
        ("另附图页", Some("continuation")),
        ("目录", Some("operation")),
        ("维修工序 A13", None),
    ];
    let book = SourceBook::open(&finished::mixed_reference(&fixture)?)?;
    let results = recognize(&book, &[])?;
    assert!(
        results.iter().all(|s| s.sop),
        "旧识别不能区分图片与合并区相同的工作表"
    );
    assert_eq!(
        results
            .iter()
            .map(|s| s.classification.ok_or("missing classification"))
            .collect::<Result<Vec<_>, _>>()?,
        [
            Declared {
                sheet_kind: SheetKind::Contents
            },
            Declared {
                sheet_kind: SheetKind::FlowChart
            },
            Declared {
                sheet_kind: SheetKind::RepairFlow
            },
            Declared {
                sheet_kind: SheetKind::Continuation
            },
            Declared {
                sheet_kind: SheetKind::Operation
            },
            NotDeclared,
        ]
    );

    let mut pkg = sop_writer::Package::from_bytes(&finished::mixed_reference(&fixture)?)?;
    let manifest = "xl/workbook.xml";
    let manifest_xml = pkg.text(manifest)?.replace(
        "</definedNames>",
        r#"<definedName name="sop_sheetrole" localSheetId="0">"operation"</definedName>
           <definedName name="SOP_SheetRole" localSheetId="5">IF(TRUE,"operation","cover")</definedName>
           <definedName name="SOP_SheetRole">"operation"</definedName></definedNames>"#,
    );
    pkg.set(manifest, manifest_xml.into_bytes());
    let results = recognize(&SourceBook::from_package(pkg)?, &[])?;
    assert_eq!(results[0].classification, Some(InvalidDeclaration));
    assert_eq!(results[5].classification, Some(InvalidDeclaration));
    assert_eq!(
        results[2].classification,
        Some(Declared {
            sheet_kind: SheetKind::RepairFlow
        })
    );
    Ok(())
}

#[test]
fn prefill_takes_grid_slots_and_callout_style_from_the_sheet() -> TestResult {
    let book = SourceBook::open(&finished::book()?)?;
    let p = preview(&book)?;
    let layout = prefill_layout(&book, &p, default_formats(), default_callout_style())?;
    assert!(layout.id.is_empty() && layout.map.fields.is_empty());
    assert_eq!(layout.paper, Paper::A3);
    assert_eq!(layout.orientation, Orientation::Landscape);
    assert_eq!(layout.map.print_area, "A1:H12");
    assert_eq!(layout.map.grid, p.grid);
    assert_eq!(
        layout.map.panel_slots,
        ["A6:D8"],
        "页脚标志太小，不算放图区域"
    );
    let style = &layout.map.callout_style;
    assert_eq!(
        (style.fill.as_str(), style.line.as_str(), style.line_width),
        ("FFFF00", "FF0000", 19_050)
    );
    assert_eq!(
        (style.text_color.as_str(), style.font_size, style.bold),
        ("0000FF", 1000, true)
    );
    assert_eq!(
        (style.east_asian_font.as_str(), style.latin_font.as_str()),
        ("黑体", "Arial")
    );
    Ok(())
}

#[test]
fn check_lists_what_is_missing_or_misplaced() -> TestResult {
    let book = SourceBook::open(&finished::book()?)?;
    let p = preview(&book)?;
    let blank = prefill_layout(&book, &p, default_formats(), default_callout_style())?;
    let issues = check_layout(&blank, &[], &p, &[]);
    let messages: Vec<&str> = issues.iter().map(|i| i.message.as_str()).collect();
    for expected in [
        "填写版式编号",
        "填写版式名称",
        "填写模板号",
        "指认「工序名称」格：草稿标识写在这一格",
        "框选物料表",
    ] {
        assert!(
            messages.contains(&expected),
            "缺「{expected}」：{messages:?}"
        );
    }

    let mut layout = blank;
    finished::assign(&mut layout);
    let checkboxes = finished::checkboxes();
    let issues = check_layout(&layout, &checkboxes, &p, &[]);
    assert!(issues.is_empty(), "{issues:?}");

    let issues = check_layout(&layout, &checkboxes, &p, &["new-a3".to_owned()]);
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].message, "公司库里已有版式「new-a3」");

    layout.map.fields.push(CellField {
        field: SheetField::OperationCode,
        cell: "C1".into(),
    });
    let issues = check_layout(&layout, &checkboxes, &p, &[]);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].at.as_deref(), Some("C1"));
    assert_eq!(
        issues[0].message,
        "「工序号」的格 C1 在合并区里，要用左上格 B1"
    );
    Ok(())
}

#[test]
fn extraction_drops_panel_shapes_and_names_checkboxes() -> TestResult {
    let book = SourceBook::open(&finished::book()?)?;
    let p = preview(&book)?;
    let mut layout = prefill_layout(&book, &p, default_formats(), default_callout_style())?;
    finished::assign(&mut layout);
    let checkboxes = finished::checkboxes();

    let removed = panel_shapes(&layout, &[5, 6], &p);
    assert_eq!(removed, [2, 4], "工序图，以及从图外起笔、压到图上的标注");
    let (layout, mapping) = register_checkboxes(&layout, &checkboxes);
    let names: Vec<&str> = layout
        .map
        .checkboxes
        .iter()
        .map(|c| c.shape.as_str())
        .collect();
    assert_eq!(names, ["Chk_hsf_yes", "Chk_hsf_no"]);

    let template = extract_template_removing(&book, finished::SHEET, &layout, &mapping, &removed)?;
    let bytes = template.to_package("模板", &layout)?.to_bytes()?;
    assert_eq!(SourceBook::open(&bytes)?.print_area("模板"), Some("A1:H12"));
    let view = BookView::open(&bytes)?;
    let sheet = view.sheet("模板")?;
    let mut shapes: Vec<&str> = sheet.shapes().iter().map(|s| s.name.as_str()).collect();
    shapes.sort_unstable();
    assert_eq!(shapes, ["Chk_hsf_no", "Chk_hsf_yes", "图片 2"]);
    for cell in ["B1", "B2", "A3", "A5", "B5", "C5", "A12"] {
        assert_eq!(sheet.text(cell)?, None, "受管格 {cell} 清空");
    }
    assert_eq!(
        sheet.text("H1")?.as_deref(),
        Some("作业指导书"),
        "版面文字保留"
    );
    Ok(())
}
