//! 受控 STEP 换版的实例级差异：先按路径配对两版实例，配不上的再按指纹配对并标为疑似。
//! 纯函数，输入是实例树与逐实例属性测量，不读取或启动 SolidCraft。

use std::collections::HashMap;

use serde::Deserialize;

use crate::GeometryError;
use crate::math::{Vec3, finite};
use crate::query::Aabb;
use crate::tree::Instance;

/// 位置判定容差：包围盒中心或质心的平移，mm。
pub const POSITION_TOL: f64 = 1e-3;
/// 包围盒各轴尺寸的判定容差，mm。
pub const SIZE_TOL: f64 = 1e-3;
/// 体积的相对判定容差。
pub const VOLUME_REL_TOL: f64 = 1e-4;
/// 两版实例世界姿态的夹角判定容差，弧度。
pub const ROTATION_TOL: f64 = 1e-4;

/// 一版 STEP 的出处。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub step_digest: String,
    pub engine_version: String,
}

/// `occurrence.properties` 给出的一个实例的测量，世界坐标。
#[derive(Debug, Clone, PartialEq)]
pub struct OccurrenceProperties {
    /// 实例路径，由 `properties.path` 的编号以 `/` 连接；`path` 缺失时退化为 occurrence 编号。
    pub path: String,
    /// 全部几何体的世界包围盒；没有几何体时为空。
    pub bbox: Option<Aabb>,
    /// 质心；质量为 0 或未测得时为空。
    pub centroid: Option<Vec3>,
    /// 体积，mm³；SolidCraft 0.58 起才有该字段。
    pub volume: Option<f64>,
    /// `placement.world.matrix` 的 3×3 旋转部分，按行；输出未带 placement 时为空。
    pub rotation: Option<[[f64; 3]; 3]>,
}

/// 一个实例在一版里的零件名、形状与位置。
#[derive(Debug, Clone, PartialEq)]
pub struct InstanceFacts {
    /// SolidCraft 实例路径，各级编号以 `/` 分隔。
    pub path: String,
    pub component_name: String,
    pub bbox: Option<Aabb>,
    pub centroid: Option<Vec3>,
    pub volume: Option<f64>,
    /// 世界姿态的旋转部分，按行；缺失时只靠包围盒判朝向。
    pub rotation: Option<[[f64; 3]; 3]>,
}

/// 一版 STEP 的实例快照。
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub version: Version,
    pub instances: Vec<InstanceFacts>,
}

/// 变化的类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    /// 新版独有。
    Added,
    /// 旧版独有。
    Removed,
    /// 同一路径，包围盒中心或质心的平移、朝向变化超出容差。
    Moved,
    /// 同一路径，零件名、包围盒尺寸或体积超出容差；与移位同时发生时记为外形变化。
    ShapeChanged,
    /// 路径对不上，但同名且包围盒尺寸、体积一致，疑似改名或换了实例编号。
    Suspected,
}

impl ChangeKind {
    fn rank(self) -> u8 {
        match self {
            Self::Added => 0,
            Self::Removed => 1,
            Self::Moved => 2,
            Self::ShapeChanged => 3,
            Self::Suspected => 4,
        }
    }
}

/// 一条实例级变化，带两版出处。
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub kind: ChangeKind,
    pub old_version: Version,
    pub new_version: Version,
    /// 旧版实例；新增项为空。
    pub old: Option<InstanceFacts>,
    /// 新版实例；删除项为空。
    pub new: Option<InstanceFacts>,
}

impl Snapshot {
    /// 由实例树与逐实例测量构造。树中每个实例都必须有测量；多余的测量忽略。
    pub fn new(
        version: Version,
        instances: &[Instance],
        measured: &[OccurrenceProperties],
    ) -> Result<Self, GeometryError> {
        let mut by_path: HashMap<&str, &OccurrenceProperties> = HashMap::new();
        for m in measured {
            if by_path.insert(m.path.as_str(), m).is_some() {
                return Err(GeometryError::Invalid(format!(
                    "实例 {} 的属性测量重复",
                    m.path
                )));
            }
        }
        let mut facts = Vec::with_capacity(instances.len());
        for instance in instances {
            let m = by_path
                .get(instance.occurrence_id.as_str())
                .ok_or_else(|| {
                    GeometryError::Invalid(format!("实例 {} 缺少属性测量", instance.occurrence_id))
                })?;
            facts.push(InstanceFacts {
                path: instance.occurrence_id.clone(),
                component_name: instance.component_name.clone(),
                bbox: m.bbox,
                centroid: m.centroid,
                volume: m.volume,
                rotation: m.rotation,
            });
        }
        Ok(Self {
            version,
            instances: facts,
        })
    }
}

