//! Agent 试视角用的临时 CAD 预览：按正式出图的同一套规则出一张图，只回传图片和实际相机、
//! 拾取结果，不挂图、不写草稿或修订、不留图片文件。

use super::*;
use sop_model::{
    Explode, Framing, Rect, RenderStyle, SectionPlane, Side, ViewDirection, ViewPurpose, ViewSource,
};
use sop_render::{
    FocusTarget, RenderError, RenderedView, Renderer, ViewRequest, canonical_occurrence_path,
};

/// 不填 size 时的预览像素尺寸。
const DEFAULT_SIZE: [u32; 2] = [1024, 768];
const MIN_SIDE: u32 = 320;
const MAX_SIDE: u32 = 1600;
/// 与 sop-render 的面板换算一致：96 dpi 下一像素 9525 EMU，按两倍分辨率出图。
const EMU_PER_PIXEL: f64 = 9525.0;
const PIXEL_DENSITY: f64 = 2.0;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PreviewArgs {
    purpose: ViewPurpose,
    focus: Vec<FocusTarget>,
    intent: String,
    #[serde(default)]
    context: Vec<String>,
    #[serde(default)]
    hidden: Vec<String>,
    style: Option<RenderStyle>,
    direction: Option<ViewDirection>,
    view_direction: Option<[f64; 3]>,
    framing: Option<Framing>,
    side: Option<Side>,
    explode: Option<Explode>,
    section: Option<SectionPlane>,
    size: Option<Size>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Size {
    width: u32,
    height: u32,
}

/// 在正式出图的 order 结构上去掉图位，只出单张。
pub(super) fn schema() -> Value {
    let mut schema = super::view_schema();
    if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        properties.remove("slot");
        properties.remove("cell");
        properties.insert(
            "side".into(),
            json!({"type": "string", "enum": ["front", "back"], "description": "不填为 front"}),
        );
        properties.insert(
            "size".into(),
            object(
                json!({
                    "width": {"type": "integer", "minimum": MIN_SIDE, "maximum": MAX_SIDE},
                    "height": {"type": "integer", "minimum": MIN_SIDE, "maximum": MAX_SIDE},
                }),
                &["width", "height"],
            ),
        );
    }
    schema["required"] = json!(["purpose", "focus", "intent"]);
    schema
}

/// 解析并校验预览要求；不需要打开模型，可在占用渲染会话前调用。
pub(super) fn request(args: Value) -> Result<ViewRequest, RenderError> {
    let a: PreviewArgs =
        serde_json::from_value(args).map_err(|e| RenderError::Invalid(format!("参数不对：{e}")))?;
    if a.intent.trim().is_empty() {
        return Err(RenderError::Invalid(
            "intent 要写这张图让操作员看清什么".into(),
        ));
    }
    let [width, height] = a.size.map_or(DEFAULT_SIZE, |s| [s.width, s.height]);
    if ![width, height]
        .iter()
        .all(|side| (MIN_SIDE..=MAX_SIDE).contains(side))
    {
        return Err(RenderError::Invalid(format!(
            "size 的宽和高须在 {MIN_SIDE} 到 {MAX_SIDE} 像素之间"
        )));
    }
    let request = ViewRequest {
        view_id: "preview".into(),
        callout_prefix: "preview_".into(),
        purpose: a.purpose,
        style: a.style,
        direction: a.direction,
        focus: a.focus,
        context: a.context,
        hidden: a.hidden,
        side: a.side.unwrap_or(Side::Front),
        intent: a.intent,
        rect: Rect {
            x: 0,
            y: 0,
            cx: panel_emu(width),
            cy: panel_emu(height),
        },
        explode: a.explode,
        section: a.section,
        view_direction: a.view_direction,
        framing: a.framing,
    };
    request.check()?;
    Ok(request)
}

/// 出一张预览，返回元数据和 PNG。模型显示状态由 `Renderer::render` 恢复并核对。
pub(super) fn run(
    renderer: &mut Renderer,
    request: &ViewRequest,
) -> Result<(Value, Vec<u8>), RenderError> {
    let view = renderer.render(request)?;
    let meta = metadata(request, &view)?;
    Ok((meta, view.png))
}

