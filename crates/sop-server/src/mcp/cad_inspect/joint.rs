//! 孔串坐标下的支承与旋合。实体对报告的是最长一段同规格螺纹的交叠，不按孔层分摊。
use super::*;
use sop_render::{BoreLayer, ShaftAlignment};

mod length;

const EPS: f64 = 0.001; // 与 SolidCraft 共轴孔的毫米位置容差一致。

fn metric(value: &str) -> Option<f64> {
    let number = value.strip_prefix(['M', 'm'])?;
    let len = number
        .bytes()
        .take_while(|c| c.is_ascii_digit() || *c == b'.')
        .count();
    let d = number[..len].parse::<f64>().ok()?;
    let rest = number[len..].trim();
    let rest = rest.strip_suffix("LH").unwrap_or(rest).trim();
    if !rest.is_empty() {
        let pitch = rest
            .strip_prefix(['x', 'X', '×', '*'])?
            .trim()
            .parse::<f64>()
            .ok()?;
        if !pitch.is_finite() || pitch <= 0. {
            return None;
        }
    }
    (d.is_finite() && d > 0.).then_some(d)
}

pub(super) fn has_metric(text: &str) -> bool {
    text.match_indices(['M', 'm'])
        .any(|(i, _)| text[i + 1..].starts_with(|c: char| c.is_ascii_digit()))
}

// 只从可靠物料行中取单一 M 规格，不从光杆或底孔测量反推公称直径。
pub(super) fn bom_metric(spec: &str) -> Option<(f64, &str)> {
    let mut found = None;
    for (i, _) in spec.match_indices(['M', 'm']) {
        let tail = &spec[i + 1..];
        if !tail.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        if spec[..i].ends_with(|c: char| c.is_ascii_alphanumeric()) || found.is_some() {
            return None;
        }
        let end = tail
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(tail.len());
        let rest = &tail[end..];
        if let Some(length) = rest.strip_prefix(['x', 'X', '×', '*']) {
            if !length
                .trim_start()
                .starts_with(|c: char| c.is_ascii_digit())
            {
                return None;
            }
        } else if !rest.is_empty()
            && !rest.starts_with([' ', '，', ',', '）', ')', '；', ';'])
            && !rest.starts_with("螺母")
            && !rest.starts_with("六角螺母")
        {
            return None;
        }
        found = Some((metric(&spec[i..i + 1 + end])?, rest.trim_start()));
    }
    found
}

fn same_specification(name: &str, spec: Option<(f64, &str)>) -> bool {
    let (Some((d, a)), Some((other, b))) = (bom_metric(name), spec) else {
        return false;
    };
    d == other
        && (a == b
            || length::dimension(a)
                .zip(length::dimension(b))
                .is_some_and(|(x, y)| x == y))
}

struct Shoulder {
    seat: f64,
    direction: f64,
    rod_end: f64,
    shaft: f64,
    head: f64,
}

pub(super) fn sample_length(
    renderer: &mut Renderer,
    groups: &fasteners::Groups,
    stack: &Stack,
    path: &str,
    body: &str,
) -> Result<Option<f64>, RenderError> {
    let Some(s) = shoulder(groups.profile(stack, body)) else {
        return Ok(None);
    };
    Ok(length::measure(renderer, stack, body, path, &s)?
        .filter(|ends| ends.outer_verified)
        .map(|e| (e.tip_t - e.seat_t) * s.direction))
}

pub(super) fn head_direction(profile: Vec<ShaftAlignment>) -> Option<f64> {
    shoulder(profile).map(|s| s.direction)
}

// 只接受一段直杆与相接的大径头。不跨越退刀槽，也不把头部当成入孔杆长。
fn shoulder(mut profile: Vec<ShaftAlignment>) -> Option<Shoulder> {
    profile.sort_by(|a, b| a.t[0].total_cmp(&b.t[0]));
    let [a, b] = profile.as_slice() else {
        return None;
    };
    if (a.t[1] - b.t[0]).abs() > EPS
        || a.offset_mm.max(b.offset_mm) > EPS
        || (a.diameter_mm - b.diameter_mm).abs() <= EPS
    {
        return None;
    }
    let (head, rod, direction, seat, rod_end) = if a.diameter_mm > b.diameter_mm {
        (a, b, 1., a.t[1], b.t[1])
    } else {
        (b, a, -1., b.t[0], a.t[0])
    };
    Some(Shoulder {
        seat,
        direction,
        rod_end,
        shaft: rod.diameter_mm,
        head: head.diameter_mm,
    })
}

