//! SolidCraft 的环绕相机与包围盒。
//!
//! 相机绕 `target` 以 `yaw`/`pitch` 观察，`fov=0` 时为正交投影，可见区域半高为 0.4 倍距离。

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use serde_json::{Value, json};
use sop_model::{Camera, Projection, ViewDirection};

use crate::RenderError;

pub(crate) type Vec3 = [f64; 3];

/// 正交投影下可见区域高度与相机距离之比。
pub(crate) const VIEW_HEIGHT_PER_DISTANCE: f64 = 0.8;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Orbit {
    pub target: Vec3,
    pub yaw: f64,
    pub pitch: f64,
    pub distance: f64,
}

fn project(
    offset: Vec3,
    right: Vec3,
    up: Vec3,
    [width, height]: [u32; 2],
    density: f64,
) -> [f64; 2] {
    [
        f64::from(width) / 2.0 + dot(offset, right) * density,
        f64::from(height) / 2.0 - dot(offset, up) * density,
    ]
}

/// 与渲染器指定观察方向时相同的画面右、上单位向量，供局部取景。
pub fn view_axes(direction: [f64; 3]) -> [[f64; 3]; 2] {
    let (yaw, pitch) = Orbit::angles_from_direction(direction);
    let orbit = Orbit {
        target: [0.; 3],
        yaw,
        pitch,
        distance: 1.,
    };
    [orbit.right(), orbit.up()]
}

/// 按保存的实际正交相机把三维点投回未裁切的 PNG。左上角为 [0, 0]，画外不吸附到边缘。
pub fn projected_pixel(camera: &Camera, size: [u32; 2], point: [f64; 3]) -> Option<[u32; 2]> {
    if camera.projection != Projection::Orthographic
        || !camera.scale.is_finite()
        || camera.scale <= 0.0
    {
        return None;
    }
    let unit = |vector| {
        let length = norm(vector);
        (length.is_finite() && length > 0.0).then(|| scale(vector, 1.0 / length))
    };
    let forward = unit(sub(camera.target, camera.eye))?;
    let right = unit(cross(forward, camera.up))?;
    let up = cross(right, forward);
    let [w, h] = size;
    let [x, y] = project(
        sub(point, camera.target),
        right,
        up,
        size,
        f64::from(h) / camera.scale,
    );
    ((0.0..f64::from(w)).contains(&x) && (0.0..f64::from(h)).contains(&y))
        .then_some([x as u32, y as u32])
}

impl Orbit {
    pub fn angles(direction: ViewDirection) -> (f64, f64) {
        match direction {
            ViewDirection::Isometric => (FRAC_PI_4, (1.0_f64 / 2.0_f64.sqrt()).atan()),
            ViewDirection::Front => (0.0, 0.0),
            ViewDirection::Top => (0.0, FRAC_PI_2),
            ViewDirection::Right => (-FRAC_PI_2, 0.0),
        }
    }