/// 读取 `occurrence.properties` 的输出：单个结果对象，或 CLI `run --results` 的结果数组（可含多项）。
pub fn read_occurrence_properties(json: &[u8]) -> Result<Vec<OccurrenceProperties>, GeometryError> {
    let value: serde_json::Value = serde_json::from_slice(json)?;
    let items = match value {
        serde_json::Value::Array(items) => items,
        item => vec![item],
    };
    if items.is_empty() {
        return Err(GeometryError::Invalid(
            "SolidCraft 输出中缺少 occurrence.properties 结果".into(),
        ));
    }
    items.into_iter().map(parse_properties).collect()
}

/// 比较两版快照，返回按路径升序的变化列表：配对的条目取旧版路径，新增项取新版路径。
///
/// 先按路径配对；路径对不上的旧/新实例再按零件名、包围盒尺寸与体积配对，同一指纹有多个候选时
/// 取包围盒中心最近的（距离相同再按路径），配上的记为疑似。
pub fn diff(old: &Snapshot, new: &Snapshot) -> Vec<Change> {
    let old_by_path: HashMap<&str, &InstanceFacts> =
        old.instances.iter().map(|i| (i.path.as_str(), i)).collect();
    let new_by_path: HashMap<&str, &InstanceFacts> =
        new.instances.iter().map(|i| (i.path.as_str(), i)).collect();

    let mut changes = Vec::new();
    let mut removed: Vec<&InstanceFacts> = Vec::new();
    for item in &old.instances {
        match new_by_path.get(item.path.as_str()) {
            Some(matched) => {
                if let Some(kind) = kind_of(item, matched) {
                    changes.push(change(kind, Some(item), Some(matched), old, new));
                }
            }
            None => removed.push(item),
        }
    }
    let mut added: Vec<&InstanceFacts> = new
        .instances
        .iter()
        .filter(|i| !old_by_path.contains_key(i.path.as_str()))
        .collect();
    removed.sort_by(|a, b| a.path.cmp(&b.path));
    added.sort_by(|a, b| a.path.cmp(&b.path));

    let mut paired = vec![false; added.len()];
    let mut unpaired = Vec::new();
    for gone in removed {
        let mut best: Option<(f64, usize)> = None;
        for (i, arrived) in added.iter().enumerate() {
            if paired[i] || !same_fingerprint(gone, arrived) {
                continue;
            }
            let distance = center_distance(gone, arrived);
            let better = match best {
                None => true,
                Some((nearest, nearest_at)) => {
                    distance
                        .total_cmp(&nearest)
                        .then(arrived.path.cmp(&added[nearest_at].path))
                        == std::cmp::Ordering::Less
                }
            };
            if better {
                best = Some((distance, i));
            }
        }
        match best {
            Some((_, i)) => {
                paired[i] = true;
                changes.push(change(
                    ChangeKind::Suspected,
                    Some(gone),
                    Some(added[i]),
                    old,
                    new,
                ));
            }
            None => unpaired.push(gone),
        }
    }
    for gone in unpaired {
        changes.push(change(ChangeKind::Removed, Some(gone), None, old, new));
    }
    for (i, arrived) in added.iter().enumerate() {
        if !paired[i] {
            changes.push(change(ChangeKind::Added, None, Some(arrived), old, new));
        }
    }

    changes.sort_by(|a, b| {
        reference_path(a)
            .cmp(reference_path(b))
            .then(a.kind.rank().cmp(&b.kind.rank()))
    });
    changes
}

fn change(
    kind: ChangeKind,
    old_item: Option<&InstanceFacts>,
    new_item: Option<&InstanceFacts>,
    old: &Snapshot,
    new: &Snapshot,
) -> Change {
    Change {
        kind,
        old_version: old.version.clone(),
        new_version: new.version.clone(),
        old: old_item.cloned(),
        new: new_item.cloned(),
    }
}

fn reference_path(change: &Change) -> &str {
    change
        .old
        .as_ref()
        .or(change.new.as_ref())
        .map_or("", |i| i.path.as_str())
}

/// 同一路径的实例发生了什么变化。
fn kind_of(old: &InstanceFacts, new: &InstanceFacts) -> Option<ChangeKind> {
    if old.component_name != new.component_name || shape_changed(old, new) {
        Some(ChangeKind::ShapeChanged)
    } else if moved(old, new) {
        Some(ChangeKind::Moved)
    } else {
        None
    }
}

fn moved(old: &InstanceFacts, new: &InstanceFacts) -> bool {
    let translated = match (old.bbox, new.bbox) {
        (Some(a), Some(b)) => (a.center() - b.center()).norm() > POSITION_TOL,
        _ => false,
    };
    let shifted = match (old.centroid, new.centroid) {
        (Some(a), Some(b)) => (a - b).norm() > POSITION_TOL,
        _ => false,
    };
    translated || shifted || rotated(old, new)
}

/// 朝向变化。两版都有世界姿态时比较旋转夹角；否则退回包围盒边长排列互换这一迹象，
/// 它只能认出绕世界轴转 90° 的整数倍，绕零件自身轴的转动看不出来。
fn rotated(old: &InstanceFacts, new: &InstanceFacts) -> bool {
    if let (Some(a), Some(b)) = (old.rotation, new.rotation) {
        return rotation_angle(a, b) > ROTATION_TOL;
    }
    let (Some(a), Some(b)) = (old.bbox, new.bbox) else {
        return false;
    };
    let (ea, eb) = (a.extents(), b.extents());
    (ea - eb).norm() > SIZE_TOL && same_sorted_dims(ea, eb)
}

