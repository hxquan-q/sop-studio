//! 原生相似名称实例验收：SOP_SOLIDCRAFT 与 SOP_PUBLIC_STEP 指向 仓库固定版本 和 cylinder_twice.step。

mod common;

use std::error::Error;
use std::path::PathBuf;

use sop_model::{Rect, SectionPlane, Side, ViewPurpose};
use sop_render::{FocusTarget, RenderError, RenderedView, ViewRequest};

type TestResult = Result<(), Box<dyn Error>>;

#[test]
#[ignore = "需要固定版本的 CLI、公开双圆柱 STEP 和硬件 GPU"]
fn native_manifest_and_render_bundle_identify_only_the_requested_copy() -> TestResult {
    use serde_json::{Value, json};
    use std::time::Duration;

    let cli = PathBuf::from(std::env::var_os("SOP_SOLIDCRAFT").ok_or("缺少 SOP_SOLIDCRAFT")?);
    let scratch = tempfile::tempdir()?;
    let mut native = common::open_cylinders(&cli, scratch.path())?;
    let scene = native.scene_bodies()?;
    let timeout = Duration::from_secs(90);
    let manifest = native.tool(
        "call_command",
        json!({"id":"sop.manifest","params":{}}),
        timeout,
    )?;
    let leaves = manifest["leaves"].as_array().ok_or("缺少实体清单")?;
    assert_eq!(leaves.len(), 2);
    assert_eq!(leaves[0]["body_key"], leaves[1]["body_key"]);
    assert_ne!(leaves[0]["occurrence_path"], leaves[1]["occurrence_path"]);
    assert_ne!(leaves[0]["world"], leaves[1]["world"]);
    for leaf in leaves {
        let path = serde_json::from_value::<Vec<String>>(leaf["path_ids"].clone())?.join("/");
        let name = leaf["world_name"].as_str().ok_or("缺少世界实体名")?;
        assert_eq!(scene.occurrence(name)?, path);
        assert_eq!(scene.bodies(&path)?, [name]);
        assert_eq!(leaf["bbox_method"], "kernel_exact_bounds");
    }
    let leaf = &leaves[1];
    let min: [f64; 3] = serde_json::from_value(leaf["bbox"]["min"].clone())?;
    let max: [f64; 3] = serde_json::from_value(leaf["bbox"]["max"].clone())?;
    let target = [0, 1, 2].map(|i| (min[i] + max[i]) / 2.);
    let distance = 3. * (0..3).map(|i| max[i] - min[i]).fold(0., f64::max);
    let out = scratch.path().join("bundle");
    let params = json!({"out_dir":out,"width":256,"height":192,
        "camera":{"target":target,"distance":distance,"pitch":0.5,"yaw":0.3,"fov":0.0},
        "visible":[{"occurrence_path":leaf["occurrence_path"],"rgb_srgb":[220,50,30]}]});
    let reply = native.tool(
        "call_command",
        json!({"id":"sop.render_bundle","params":params}),
        timeout,
    )?;
    assert_eq!(reply["samples"], 1);
    let map: Value = serde_json::from_slice(&std::fs::read(out.join("instances.json"))?)?;
    assert_eq!(map.as_array().map(Vec::len), Some(1));
    assert_eq!(map[0]["instance_id"], 2);
    for field in ["occurrence_path", "body_key", "path_ids", "world", "bbox"] {
        assert_eq!(map[0][field], leaf[field]);
    }
    let read = |name: &str| -> Result<_, Box<dyn Error>> {
        let png = std::io::BufReader::new(std::fs::File::open(out.join(name))?);
        let mut reader = png::Decoder::new(png).read_info()?;
        assert_eq!(reader.info().size(), (256, 192));
        assert_eq!(
            reader.output_color_type(),
            (png::ColorType::Rgb, png::BitDepth::Eight)
        );
        let mut bytes = vec![0; 256 * 192 * 3];
        reader.next_frame(&mut bytes)?;
        Ok(bytes)
    };
    let color = read("color.png")?;
    let ids = read("id.png")?;
    let mut painted = 0;
    let mask = ids.as_chunks::<3>().0;
    for (index, (id, rgb)) in mask.iter().zip(color.as_chunks::<3>().0).enumerate() {
        match id {
            [0, 0, 0] if *rgb != [255; 3] => {
                // 颜色层另画 1.2 px 轮廓，实例层只编码实体表面。
                assert_eq!(*rgb, [45; 3], "背景上只能出现轮廓线");
                let (x, y) = (index % 256, index / 256);
                assert!(
                    (y.saturating_sub(1)..=(y + 1).min(191)).any(|row| {
                        (x.saturating_sub(1)..=(x + 1).min(255))
                            .any(|col| mask[row * 256 + col] == [0, 0, 2])
                    }),
                    "轮廓与实例掩码错位 ({x}, {y})"
                );
            }
            [0, 0, 0] => {}
            [0, 0, 2] => {
                if *rgb != [255, 255, 255] {
                    painted += 1;
                }
            }
            _ => return Err("未选中的实例进入 ID 图".into()),
        }
    }
    assert!(painted > 100 && painted < 256 * 192);
    eprintln!(
        "identified bundle: {painted} colored pixels, renderer {}, adapter {}",
        reply["renderer"], reply["adapter"]
    );
    Ok(())
}

#[test]
#[ignore = "需要真实 SolidCraft 和公开 cylinder_twice STEP"]
fn repeated_definition_keeps_each_label_bound_to_its_own_occurrence() -> TestResult {
    let cli = PathBuf::from(std::env::var_os("SOP_SOLIDCRAFT").ok_or("缺少 SOP_SOLIDCRAFT")?);
    let scratch = tempfile::tempdir()?;
    let mut native = common::open_cylinders(&cli, scratch.path())?;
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
        intent: "区分两处共享定义的实例".into(),
        rect: Rect {
            x: 0,
            y: 0,
            cx: 3_810_000,
            cy: 1_905_000,
        },
        explode: None,
        section: None,
        view_direction: None,
        framing: None,
    };
    let output = native.render(&request)?;
    assert_eq!(output.callouts.len(), 2);
    assert_label(&output, 0, "2/4", "cylinder_twice")?;
    assert_label(&output, 1, "2/5", "cylinder_twice (2)")?;
    assert_ne!(output.callouts[0].tip, output.callouts[1].tip);

    let mut section = request.clone();
    section.focus.truncate(1);
    section.section = Some(SectionPlane {
        origin: [0.0, 0.0, 15.0],
        normal: [0.0, 0.0, 1.0],
    });
    let cut = native.render_on_requested_side(&section)?;
    let anchor = cut.view.anchors.first().ok_or("剖切面缺少锚点")?;
    assert_eq!(anchor.occurrence_path.as_deref(), Some("2/4"));
    assert!((anchor.point[2] - 15.0).abs() < 1e-6, "{:?}", anchor.point);
    eprintln!("section cap 2/4 at z={:.6} mm", anchor.point[2]);

    request.focus.reverse();
    let reordered = native.render(&request)?;
    assert_label(&reordered, 0, "2/5", "cylinder_twice (2)")?;
    assert_label(&reordered, 1, "2/4", "cylinder_twice")?;

    // 手工标签与另一实例的默认名重名时，只为自动标签补充路径。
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