fn support(
    renderer: &mut Renderer,
    stack: &Stack,
    layers: &Value,
    body: &str,
    host: usize,
    s: &Shoulder,
) -> Result<Value, RenderError> {
    let unknown = |why: &str| json!({"status":"unknown","reason":why});
    let mut order: Vec<_> = (0..stack.layers.len()).collect();
    if s.direction < 0. {
        order.reverse();
    }
    let first = order[0];
    let entry = usize::from(s.direction < 0.);
    let target = &stack.layers[host];
    let interface = target.t[entry];
    let distance = (interface - s.seat) * s.direction;
    if host == first || distance <= EPS || (s.rod_end - interface) * s.direction <= EPS {
        return Ok(unknown("noClampedStack"));
    }
    let mut prev = body;
    let mut prev_t = s.seat;
    let mut prev_d = s.shaft;
    let mut clamped = Vec::new();
    for i in order {
        let l = &stack.layers[i];
        let bore = &layers[i]["bore"];
        if bore["status"] != "matched"
            || bore["feature"]["off_normal"] == true
            || !bore["feature"]["counterbore"].is_null()
            || !bore["feature"]["countersink"].is_null()
        {
            return Ok(unknown("unverifiedOrSteppedBore"));
        }
        if i != host
            && (bore["kind"] != "through"
                || bore["threadStatus"] == "explicit"
                || l.d_mm + EPS < s.shaft)
        {
            return Ok(unknown("notClearThroughLayer"));
        }
        if prev == l.body || (prev_t - l.t[entry]).abs() > EPS {
            return Ok(unknown("gapOrOverlappingLayers"));
        }
        let inner = prev_d.max(l.d_mm).max(s.shaft);
        if s.head <= inner + EPS {
            return Ok(unknown("noBearingAnnulus"));
        }
        let axis = BoreLayer {
            start: stack.start,
            axis: stack.axis,
            t: l.t,
            diameter_mm: l.d_mm,
        };
        if !renderer.bore_support(
            &axis,
            [prev, &l.body],
            l.t[entry],
            (inner + s.head) / 4.,
            s.direction,
        )? {
            return Ok(unknown("supportNotVerified"));
        }
        if i == host {
            let span = (s.rod_end - interface) * s.direction;
            return Ok(
                json!({"status":"supported","layers":clamped,"seatT":s.seat,"interfaceT":interface,
                "supportedSpanMm":distance,"shaftInHostMm":span.min(l.t[1]-l.t[0])}),
            );
        }
        clamped.push(i);
        prev = &l.body;
        prev_t = l.t[1 - entry];
        prev_d = l.d_mm;
    }
    Ok(unknown("noInterface"))
}

