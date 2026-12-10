//! 原生 SolidCraft 共享组件配图：SOP_SOLIDCRAFT 与 SOP_PUBLIC_STEP 指向 0.53.0 和 cylinder_twice.step。

use std::error::Error;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::json;
use sop_model::{FieldRef, Rect, SelectorRole, Side, ViewPurpose, ViewSource};
use sop_render::{FocusTarget, RenderedView, Renderer, ViewRequest};

type TestResult = Result<(), Box<dyn Error>>;

fn request(page: &str, focus: &str, context: &str) -> ViewRequest {
    ViewRequest {
        style: None,
        direction: None,
        view_id: format!("Panel_{page}_0"),
        callout_prefix: format!("Callout_{page}_0_"),
        purpose: ViewPurpose::LocalAssembly,
        focus: vec![FocusTarget {
            occurrence: focus.into(),
            label: Some("指定装配实例".into()),
        }],
        context: vec![context.into()],
        hidden: Vec::new(),
        side: Side::Front,
        intent: "核对装配位置".into(),
        rect: Rect {
            x: 0,
            y: 0,
            cx: 1_524_000,
            cy: 952_500,
        },
        explode: None,
        section: None,
        view_direction: None,
    }
}

fn warm_pixels(bytes: &[u8]) -> Result<usize, Box<dyn Error>> {
    let mut png = png::Decoder::new(Cursor::new(bytes)).read_info()?;
    let (color, depth) = png.output_color_type();
    assert_eq!(depth, png::BitDepth::Eight);
    let channels = match color {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        _ => return Err("原生截图不是 RGB/RGBA".into()),
    };
    let mut warm = 0;
    while let Some(row) = png.next_row()? {
        warm += row
            .data()
            .chunks_exact(channels)
            .filter(|p| p[0].saturating_sub(p[1]) > 24 && p[1].saturating_sub(p[2]) > 8)
            .count();
    }
    Ok(warm)
}

fn check_anchor(view: &RenderedView, page: &str, focus: &str, context: &str) -> TestResult {
    let ViewSource::Cad { recipe } = &view.view.source else {
        return Err("不是原生 CAD 配图".into());
    };
    assert_eq!(view.view.id, format!("Panel_{page}_0"));
    assert_eq!(view.callouts[0].panel_id, view.view.id);
    assert_eq!(view.view.anchors[0].occurrence_path.as_deref(), Some(focus));
    assert_eq!(
        view.callouts[0].anchor_id.as_deref(),
        Some(view.view.anchors[0].id.as_str())
    );
    assert_eq!(recipe.selectors[0].occurrence_path, focus);
    assert_eq!(recipe.selectors[0].role, SelectorRole::Focus);
    assert_eq!(recipe.selectors[1].occurrence_path, context);
    assert_eq!(recipe.selectors[1].role, SelectorRole::Context);
    Ok(())
}

fn separate_definitions(exe: &Path, file: &Path) -> TestResult {
    let steps = json!([
        {"command": "solid.box", "params": {"body_name": "Fixture Block", "length": 20, "width": 20, "height": 30}},
        {"command": "solid.box", "params": {"body_name": "Fixture Base", "length": 30, "width": 20, "height": 12, "corner": [40, 0, 0]}},
        {"command": "component.from_bodies", "params": {"bodies": ["Fixture Block", "Fixture Base"]}}
    ]);
    let mut cli = Command::new(exe)
        .args(["run", "-", "--out"])
        .arg(file)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let mut stdin = cli.stdin.take().ok_or("没有 CLI 输入")?;
    stdin.write_all(steps.to_string().as_bytes())?;
    drop(stdin);
    assert!(cli.wait()?.success());
    Ok(())
}

#[test]
#[ignore = "需 SOP_SOLIDCRAFT 0.53.0 和公开 SOP_PUBLIC_STEP cylinder_twice.step"]
fn shared_definition_does_not_highlight_the_reference_occurrence() -> TestResult {
    let cli = PathBuf::from(std::env::var_os("SOP_SOLIDCRAFT").ok_or("缺少 SOP_SOLIDCRAFT")?);
    let step = PathBuf::from(std::env::var_os("SOP_PUBLIC_STEP").ok_or("缺少 SOP_PUBLIC_STEP")?);
    let scratch = tempfile::tempdir()?;
    let mut native = Renderer::open(&cli, &step, scratch.path())?;
    assert_eq!(native.version(), "0.53.0");
    let a = request("A01", "2/4", "2/5");
    let b = request("A02", "2/5", "2/4");
    let first = native.render(&a)?;
    let second = native.render(&b)?;
    check_anchor(&first, "A01", "2/4", "2/5")?;
    check_anchor(&second, "A02", "2/5", "2/4")?;
    assert_ne!(first.callouts[0].tip, second.callouts[0].tip);
    for output in [&first, &second] {
        let warm = warm_pixels(&output.png)?;
        assert!(warm < 12, "共享组件的参照实例被错误高亮：{warm} 个橙色像素");
        assert!(output.findings.iter().any(|f| {
            f.id.ends_with(":shared-appearance")
                && f.target
                    == FieldRef::Panel {
                        id: output.view.id.clone(),
                    }
        }));
    }
    let retry = native.render(&a)?;
    assert_eq!(retry.png, first.png);
    assert_eq!(retry.view, first.view);
    assert!(!native.is_broken());
    drop(native);

    let different = scratch.path().join("two-definitions.step");
    separate_definitions(&cli, &different)?;
    let mut native = Renderer::open(&cli, &different, scratch.path())?;
    let positive = native.render(&request("A03", "2/4", "2/6"))?;
    check_anchor(&positive, "A03", "2/4", "2/6")?;
    assert!(warm_pixels(&positive.png)? > 50, "不同组件仍应保留焦点颜色");
    assert!(
        !positive
            .findings
            .iter()
            .any(|f| f.id.ends_with(":shared-appearance"))
    );
    Ok(())
}