    /// 视线方向。
    pub fn forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        [sy * cp, cy * cp, -sp]
    }

    /// 让 [`Orbit::forward`] 沿 `direction` 的偏航角和俯仰角，`forward` 的反算。`direction` 须非零。
    pub fn angles_from_direction(direction: Vec3) -> (f64, f64) {
        let [x, y, z] = scale(direction, 1.0 / norm(direction));
        (x.atan2(y), (-z).clamp(-1.0, 1.0).asin())
    }

    /// 画面向右的方向。
    pub fn right(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        [cy, -sy, 0.0]
    }

    /// 画面向上的方向。
    pub fn up(&self) -> Vec3 {
        cross(self.right(), self.forward())
    }

    pub fn eye(&self) -> Vec3 {
        add(self.target, scale(self.forward(), -self.distance))
    }

    /// 每单位长度对应的像素数。
    pub fn pixels_per_unit(&self, height: u32) -> f64 {
        f64::from(height) / (VIEW_HEIGHT_PER_DISTANCE * self.distance)
    }

    /// 世界坐标投影到图片像素，原点在左上角。
    pub fn project(&self, point: Vec3, width: u32, height: u32) -> [f64; 2] {
        project(
            sub(point, self.target),
            self.right(),
            self.up(),
            [width, height],
            self.pixels_per_unit(height),
        )
    }

    /// 从对面观察：视线反向，画面上下不变、左右镜像。
    pub fn flipped(self) -> Self {
        Self {
            yaw: self.yaw + PI,
            pitch: -self.pitch,
            ..self
        }
    }

    pub fn to_json(self) -> Value {
        json!({
            "target": self.target,
            "yaw": self.yaw,
            "pitch": self.pitch,
            "distance": self.distance,
            "fov": 0,
        })
    }

    /// 读取 `render.camera.fit` 的结果。
    pub fn from_fit(value: &Value) -> Result<Self, RenderError> {
        let camera = value.get("camera").unwrap_or(value);
        let number = |key: &str| {
            camera
                .get(key)
                .and_then(Value::as_f64)
                .ok_or_else(|| RenderError::Protocol(format!("取景结果缺少 {key}")))
        };
        Ok(Self {
            target: vec3(camera.get("target"))
                .ok_or_else(|| RenderError::Protocol("取景结果缺少 target".into()))?,
            yaw: number("yaw")?,
            pitch: number("pitch")?,
            distance: number("distance")?,
        })
    }

    /// 写进配方的相机。
    pub fn to_model(self) -> Camera {
        Camera {
            eye: self.eye(),
            target: self.target,
            // 俯仰达到极点时世界 Z 与视线平行，必须保存实际图像向上方向。
            up: if self.pitch.cos().abs() < 1e-12 {
                self.up()
            } else {
                [0.0, 0.0, 1.0]
            },
            projection: Projection::Orthographic,
            scale: VIEW_HEIGHT_PER_DISTANCE * self.distance,
        }
    }

    /// 以 `bounds` 中心为目标，让它在画面两个方向上都不超过 `fill` 比例。
    pub fn framing(bounds: Bounds, yaw: f64, pitch: f64, aspect: f64, fill: f64) -> Self {
        let mut orbit = Self {
            target: bounds.center(),
            yaw,
            pitch,
            distance: 1.0,
        };
        let (right, up) = (orbit.right(), orbit.up());
        let (mut half_x, mut half_y) = (0.0_f64, 0.0_f64);
        for corner in bounds.corners() {
            let offset = sub(corner, orbit.target);
            half_x = half_x.max(dot(offset, right).abs());
            half_y = half_y.max(dot(offset, up).abs());
        }
        // 薄片正对视线时某一方向的投影接近 0，至少按 1 个长度单位取景。
        let (width, height) = ((2.0 * half_x).max(1.0), (2.0 * half_y).max(1.0));
        let view_height = (height / fill).max(width / (fill * aspect));
        orbit.distance = view_height / VIEW_HEIGHT_PER_DISTANCE;
        orbit
    }
}

/// 轴对齐包围盒。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Bounds {
    pub min: Vec3,
    pub max: Vec3,
}

impl Bounds {
    /// 读取 `occurrence.properties` 的结果：各实体包围盒的并集，没有实体时用总包围盒。
    pub fn from_properties(value: &Value) -> Result<Self, RenderError> {
        let bodies = value
            .get("bodies")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|body| Self::from_json(body.get("bbox")?));
        let union = bodies.reduce(Self::union);
        union
            .or_else(|| Self::from_json(value.get("total")?.get("bbox")?))
            .ok_or_else(|| RenderError::Protocol("零件属性中没有包围盒".into()))
    }

    /// 预览只接受引擎证明属于指定完整实例路径的世界坐标，不把定义的盒子当作实例的盒子。
    pub(crate) fn from_placed_occurrence(value: &Value, path: &[u64]) -> Result<Self, RenderError> {
        let unavailable = || RenderError::Protocol("没有核实该装配实例的世界坐标包围盒".into());
        let matches = |value: &Value, exact: bool| {
            value
                .get("path")
                .and_then(Value::as_array)
                .is_some_and(|v| {
                    v.len() >= path.len()
                        && (!exact || v.len() == path.len())
                        && v.iter().zip(path).all(|(a, b)| a.as_u64() == Some(*b))
                        && v.iter().all(Value::is_u64)
                })
        };
        if value.get("coordinate_frame").and_then(Value::as_str) != Some("world")
            || value.get("occurrence").and_then(Value::as_u64) != path.last().copied()
            || !matches(value, true)
        {
            return Err(unavailable());
        }
        let bodies = value
            .get("bodies")
            .and_then(Value::as_array)
            .ok_or_else(unavailable)?;
        if value
            .get("body_count")
            .and_then(Value::as_u64)
            .and_then(|count| usize::try_from(count).ok())
            != Some(bodies.len())
        {
            return Err(unavailable());
        }
        let bounds = bodies
            .iter()
            .map(|body| {
                let bounds = Self::from_json(body.get("bbox").ok_or_else(unavailable)?)
                    .ok_or_else(unavailable)?;
                if !matches(body, false)
                    || !(0..3).all(|i| {
                        let (min, max) = (bounds.min[i], bounds.max[i]);
                        min.is_finite() && max.is_finite() && max >= min
                    })
                {
                    return Err(unavailable());
                }
                Ok(bounds)
            })
            .try_fold(None::<Self>, |all, bounds| {
                bounds.map(|b| Some(all.map_or(b, |a| a.union(b))))
            })?
            .filter(|b| (0..3).any(|i| b.max[i] > b.min[i]))
            .ok_or_else(unavailable)?;
        Ok(bounds)
    }

    pub(crate) fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            min: vec3(value.get("min"))?,
            max: vec3(value.get("max"))?,
        })
    }

    pub fn union(self, other: Self) -> Self {
        Self {
            min: std::array::from_fn(|i| self.min[i].min(other.min[i])),
            max: std::array::from_fn(|i| self.max[i].max(other.max[i])),
        }
    }

    /// 自身周围的一块：每个方向外扩 `whole` 对角线的 `margin` 倍，但不超过自身对角线，
    /// 不超出 `whole`。`whole` 须包含自身。
    pub fn neighborhood(self, whole: Self, margin: f64) -> Self {
        let pad = (margin * whole.diag()).min(self.diag());
        Self {
            min: std::array::from_fn(|i| (self.min[i] - pad).max(whole.min[i])),
            max: std::array::from_fn(|i| (self.max[i] + pad).min(whole.max[i])),
        }
    }

    pub fn center(&self) -> Vec3 {
        std::array::from_fn(|i| (self.min[i] + self.max[i]) / 2.0)
    }

    pub fn diag(&self) -> f64 {
        norm(sub(self.max, self.min))
    }

    pub fn shifted(self, offset: Vec3) -> Self {
        Self {
            min: add(self.min, offset),
            max: add(self.max, offset),
        }
    }

    pub fn corners(&self) -> [Vec3; 8] {
        std::array::from_fn(|k| {
            std::array::from_fn(|i| {
                if k >> i & 1 == 0 {
                    self.min[i]
                } else {
                    self.max[i]
                }
            })
        })
    }
}