/// 两个旋转之间的夹角：`trace(aᵀ b) = Σ a[r][c]·b[r][c]`。
fn rotation_angle(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> f64 {
    let trace: f64 = a
        .iter()
        .zip(b.iter())
        .map(|(row_a, row_b)| row_a.iter().zip(row_b).map(|(x, y)| x * y).sum::<f64>())
        .sum();
    ((trace - 1.0) * 0.5).clamp(-1.0, 1.0).acos()
}

/// 两件实例包围盒中心的距离；指纹配对已保证两版都有包围盒。
fn center_distance(a: &InstanceFacts, b: &InstanceFacts) -> f64 {
    match (a.bbox, b.bbox) {
        (Some(x), Some(y)) => (x.center() - y.center()).norm(),
        _ => f64::INFINITY,
    }
}

fn shape_changed(old: &InstanceFacts, new: &InstanceFacts) -> bool {
    match (old.bbox, new.bbox) {
        (Some(a), Some(b)) => {
            if !same_sorted_dims(a.extents(), b.extents()) {
                return true;
            }
        }
        (None, None) => {}
        _ => return true,
    }
    match (old.volume, new.volume) {
        (Some(a), Some(b)) => (a - b).abs() > VOLUME_REL_TOL * a.abs().max(b.abs()),
        _ => false,
    }
}

/// 零件名与形状一致，可视为同一件换了路径。两版都缺包围盒时不算指纹命中。
fn same_fingerprint(old: &InstanceFacts, new: &InstanceFacts) -> bool {
    if old.component_name != new.component_name {
        return false;
    }
    let (Some(a), Some(b)) = (old.bbox, new.bbox) else {
        return false;
    };
    if !same_sorted_dims(a.extents(), b.extents()) {
        return false;
    }
    match (old.volume, new.volume) {
        (Some(x), Some(y)) => (x - y).abs() <= VOLUME_REL_TOL * x.abs().max(y.abs()),
        _ => true,
    }
}

fn same_sorted_dims(a: Vec3, b: Vec3) -> bool {
    let mut a = [a.x, a.y, a.z];
    let mut b = [b.x, b.y, b.z];
    a.sort_unstable_by(f64::total_cmp);
    b.sort_unstable_by(f64::total_cmp);
    (0..3).all(|i| (a[i] - b[i]).abs() <= SIZE_TOL)
}

#[derive(Deserialize)]
struct RawProperties {
    occurrence: u64,
    #[serde(default)]
    path: Vec<u64>,
    #[serde(default)]
    total: Option<RawTotal>,
    #[serde(default)]
    placement: Option<RawPlacement>,
}

#[derive(Deserialize)]
struct RawPlacement {
    #[serde(default)]
    world: Option<RawPose>,
}

/// `PlacementPose.matrix`：三行四列，最后一列是平移。
#[derive(Deserialize)]
struct RawPose {
    matrix: [[f64; 4]; 3],
}

#[derive(Deserialize)]
struct RawTotal {
    #[serde(default)]
    bbox: Option<RawBox>,
    #[serde(default)]
    center_of_mass: Option<[f64; 3]>,
    #[serde(default)]
    volume_mm3: Option<f64>,
}

#[derive(Deserialize)]
struct RawBox {
    min: [f64; 3],
    max: [f64; 3],
}

fn parse_properties(value: serde_json::Value) -> Result<OccurrenceProperties, GeometryError> {
    let raw: RawProperties = serde_json::from_value(value)?;
    let path = if raw.path.is_empty() {
        raw.occurrence.to_string()
    } else {
        raw.path
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join("/")
    };
    let (bbox, centroid, volume) = match raw.total {
        Some(total) => (
            total.bbox.and_then(valid_box),
            total.center_of_mass.and_then(finite),
            total.volume_mm3.filter(|v| v.is_finite()),
        ),
        None => (None, None, None),
    };
    let rotation = raw.placement.and_then(|p| p.world).and_then(rotation_of);
    Ok(OccurrenceProperties {
        path,
        bbox,
        centroid,
        volume,
        rotation,
    })
}

/// 取矩阵左上 3×3；任一元素非有限时视为没有姿态。
fn rotation_of(pose: RawPose) -> Option<[[f64; 3]; 3]> {
    let mut rotation = [[0.0f64; 3]; 3];
    for (row, out) in rotation.iter_mut().enumerate() {
        for (col, cell) in out.iter_mut().enumerate() {
            let value = pose.matrix[row][col];
            if !value.is_finite() {
                return None;
            }
            *cell = value;
        }
    }
    Some(rotation)
}

fn valid_box(raw: RawBox) -> Option<Aabb> {
    let min = finite(raw.min)?;
    let max = finite(raw.max)?;
    Some(Aabb::new(min, max))
}
