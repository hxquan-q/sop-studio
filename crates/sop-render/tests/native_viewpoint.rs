//! 真实 SolidCraft 视角与版式验收：SOP_SOLIDCRAFT 指向 0.53.0，SOP_PUBLIC_STEP 指向 cylinder_twice.step。

use std::error::Error;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::json;
use sop_model::{CadRecipe, Rect, Side, ViewPurpose, ViewSource};
use sop_render::{FocusTarget, RenderedView, Renderer, ViewRequest};

type TestResult = Result<(), Box<dyn Error>>;

fn request(slot: usize, side: Side, paths: &[&str]) -> ViewRequest {
    ViewRequest {
        style: None,
        direction: None,
        view_id: format!("Panel_A01_{slot}"),
        callout_prefix: format!("Callout_A01_{slot}_"),
        purpose: ViewPurpose::LocalAssembly,
        focus: paths
            .iter()
            .map(|&occurrence| FocusTarget {
                occurrence: occurrence.into(),
                label: None,
            })
            .collect(),
        context: Vec::new(),
        hidden: Vec::new(),
        side,
        intent: "核对装配实例".into(),
        rect: Rect {
            x: 0,
            y: 0,
            cx: 2_286_000,
            cy: 1_524_000,
        },
        explode: None,
        section: None,
        view_direction: None,
    }
}

fn path(key: &str) -> Result<PathBuf, Box<dyn Error>> {
    Ok(PathBuf::from(
        std::env::var_os(key).ok_or_else(|| format!("缺少 {key}"))?,
    ))
}

fn recipe(view: &RenderedView) -> Result<&CadRecipe, Box<dyn Error>> {
    match &view.view.source {
        ViewSource::Cad { recipe } => Ok(recipe),
        _ => Err("没有 CAD 配方".into()),
    }
}

fn occluded_fixture(cli: &Path, step: &Path) -> TestResult {
    let commands = json!([
        {"command": "solid.box", "params": {"body_name": "Fixture Block", "length": 12, "width": 12, "height": 12, "corner": [-6,-6,0]}},
        {"command": "solid.box", "params": {"body_name": "Fixture Cover", "length": 180, "width": 180, "height": 4, "corner": [-90,-90,22]}},
        {"command": "component.from_bodies", "params": {"bodies": ["Fixture Block","Fixture Cover"]}}
    ]);
    let mut engine = Command::new(cli)
        .args(["run", "-", "--out"])
        .arg(step)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let mut input = engine.stdin.take().ok_or("没有 SolidCraft 输入")?;
    input.write_all(commands.to_string().as_bytes())?;
    drop(input);
    assert!(engine.wait()?.success());
    Ok(())
}

#[test]
#[ignore = "需要真实 SolidCraft 原生环境"]
fn opposite_slots_do_not_silently_reuse_one_side() -> TestResult {
    let cli = path("SOP_SOLIDCRAFT")?;
    let scratch = tempfile::tempdir()?;
    let step = scratch.path().join("occluded.step");
    occluded_fixture(&cli, &step)?;
    let mut native = Renderer::open(&cli, &step, scratch.path())?;
    assert_eq!(native.version(), "0.53.0");
    let front_request = request(0, Side::Front, &["2/4", "2/6"]);
    let back_request = request(1, Side::Back, &["2/4", "2/6"]);
    let front = native.render_on_requested_side(&front_request)?;
    let back = native.render_on_requested_side(&back_request)?;
    let front_cad = recipe(&front)?;
    let back_cad = recipe(&back)?;

    assert_eq!(front_cad.side, Side::Front);
    assert_eq!(back_cad.side, Side::Back);
    assert!(front_cad.camera.eye[2] > front_cad.camera.target[2]);
    assert!(back_cad.camera.eye[2] < back_cad.camera.target[2]);
    assert_eq!(front.view.id, "Panel_A01_0");
    assert_eq!(back.view.id, "Panel_A01_1");
    assert_eq!(front.callouts[0].panel_id, front.view.id);
    assert_eq!(back.callouts[0].panel_id, back.view.id);
    assert!(front.callouts[0].anchor_id.is_none(), "盖板遮挡了焦点");
    assert!(
        front
            .findings
            .iter()
            .any(|finding| finding.message.contains("遮挡"))
    );
    let block = back
        .view
        .anchors
        .iter()
        .find(|a| a.occurrence_path.as_deref() == Some("2/4"))
        .ok_or("从背面应拾取到块件")?;
    assert!(block.point[2].abs() < 1e-5, "背面命中块件底面：{block:?}");
    assert_ne!(front.png, back.png);

    // 单图仍可自动翻到开口一侧，但不再静默称为原方向。
    let adaptive = native.render(&front_request)?;
    assert_eq!(recipe(&adaptive)?.camera, back_cad.camera);
    assert_eq!(adaptive.png, back.png);
    assert!(
        adaptive
            .findings
            .iter()
            .any(|finding| finding.id.ends_with(":alternate-side"))
    );
    Ok(())
}

