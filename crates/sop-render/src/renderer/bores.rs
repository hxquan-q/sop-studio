//! 用世界实体的原生孔特征核对孔层；端部采样只提供局部证据。

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};
use sop_geometry::{AXIS_PARALLEL_TOL, CLASSIFY_BATCH, POSITION_TOL, Ray, SIZE_TOL, Vec3};

use super::{Renderer, STEP_TIMEOUT};
use crate::RenderError;

#[derive(Debug, Clone, Copy)]
pub struct BoreLayer {
    pub start: [f64; 3],
    pub axis: [f64; 3],
    /// 沿孔串轴线相对 start 的两端投影，单位 mm，按升序排列。
    pub t: [f64; 2],
    /// 孔层最窄处直径，不含沉孔扩径。
    pub diameter_mm: f64,
}

/// 世界实体上沿孔串轴线定位的采样环，t 和半径单位为 mm。
#[derive(Debug, Clone)]
pub struct InterfaceProbe {
    pub body: String,
    pub layer: BoreLayer,
    pub t: f64,
    pub radius: f64,
    pub normal: ProbeNormal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeNormal {
    Outward,
    Inward,
    Forward,
    Backward,
}

#[derive(Deserialize)]
struct Hole<'a> {
    body: &'a str,
    center: [f64; 3],
    axis: [f64; 3],
    depth: f64,
    diameter: f64,
    through: bool,
}

