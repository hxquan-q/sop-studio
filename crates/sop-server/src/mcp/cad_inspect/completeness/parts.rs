//! 孔口端面与孔内外圆分开取证。同轴或投影重叠不能单独证明接触。
use super::*;
use sop_render::{BoreLayer, InterfaceProbe, ProbeNormal};

const TOL: f64 = 0.001;

struct Candidate {
    site: usize,
    layer: BoreLayer,
    t: f64,
    a: String,
    b: String,
    inner: f64,
    outer: f64,
    overlap: Option<[f64; 2]>,
}

fn related(a: &str, b: &str) -> bool {
    cad_preview::within(a, b) || cad_preview::within(b, a)
}

impl Candidate {
    fn probes(&self, first: &str, second: &str) -> [InterfaceProbe; 2] {
        let normals = if self.overlap.is_some() {
            [ProbeNormal::Outward, ProbeNormal::Inward]
        } else {
            [ProbeNormal::Forward, ProbeNormal::Backward]
        };
        [0, 1].map(|i| InterfaceProbe {
            body: [first, second][i].to_owned(),
            layer: self.layer,
            t: self.t,
            radius: [self.inner, self.outer][i],
            normal: normals[i],
        })
    }
    fn point(&self) -> [f64; 3] {
        let norm = self.layer.axis.iter().map(|v| v * v).sum::<f64>().sqrt();
        [0, 1, 2].map(|k| self.layer.start[k] + self.layer.axis[k] * self.t / norm)
    }
}