fn silhouette_bounds(bytes: &[u8]) -> Result<[usize; 4], Box<dyn Error>> {
    let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info()?;
    let width = reader.info().width as usize;
    let height = reader.info().height as usize;
    let (color, depth) = reader.output_color_type();
    assert_eq!(depth, png::BitDepth::Eight);
    let channels = match color {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        _ => return Err("原生截图不是 RGB/RGBA".into()),
    };
    let mut bounds = [width, height, 0, 0];
    let mut y = 0;
    while let Some(row) = reader.next_row()? {
        let row = row.data();
        for (x, pixel) in row.chunks_exact(channels).enumerate() {
            let different = (0..3).any(|i| {
                let background =
                    (u16::from(row[i]) + u16::from(row[(width - 1) * channels + i])) / 2;
                u16::from(pixel[i]).abs_diff(background) > 26
            });
            if different {
                bounds[0] = bounds[0].min(x);
                bounds[1] = bounds[1].min(y);
                bounds[2] = bounds[2].max(x);
                bounds[3] = bounds[3].max(y);
            }
        }
        y += 1;
    }
    if bounds[0] >= bounds[2] || bounds[1] >= bounds[3] {
        return Err("没有测得配图轮廓".into());
    }
    Ok(bounds)
}

#[test]
#[ignore = "需要真实 SolidCraft 和公开 cylinder_twice STEP"]
fn public_occurrence_stays_inside_portrait_and_landscape_after_reopen() -> TestResult {
    let cli = path("SOP_SOLIDCRAFT")?;
    let step = path("SOP_PUBLIC_STEP")?;
    let scratch = tempfile::tempdir()?;
    let mut native = Renderer::open(&cli, &step, scratch.path())?;
    let mut landscape = request(0, Side::Front, &["2/4"]);
    landscape.rect.cy = landscape.rect.cx / 2;
    let mut portrait = landscape.clone();
    portrait.rect.cx = landscape.rect.cy;
    portrait.rect.cy = landscape.rect.cx;
    let landscape_png = native.render_on_requested_side(&landscape)?;
    let portrait_png = native.render_on_requested_side(&portrait)?;
    for (output, (width, height)) in [(&landscape_png, (480, 240)), (&portrait_png, (240, 480))] {
        let cad = recipe(output)?;
        assert_eq!(cad.resolution, [width as u32, height as u32]);
        let [x0, y0, x1, y1] = silhouette_bounds(&output.png)?;
        assert!(
            x0 > 8 && y0 > 8 && x1 + 8 < width && y1 + 8 < height,
            "轮廓越过 {width}×{height} 的取景边距：{x0},{y0}—{x1},{y1}",
        );
        let horizontal = (x1 - x0) * 100 / width;
        let vertical = (y1 - y0) * 100 / height;
        assert!(
            horizontal > 12 && vertical > 12 && horizontal.max(vertical) > 50,
            "轮廓只占画幅 {horizontal}%×{vertical}%",
        );
        eprintln!("本机原生轮廓 {width}×{height}: {x0},{y0}—{x1},{y1}");
        let a = output.view.anchors.first().ok_or("没有原生焦点命中")?;
        assert_eq!(a.occurrence_path.as_deref(), Some("2/4"));
        assert!(a.point[0].abs() <= 10.001);
        assert_eq!(output.callouts[0].panel_id, "Panel_A01_0");
    }

    drop(native);
    let mut reopened = Renderer::open(&cli, &step, scratch.path())?;
    let replay = reopened.render_on_requested_side(&portrait)?;
    assert_eq!(replay.view, portrait_png.view);
    assert_eq!(
        silhouette_bounds(&replay.png)?,
        silhouette_bounds(&portrait_png.png)?
    );
    let mut other_request = portrait.clone();
    other_request.focus[0].occurrence = "2/5".into();
    let next = reopened.render_on_requested_side(&other_request)?;
    let a = next
        .view
        .anchors
        .first()
        .ok_or("没有另一个实例的原生命中")?;
    assert_eq!(a.occurrence_path.as_deref(), Some("2/5"));
    assert!(a.point[0] >= 60.0 - 1e-6);
    assert_eq!(next.callouts[0].panel_id, "Panel_A01_0");
    Ok(())
}

