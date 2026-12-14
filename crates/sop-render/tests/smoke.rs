//! 用真实 SolidCraft 和小型 STEP 夹具出图。
//!
//! 设置 SOP_RENDER_EXE（solidcraft-cli 可执行文件）和 SOP_RENDER_STEP（单零件 STEP），
//! 再运行 cargo test -p sop-render -- --include-ignored。

use std::env;
use std::error::Error;
use std::path::PathBuf;

use sop_model::{Rect, SelectorRole, Side, ViewPurpose, ViewSource};
use sop_render::{FocusTarget, Renderer, ViewRequest};

type TestResult = Result<(), Box<dyn Error>>;

fn fixture(key: &str) -> Result<PathBuf, Box<dyn Error>> {
    Ok(PathBuf::from(
        env::var(key).map_err(|_| format!("请用 {key} 指定真实夹具"))?,
    ))
}

fn request(side: Side) -> ViewRequest {
    ViewRequest {
        style: None,
        direction: None,
        view_id: "Panel_T01_0".to_owned(),
        callout_prefix: "Callout_T01_0_".to_owned(),
        purpose: ViewPurpose::LocalAssembly,
        focus: vec![FocusTarget {
            occurrence: "2".to_owned(),
            label: Some("焦点件".to_owned()),
        }],
        context: Vec::new(),
        hidden: Vec::new(),
        side,
        intent: "冒烟测试".to_owned(),
        rect: Rect {
            x: 1_000_000,
            y: 1_000_000,
            cx: 7_200_000,
            cy: 5_400_000,
        },
        explode: None,
        section: None,
        view_direction: None,
        framing: None,
    }
}

#[test]
#[ignore = "需要本地真实夹具"]
fn renders_focus_with_anchored_callout() -> TestResult {
    let exe = fixture("SOP_RENDER_EXE")?;
    let step = fixture("SOP_RENDER_STEP")?;
    let work = tempfile::tempdir()?;
    let mut renderer = Renderer::open(&exe, &step, work.path())?;
    eprintln!("SolidCraft {}", renderer.version());

    let front = renderer.render(&request(Side::Front))?;
    eprintln!("findings: {:?}", front.findings);
    eprintln!("anchors: {:?}", front.view.anchors);
    assert!(front.png.starts_with(b"\x89PNG"));
    assert_eq!(front.callouts.len(), 1);
    let rect = request(Side::Front).rect;
    for callout in &front.callouts {
        assert!((rect.x..=rect.x + rect.cx).contains(&callout.tip.x));
        assert!((rect.y..=rect.y + rect.cy).contains(&callout.tip.y));
        assert_eq!(callout.panel_id, "Panel_T01_0");
    }
    let ViewSource::Cad { recipe } = &front.view.source else {
        return Err("出图结果应带 CAD 配方".into());
    };
    assert_eq!(recipe.selectors.len(), 1);
    assert_eq!(recipe.selectors[0].role, SelectorRole::Focus);
    assert!(!front.view.anchors.is_empty(), "焦点件应被视线拾取命中");

    let back = renderer.render(&request(Side::Back))?;
    eprintln!("back findings: {:?}", back.findings);
    assert!(back.png.starts_with(b"\x89PNG"));
    assert!(!renderer.is_broken());
    Ok(())
}
