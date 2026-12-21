//! 由 SolidCraft 的实例树与面数据推导世界坐标下的几何事实：孔轴、同轴组与配合。
//! 不启动或连接 SolidCraft；采集经调用方实现的 [`Engine`] 发出请求。
//! 验证：`cargo test -p sop-geometry`。

mod collect;
mod cylinder;
mod diff;
mod faces;
mod facts;
mod math;
mod query;
mod tree;

pub use collect::{
    CLASSIFY_BATCH, CollectError, Collection, CylinderQuery, Engine, Site, Step, collect,
};
pub use cylinder::{BodyCylinders, Convexity, Cylinder, read_cylinders};
pub use diff::{
    Change, ChangeKind, InstanceFacts, OccurrenceProperties, POSITION_TOL, ROTATION_TOL, SIZE_TOL,
    Snapshot, VOLUME_REL_TOL, Version, diff, read_occurrence_properties,
};
pub use faces::{
    Classification, Classified, FacePoint, FacePoints, convexities, cylinder_convexity,
    read_classification, read_face_points,
};
pub use facts::{
    AXIS_COINCIDENT_TOL, AXIS_PARALLEL_TOL, AxialCheck, CoaxialGroup, Feature, Fit, FitBands,
    FitRecord, LINE_FIT_TOL, Provenance, Role, coaxial_groups, features, fits, sort_features,
};
pub use math::{Ray, Vec3, Xf3};
pub use query::{Aabb, Condition, FitCounts, Joint, Summary, matches, select, summary};
pub use tree::{Instance, instances_from, read_instances};

#[derive(Debug, thiserror::Error)]
pub enum GeometryError {
    #[error("SolidCraft 输出不是有效 JSON：{0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Invalid(String),
}

/// 接受 CLI `run --results` 的结果数组（取首项）或单个结果对象。
pub(crate) fn first_result(json: &[u8], what: &str) -> Result<serde_json::Value, GeometryError> {
    let value: serde_json::Value = serde_json::from_slice(json)?;
    match value {
        serde_json::Value::Array(results) => results
            .into_iter()
            .next()
            .ok_or_else(|| GeometryError::Invalid(format!("SolidCraft 输出中缺少 {what} 结果"))),
        value => Ok(value),
    }
}
