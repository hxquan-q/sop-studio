//! 读取 `body_topology {faces:"cylinders"}` 的结果：每个几何体合并后的圆柱面。

use serde::{Deserialize, Serialize};

use crate::GeometryError;
use crate::first_result;
use crate::math::Vec3;

/// 圆柱面是材料外凸还是内凹。合并输出不带朝向，由 [`crate::faces`] 用面点与分类结果判定后标注。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Convexity {
    Convex,
    Concave,
    Unknown,
}

/// 一个几何体上的一根圆柱轴。`body_topology` 在世界状态上计算，坐标已是世界系。
#[derive(Debug, Clone, PartialEq)]
pub struct Cylinder {
    pub radius: f64,
    /// 轴线上的一点。
    pub origin: Vec3,
    /// 单位轴向。
    pub axis: Vec3,
    /// 合并到同一圆柱面的面名；没有名字的面用 `#合并序号` 占位。
    pub names: Vec<String>,
    /// 沿轴线的区间，相对 `origin`。面上点和边端点都取不到时为空。
    pub extent: Option<(f64, f64)>,
    pub convexity: Convexity,
}

/// 一个实例内一个几何体的圆柱集合。
#[derive(Debug, Clone, PartialEq)]
pub struct BodyCylinders {
    pub body: String,
    pub cylinders: Vec<Cylinder>,
}

#[derive(Deserialize)]
struct MergedTopology {
    body: Option<String>,
    #[serde(default)]
    cylinders: Vec<RawMergedCylinder>,
}

#[derive(Deserialize)]
struct RawMergedCylinder {
    radius: f64,
    origin: [f64; 3],
    axis: [f64; 3],
    #[serde(default)]
    names: Vec<Option<String>>,
    #[serde(default)]
    extent: Option<[f64; 2]>,
}

/// 读取 `body_topology {faces:"cylinders"}` 的合并圆柱：对象形态，或 CLI 结果数组的首项。
/// 合并输出不带面法向，凸凹一律为 [`Convexity::Unknown`]；需要凸凹时用面点配合
/// [`crate::faces::convexity`]。
pub fn read_cylinders(json: &[u8]) -> Result<BodyCylinders, GeometryError> {
    cylinders_from(first_result(json, "body_topology")?)
}

/// 由 `body_topology {faces:"cylinders"}` 的结果对象读取合并圆柱。
pub(crate) fn cylinders_from(value: serde_json::Value) -> Result<BodyCylinders, GeometryError> {
    let topology: MergedTopology = serde_json::from_value(value)?;

    let mut cylinders = Vec::with_capacity(topology.cylinders.len());
    for raw in topology.cylinders {
        let axis = Vec3::new(raw.axis[0], raw.axis[1], raw.axis[2])
            .unit()
            .ok_or_else(|| GeometryError::Invalid("圆柱面的轴向为零向量".into()))?;
        cylinders.push(Cylinder {
            radius: raw.radius,
            origin: Vec3::new(raw.origin[0], raw.origin[1], raw.origin[2]),
            axis,
            names: raw
                .names
                .into_iter()
                .enumerate()
                .map(|(at, name)| match name {
                    Some(name) => name,
                    None => format!("#{at}"),
                })
                .collect(),
            extent: raw
                .extent
                .filter(|e| e.iter().all(|c| c.is_finite()))
                .map(|e| (e[0].min(e[1]), e[0].max(e[1]))),
            convexity: Convexity::Unknown,
        });
    }
    Ok(BodyCylinders {
        body: topology.body.unwrap_or_default(),
        cylinders,
    })
}