pub(super) fn measure(
    renderer: &mut Renderer,
    groups: &fasteners::Groups,
    stack: &Stack,
    record: Option<&IngestRecord>,
    item: &mut Value,
) -> Result<(), RenderError> {
    let mut ends = HashMap::new();
    let mut pairs = item["bodyPairs"].take();
    let layers = &item["layers"];
    let candidates = &item["shaftCandidates"];
    for check in pairs
        .as_array_mut()
        .ok_or_else(|| RenderError::Protocol("缺少实体对".into()))?
    {
        let body = check["shaft"]["body"]
            .as_str()
            .ok_or_else(|| RenderError::Protocol("缺少杆件实体".into()))?;
        let path = &check["shaft"]["occurrence"];
        let candidate = candidates
            .as_array()
            .and_then(|c| c.iter().find(|c| c["occurrence"] == *path));
        let Some(c) = candidate else { continue };
        let id = &c["identity"];
        let threaded = matches!(
            id["role"].as_str(),
            Some("screw" | "screwAssembly" | "bolt" | "stud")
        );
        let mut joint = json!({"engagementScope":"bodyPair","effectiveEngagementMm":null,"nominalDiameterMm":null,"clampThicknessMm":null});
        let host = &check["host"]["body"];
        let engagement = &check["threadEngagement"];
        let oriented = engagement["a"] == body && engagement["b"] == *host;
        let measured = oriented
            .then(|| engagement["engagement_length_mm"].as_f64())
            .flatten();
        let designation = engagement["designation"].as_str().and_then(metric);
        let line = id["bom"]["row"]
            .as_u64()
            .and_then(|row| record?.bom.iter().find(|l| u64::from(l.row) == row));
        let spec = line.and_then(|l| {
            let field = l
                .specification
                .as_deref()
                .filter(|s| has_metric(s))
                .unwrap_or(&l.name);
            bom_metric(field)
        });
        let ambiguous_bom = line.is_some_and(|l| {
            (has_metric(&l.name) || l.specification.as_deref().is_some_and(has_metric))
                && spec.is_none()
                || (has_metric(&l.name)
                    && l.specification.as_deref().is_some_and(has_metric)
                    && !same_specification(&l.name, spec))
        });
        let bom = spec.map(|(d, _)| d);
        let indices = check["candidateLayers"]
            .as_array()
            .ok_or_else(|| RenderError::Protocol("缺少候选孔层".into()))?;
        let hole_diameter = match indices.as_slice() {
            [i] => i
                .as_u64()
                .and_then(|i| {
                    layers[i as usize]["bore"]["feature"]["thread"]["designation"].as_str()
                })
                .and_then(metric),
            _ => None,
        };
        let differs =
            |a: Option<f64>, b: Option<f64>| matches!((a,b),(Some(a),Some(b)) if (a-b).abs()>EPS);
        let conflict = differs(designation, bom) || differs(hole_diameter, designation.or(bom));
        if conflict {
            joint["diametersMm"] = json!({"bom":bom,"engagement":designation,"bore":hole_diameter});
        }
        let nominal = if threaded && !conflict && !ambiguous_bom {
            designation.or(bom)
        } else {
            None
        };
        joint["nominalDiameterMm"] = json!(nominal);
        if nominal.is_some() {
            joint["diameterSource"] = if designation.is_some() {
                json!("threadEngagement")
            } else {
                json!({"bomRow":id["bom"]["row"]})
            };
        }
        joint["effectiveEngagementMm"] = json!(measured);
        let issue = if !threaded {
            Some("unverifiedFastenerRole")
        } else if ambiguous_bom {
            Some("ambiguousBomSpecification")
        } else if conflict {
            Some("diameterConflict")
        } else if engagement.is_null() {
            Some("noThreadEngagement")
        } else if !oriented {
            Some("reversedThreadRoles")
        } else if designation.is_none() {
            Some("unsupportedThreadDesignation")
        } else {
            None
        };
        joint["engagementIssue"] = json!(issue);
        let mut bearing = json!({"status":"unknown","reason":"ambiguousSupport"});
        joint["length"] = json!({"status":"unverifiedProfile"});
        if threaded
            && id["role"] != "stud"
            && indices.len() == 1
            && stack.layers.len() <= fit::MAX_LAYERS
            && check["status"] != "unchecked"
            && let Some(idx) = indices[0].as_u64().map(|x| x as usize)
            && let Some(s) = shoulder(groups.profile(stack, body))
        {
            let path = path
                .as_str()
                .ok_or_else(|| RenderError::Protocol("缺少杆件实例".into()))?;
            let e = match ends.entry(body.to_owned()) {
                std::collections::hash_map::Entry::Vacant(slot) => {
                    *slot.insert(length::measure(renderer, stack, body, path, &s)?)
                }
                std::collections::hash_map::Entry::Occupied(slot) => *slot.get(),
            };
            let expected = line.and_then(|l| {
                if id["role"] == "screwAssembly" || ambiguous_bom {
                    return None;
                }
                length::nominal(
                    &l.name,
                    l.specification.as_deref().unwrap_or_default(),
                    spec?,
                )
            });
            let mut dimensions = length::describe(groups, path, &s, e, expected, nominal);
            if let Some(l) = line {
                dimensions["bomRow"] = json!(l.row);
            }
            let bore = &layers[idx]["bore"];
            if bore["kind"] == "blind" && bore["status"] == "matched" {
                dimensions["blindFloor"] = length::floor(renderer, stack, idx, bore, &s, e)?;
            }
            if let (Some(actual), Some(max)) = (measured, dimensions["underHeadLengthMm"].as_f64())
                && actual > max + EPS
            {
                joint["engagementIssue"] = json!("lengthEvidenceConflict");
            }
            joint["length"] = dimensions;
            bearing = support(renderer, stack, layers, body, idx, &s)?;
            // 支承跨度只有在承接件的身份另有依据时才作为夹持厚度。
            if bearing["status"] == "supported"
                && !conflict
                && !ambiguous_bom
                && (engagement.is_null() || oriented)
                && (layers[idx]["identity"]["role"] == "nut"
                    || layers[idx]["bore"]["threadStatus"] == "explicit")
            {
                joint["clampThicknessMm"] = bearing["supportedSpanMm"].clone();
            }
        }
        joint["support"] = bearing;
        check["joint"] = joint;
    }
    item["bodyPairs"] = pairs;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn head_is_not_part_of_the_shank_in_either_direction() {
        let profile = |d, t| ShaftAlignment {
            diameter_mm: d,
            t,
            offset_mm: 0.,
        };
        let a = profile(6., [0., 2.]);
        let b = profile(3., [2., 12.]);
        assert_eq!(
            shoulder(vec![b, a]).map(|s| (s.direction, s.seat, s.rod_end)),
            Some((1., 2., 12.))
        );
        assert_eq!(
            shoulder(vec![b, profile(6., [12., 14.])]).map(|s| (s.direction, s.seat, s.rod_end)),
            Some((-1., 12., 2.))
        );
        assert!(shoulder(vec![a, profile(3., [2.4, 12.])]).is_none());
        assert_eq!(bom_metric("组合螺钉 M2.5×8").map(|x| x.0), Some(2.5));
        assert_eq!(bom_metric("M3×6/M4×8"), None);
        assert!(!same_specification("盘头螺钉 M5×12", bom_metric("M5×8")));
        assert!(same_specification("盘头螺钉 M5×8", bom_metric("M5x8mm")));
        assert!(same_specification(
            "盘头螺钉 M5× 8",
            bom_metric("M5 * 8.0 mm")
        ));
        assert!(!same_specification("盘头螺钉 M5×8", bom_metric("M5x8/10")));
    }
}
