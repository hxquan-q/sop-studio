//! 世界坐标下的几何事实：孔轴、跨实例同轴组与配合分类。

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::GeometryError;
use crate::cylinder::{BodyCylinders, Convexity};
use crate::math::{Ray, Vec3};
use crate::tree::Instance;

/// 判定两根圆柱同轴的径向容差，与 SolidCraft 合并同一圆柱面时一致。
pub const AXIS_COINCIDENT_TOL: f64 = 1e-3;
/// 判定两根轴平行的角度余量：方向点积绝对值不小于 `1 - AXIS_PARALLEL_TOL`。
pub const AXIS_PARALLEL_TOL: f64 = 1e-6;
/// 孔与轴半径差在此范围内判为线对线，可由 [`FitBands`] 覆盖。
pub const LINE_FIT_TOL: f64 = 1e-3;

/// 一条事实的来源。面编号不跨 SolidCraft 版本复用，必须连同版本一起记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    pub step_digest: String,
    pub engine_version: String,
    pub occurrence: String,
    /// 组件定义里的几何体原名，即首个放置那份几何；非首个放置的实例也记原名，不是该实例的副本名。
    pub body: String,
    /// 原名几何体上的面名，与 `body` 同口径。
    pub faces: Vec<String>,
}

/// 一个圆柱面在世界坐标下的事实。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Feature {
    pub axis: Ray,
    pub radius: f64,
    /// 圆柱面沿轴线的区间，相对 `axis.origin`；刚体变换不改变两端到轴起点的参数距离。
    /// SolidCraft 未给出区间时为空。
    pub extent: Option<(f64, f64)>,
    pub convexity: Convexity,
    pub provenance: Provenance,
}

/// 孔或轴，由凸凹判定；凸凹未知的圆柱不参与配合。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Hole,
    Shaft,
}

impl Feature {
    pub fn role(&self) -> Option<Role> {
        match self.convexity {
            Convexity::Concave => Some(Role::Hole),
            Convexity::Convex => Some(Role::Shaft),
            Convexity::Unknown => None,
        }
    }
}

/// 配合分类，`gap = 孔半径 - 轴半径`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fit {
    Clearance,
    Line,
    Interference,
}

/// 线对线的判定带宽。
#[derive(Debug, Clone, Copy)]
pub struct FitBands {
    pub line: f64,
}

impl Default for FitBands {
    fn default() -> Self {
        Self { line: LINE_FIT_TOL }
    }
}

impl FitBands {
    pub fn classify(&self, gap: f64) -> Fit {
        if gap.abs() <= self.line {
            Fit::Line
        } else if gap > 0.0 {
            Fit::Clearance
        } else {
            Fit::Interference
        }
    }
}

/// 同一根空间轴上的一组圆柱面，可能来自不同实例。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoaxialGroup {
    /// 组内第一根轴，作为整组的代表；组内各轴与它共线。
    pub axis: Ray,
    /// 在输入事实中的下标，按发现顺序（即输入顺序）排列。
    pub features: Vec<usize>,
}

/// 一次孔轴配合。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FitRecord {
    pub hole: usize,
    pub shaft: usize,
    /// 孔半径减轴半径。
    pub gap: f64,
    pub fit: Fit,
    /// 轴向区间核对结果。两端区间不相交的孔轴不产生记录。
    pub axial: AxialCheck,
    /// 轴向重叠长度（mm）；缺区间时为空。
    pub overlap: Option<f64>,
}

/// 轴向区间是否核对过。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AxialCheck {
    /// 两端区间有正的重叠长度，孔与轴在轴向上接触。
    Overlapping,
    /// 至少一端没有区间，保留配对但不作轴向核对，事实记录须标明。
    Unverified,
}

/// 把一个实例内各几何体的圆柱面记为事实。
///
/// `body_topology` 在世界状态上计算，输出的原点与轴向已经是世界坐标，这里不再套实例变换；
/// 实例只用于事实出处。轴向为零向量时无法确定轴线，视为非法输入。
/// 圆柱的凸凹由调用方在 [`Cylinder::convexity`](crate::cylinder::Cylinder::convexity) 上标注。
pub fn features(
    instance: &Instance,
    bodies: &[BodyCylinders],
    step_digest: &str,
    engine_version: &str,
) -> Result<Vec<Feature>, GeometryError> {
    let mut out = Vec::new();
    for body in bodies {
        for cylinder in &body.cylinders {
            let direction = cylinder.axis.unit().ok_or_else(|| {
                GeometryError::Invalid(format!("几何体 {} 的圆柱面轴向为零向量", body.body))
            })?;
            out.push(Feature {
                axis: Ray {
                    origin: cylinder.origin,
                    direction,
                },
                radius: cylinder.radius,
                extent: cylinder.extent,
                convexity: cylinder.convexity,
                provenance: Provenance {
                    step_digest: step_digest.to_string(),
                    engine_version: engine_version.to_string(),
                    occurrence: instance.occurrence_id.clone(),
                    body: body.body.clone(),
                    faces: cylinder.names.clone(),
                },
            });
        }
    }
    sort_features(&mut out);
    Ok(out)
}

