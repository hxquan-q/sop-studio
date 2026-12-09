//! 面级输出（`body_topology` 默认形态）与 `inspect.classify_points` 的解析，以及由二者判凸凹。
//!
//! SolidCraft 的圆柱面只给出面上一点，没有逐点法向；法向由 `inspect.classify_points` 在同一个点上
//! 返回（背离材料，孔的指向轴线）。两者都解析成纯数据，凸凹判定不依赖调用顺序以外的状态。

use serde::Deserialize;

use crate::GeometryError;
use crate::cylinder::{Convexity, Cylinder};
use crate::first_result;
use crate::math::{Vec3, finite};

/// 点与材料的关系，取自 `inspect.classify_points` 的一项结果。
#[derive(Debug, Clone, PartialEq)]
pub enum Classified {
    Inside,
    Outside,
    /// 落在有持久名的边界面上，带背离材料的单位法向。
    On {
        face: String,
        normal: Vec3,
    },
}

/// 一个圆柱面上用于判定凸凹的点，世界坐标。
#[derive(Debug, Clone, PartialEq)]
pub struct FacePoint {
    pub face: String,
    pub point: Vec3,
}

/// 面点的出处几何体名。
#[derive(Debug, Clone, PartialEq)]
pub struct FacePoints {
    pub body: String,
    pub points: Vec<FacePoint>,
}

/// 分类结果的出处几何体名。
#[derive(Debug, Clone, PartialEq)]
pub struct Classification {
    pub body: String,
    pub results: Vec<Classified>,
}

#[derive(Deserialize)]
struct FaceTopology {
    body: Option<String>,
    #[serde(default)]
    faces: Vec<RawFace>,
}

#[derive(Deserialize)]
struct RawFace {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    point: Option<[f64; 3]>,
    surface_type: String,
}

#[derive(Deserialize)]
struct RawClassification {
    body: Option<String>,
    #[serde(default)]
    results: Vec<RawClassified>,
}

#[derive(Deserialize)]
#[serde(tag = "class", rename_all = "snake_case")]
enum RawClassified {
    Inside,
    Outside,
    On { face: String, normal: [f64; 3] },
}

/// 读取 `body_topology`（默认 `faces:"all"`）里圆柱面的面名与面上点。
/// 无名或无点的面跳过：前者无法与合并圆柱对应，后者判不出方向。
pub fn read_face_points(json: &[u8]) -> Result<FacePoints, GeometryError> {
    face_points_from(first_result(json, "body_topology")?)
}

/// 由 `body_topology`（`faces:"all"`）的结果对象读取圆柱面的面名与面上点。
pub(crate) fn face_points_from(value: serde_json::Value) -> Result<FacePoints, GeometryError> {
    let topology: FaceTopology = serde_json::from_value(value)?;
    let mut points = Vec::new();
    for face in topology.faces {
        if face.surface_type != "cylinder" {
            continue;
        }
        let (Some(face_name), Some(point)) = (face.name, face.point.and_then(finite)) else {
            continue;
        };
        points.push(FacePoint {
            face: face_name,
            point,
        });
    }
    Ok(FacePoints {
        body: topology.body.unwrap_or_default(),
        points,
    })
}

/// 读取 `inspect.classify_points` 的结果：对象形态，或 CLI 结果数组的首项。
pub fn read_classification(json: &[u8]) -> Result<Classification, GeometryError> {
    classification_from(first_result(json, "inspect.classify_points")?)
}

/// 由 `inspect.classify_points` 的结果对象读取分类结果。
pub(crate) fn classification_from(
    value: serde_json::Value,
) -> Result<Classification, GeometryError> {
    let classification: RawClassification = serde_json::from_value(value)?;
    let mut results = Vec::with_capacity(classification.results.len());
    for result in classification.results {
        results.push(match result {
            RawClassified::Inside => Classified::Inside,
            RawClassified::Outside => Classified::Outside,
            RawClassified::On { face, normal } => Classified::On {
                face,
                normal: finite(normal).and_then(Vec3::unit).ok_or_else(|| {
                    GeometryError::Invalid("分类结果的边界法向不是有效单位向量".into())
                })?,
            },
        });
    }
    Ok(Classification {
        body: classification.body.unwrap_or_default(),
        results,
    })
}

/// 由一根合并圆柱的面上点与分类结果判凸凹。
///
/// 每个可用样本算径向方向与法向夹角的余弦：小于 0 为孔（法向指向轴线），大于 0 为轴。
/// 余弦与半径无关，圆柱再小也能判。结果不是 `on`、面名对不上、点落在轴线上或余弦接近 0
/// 的样本不计；没有可用样本为未知；可用样本方向互相矛盾也为未知。
pub fn cylinder_convexity(cylinder: &Cylinder, samples: &[(FacePoint, Classified)]) -> Convexity {
    let mut sign = 0.0f64;
    let mut seen = false;
    for (sample, classified) in samples {
        if !cylinder.names.contains(&sample.face) {
            continue;
        }
        let Classified::On { face, normal } = classified else {
            continue;
        };
        if *face != sample.face {
            continue;
        }
        let along = (sample.point - cylinder.origin).dot(cylinder.axis);
        let radial = sample.point - cylinder.origin - cylinder.axis.scale(along);
        let Some(radial) = radial.unit() else {
            // 点落在轴线上：径向方向无意义，这个样本什么也判不出。
            continue;
        };
        // 法向由调用方给出，不一定已归一；夹角余弦按两侧归一后计算，与半径和法向长度都无关。
        let Some(normal) = normal.unit() else {
            continue;
        };
        let cosine = radial.dot(normal);
        if cosine > SAMPLES_COS_TOL {
            if sign < 0.0 {
                return Convexity::Unknown;
            }
            sign = cosine;
            seen = true;
        } else if cosine < -SAMPLES_COS_TOL {
            if sign > 0.0 {
                return Convexity::Unknown;
            }
            sign = cosine;
            seen = true;
        }
    }
    if !seen {
        return Convexity::Unknown;
    }
    if sign > 0.0 {
        Convexity::Convex
    } else {
        Convexity::Concave
    }
}

/// 判定一根合并圆柱的凸凹：按面名把面点与分类结果配对，逐根圆柱调
/// [`cylinder_convexity`]。点与分类结果须一一对应，数量不等视为调用方错误。
pub fn convexities(
    cylinders: &[Cylinder],
    faces: &FacePoints,
    classification: &Classification,
) -> Result<Vec<Convexity>, GeometryError> {
    if faces.points.len() != classification.results.len() {
        return Err(GeometryError::Invalid(format!(
            "分类请求 {} 个点，返回 {} 个结果",
            faces.points.len(),
            classification.results.len()
        )));
    }
    let samples: Vec<(FacePoint, Classified)> = faces
        .points
        .iter()
        .cloned()
        .zip(classification.results.iter().cloned())
        .collect();
    Ok(cylinders
        .iter()
        .map(|cylinder| cylinder_convexity(cylinder, &samples))
        .collect())
}

/// 径向与法向夹角余弦的绝对值低于它视为没有方向信息。
const SAMPLES_COS_TOL: f64 = 1e-6;