fn vec3(value: Option<&Value>) -> Option<Vec3> {
    let items = value?.as_array()?;
    if items.len() != 3 {
        return None;
    }
    Some([items[0].as_f64()?, items[1].as_f64()?, items[2].as_f64()?])
}

pub(crate) fn add(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|i| a[i] + b[i])
}

pub(crate) fn sub(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|i| a[i] - b[i])
}

pub(crate) fn scale(a: Vec3, k: f64) -> Vec3 {
    a.map(|v| v * k)
}

pub(crate) fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn norm(a: Vec3) -> f64 {
    dot(a, a).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SolidCraft 0.53.0 实测：同一相机下截图中各点的像素位置。
    const PROBE: Orbit = Orbit {
        target: [25.8, 144.4, 9.35],
        yaw: 0.6,
        pitch: 0.55,
        distance: 141.050_392_509_787_34,
    };

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn projection_matches_solidcraft_probe() {
        let cases = [
            ([58.85, 144.4, 9.35], [817.5606, 372.2026]),
            ([-7.25, 144.4, 9.35], [382.4394, 527.7974]),
            ([58.85, 144.4, 8.05], [817.5606, 381.0421]),
        ];
        for (point, pixel) in cases {
            let [x, y] = PROBE.project(point, 1200, 900);
            assert_eq!(
                projected_pixel(&PROBE.to_model(), [1200, 900], point),
                Some([pixel[0] as u32, pixel[1] as u32])
            );
            assert!(
                close(x, pixel[0]) && close(y, pixel[1]),
                "{point:?} -> {x},{y}"
            );
        }
        assert!((PROBE.pixels_per_unit(900) - 7.9759).abs() < 1e-4);
        assert_eq!(
            projected_pixel(&PROBE.to_model(), [1200, 900], [1000.0, 0.0, 0.0]),
            None
        );
    }

    #[test]
    fn angles_point_forward_along_the_direction() {
        let directions = [
            [1.0, -2.0, -1.0],
            [0.0, 0.0, -3.0],
            [0.0, 0.0, 1.0],
            [-4.0, 0.0, 0.0],
            PROBE.forward(),
        ];
        for direction in directions {
            let (yaw, pitch) = Orbit::angles_from_direction(direction);
            let orbit = Orbit {
                yaw,
                pitch,
                ..PROBE
            };
            let unit = scale(direction, 1.0 / norm(direction));
            let forward = orbit.forward();
            assert!(
                (0..3).all(|i| (forward[i] - unit[i]).abs() < 1e-12),
                "{direction:?} -> {forward:?}"
            );
            // 配方里的相机能换回同一方向。
            let camera = orbit.to_model();
            let back = sub(camera.target, camera.eye);
            let back = scale(back, 1.0 / norm(back));
            assert!((0..3).all(|i| (back[i] - unit[i]).abs() < 1e-9));
        }
        let (yaw, pitch) = Orbit::angles_from_direction(PROBE.forward());
        assert!(close(yaw, PROBE.yaw) && close(pitch, PROBE.pitch));
    }

    #[test]
    fn flipped_camera_looks_back_along_the_same_line() {
        let back = PROBE.flipped();
        let (f, b) = (PROBE.forward(), back.forward());
        assert!((0..3).all(|i| close(f[i], -b[i])));
        assert!((0..3).all(|i| close(PROBE.up()[i], back.up()[i])));
    }

    #[test]
    fn framing_keeps_bounds_inside_fill() {
        let bounds = Bounds {
            min: [-7.25, 134.0, 0.0],
            max: [58.85, 154.8, 18.7],
        };
        let (width, height) = (1600, 900);
        let orbit = Orbit::framing(bounds, 0.6, 0.55, 16.0 / 9.0, 0.6);
        let pixels: Vec<[f64; 2]> = bounds
            .corners()
            .iter()
            .map(|c| orbit.project(*c, width, height))
            .collect();
        let span = |axis: usize| {
            let values = pixels.iter().map(|p| p[axis]);
            values.clone().fold(f64::MIN, f64::max) - values.fold(f64::MAX, f64::min)
        };
        let (w, h) = (span(0), span(1));
        assert!(w <= 0.6 * 1600.0 + 1e-6 && h <= 0.6 * 900.0 + 1e-6);
        assert!(close(w, 0.6 * 1600.0) || close(h, 0.6 * 900.0));
    }

    #[test]
    fn neighborhood_pads_by_the_whole_but_not_past_itself_or_the_whole() {
        let whole = Bounds {
            min: [0.0, 0.0, 0.0],
            max: [300.0, 400.0, 0.0],
        };
        let board = Bounds {
            min: [10.0, 100.0, 0.0],
            max: [130.0, 150.0, 0.0],
        };
        // 外扩 0.04 × 500 = 20，左侧只剩 10 就停在整体边上。
        let around = board.neighborhood(whole, 0.04);
        assert_eq!(around.min, [0.0, 80.0, 0.0]);
        assert_eq!(around.max, [150.0, 170.0, 0.0]);
        let screw = Bounds {
            min: [200.0, 200.0, 0.0],
            max: [203.0, 204.0, 0.0],
        };
        // 螺钉对角线 5，外扩不超过 5。
        let close = screw.neighborhood(whole, 0.04);
        assert_eq!(close.min, [195.0, 195.0, 0.0]);
        assert_eq!(close.max, [208.0, 209.0, 0.0]);
    }

    #[test]
    fn bounds_fall_back_to_total() {
        let value =
            json!({ "bodies": [], "total": { "bbox": { "min": [0, 0, 0], "max": [3, 4, 0] } } });
        let bounds = Bounds::from_properties(&value).ok();
        assert_eq!(bounds.map(|b| b.diag()), Some(5.0));
    }

    #[test]
    fn preview_bounds_require_the_exact_instance_and_only_its_world_bodies()
    -> Result<(), RenderError> {
        let path = &[2, 5];
        let native = json!({
            "coordinate_frame":"world", "occurrence":5, "path":[2,5], "body_count":2, "bodies":[
                {"path":[2,5],"bbox":{"min":[60,-10,0],"max":[90,10,20]}},
                {"path":[2,5,8],"bbox":{"min":[58,0,0],"max":[62,2,3]}}
            ]
        });
        assert_eq!(
            Bounds::from_placed_occurrence(&native, path)?,
            Bounds {
                min: [58., -10., 0.],
                max: [90., 10., 20.]
            }
        );
        for (field, replacement) in [
            ("/path", json!([1, 5])),
            ("/occurrence", json!(4)),
            ("/coordinate_frame", json!("local")),
            ("/body_count", json!(3)),
            ("/bodies/1/path", json!([2, 4, 8])),
            ("/bodies/1/bbox/min/0", json!(111)),
            ("/bodies/1/bbox", Value::Null),
            ("/bodies", json!([])),
        ] {
            let mut bad = native.clone();
            let value = bad
                .pointer_mut(field)
                .ok_or_else(|| RenderError::Protocol(format!("无此夹具字段：{field}")))?;
            *value = replacement;
            assert!(
                Bounds::from_placed_occurrence(&bad, path).is_err(),
                "{field}"
            );
        }
        Ok(())
    }
}