/// 面板宽或高（EMU），使 sop-render 换算出的像素恰为 `pixels`。
fn panel_emu(pixels: u32) -> i32 {
    (f64::from(pixels) * EMU_PER_PIXEL / PIXEL_DENSITY).round() as i32
}

fn metadata(request: &ViewRequest, rendered: &RenderedView) -> Result<Value, RenderError> {
    let ViewSource::Cad { recipe } = &rendered.view.source else {
        return Err(RenderError::Protocol("预览没有返回 CAD 配方".into()));
    };
    let camera = &recipe.camera;
    let size = recipe.resolution;
    let pixel = |point| sop_render::projected_pixel(camera, size, point);
    let anchors = &rendered.view.anchors;

    // 只认路径与焦点件完全相同且唯一的锚点；命中子件或没命中都只算未证实，不推断为不可见。
    let focus = request
        .focus
        .iter()
        .map(|target| -> Result<Value, RenderError> {
            let path = canonical_occurrence_path(&target.occurrence)?;
            let mut exact = anchors
                .iter()
                .filter(|anchor| anchor.occurrence_path.as_deref() == Some(path.as_str()));
            let hit = match (exact.next(), exact.next()) {
                (Some(anchor), None) => {
                    json!({"point": anchor.point, "pixel": pixel(anchor.point)})
                }
                _ => Value::Null,
            };
            Ok(json!({"occurrence": path, "surfaceHit": hit}))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let hits: Vec<Value> = anchors
        .iter()
        .map(|anchor| {
            json!({
                "occurrence": anchor.occurrence_path,
                "point": anchor.point,
                "pixel": pixel(anchor.point),
            })
        })
        .collect();
    let findings: Vec<Value> = rendered
        .findings
        .iter()
        .map(|f| json!({"severity": f.severity, "message": f.message, "actual": f.actual}))
        .collect();

    Ok(json!({
        "image": {"width": size[0], "height": size[1]},
        "camera": camera,
        "focus": focus,
        "anchors": hits,
        "findings": findings,
        "reuse": reuse(request, recipe)?,
    }))
}

/// 并入 render 的 order 再补图位即可按这次的视角正式出图。请求给过机位或观察方向时原样保留，
/// 不用实际相机反推，免得俯视极点处丢掉画面转角；图位宽高比不同，画幅不保证一致。
fn reuse(request: &ViewRequest, recipe: &sop_model::CadRecipe) -> Result<Value, RenderError> {
    let camera = &recipe.camera;
    let forward = [0, 1, 2].map(|i| camera.target[i] - camera.eye[i]);
    let distance = forward.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !distance.is_finite() || distance <= 0.0 {
        return Err(RenderError::Protocol("预览相机位置与目标重合".into()));
    }
    let mut order = json!({
        "purpose": request.purpose,
        "focus": request.focus,
        "context": request.context,
        "hidden": request.hidden,
        "intent": request.intent,
        "side": request.side,
        "style": request.style,
        "direction": request.direction,
        "viewDirection": request.view_direction,
        "explode": recipe.explode,
        "section": recipe.section,
    });
    // 自动取景可能换到备选视角，按实际视线固定下来；剖视图的视线由剖切面决定，不另给。
    if request.direction.is_none() && request.view_direction.is_none() && recipe.section.is_none() {
        order["viewDirection"] = json!(forward.map(|v| v / distance));
        order["side"] = json!(Side::Front);
    }
    if !order["direction"].is_null() || !order["viewDirection"].is_null() {
        order["framing"] = json!({"target": camera.target, "distance": distance});
    }
    if let Some(fields) = order.as_object_mut() {
        fields.retain(|_, value| !value.is_null());
    }
    Ok(order)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sop_model::{Anchor3d, CadRecipe, Camera, LengthUnit, Projection, View};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn args() -> Value {
        json!({
            "purpose": "localAssembly",
            "focus": [{"occurrence": "2/6"}],
            "context": ["2"],
            "intent": "看清装入位置",
        })
    }

    fn with(extra: Value) -> Value {
        let mut value = args();
        if let (Some(base), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
            base.extend(extra.clone());
        }
        value
    }

    fn invalid(args: Value) -> bool {
        matches!(request(args), Err(RenderError::Invalid(_)))
    }

    #[test]
    fn schema_is_the_render_order_without_slots() {
        let schema = schema();
        let properties = &schema["properties"];
        for gone in ["slot", "cell", "pageId"] {
            assert!(properties.get(gone).is_none(), "{gone}");
        }
        for kept in [
            "purpose",
            "focus",
            "context",
            "hidden",
            "direction",
            "viewDirection",
            "framing",
            "explode",
            "section",
            "style",
            "intent",
            "size",
        ] {
            assert!(properties.get(kept).is_some(), "{kept}");
        }
        assert_eq!(properties["side"]["enum"], json!(["front", "back"]));
        assert_eq!(schema["required"], json!(["purpose", "focus", "intent"]));
        assert_eq!(schema["additionalProperties"], json!(false));
    }

    #[test]
    fn request_defaults_to_front_and_a_bounded_preview_size() -> TestResult {
        let request = request(args())?;
        assert_eq!(request.side, Side::Front);
        assert_eq!(request.view_id, "preview");
        assert_eq!((request.rect.x, request.rect.y), (0, 0));
        assert_eq!(rendered_pixels(request.rect.cx), DEFAULT_SIZE[0]);
        assert_eq!(rendered_pixels(request.rect.cy), DEFAULT_SIZE[1]);
        Ok(())
    }

    /// sop-render 的面板换算：EMU 换像素后四舍五入，长边不超过 4096。
    fn rendered_pixels(emu: i32) -> u32 {
        (f64::from(emu) / EMU_PER_PIXEL * PIXEL_DENSITY).round() as u32
    }

    #[test]
    fn every_allowed_size_renders_at_exactly_that_many_pixels() {
        for side in MIN_SIDE..=MAX_SIDE {
            assert_eq!(rendered_pixels(panel_emu(side)), side);
        }
    }

    #[test]
    fn rejects_page_binding_both_sides_and_out_of_range_requests() {
        assert!(invalid(with(json!({"pageId": "p1"}))));
        assert!(invalid(with(json!({"slot": 0}))));
        assert!(invalid(with(json!({"side": "both"}))));
        assert!(invalid(with(json!({"intent": "  "}))));
        assert!(invalid(with(
            json!({"size": {"width": MIN_SIDE - 1, "height": 600}})
        )));
        assert!(invalid(with(
            json!({"size": {"width": 800, "height": MAX_SIDE + 1}})
        )));
        assert!(invalid(with(
            json!({"direction": "front", "viewDirection": [0.0, 1.0, 0.0]})
        )));
        assert!(invalid(with(json!({
            "side": "back",
            "section": {"origin": [0.0, 0.0, 0.0], "normal": [0.0, 0.0, 1.0]},
        }))));
    }

    fn camera() -> Camera {
        Camera {
            eye: [0.0, -100.0, 0.0],
            target: [0.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            projection: Projection::Orthographic,
            scale: 50.0,
        }
    }

    fn rendered(anchors: Vec<Anchor3d>, section: Option<SectionPlane>) -> RenderedView {
        RenderedView {
            view: View {
                id: "preview".into(),
                purpose: ViewPurpose::LocalAssembly,
                source: ViewSource::Cad {
                    recipe: Box::new(CadRecipe {
                        selectors: Vec::new(),
                        camera: camera(),
                        style: None,
                        direction: None,
                        resolution: [1024, 768],
                        crop: None,
                        units: LengthUnit::Millimeter,
                        intent: "看清装入位置".into(),
                        side: Side::Front,
                        verified: Vec::new(),
                        explode: Some(Explode {
                            direction: Some([0.0, 0.0, 1.0]),
                            distance: Some(12.0),
                        }),
                        section,
                    }),
                },
                datum_id: None,
                anchors,
            },
            png: Vec::new(),
            callouts: Vec::new(),
            findings: vec![Finding {
                id: "render:preview:alternate-side".into(),
                severity: Severity::Review,
                page_id: None,
                target: FieldRef::Panel {
                    id: "preview".into(),
                },
                message: "已改从另一侧出图".into(),
                expected: None,
                actual: None,
                sources: Vec::new(),
            }],
        }
    }

    fn anchor(path: &str, point: [f64; 3]) -> Anchor3d {
        Anchor3d {
            id: format!("preview_{path}"),
            point,
            occurrence_path: Some(path.into()),
        }
    }

    #[test]
    fn only_exact_path_anchors_confirm_a_focus_part() -> TestResult {
        let request = request(with(json!({
            "focus": [{"occurrence": "2"}, {"occurrence": " 3 / 1 "}],
            "context": [],
            "explode": {"direction": [0.0, 0.0, 1.0]},
        })))?;
        let view = rendered(
            vec![
                anchor("2/6", [5.0, 0.0, 0.0]),
                anchor("3/1", [0.0, 0.0, 0.0]),
            ],
            None,
        );
        let meta = metadata(&request, &view)?;

        assert_eq!(
            meta["focus"][0],
            json!({"occurrence": "2", "surfaceHit": null})
        );
        assert_eq!(meta["focus"][1]["occurrence"], "3/1");
        assert_eq!(meta["focus"][1]["surfaceHit"]["pixel"], json!([512, 384]));
        assert_eq!(meta["anchors"][0]["occurrence"], "2/6");
        assert_eq!(meta["anchors"].as_array().map(Vec::len), Some(2));
        assert_eq!(meta["image"], json!({"width": 1024, "height": 768}));
        assert_eq!(meta["camera"]["eye"], json!([0.0, -100.0, 0.0]));
        assert_eq!(meta["findings"][0]["message"], "已改从另一侧出图");
        Ok(())
    }

    #[test]
    fn duplicate_exact_anchors_stay_unconfirmed() -> TestResult {
        let request = request(args())?;
        let view = rendered(
            vec![
                anchor("2/6", [0.0, 0.0, 0.0]),
                anchor("2/6", [1.0, 0.0, 0.0]),
            ],
            None,
        );
        assert_eq!(
            metadata(&request, &view)?["focus"][0]["surfaceHit"],
            Value::Null
        );
        Ok(())
    }

    #[test]
    fn automatic_view_is_pinned_to_the_actual_sight_line() -> TestResult {
        let request = request(with(json!({"side": "back"})))?;
        let reuse = &metadata(&request, &rendered(Vec::new(), None))?["reuse"];
        assert_eq!(reuse["viewDirection"], json!([0.0, 1.0, 0.0]));
        assert_eq!(reuse["side"], "front");
        assert_eq!(
            reuse["framing"],
            json!({"target": [0.0, 0.0, 0.0], "distance": 100.0})
        );
        assert_eq!(
            reuse["explode"],
            json!({"direction": [0.0, 0.0, 1.0], "distance": 12.0})
        );
        assert_eq!(reuse["focus"], json!([{"occurrence": "2/6"}]));
        for gone in ["slot", "cell", "pageId", "direction", "section"] {
            assert!(reuse.get(gone).is_none(), "{gone}");
        }
        Ok(())
    }

    #[test]
    fn requested_direction_is_kept_instead_of_the_derived_sight_line() -> TestResult {
        let request = request(with(json!({"direction": "top", "side": "back"})))?;
        let reuse = &metadata(&request, &rendered(Vec::new(), None))?["reuse"];
        assert_eq!(reuse["direction"], "top");
        assert_eq!(reuse["side"], "back");
        assert!(reuse.get("viewDirection").is_none());
        assert_eq!(reuse["framing"]["distance"], json!(100.0));
        Ok(())
    }

    #[test]
    fn section_view_keeps_its_plane_and_no_sight_line() -> TestResult {
        let plane = SectionPlane {
            origin: [0.0, 0.0, 0.0],
            normal: [0.0, -1.0, 0.0],
        };
        let request = request(with(json!({"section": plane})))?;
        let reuse = &metadata(&request, &rendered(Vec::new(), Some(plane)))?["reuse"];
        assert_eq!(reuse["section"]["normal"], json!([0.0, -1.0, 0.0]));
        assert!(reuse.get("viewDirection").is_none());
        assert!(reuse.get("framing").is_none());
        Ok(())
    }
}
