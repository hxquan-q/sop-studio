//! 实际 SolidCraft 的 STEP 单位与嵌套实例验收：SOP_SOLIDCRAFT 与 SOP_PUBLIC_STEP。

use std::error::Error;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::json;
use sop_model::{CadRecipe, LengthUnit, Rect, Side, ViewPurpose, ViewSource};
use sop_render::{FocusTarget, RenderedView, Renderer, ViewRequest};

type TestResult = Result<(), Box<dyn Error>>;

fn fixture_path(key: &str) -> Result<PathBuf, Box<dyn Error>> {
    Ok(PathBuf::from(
        std::env::var_os(key).ok_or_else(|| format!("缺少 {key}"))?,
    ))
}

fn order(slot: u8, occurrence: &str) -> ViewRequest {
    ViewRequest {
        view_id: format!("Panel_A01_{slot}"),
        callout_prefix: format!("Callout_A01_{slot}_"),
        purpose: ViewPurpose::LocalAssembly,
        style: None,
        direction: None,
        focus: vec![FocusTarget {
            occurrence: occurrence.into(),
            label: None,
        }],
        context: Vec::new(),
        hidden: Vec::new(),
        side: Side::Front,
        intent: "按装配位置核对选件".into(),
        rect: Rect {
            x: 0,
            y: 0,
            cx: 2_286_000,
            cy: 1_524_000,
        },
        explode: None,
        section: None,
        view_direction: None,
        framing: None,
    }
}

fn occurrence_recipe<'a>(
    result: &'a RenderedView,
    order: &ViewRequest,
) -> Result<&'a CadRecipe, Box<dyn Error>> {
    let ViewSource::Cad { recipe } = &result.view.source else {
        return Err("缺少原生 CAD 配方".into());
    };
    let wanted = order.focus[0].occurrence.as_str();
    assert_eq!(result.view.id, order.view_id);
    assert_eq!(recipe.selectors[0].occurrence_path, wanted);
    assert_eq!(recipe.units, LengthUnit::Millimeter);
    assert_eq!(result.view.anchors.len(), 1);
    let anchor = &result.view.anchors[0];
    assert_eq!(anchor.occurrence_path.as_deref(), Some(wanted));
    assert_eq!(result.callouts[0].panel_id, order.view_id);
    assert_eq!(
        result.callouts[0].anchor_id.as_deref(),
        Some(anchor.id.as_str())
    );
    assert!(!result.png.is_empty());
    Ok(recipe)
}

fn assert_point(actual: [f64; 3], expected: [f64; 3]) {
    assert!(
        actual
            .iter()
            .zip(expected)
            .all(|(a, b)| (*a - b).abs() < 1e-6),
        "{actual:?} != {expected:?}"
    );
}

fn inches(text: &str) -> Result<String, Box<dyn Error>> {
    let mm: f64 = text.parse()?;
    Ok(format!("{:.16E}", mm / 25.4))
}

// These edits only generate known unit variants of the public cylinder fixture;
// the application itself uses SolidCraft's importer rather than interpreting STEP text here.
fn public_fixture_in_inches(source: &str, assembly_only: bool) -> Result<String, Box<dyn Error>> {
    let origin_line = "#84=CARTESIAN_POINT('',(60.0,0.0,10.0));";
    let assembly_line = "#88=SHAPE_REPRESENTATION('',(#79,#83,#87),#5);";
    assert!(source.contains(origin_line) && source.contains(assembly_line));
    let mut out = String::new();
    for line in source.lines() {
        let converted = if let Some((label, rest)) = line.split_once("=CARTESIAN_POINT('',(")
            && (!assembly_only || line == origin_line)
        {
            let coords = rest.strip_suffix("));").ok_or("无公开 STEP 坐标")?;
            let coords = coords
                .split(',')
                .map(inches)
                .collect::<Result<Vec<_>, _>>()?;
            format!("{label}=CARTESIAN_POINT('',({}));", coords.join(","))
        } else if !assembly_only
            && (line.contains("=CIRCLE(") || line.contains("=CYLINDRICAL_SURFACE("))
        {
            let (prefix, radius) = line
                .strip_suffix(");")
                .and_then(|s| s.rsplit_once(','))
                .ok_or("无公开 STEP 半径")?;
            format!("{prefix},{});", inches(radius)?)
        } else if line == assembly_line && assembly_only {
            line.replace("#5);", "#103);")
        } else if !assembly_only && line.starts_with("#5=") {
            line.replace("((#1,#2,#3))", "((#102,#2,#3))")
        } else if !assembly_only && line.starts_with("#4=") {
            line.replace(
                "LENGTH_MEASURE(1.E-7),#1",
                "LENGTH_MEASURE(3.937007874015748E-9),#102",
            )
        } else {
            line.to_owned()
        };
        if line == assembly_line {
            out.push_str(
                "#100=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);\n\
                 #101=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);\n\
                 #102=(CONVERSION_BASED_UNIT('INCH',#101) LENGTH_UNIT() NAMED_UNIT(#100));\n",
            );
            if assembly_only {
                out.push_str(
                    "#103=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#104)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#102,#2,#3)) REPRESENTATION_CONTEXT('','3D'));\n\
                     #104=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(3.937007874015748E-9),#102,'distance_accuracy_value','confusion accuracy');\n",
                );
            }
        }
        out.push_str(&converted);
        out.push('\n');
    }
    Ok(out)
}

