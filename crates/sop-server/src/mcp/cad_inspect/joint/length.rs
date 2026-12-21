//! 标称长度、头下实长与孔底位置各自取证。轴向空间只是旋合的必要条件。
use super::*;
use sop_render::FastenerEnds;

// 只读明确按头下计长的单一规格。短于直径的第二个数可能是螺距，宁可不判。
pub(super) fn nominal(name: &str, spec: &str, (diameter, tail): (f64, &str)) -> Option<f64> {
    let text = format!("{name} {spec}");
    if !["柱头", "盘头", "圆头", "六角头"]
        .iter()
        .any(|s| text.contains(s))
        || ["沉头", "埋头", "组合", "螺距", "全长", "总长", "含头"]
            .iter()
            .any(|s| text.contains(s))
    {
        return None;
    }
    dimension(tail).filter(|length| *length >= diameter)
}

pub(super) fn dimension(tail: &str) -> Option<f64> {
    let size = tail.strip_prefix(['x', 'X', '×', '*'])?.trim_start();
    let end = size
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(size.len());
    let length = size[..end].parse::<f64>().ok()?;
    let suffix = size[end..].trim();
    let suffix = suffix.strip_prefix("mm").unwrap_or(suffix).trim();
    if !suffix.is_empty() {
        let notes = suffix
            .strip_prefix(['(', '（'])?
            .strip_suffix([')', '）'])?;
        if !notes.starts_with("头径")
            || notes.contains(['×', '*', '/', '~', '±', '或', '长'])
            || notes.to_ascii_lowercase().contains('x')
        {
            return None;
        }
    }
    (length.is_finite() && length > 0.).then_some(length)
}

pub(super) fn measure(
    renderer: &mut Renderer,
    stack: &Stack,
    body: &str,
    path: &str,
    s: &Shoulder,
) -> Result<Option<FastenerEnds>, RenderError> {
    renderer.fastener_ends(
        path,
        body,
        &BoreLayer {
            start: stack.start,
            axis: stack.axis,
            t: [s.seat.min(s.rod_end), s.seat.max(s.rod_end)],
            diameter_mm: s.shaft,
        },
        s.head,
        s.direction,
    )
}

fn cylinder_span(s: &Shoulder) -> f64 {
    (s.rod_end - s.seat).abs()
}

fn profile_differs(a: &Shoulder, b: &Shoulder) -> bool {
    (a.shaft - b.shaft).abs() > EPS
        || (a.head - b.head).abs() > EPS
        || (cylinder_span(a) - cylinder_span(b)).abs() > EPS
}

pub(super) fn describe(
    groups: &fasteners::Groups,
    path: &str,
    s: &Shoulder,
    ends: Option<FastenerEnds>,
    nominal: Option<f64>,
    diameter: Option<f64>,
) -> Value {
    let mut result = json!({"cylindricalSpanMm":cylinder_span(s),"shaftDiameterMm":s.shaft,"headDiameterMm":s.head,
        "direction":s.direction,"nominalLengthMm":nominal,"underHeadLengthMm":null,"status":"unverifiedEnds"});
    if let Some(d) = diameter {
        result["shaftMinusNominalDiameterMm"] = json!(s.shaft - d);
        if (s.shaft - d).abs() > EPS {
            result["reviewDiameter"] = json!(true);
        }
    }
    if let Some((other, peer)) = groups
        .peer_profiles(path)
        .into_iter()
        .filter_map(|(p, v)| Some((p, shoulder(v)?)))
        .find(|(_, p)| profile_differs(s, p))
    {
        result["mixedProfileCandidate"] = json!({"occurrence":other,"cylindricalSpanMm":cylinder_span(&peer),"shaftDiameterMm":peer.shaft,"headDiameterMm":peer.head});
    }
    if let Some(e) = ends {
        let actual = (e.tip_t - e.seat_t) * s.direction;
        result["ends"] =
            json!({"seatT":e.seat_t,"seatFace":e.seat_face,"tipT":e.tip_t,"tipFace":e.tip_face});
        if !e.outer_verified {
            result["status"] = json!("axisOnly");
            result["axisLengthMm"] = json!(actual);
            return result;
        }
        result["status"] = json!("measured");
        result["underHeadLengthMm"] = json!(actual);
        if let Some(expected) = nominal {
            let delta = actual - expected;
            result["deltaMm"] = json!(delta);
            if delta.abs() > EPS {
                result["reviewLength"] = json!(if delta > 0. {
                    "modelLonger"
                } else {
                    "modelShorter"
                });
            }
        }
    }
    result
}

fn margin(gap: f64) -> &'static str {
    if gap < -EPS {
        "pastFloorCandidate"
    } else if gap <= EPS {
        "bottomingCandidate"
    } else {
        "axialGap"
    }
}

pub(super) fn floor(
    renderer: &mut Renderer,
    stack: &Stack,
    idx: usize,
    bore: &Value,
    s: &Shoulder,
    ends: Option<FastenerEnds>,
) -> Result<Value, RenderError> {
    let feature = &bore["feature"];
    let unknown = json!({"status":"unverifiedFloor"});
    let Some(e) = ends else { return Ok(unknown) };
    if feature["off_normal"] == true
        || !feature["counterbore"].is_null()
        || !feature["countersink"].is_null()
    {
        return Ok(unknown);
    }
    let l = &stack.layers[idx];
    let layer = BoreLayer {
        start: stack.start,
        axis: stack.axis,
        t: l.t,
        diameter_mm: l.d_mm,
    };
    let Some(t) = renderer.flat_bore_floor(&l.body, &layer, feature, s.direction)? else {
        return Ok(unknown);
    };
    let gap = (t - e.tip_t) * s.direction;
    Ok(
        json!({"status":margin(gap),"scope":if e.outer_verified {"tipPlane"} else {"axisOnly"},"layer":idx,"floorT":t,"gapMm":gap}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn length_is_not_pitch_or_head_diameter() {
        let read = |spec: &str| nominal("螺钉", spec, bom_metric(spec)?);
        assert_eq!(read("柱头 M5x9(头径8,钢)"), Some(9.));
        assert_eq!(read("盘头 M2.5×6mm"), Some(6.));
        for s in [
            "柱头 M4×0.7",
            "盘头 M5x8x2",
            "沉头 M4×8",
            "组合圆头 M4×8",
            "M4×7",
            "柱头 M3×6/M3×8",
            "柱头 M4×7(或8)",
        ] {
            assert_eq!(read(s), None, "{s}");
        }
    }
    #[test]
    fn bottoming_and_mixed_profiles_are_only_candidates() {
        assert_eq!(margin(-0.2), "pastFloorCandidate");
        assert_eq!(margin(0.), "bottomingCandidate");
        assert_eq!(margin(0.5), "axialGap");
        let part = |seat, rod_end| Shoulder {
            seat,
            rod_end,
            shaft: 3.,
            head: 5.,
            direction: 1.,
        };
        assert!(!profile_differs(&part(0., 8.), &part(12., 4.)));
        assert!(profile_differs(&part(0., 8.), &part(12., 5.)));
    }
}