/// 按来源与轴线排序，保证输出与输入顺序无关：实例路径、几何体、面名、轴线原点、轴向、半径。
pub fn sort_features(features: &mut [Feature]) {
    features.sort_by(|a, b| {
        a.provenance
            .occurrence
            .cmp(&b.provenance.occurrence)
            .then_with(|| a.provenance.body.cmp(&b.provenance.body))
            .then_with(|| a.provenance.faces.cmp(&b.provenance.faces))
            .then_with(|| order(a.axis.origin, b.axis.origin))
            .then_with(|| order(a.axis.direction, b.axis.direction))
            .then_with(|| a.radius.total_cmp(&b.radius))
    });
}

/// 按分量比较两个向量，顺序确定。
fn order(a: Vec3, b: Vec3) -> Ordering {
    a.x.total_cmp(&b.x)
        .then_with(|| a.y.total_cmp(&b.y))
        .then_with(|| a.z.total_cmp(&b.z))
}

/// 把共线的圆柱面归组。与组内第一根轴比较，结果不依赖遍历顺序以外的因素。
pub fn coaxial_groups(features: &[Feature]) -> Vec<CoaxialGroup> {
    let mut groups: Vec<CoaxialGroup> = Vec::new();
    for (index, feature) in features.iter().enumerate() {
        match groups.iter_mut().find(|group| {
            group
                .axis
                .coincident(&feature.axis, AXIS_PARALLEL_TOL, AXIS_COINCIDENT_TOL)
        }) {
            Some(group) => group.features.push(index),
            None => groups.push(CoaxialGroup {
                axis: feature.axis,
                features: vec![index],
            }),
        }
    }
    groups
}

/// 同一同轴组内的每个孔与每根轴构成一条配合，按孔、轴下标排序。
/// 两端都有轴向区间时，只有区间重叠为正的孔轴才配对；重叠为零（端面相接）或不相交都不配对。
/// 任一端缺区间时保留配对，记为 [`AxialCheck::Unverified`]。
///
/// 同轴组引用了不存在的事实下标时返回错误：那说明组不是由这批事实算出的。
pub fn fits(
    features: &[Feature],
    groups: &[CoaxialGroup],
    bands: FitBands,
) -> Result<Vec<FitRecord>, GeometryError> {
    let mut out = Vec::new();
    for group in groups {
        let mut members: Vec<(usize, &Feature)> = Vec::with_capacity(group.features.len());
        for &index in &group.features {
            let feature = features.get(index).ok_or_else(|| {
                GeometryError::Invalid(format!("同轴组引用了不存在的事实下标 {index}"))
            })?;
            members.push((index, feature));
        }
        let holes: Vec<(usize, &Feature)> = members
            .iter()
            .copied()
            .filter(|(_, feature)| feature.role() == Some(Role::Hole))
            .collect();
        let shafts: Vec<(usize, &Feature)> = members
            .iter()
            .copied()
            .filter(|(_, feature)| feature.role() == Some(Role::Shaft))
            .collect();
        for &(hole, hole_feature) in &holes {
            for &(shaft, shaft_feature) in &shafts {
                let Some((axial, overlap)) = axial_check(hole_feature, shaft_feature) else {
                    continue;
                };
                let gap = hole_feature.radius - shaft_feature.radius;
                out.push(FitRecord {
                    hole,
                    shaft,
                    gap,
                    fit: bands.classify(gap),
                    axial,
                    overlap,
                });
            }
        }
    }
    out.sort_by_key(|r| (r.hole, r.shaft));
    Ok(out)
}

/// 孔与轴沿孔轴的区间重叠量。任一端缺区间时返回 `Unverified`；重叠为零或为负时返回空，
/// 由 [`fits`] 丢弃这条配对。
fn axial_check(hole: &Feature, shaft: &Feature) -> Option<(AxialCheck, Option<f64>)> {
    let (Some((hlo, hhi)), Some((slo, shi))) = (hole.extent, shaft.extent) else {
        return Some((AxialCheck::Unverified, None));
    };
    // 轴原点在孔轴上的参数，以及两轴方向是否一致，把轴区间换到孔轴的参数系。
    let base = (shaft.axis.origin - hole.axis.origin).dot(hole.axis.direction);
    let sign = if shaft.axis.direction.dot(hole.axis.direction) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let (slo, shi) = (base + sign * slo, base + sign * shi);
    let (slo, shi) = (slo.min(shi), slo.max(shi));
    let overlap = hhi.min(shi) - hlo.max(slo);
    (overlap > 0.0).then_some((AxialCheck::Overlapping, Some(overlap)))
}