#[test]
#[ignore = "需要真实 SolidCraft 和公开 cylinder_twice STEP"]
fn too_short_annotated_slot_fails_without_replacing_the_render() -> TestResult {
    let cli = path("SOP_SOLIDCRAFT")?;
    let step = path("SOP_PUBLIC_STEP")?;
    let scratch = tempfile::tempdir()?;
    let mut native = Renderer::open(&cli, &step, scratch.path())?;
    let valid = request(0, Side::Front, &["2/5"]);
    let original = native.render(&valid)?;
    let mut short_slot = valid.clone();
    // A one-row 15 pt slot is 190,500 EMU (about 5.3 mm) high.
    short_slot.rect.cy = 190_500;
    let failure = native
        .render(&short_slot)
        .err()
        .ok_or("标注放不下仍生成了图片")?;
    assert!(failure.to_string().contains("图位太矮"), "{failure}");
    assert!(!native.is_broken());
    let recovered = native.render(&valid)?;
    assert_eq!(recovered.view, original.view);
    assert_eq!(recovered.callouts, original.callouts);
    assert_eq!(recovered.png, original.png);
    Ok(())
}

#[test]
#[ignore = "需要真实 SolidCraft 和公开 cylinder_twice STEP"]
fn valid_narrow_and_wide_slots_keep_the_selected_surface_and_leader_inside() -> TestResult {
    let cli = path("SOP_SOLIDCRAFT")?;
    let step = path("SOP_PUBLIC_STEP")?;
    let scratch = tempfile::tempdir()?;
    let mut native = Renderer::open(&cli, &step, scratch.path())?;
    for (cx, cy, size) in [
        (2_286_000, 571_500, [480, 120]),
        (571_500, 2_286_000, [120, 480]),
    ] {
        let mut slot = request(0, Side::Front, &["2/5"]);
        slot.rect.cx = cx;
        slot.rect.cy = cy;
        slot.focus[0].label = Some("焦点".into());
        let output = native.render(&slot)?;
        assert_eq!(recipe(&output)?.resolution, size);
        let [left, top, right, bottom] = silhouette_bounds(&output.png)?;
        assert!(
            left > 3 && top > 3 && right + 3 < size[0] as usize && bottom + 3 < size[1] as usize
        );
        let anchor = output.view.anchors.first().ok_or("没有可见焦点锚点")?;
        assert_eq!(anchor.occurrence_path.as_deref(), Some("2/5"));
        let callout = &output.callouts[0];
        assert_eq!(callout.panel_id, slot.view_id);
        assert_eq!(callout.text, "焦点");
        assert_eq!(callout.anchor_id.as_deref(), Some(anchor.id.as_str()));
        let x = f64::from(callout.tip.x) * f64::from(size[0]) / f64::from(cx);
        let y = f64::from(callout.tip.y) * f64::from(size[1]) / f64::from(cy);
        assert!((left as f64 - 2.0..=right as f64 + 2.0).contains(&x));
        assert!((top as f64 - 2.0..=bottom as f64 + 2.0).contains(&y));
    }
    Ok(())
}