pub(super) fn scan(
    renderer: &mut Renderer,
    scene: &SceneBodies,
    sites: &[Site<'_>],
    groups: &fasteners::Groups,
    matches: &materials::Matches,
    unchecked: &HashSet<&str>,
    record: Option<&IngestRecord>,
) -> Result<(Vec<Value>, Value), RenderError> {
    let mut excluded: HashSet<_> = matches.by_path.keys().map(String::as_str).collect();
    for s in sites {
        excluded.extend(s.rods.iter().filter_map(|r| r["occurrence"].as_str()));
    }
    let selected: HashSet<_> = scene
        .components()
        .filter(|(p, _)| {
            !excluded.contains(p)
                && groups.role(p).is_none()
                && !groups.conflicted(p)
                && scene.direct_bodies(p).next().is_some()
        })
        .map(|(p, _)| p.to_owned())
        .collect();
    let cylinders = renderer.part_cylinders(scene, &selected)?;
    let labels = assembly::host_labels(scene, record);
    let mut probes = Vec::new();
    let mut candidates = Vec::new();
    let mut near_rims = Vec::new();
    let mut oversize = 0;
    let mut holes = 0;
    for (site, s) in sites.iter().enumerate() {
        let stack = s.stack;
        let valid = |i: usize| {
            let l = &stack.layers[i];
            selected.contains(s.paths[i])
                && !unchecked.contains(l.body.as_str())
                && l.slot.is_none()
                && l.d_mm > 0.
                && l.t[1] - l.t[0] > TOL
        };
        for (i, l) in stack.layers.iter().enumerate().filter(|(i, _)| valid(*i)) {
            holes += 1;
            let host = s.paths[i];
            let layer = BoreLayer {
                start: stack.start,
                axis: stack.axis,
                t: l.t,
                diameter_mm: l.d_mm,
            };
            for (j, r) in stack.layers.iter().enumerate().filter(|(j, _)| valid(*j)) {
                if related(host, s.paths[j]) || (l.t[1] - r.t[0]).abs() > TOL {
                    continue;
                }
                // 从较大的孔口向外留出四分之一半径，避开孔边棱线。
                let radius = l.d_mm.max(r.d_mm) * 0.625;
                let c = Candidate {
                    site,
                    layer,
                    t: (l.t[1] + r.t[0]) * 0.5,
                    a: host.into(),
                    b: s.paths[j].into(),
                    inner: radius,
                    outer: radius,
                    overlap: None,
                };
                probes.extend(c.probes(&l.body, &r.body));
                // 薄壁孔口的外缘可能落在首圈以内，补一圈靠近孔缘的采样，整对仍只计一次。
                let near = l.d_mm.max(r.d_mm) * 0.5 + 2. * TOL;
                if near < radius {
                    near_rims.push((candidates.len(), near));
                }
                candidates.push(c);
            }
            for cylinder in &cylinders {
                let Some(aligned) = cylinder.align(stack.start, stack.axis) else {
                    continue;
                };
                if aligned.offset_mm > TOL
                    || related(host, &cylinder.occurrence)
                    || unchecked.contains(cylinder.body.as_str())
                {
                    continue;
                }
                let lo = l.t[0].max(aligned.t[0]);
                let hi = l.t[1].min(aligned.t[1]);
                if hi - lo <= TOL || aligned.diameter_mm <= 0. {
                    continue;
                }
                if aligned.diameter_mm > l.d_mm + 1e-6 {
                    oversize += 1;
                    continue;
                }
                let c = Candidate {
                    site,
                    layer,
                    t: (lo + hi) * 0.5,
                    a: cylinder.occurrence.clone(),
                    b: host.into(),
                    inner: aligned.diameter_mm / 2.,
                    outer: l.d_mm / 2.,
                    overlap: Some([lo, hi]),
                };
                probes.extend(c.probes(&cylinder.body, &l.body));
                candidates.push(c);
            }
        }
    }
    let total = candidates.len();
    for &(i, radius) in &near_rims {
        for side in [0, 1] {
            let mut p = probes[2 * i + side].clone();
            p.radius = radius;
            probes.push(p);
        }
    }
    let confirmed = renderer.interface_probes(&probes)?;
    let both = |i: usize| confirmed[2 * i] && confirmed[2 * i + 1];
    let mut accepted: Vec<_> = (0..total).map(both).collect();
    for (n, (i, radius)) in near_rims.into_iter().enumerate() {
        if !accepted[i] && both(total + n) {
            accepted[i] = true;
            candidates[i].inner = radius;
        }
    }
    let mut sections = Vec::new();
    let mut rays = Vec::new();
    let mut radial = Vec::new();
    for (i, c) in candidates.iter().enumerate() {
        if !accepted[i] {
            continue;
        }
        let mut row = json!({"kind":"partInterface","site":c.site,"a":c.a,"b":c.b,"point":c.point(),"axis":c.layer.axis,
            "aBomRows":labels.get(c.a.as_str()).map(|v|&v.0),"bBomRows":labels.get(c.b.as_str()).map(|v|&v.0)});
        if let Some([lo, hi]) = c.overlap {
            let gap = if (c.outer - c.inner).abs() < 1e-9 {
                0.
            } else {
                c.outer - c.inner
            };
            row["relation"] = json!("coaxialNesting");
            row["outerDiameterMm"] = json!(2. * c.inner);
            row["boreDiameterMm"] = json!(2. * c.outer);
            row["axialOverlapMm"] = json!(hi - lo);
            row["radiusDifferenceMm"] = json!(gap);
            if gap > TOL {
                let center = c.point();
                let origins = c.layer.ring(c.t, c.inner)?;
                let unit = c.layer.ring(c.t, 1.)?;
                for j in 0..4 {
                    let direction = [0, 1, 2].map(|k| unit[j][k] - center[k]);
                    rays.push((origins[j], direction));
                }
                radial.push(sections.len());
            } else {
                row["radialStatus"] = json!("nominalCoincidence");
            }
        } else {
            row["relation"] = json!("localFaceContact");
            row["sampleRadiusMm"] = json!(c.inner);
        }
        sections.push(row);
    }
    let warnings = check_radial(renderer, &rays, &radial, &mut sections)?;
    let mut pairs = BTreeSet::new();
    let mut touched = BTreeSet::new();
    for r in &sections {
        let mut pair = [r["a"].as_str(), r["b"].as_str()];
        pair.sort();
        pairs.insert(pair);
        touched.extend(pair);
    }
    let contacts = sections
        .iter()
        .filter(|r| r["relation"] == "localFaceContact")
        .count();
    let instances: BTreeSet<_> = selected.iter().collect();
    let coverage = json!({"scope":"boreInterfaces","instances":instances,"eligibleInstances":selected.len(),"cylinderSegments":cylinders.len(),"holeLayers":holes,"oversizeExcluded":oversize,"sampledCandidates":total,"rejectedByNormals":total-sections.len(),"faceSections":contacts,"nestedSections":sections.len()-contacts,"instancePairs":pairs.len(),"observedInstances":touched.len(),"radialWarnings":warnings,"intermediateSections":sections.iter().filter(|r|r["radialStatus"]=="intermediateObserved").count()});
    Ok((sections, coverage))
}

fn check_radial(
    renderer: &mut Renderer,
    rays: &[([f64; 3], [f64; 3])],
    indices: &[usize],
    sections: &mut [Value],
) -> Result<usize, RenderError> {
    let mut warnings = 0;
    // 保持每截面四线同批。只核实两圈之间的首交，不用射线推算最小间隙或可装入方向。
    for (batch, ids) in rays.chunks(64).zip(indices.chunks(16)) {
        let (hits, count) = renderer.interface_rays(batch)?;
        warnings += count;
        for (&index, four) in ids.iter().zip(hits.as_chunks::<4>().0) {
            let row = &mut sections[index];
            let gap = row["radiusDifferenceMm"]
                .as_f64()
                .ok_or_else(|| RenderError::Protocol("缺少孔轴半径差".into()))?;
            let mut between = BTreeSet::new();
            let mut unclear = count != 0;
            let mut walls = 0;
            for ray in four {
                if ray.iter().any(|h| {
                    h.occurrence.as_deref() == row["b"].as_str() && (h.depth - gap).abs() <= TOL
                }) {
                    walls += 1;
                }
                // 套筒与轴或孔壁贴合时，第三件首交可能恰在射线端点。
                for h in ray.iter().filter(|h| h.depth <= gap + TOL) {
                    match &h.occurrence {
                        Some(p) if row["a"] == *p && h.depth <= TOL => (),
                        Some(p) if row["b"] == *p && (h.depth - gap).abs() <= TOL => (),
                        Some(p) if row["a"] != *p && row["b"] != *p => {
                            between.insert(p);
                        }
                        _ => unclear = true,
                    }
                }
            }
            let status = if !between.is_empty() {
                "intermediateObserved"
            } else if unclear || walls < 4 {
                "incomplete"
            } else {
                "noIntermediateHit"
            };
            row["radialStatus"] = json!(status);
            row["wallHits"] = json!(walls);
            row["partial"] = json!(unclear || walls < 4);
            row["intermediate"] = json!(between);
        }
    }
    Ok(warnings)
}
