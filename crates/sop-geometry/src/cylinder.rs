//! 读取 `body_topology {faces:"cylinders"}` 的结果：每个几何体合并后的圆柱面。

use serde::Deserialize;

use crate::GeometryError;
use crate::math::Vec3;

/// 圆柱面是材料外凸还是内凹。SolidCraft 的圆柱数据不含朝向，只能由调用方标注。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Convexity {
    Convex,
    Concave,
    Unknown,
}

/// 一个几何体上的一根圆柱轴，坐标在实例局部系。
#[derive(Debug, Clone, PartialEq)]
pub struct Cylinder {
    pub radius: f64,
    pub origin: Vec3,
    pub axis: Vec3,
    /// 合并到同一圆柱面的显示名。
    pub names: Vec<String>,
    pub convexity: Convexity,
}

/// 一个实例内一个几何体的圆柱集合。
#[derive(Debug, Clone, PartialEq)]
pub struct BodyCylinders {
    pub body: String,
    pub cylinders: Vec<Cylinder>,
}

#[derive(Deserialize)]
struct Topology {
    body: Option<String>,
    #[serde(default)]
    cylinders: Vec<RawCylinder>,
}

#[derive(Deserialize)]
struct RawCylinder {
    radius: f64,
    origin: [f64; 3],
    axis: [f64; 3],
    #[serde(default)]
    names: Vec<String>,
}

/// 读取 `body_topology {faces:"cylinders"}` 的 JSON：对象形态，或 CLI 结果数组的首项。
/// 解析出的圆柱凸凹为 [`Convexity::Unknown`]，由调用方按需标注。
pub fn read_cylinders(json: &[u8]) -> Result<BodyCylinders, GeometryError> {
    let value: serde_json::Value = serde_json::from_slice(json)?;
    let topology: Topology = match value {
        serde_json::Value::Array(results) => {
            let first = results.into_iter().next().ok_or_else(|| {
                GeometryError::Invalid("SolidCraft 输出中缺少 body_topology 结果".into())
            })?;
            serde_json::from_value(first)?
        }
        value => serde_json::from_value(value)?,
    };

    let mut cylinders = Vec::with_capacity(topology.cylinders.len());
    for raw in topology.cylinders {
        let axis = Vec3::new(raw.axis[0], raw.axis[1], raw.axis[2])
            .unit()
            .ok_or_else(|| GeometryError::Invalid("圆柱面的轴向为零向量".into()))?;
        cylinders.push(Cylinder {
            radius: raw.radius,
            origin: Vec3::new(raw.origin[0], raw.origin[1], raw.origin[2]),
            axis,
            names: raw.names,
            convexity: Convexity::Unknown,
        });
    }
    Ok(BodyCylinders {
        body: topology.body.unwrap_or_default(),
        cylinders,
    })
}