fn vector([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn radial_samples(ray: &Ray, t: f64, radius: f64) -> [([f64; 3], Vec3); 4] {
    let axis = ray.direction;
    let reference = if axis.x.abs() < axis.z.abs() {
        Vec3::new(1., 0., 0.)
    } else {
        Vec3::new(0., 0., 1.)
    };
    let cross = axis.cross(reference);
    let u = cross.scale(1. / cross.norm());
    let v = axis.cross(u);
    [u, v, u.scale(-1.), v.scale(-1.)].map(|r| {
        let p = ray.at(t) + r.scale(radius);
        ([p.x, p.y, p.z], r)
    })
}

fn radial_points(ray: &Ray, t: f64, radius: f64) -> [[f64; 3]; 4] {
    radial_samples(ray, t, radius).map(|(point, _)| point)
}

fn matches_normal(sample: &Value, axis: Vec3, accept: impl FnOnce(&str) -> bool) -> bool {
    if sample["class"] != "on" || !sample["face"].as_str().is_some_and(accept) {
        return false;
    }
    let Ok(normal) = <[f64; 3]>::deserialize(&sample["normal"]) else {
        return false;
    };
    vector(normal)
        .unit()
        .is_some_and(|n| n.dot(axis) >= 1. - AXIS_PARALLEL_TOL)
}

fn unknown(status: &str) -> Value {
    json!({"status": status, "kind": "unknown", "threadStatus": "unknown"})
}

impl BoreLayer {
    fn ray(&self) -> Result<Ray, RenderError> {
        let direction = vector(self.axis)
            .unit()
            .ok_or_else(|| RenderError::Invalid("孔串轴向量为零".into()))?;
        Ok(Ray {
            origin: vector(self.start),
            direction,
        })
    }

    pub fn ring(&self, t: f64, radius: f64) -> Result<[[f64; 3]; 4], RenderError> {
        Ok(radial_points(&self.ray()?, t, radius))
    }

    pub fn match_hole(&self, body: &str, report: &Value) -> Result<Value, RenderError> {
        let entries = |key: &str| {
            report[key]
                .as_array()
                .ok_or_else(|| RenderError::Protocol(format!("inspect.holes 缺少 {key} 数组")))
        };
        for entry in entries("unchecked")? {
            let name = entry["body"]
                .as_str()
                .ok_or_else(|| RenderError::Protocol("inspect.holes 未检查项缺少实体名".into()))?;
            if name == body {
                let mut result = unknown("unchecked");
                result["reason"] = entry["reason"].clone();
                return Ok(result);
            }
        }

        let stack = self.ray()?;
        let mut matched = None;
        for feature in entries("holes")? {
            let hole = Hole::deserialize(feature)
                .map_err(|e| RenderError::Protocol(format!("inspect.holes: {e}")))?;
            if hole.body != body || (hole.diameter - self.diameter_mm).abs() > SIZE_TOL {
                continue;
            }
            let native = Ray {
                origin: vector(hole.center),
                direction: vector(hole.axis)
                    .unit()
                    .ok_or_else(|| RenderError::Protocol("inspect.holes 孔轴向量为零".into()))?,
            };
            if !native.parallel(&stack, AXIS_PARALLEL_TOL) {
                continue;
            }
            // 原生孔从孔口沿自身轴向计深，反轴时孔口对应孔层的较大投影。
            let ends = [native.origin, native.at(hole.depth)].map(|p| p - stack.origin);
            let [a, b] = ends.map(|p| p.dot(stack.direction));
            if (a.min(b) - self.t[0]).abs() > POSITION_TOL
                || (a.max(b) - self.t[1]).abs() > POSITION_TOL
                || ends.iter().any(|p| p.cross(stack.direction).norm() > 0.1)
            {
                continue;
            }
            if matched.is_some() {
                return Ok(unknown("ambiguous"));
            }
            matched = Some((feature, hole.through));
        }
        let Some((feature, through)) = matched else {
            return Ok(unknown("unmatched"));
        };
        let thread = &feature["thread"];
        let thread_status = if thread.is_null() {
            "unknown"
        } else if thread["designation"].is_string()
            && thread["hand"].is_string()
            && thread["modeled"].is_boolean()
        {
            "explicit"
        } else {
            return Err(RenderError::Protocol("inspect.holes 螺纹字段不完整".into()));
        };
        Ok(json!({
            "status": "matched",
            "kind": if through { "through" } else { "blind" },
            "threadStatus": thread_status,
            "feature": feature,
        }))
    }
}

/// 头下和杆端为垂直轴线的平面，坐标均沿孔串轴投影。
#[derive(Debug, Clone, Copy)]
pub struct FastenerEnds {
    pub seat_t: f64,
    pub tip_t: f64,
    pub seat_face: u64,
    pub tip_face: u64,
    /// 轴心首交不排除外圈凸起，只有整体外界也吻合才能用作全长上限。
    pub outer_verified: bool,
}

struct Plane {
    t: f64,
    index: u64,
    name: String,
}

impl Renderer {
    fn cross_planes(&mut self, body: &str, ray: &Ray) -> Result<Vec<Plane>, RenderError> {
        let topology = self.session.tool(
            "body_topology",
            json!({"body":body,"faces":"all"}),
            STEP_TIMEOUT,
        )?;
        let faces = topology["faces"]
            .as_array()
            .filter(|_| topology["body"] == body)
            .ok_or_else(|| RenderError::Protocol("拓扑与实际实体不符".into()))?;
        let mut planes = Vec::new();
        for f in faces {
            if f["surface_type"] != "plane" || f["exact"] != true {
                continue;
            }
            let (Ok(point), Ok(normal), Some(index), Some(name)) = (
                <[f64; 3]>::deserialize(&f["point"]),
                <[f64; 3]>::deserialize(&f["plane_normal"]),
                f["index"].as_u64(),
                f["name"].as_str(),
            ) else {
                continue;
            };
            if !vector(normal)
                .unit()
                .is_some_and(|n| n.dot(ray.direction).abs() >= 1. - AXIS_PARALLEL_TOL)
            {
                continue;
            }
            let t = (vector(point) - ray.origin).dot(ray.direction);
            planes.push(Plane {
                t,
                index,
                name: name.to_owned(),
            });
        }
        Ok(planes)
    }

    /// 包围盒这里只作最外边界约束，长度取自两个精确平面。圆柱的终点可能只是倒角起点。
    pub fn fastener_ends(
        &mut self,
        occurrence: &str,
        body: &str,
        rod: &BoreLayer,
        head_diameter: f64,
        sign: f64,
    ) -> Result<Option<FastenerEnds>, RenderError> {
        let ray = rod.ray()?;
        let [seat, end] = if sign > 0. {
            rod.t
        } else {
            [rod.t[1], rod.t[0]]
        };
        let planes = self.cross_planes(body, &ray)?;
        let Some(seat_plane) = planes.iter().find(|p| (p.t - seat).abs() <= POSITION_TOL) else {
            return Ok(None);
        };
        let Some(tip_plane) = planes
            .iter()
            .filter(|p| (p.t - end) * sign >= -POSITION_TOL)
            .max_by(|a, b| (a.t * sign).total_cmp(&(b.t * sign)))
        else {
            return Ok(None);
        };
        let (seat_t, tip_t) = (seat_plane.t, tip_plane.t);
        let bounds = self.occurrence_bounds(occurrence)?;
        let outer = [0, 1, 2].map(|i| {
            if rod.axis[i] * sign >= 0. {
                bounds.max[i]
            } else {
                bounds.min[i]
            }
        });
        let outer_t = (vector(outer) - ray.origin).dot(ray.direction);
        let outer_verified = (outer_t - tip_t).abs() <= POSITION_TOL;
        let axis = ray.direction.scale(sign);
        if !outer_verified {
            // 斜放时世界包围盒角点会超出真实端面。只取轴心首交，不将其当整体外界。
            if (outer_t - tip_t) * sign < 0.
                || rod.axis.iter().filter(|v| v.abs() > 1e-9).count() < 2
            {
                return Ok(None);
            }
            let from = ray.at(outer_t + sign * head_diameter);
            let (hit, _) = self.pick_ray_through(
                [from.x, from.y, from.z],
                [-axis.x, -axis.y, -axis.z],
                occurrence,
            )?;
            if !hit.is_some_and(|h| {
                h.occurrence == occurrence
                    && h.body.as_deref() == Some(body)
                    && (vector(h.point) - ray.at(tip_t)).norm() <= POSITION_TOL
            }) {
                return Ok(None);
            }
        }
        let ring = radial_points(&ray, seat_t, (rod.diameter_mm + head_diameter) / 4.);
        let p = ray.at(tip_t);
        let mut points = ring.to_vec();
        points.push([p.x, p.y, p.z]);
        let expected = |i| {
            if i == 4 {
                tip_plane.name.as_str()
            } else {
                seat_plane.name.as_str()
            }
        };
        if !self.normal_at(body, &points, axis, |i, name| name == expected(i))? {
            return Ok(None);
        }
        Ok(Some(FastenerEnds {
            seat_t,
            tip_t,
            seat_face: seat_plane.index,
            tip_face: tip_plane.index,
            outer_verified,
        }))
    }

    fn classify_points(
        &mut self,
        body: &str,
        points: &[[f64; 3]],
    ) -> Result<Vec<Value>, RenderError> {
        let mut report = self.session.command(
            "inspect.classify_points",
            json!({"body":body,"points":points}),
            STEP_TIMEOUT,
        )?;
        let same_body = report["body"] == body;
        report
            .get_mut("results")
            .and_then(Value::as_array_mut)
            .filter(|r| same_body && r.len() == points.len())
            .map(std::mem::take)
            .ok_or_else(|| RenderError::Protocol("采样点分类回包与实体或点数不符".into()))
    }

    pub fn interior_samples(
        &mut self,
        body: &str,
        points: &[[f64; 3]],
    ) -> Result<Vec<bool>, RenderError> {
        let mut inside = Vec::with_capacity(points.len());
        for batch in points.chunks(CLASSIFY_BATCH) {
            for sample in self.classify_points(body, batch)? {
                inside.push(match sample["class"].as_str() {
                    Some("inside") => true,
                    Some("outside" | "on") => false,
                    _ => return Err(RenderError::Protocol("采样点分类无效".into())),
                });
            }
        }
        Ok(inside)
    }

    fn normal_at(
        &mut self,
        body: &str,
        points: &[[f64; 3]],
        axis: Vec3,
        mut accept: impl FnMut(usize, &str) -> bool,
    ) -> Result<bool, RenderError> {
        let results = self.classify_points(body, points)?;
        Ok(results
            .iter()
            .enumerate()
            .all(|(i, sample)| matches_normal(sample, axis, |name| accept(i, name))))
    }

    /// 同一截面四点均命中指定方向的有名面才算通过，按输入顺序返回。
    pub fn interface_probes(
        &mut self,
        probes: &[InterfaceProbe],
    ) -> Result<Vec<bool>, RenderError> {
        let mut by_body: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (i, probe) in probes.iter().enumerate() {
            by_body.entry(&probe.body).or_default().push(i);
        }
        let mut matched = vec![false; probes.len()];
        for (body, indices) in by_body {
            for batch in indices.chunks(CLASSIFY_BATCH / 4) {
                let mut points = Vec::with_capacity(batch.len() * 4);
                let mut normals = Vec::with_capacity(batch.len() * 4);
                for &i in batch {
                    let probe = &probes[i];
                    let ray = probe.layer.ray()?;
                    for (point, radial) in radial_samples(&ray, probe.t, probe.radius) {
                        points.push(point);
                        normals.push(match probe.normal {
                            ProbeNormal::Outward => radial,
                            ProbeNormal::Inward => radial.scale(-1.),
                            ProbeNormal::Forward => ray.direction,
                            ProbeNormal::Backward => ray.direction.scale(-1.),
                        });
                    }
                }
                let results = self.classify_points(body, &points)?;
                let rings = results
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(normals.as_chunks::<4>().0);
                for (&i, (samples, axes)) in batch.iter().zip(rings) {
                    matched[i] = samples.iter().zip(axes).all(|(sample, &axis)| {
                        matches_normal(sample, axis, |name| !name.is_empty())
                    });
                }
            }
        }
        Ok(matched)
    }

    /// 在同一圆环的四个方位核实两侧均命中且外法向相反。只证明局部支承，不证明预紧力。
    pub fn bore_support(
        &mut self,
        layer: &BoreLayer,
        bodies: [&str; 2],
        t: f64,
        radius: f64,
        direction: f64,
    ) -> Result<bool, RenderError> {
        let ray = layer.ray()?;
        let axis = ray.direction.scale(direction);
        let points = radial_points(&ray, t, radius);
        Ok(self.normal_at(bodies[0], &points, axis, |_, _| true)?
            && self.normal_at(bodies[1], &points, axis.scale(-1.), |_, _| true)?)
    }

    /// 原生 depth 不含钻尖。仅当入口方向吻合且孔底中心和四周均命中横向底面，才返回平底位置。
    pub fn flat_bore_floor(
        &mut self,
        body: &str,
        layer: &BoreLayer,
        feature: &Value,
        direction: f64,
    ) -> Result<Option<f64>, RenderError> {
        let ray = layer.ray()?;
        let axis = ray.direction.scale(direction);
        let hole = Hole::deserialize(feature).map_err(|e| RenderError::Protocol(e.to_string()))?;
        if hole.body != body
            || hole.through
            || !vector(hole.axis)
                .unit()
                .is_some_and(|n| n.dot(axis) >= 1. - AXIS_PARALLEL_TOL)
        {
            return Ok(None);
        }
        let floor = vector(hole.center) + axis.scale(hole.depth);
        let t = (floor - ray.origin).dot(ray.direction);
        let planes = self.cross_planes(body, &ray)?;
        // 同一实体常有多个等深孔。先按五点实际命中的面名定位，再取其精确投影。
        let mut points = radial_points(&ray, t, hole.diameter * 0.25).to_vec();
        let p = ray.at(t);
        points.push([p.x, p.y, p.z]);
        let mut matched = None;
        let verified = self.normal_at(body, &points, axis.scale(-1.), |_, name| {
            let plane = matched.get_or_insert_with(|| {
                planes
                    .iter()
                    .find(|p| p.name == name && (p.t - t).abs() <= POSITION_TOL)
            });
            plane.is_some_and(|p| p.name == name)
        })?;
        Ok(matched.flatten().filter(|_| verified).map(|p| p.t))
    }

    pub fn probe_bore_ends(&mut self, body: &str, layer: &BoreLayer) -> Result<Value, RenderError> {
        let stack = layer.ray()?;
        let radius = layer.diameter_mm * 0.5;
        let step = (radius * 0.05).clamp(1e-3, 0.5);
        let axis = stack.direction;
        let reference = if axis.x.abs() < axis.z.abs() {
            Vec3::new(1.0, 0.0, 0.0)
        } else {
            Vec3::new(0.0, 0.0, 1.0)
        };
        // 钻尖处轴心可能仍在空腔内，另取一对接近孔壁的对称点。
        let radial = axis.cross(reference);
        let offset = radial.scale(0.98 * radius / radial.norm());
        let t = [layer.t[0] - step, layer.t[1] + step];
        let points: Vec<_> = t
            .into_iter()
            .flat_map(|s| {
                let center = stack.at(s);
                [center, center + offset, center - offset]
            })
            .map(|p| [p.x, p.y, p.z])
            .collect();
        let report = self.session.command(
            "inspect.classify_points",
            json!({"body": body, "points": points}),
            STEP_TIMEOUT,
        )?;
        if report["body"].as_str() != Some(body) {
            return Err(RenderError::Protocol(
                "inspect.classify_points 返回的实体与孔层不符".into(),
            ));
        }
        let results = report["results"]
            .as_array()
            .filter(|rows| {
                rows.len() == points.len() && rows.iter().all(|r| r["class"].is_string())
            })
            .ok_or_else(|| {
                RenderError::Protocol("inspect.classify_points 端点分类不完整".into())
            })?;
        let ends = [0, 1].map(|i| {
            let base = i * 3;
            json!({
                "t": t[i],
                "center": results[base]["class"],
                "nearWall": [results[base + 1]["class"], results[base + 2]["class"]],
            })
        });
        let mut result = unknown("endSamples");
        result["body"] = json!(body);
        result["ends"] = json!(ends);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYER: BoreLayer = BoreLayer {
        start: [10.0, 2.0, 1.0],
        axis: [1.0, 0.0, 0.0],
        t: [3.0, 8.0],
        diameter_mm: 4.0,
    };

    #[test]
    fn reversed_hole_matches_world_endpoints_and_keeps_native_feature() -> Result<(), RenderError> {
        let hole = json!({
            "body": "plate", "center": [18, 2, 1], "axis": [-1, 0, 0],
            "depth": 5, "diameter": 4, "through": false,
            "thread": {"designation": "M5", "hand": "right", "modeled": false},
            "counterbore": {"diameter": 8},
        });
        let mut other = hole.clone();
        other["body"] = json!("other");
        let report = json!({"holes": [other, hole], "unchecked": []});
        assert_eq!(
            LAYER.match_hole("plate", &report)?,
            json!({"status":"matched", "kind":"blind", "threadStatus":"explicit", "feature":hole})
        );
        Ok(())
    }

    #[test]
    fn two_matching_features_leave_kind_and_thread_unknown() -> Result<(), RenderError> {
        let report = json!({"unchecked": [], "holes": [
            {"body":"plate", "center":[13,2,1], "axis":[1,0,0], "depth":5, "diameter":4, "through":true},
            {"body":"plate", "center":[18,2,1], "axis":[-1,0,0], "depth":5, "diameter":4, "through":false}
        ]});
        assert_eq!(
            LAYER.match_hole("plate", &report)?,
            json!({"status":"ambiguous", "kind":"unknown", "threadStatus":"unknown"})
        );
        Ok(())
    }
}
