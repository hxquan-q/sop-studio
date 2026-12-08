//! 由 SolidCraft 的实例树与面数据推导世界坐标下的几何事实：孔轴、同轴组与配合。
//! 只做解析与计算，不启动或连接 SolidCraft。
//! 验证：`cargo test -p sop-geometry`。

mod cylinder;
mod facts;
mod math;
mod tree;

pub use cylinder::{BodyCylinders, Convexity, Cylinder, read_cylinders};
pub use facts::{
    AXIS_COINCIDENT_TOL, AXIS_PARALLEL_TOL, CoaxialGroup, Feature, Fit, FitBands, FitRecord,
    LINE_FIT_TOL, Provenance, Role, coaxial_groups, features, fits, sort_features,
};
pub use math::{Ray, Vec3, Xf3};
pub use tree::{Instance, read_instances};

#[derive(Debug, thiserror::Error)]
pub enum GeometryError {
    #[error("SolidCraft 输出不是有效 JSON：{0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Invalid(String),
}
