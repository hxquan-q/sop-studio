//! 不依赖真实资料的复审检查：用写出器按配方写出一页，再改动配方或文件，
//! 核对复审器只凭最终文件就能拦下用量、参数和标注问题，并给出差异。

#[path = "../../sop-writer/tests/support/mod.rs"]
mod support;

use std::error::Error;

use serde_json::json;
use sop_model::{
    CompanyLibrary, FieldRef, FileChange, Finding, MaterialAttr, Page, Point, Quantity, Rect,
    Severity, Verdict,
};
use sop_writer::{BookSheetInput, MediaSource, Package, write_book};
use support::{FixedMedia, layout, page, template, tools};

type TestResult = Result<(), Box<dyn Error>>;

fn library() -> Result<CompanyLibrary, Box<dyn Error>> {
    let mut lib: CompanyLibrary = serde_json::from_value(json!({
        "layouts": [], "standards": [], "tools": [], "stepPhrases": [],
        "standardParts": [], "consumables": []
    }))?;
    lib.layouts.push(layout()?);
    Ok(lib)
}

fn recipe() -> Result<Page, Box<dyn Error>> {
    page("OP2", "工序二", 1, tools())
}

/// 按给定页面写出只含这一页的工作簿。
fn written(page: &Page) -> Result<Vec<u8>, Box<dyn Error>> {
    let layout = layout()?;
    let template = template(&layout)?;
    let pkg = write_book(
        &template,
        &layout,
        &[BookSheetInput {
            page,
            hidden: false,
        }],
        &FixedMedia,
    )?;
    Ok(pkg.to_bytes()?)
}

fn blocking<'a>(findings: &'a [Finding], id: &str) -> Option<&'a Finding> {
    findings
        .iter()
        .find(|f| f.id == id && f.severity == Severity::Blocking)
}

#[test]
fn file_written_from_recipe_passes() -> TestResult {
    let recipe = recipe()?;
    let result = sop_audit::audit(
        &library()?,
        std::slice::from_ref(&recipe),
        1,
        &written(&recipe)?,
    )?;
    assert!(result.findings.is_empty(), "{:#?}", result.findings);
    assert_eq!(result.verdict, Verdict::Pass);
    Ok(())
}

#[test]
fn empty_or_missing_picture_part_does_not_pass_its_operation_panel() -> TestResult {
    let recipe = recipe()?;
    let library = library()?;
    let pages = std::slice::from_ref(&recipe);
    let panel = &recipe.panels[0];
    let original = written(&recipe)?;
    assert_eq!(
        sop_audit::audit(&library, pages, 1, &original)?.verdict,
        Verdict::Pass
    );
    let package = Package::from_bytes(&original)?;
    let actual_picture = FixedMedia.load(&panel.image)?;
    let media = package
        .names()
        .find(|key| package.get(key) == Some(actual_picture.as_slice()))
        .ok_or("没有该图位的图片部件")?;

    // 出表的工作表、图形和关系都还在，只模拟 Office 归还包少了图片数据。
    for empty in [false, true] {
        let mut returned = package.clone();
        if empty {
            returned.set(media, Vec::new());
        } else {
            returned.remove(media);
        }
        let bytes = returned.to_bytes()?;
        let report = sop_audit::audit(&library, pages, 2, &bytes)?;
        assert_eq!(
            report.verdict,
            Verdict::Blocked,
            "空部件 {empty}：{report:#?}"
        );
        let f = blocking(
            &report.findings,
            &format!("{}:panel:{}", recipe.id, panel.id),
        )
        .ok_or("没有定位到缺图位")?;
        assert_eq!(f.page_id.as_deref(), Some(recipe.id.as_str()));
        assert_eq!(
            f.target,
            FieldRef::Panel {
                id: panel.id.clone()
            }
        );
        assert!(f.message.contains("缺少视图图片"), "{f:?}");
    }
    assert_eq!(
        Package::from_bytes(&original)?.get(media),
        Some(actual_picture.as_slice())
    );
    Ok(())
}

#[test]
fn file_written_with_builtin_layout_passes() -> TestResult {
    let (layout, master) = sop_writer::builtin_layout("模板")?;
    let template = sop_writer::Template::open(&master)?;
    let mut recipe = recipe()?;
    recipe.layout_id = layout.id.clone();
    let pkg = write_book(
        &template,
        &layout,
        &[BookSheetInput {
            page: &recipe,
            hidden: false,
        }],
        &FixedMedia,
    )?;
    let mut library = library()?;
    library.layouts = vec![layout];
    let result = sop_audit::audit(&library, std::slice::from_ref(&recipe), 1, &pkg.to_bytes()?)?;
    assert!(result.findings.is_empty(), "{:#?}", result.findings);
    assert_eq!(result.verdict, Verdict::Pass);
    Ok(())
}