#[test]
#[ignore = "需要固定版 SolidCraft CLI 与公开 cylinder_twice STEP"]
fn metric_inch_and_mixed_contexts_render_the_same_world_placement() -> TestResult {
    let exe = fixture_path("SOP_SOLIDCRAFT")?;
    let metric = fixture_path("SOP_PUBLIC_STEP")?;
    let scratch = tempfile::tempdir()?;
    let mut native = Renderer::open(&exe, &metric, scratch.path())?;
    assert_eq!(native.version(), sop_render::solidcraft_pin()?.version);
    let selected = order(0, "2/5");
    let baseline = native.render(&selected)?;
    let base = occurrence_recipe(&baseline, &selected)?;
    assert_point(base.camera.target, [75.0, 0.0, 10.0]);
    drop(native);

    let original = fs::read_to_string(metric)?;
    for (filename, assembly_only) in [("inch.step", false), ("assembly-inch.step", true)] {
        let step = scratch.path().join(filename);
        fs::write(&step, public_fixture_in_inches(&original, assembly_only)?)?;
        let mut native = Renderer::open(&exe, &step, scratch.path())?;
        let result = native.render(&selected)?;
        let recipe = occurrence_recipe(&result, &selected)?;
        assert_point(recipe.camera.target, base.camera.target);
        assert_point(recipe.camera.eye, base.camera.eye);
        assert!((recipe.camera.scale - base.camera.scale).abs() < 1e-6);
        assert_point(result.view.anchors[0].point, baseline.view.anchors[0].point);
        assert_eq!(result.callouts[0].tip, baseline.callouts[0].tip);
    }
    Ok(())
}

fn rotated_nested_fixture(exe: &Path, step: &Path) -> TestResult {
    let commands = json!([
        {"command":"component.create","params":{"name":"Fixture Carrier"}},
        {"command":"component.create","params":{"name":"Fixture Insert"}},
        {"command":"solid.box","params":{"body_name":"Fixture Insert Block","length":28,"width":12,"height":8,"corner":[4,2,0]}},
        {"command":"component.activate","params":{"component":"root"}},
        {"command":"occurrence.copy","params":{"component":"Fixture Carrier","translate":[100,20,0]}},
        {"command":"occurrence.move","params":{"occurrence":"Fixture Carrier:2","space":"world","axis":[0,0,1],"angle":"90 deg","origin":[100,20,0]}}
    ]);
    let mut cli = Command::new(exe)
        .args(["run", "-", "--out"])
        .arg(step)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let mut stdin = cli.stdin.take().ok_or("没有 SolidCraft 输入")?;
    stdin.write_all(commands.to_string().as_bytes())?;
    drop(stdin);
    assert!(cli.wait()?.success());
    Ok(())
}

#[test]
#[ignore = "需要固定版 SolidCraft CLI"]
fn rotated_reused_leaf_tracks_the_full_parent_path_after_reopening() -> TestResult {
    let exe = fixture_path("SOP_SOLIDCRAFT")?;
    let scratch = tempfile::tempdir()?;
    let step = scratch.path().join("rotated-nested.step");
    rotated_nested_fixture(&exe, &step)?;
    let mut native = Renderer::open(&exe, &step, scratch.path())?;
    let first = order(0, "2/4/6");
    let second = order(1, "2/7/6");
    let a = native.render(&first)?;
    let b = native.render(&second)?;
    assert_point(
        occurrence_recipe(&a, &first)?.camera.target,
        [18.0, 8.0, 4.0],
    );
    assert_point(
        occurrence_recipe(&b, &second)?.camera.target,
        [92.0, 38.0, 4.0],
    );
    let first_anchor = a.view.anchors[0].point;
    let second_anchor = b.view.anchors[0].point;
    assert!((4.0..=32.0).contains(&first_anchor[0]));
    assert!((86.0..=98.0).contains(&second_anchor[0]));

    drop(native);
    let mut reopened = Renderer::open(&exe, &step, scratch.path())?;
    let replay = reopened.render(&second)?;
    assert_eq!(replay.view, b.view);
    assert_eq!(replay.callouts, b.callouts);
    assert_eq!(replay.png, b.png);
    Ok(())
}
