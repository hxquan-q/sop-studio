//! 原生相似名称实例验收：SOP_SOLIDCRAFT 与 SOP_PUBLIC_STEP 指向 0.53.0 和 cylinder_twice.step。

use std::error::Error;
use std::path::PathBuf;

use sop_model::{Rect, Side, ViewPurpose};
use sop_render::{FocusTarget, RenderError, RenderedView, Renderer, ViewRequest};

type TestResult = Result<(), Box<dyn Error>>;

#[test]
#[ignore = "需要真实 SolidCraft 和公开 cylinder_twice STEP"]
fn repeated_default_names_keep_each_label_bound_to_its_own_occurrence() -> TestResult {
    let cli = PathBuf::from(std::env::var_os("SOP_SOLIDCRAFT").ok_or("缺少 SOP_SOLIDCRAFT")?);
    let step = PathBuf::from(std::env::var_os("SOP_PUBLIC_STEP").ok_or("缺少 SOP_PUBLIC_STEP")?);
    let scratch = tempfile::tempdir()?;
    let mut native = Renderer::open(&cli, &step, scratch.path())?;
    let mut request = ViewRequest {
        view_id: "Panel_A01_0".into(),
        callout_prefix: "Callout_A01_0_".into(),
        purpose: ViewPurpose::LocalAssembly,
        style: None,
        direction: None,
        focus: ["2/4", "2/5"]
            .into_iter()
            .map(|occurrence| FocusTarget {
                occurrence: occurrence.into(),
                label: None,
            })
            .collect(),
        context: Vec::new(),
        hidden: Vec::new(),
        side: Side::Front,
        intent: "区分两处相同名称的实例".into(),
        rect: Rect {
            x: 0,
            y: 0,
            cx: 3_810_000,
            cy: 1_905_000,
        },
        explode: None,
        section: None,
        view_direction: None,
    };
    let output = native.render(&request)?;
    assert_eq!(output.callouts.len(), 2);
    assert_label(&output, 0, "2/4", "[2/4] cylinder_twice")?;
    assert_label(&output, 1, "2/5", "[2/5] cylinder_twice")?;
    assert_ne!(output.callouts[0].tip, output.callouts[1].tip);

    request.focus.reverse();
    let reordered = native.render(&request)?;
    assert_label(&reordered, 0, "2/5", "[2/5] cylinder_twice")?;
    assert_label(&reordered, 1, "2/4", "[2/4] cylinder_twice")?;

    // No occurrence is chosen by name. A manually entered label is never rewritten.
    request.focus[0].label = Some("cylinder_twice".into());
    let manual = native.render(&request)?;
    assert_label(&manual, 0, "2/5", "cylinder_twice")?;
    assert_label(&manual, 1, "2/4", "[2/4] cylinder_twice")?;
    request.focus[0].occurrence = "cylinder_twice".into();
    assert!(matches!(
        native.render(&request),
        Err(RenderError::Invalid(_))
    ));
    assert!(!native.is_broken());
    Ok(())
}

fn assert_label(image: &RenderedView, index: usize, occurrence: &str, label: &str) -> TestResult {
    let callout = &image.callouts[index];
    let anchor = image
        .view
        .anchors
        .iter()
        .find(|anchor| Some(anchor.id.as_str()) == callout.anchor_id.as_deref())
        .ok_or("没有原生可见表面锚点")?;
    assert_eq!(callout.panel_id, "Panel_A01_0");
    assert_eq!(callout.text, label);
    assert_eq!(anchor.occurrence_path.as_deref(), Some(occurrence));
    Ok(())
}