#[test]
fn changed_quantity_is_blocked_and_shown_in_diff() -> TestResult {
    let recipe = recipe()?;
    let mut edited = recipe.clone();
    edited.materials[1].qty_page = Quantity::Count { value: 5 };
    let (before, after) = (written(&recipe)?, written(&edited)?);

    let result = sop_audit::audit(&library()?, std::slice::from_ref(&recipe), 2, &after)?;
    let f = blocking(&result.findings, "OP2:material:M-002:qtyPage").ok_or("没有拦下用量")?;
    assert_eq!(f.message, "物料用量与配方不符");
    assert_eq!(
        (f.expected.as_deref(), f.actual.as_deref()),
        (Some("4"), Some("5"))
    );
    assert_eq!(
        f.target,
        FieldRef::Material {
            part_no: "M-002".into(),
            attr: MaterialAttr::QtyPage
        }
    );
    assert_eq!(result.verdict, Verdict::Blocked);

    let diff = sop_audit::diff(&library()?, &[recipe], (1, &before), (2, &after))?;
    let changed: Vec<_> = diff
        .changes
        .iter()
        .filter_map(|c| match c {
            FileChange::Field {
                field,
                before,
                after,
                ..
            } => Some((field.clone(), before.as_str(), after.as_str())),
            FileChange::FileOnly { .. } => None,
        })
        .collect();
    assert_eq!(
        changed,
        [(
            FieldRef::Material {
                part_no: "M-002".into(),
                attr: MaterialAttr::QtyPage
            },
            "4",
            "5"
        )],
        "{:#?}",
        diff.changes
    );
    Ok(())
}

#[test]
fn whole_product_quantity_on_page_is_named() -> TestResult {
    let mut recipe = recipe()?;
    recipe.materials[1].qty_product = Some(Quantity::Count { value: 28 });
    let mut edited = recipe.clone();
    edited.materials[1].qty_page = Quantity::Count { value: 28 };
    let result = sop_audit::audit(&library()?, &[recipe], 2, &written(&edited)?)?;
    let f = blocking(&result.findings, "OP2:material:M-002:qtyPage").ok_or("没有拦下用量")?;
    assert_eq!(f.message, "本工序用量填成了整机用量");
    Ok(())
}

#[test]
fn deleted_torque_parameter_is_blocked() -> TestResult {
    let recipe = recipe()?;
    let mut edited = recipe.clone();
    edited.parameters.retain(|p| p.name != "螺钉M3");
    let result = sop_audit::audit(&library()?, &[recipe], 2, &written(&edited)?)?;
    let f = blocking(&result.findings, "OP2:parameter:螺钉M3").ok_or("没有拦下删参数")?;
    assert_eq!(f.message, "工艺参数被删除");
    assert_eq!(f.expected.as_deref(), Some("1.2N·m"));
    assert_eq!(f.actual, None);
    Ok(())
}

#[test]
fn crossing_leaders_are_blocked() -> TestResult {
    let mut recipe = recipe()?;
    let panel = recipe.panels[0].id.clone();
    recipe.callouts = vec![
        sop_model::Callout {
            id: "Callout_OP2_0".into(),
            panel_id: panel.clone(),
            anchor_id: None,
            text: "上".into(),
            rect: Rect {
                x: 2_000_000,
                y: 1_000_000,
                cx: 600_000,
                cy: 200_000,
            },
            tip: Point {
                x: 700_000,
                y: 1_350_000,
            },
        },
        sop_model::Callout {
            id: "Callout_OP2_1".into(),
            panel_id: panel,
            anchor_id: None,
            text: "下".into(),
            rect: Rect {
                x: 2_000_000,
                y: 1_200_000,
                cx: 600_000,
                cy: 200_000,
            },
            tip: Point {
                x: 700_000,
                y: 1_050_000,
            },
        },
    ];
    let result = sop_audit::audit(
        &library()?,
        std::slice::from_ref(&recipe),
        1,
        &written(&recipe)?,
    )?;
    let f = blocking(&result.findings, "OP2:callout:Callout_OP2_0+Callout_OP2_1")
        .ok_or_else(|| format!("没有拦下交叉引线：{:#?}", result.findings))?;
    assert_eq!(f.message, "标注引线交叉");
    Ok(())
}

#[test]
fn leader_outside_panel_is_blocked() -> TestResult {
    let mut recipe = recipe()?;
    recipe.callouts[0].tip = Point {
        x: 3_000_000,
        y: 1_200_000,
    };
    let result = sop_audit::audit(
        &library()?,
        std::slice::from_ref(&recipe),
        1,
        &written(&recipe)?,
    )?;
    let f = blocking(&result.findings, "OP2:callout:Callout_OP2_0:tip")
        .ok_or_else(|| format!("没有拦下出界引线：{:#?}", result.findings))?;
    assert_eq!(f.message, "标注引线指向面板之外");
    Ok(())
}
