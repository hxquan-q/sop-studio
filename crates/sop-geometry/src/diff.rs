//! 受控 STEP 换版的实例级差异：先按路径配对两版实例，配不上的再按指纹配对并标为疑似。
//! 纯函数，输入是实例树与逐实例属性测量，不读取或启动 SolidCraft。
//!
//! 装配实例（有子实例的）只看 placement 姿态，不比较外形：`total` 按 `descendants: true`
//! 汇总了子件，装配自己直属几何体的变化检测不到，本版不处理。镜像例外：placement 翻转后
//! 左右件不同，装配实例同样报外形变化。
//!
//! 快照要求两版出自同一引擎版本。SolidCraft 升级后旧 STEP 必须用新引擎重新测量，不能直接
//! 拿旧快照比较；重新测量由接入层负责。

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::GeometryError;
use crate::math::{Vec3, finite};
use crate::query::Aabb;
use crate::tree::Instance;

/// 位置判定容差：包围盒中心、质心或 placement 的平移，mm。
pub const POSITION_TOL: f64 = 1e-3;
/// 包围盒各轴尺寸的判定容差，mm。
pub const SIZE_TOL: f64 = 1e-3;
/// 体积的相对判定容差。
pub const VOLUME_REL_TOL: f64 = 1e-4;
/// 两版实例世界姿态的夹角判定容差，弧度。
pub const ROTATION_TOL: f64 = 1e-4;

/// 一版 STEP 的出处。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub step_digest: String,
    pub engine_version: String,
}

/// `occurrence.properties` 给出的一个实例的测量，世界坐标。
///
/// 输出按 `descendants: true`（默认）测量，总计含该实例下的全部子件。
#[derive(Debug, Clone, PartialEq)]
pub struct OccurrenceProperties {
    /// 实例路径，由 `properties.path` 的编号以 `/` 连接；`path` 为空视为输出错误。
    pub path: String,
    /// 全部几何体的世界包围盒；没有几何体时为空。
    pub bbox: Option<Aabb>,
    /// 质心；质量为 0 或未测得时为空。
    pub centroid: Option<Vec3>,
    /// 体积，mm³。`total.volume_mm3` 在 0.53 的输出里必有；缺字段只作为解析容错。
    pub volume: Option<f64>,
    /// `placement.world.matrix` 最后一列的平移，mm；输出未带 placement 时为空。
    pub translation: Option<Vec3>,
    /// `placement.world.matrix` 的 3×3 旋转部分，按行；输出未带 placement 时为空。
    pub rotation: Option<[[f64; 3]; 3]>,
}

/// 一个实例在一版里的零件名、形状与位置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstanceFacts {
    /// SolidCraft 实例路径，各级编号以 `/` 分隔。
    pub path: String,
    pub component_name: String,
    /// 下面还有别的实例。`total` 按 `descendants: true` 汇总了子件，子件一动包围盒与体积就跟着变，
    /// 因此装配实例只报姿态变化，不拿这些量判外形。
    pub has_children: bool,
    pub bbox: Option<Aabb>,
    pub centroid: Option<Vec3>,
    pub volume: Option<f64>,
    /// `placement.world` 最后一列的平移，mm；缺失时只靠包围盒中心与质心判移位。
    pub translation: Option<Vec3>,
    /// 世界姿态的旋转部分，按行；缺失时只靠包围盒判朝向。
    pub rotation: Option<[[f64; 3]; 3]>,
}

/// 一版 STEP 的实例快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: Version,
    /// 测量范围：实例路径前缀，按 `/` 分段匹配；空表示全部实例。两版范围必须相同才能比较。
    pub scope: Vec<String>,
    pub instances: Vec<InstanceFacts>,
}

/// 变化的类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    /// 新版独有。
    Added,
    /// 旧版独有。
    Removed,
    /// 同一路径，实例在世界坐标里换了位置或朝向，超出容差：有 placement 时按它的平移与转角判断，
    /// 没有 placement 的叶子实例才退回包围盒中心、质心与边长排列。
    Moved,
    /// 同一路径，零件名、外形或镜像关系变了，或放置没变而质心偏了。零件名、体积或镜像关系的变化
    /// 与移位同时发生时仍记为外形变化；包围盒尺寸与质心只在没有移位和转向时才用来判外形。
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
    /// 由范围内的实例与逐实例测量构造。每个实例都必须有测量；多余的测量忽略。
    pub fn new(
        version: Version,
        scope: &[&str],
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
        // 有子实例的父路径：子路径形如 `父/子`。
        let parent_paths: HashSet<&str> = instances
            .iter()
            .filter_map(|i| i.occurrence_id.rsplit_once('/').map(|(parent, _)| parent))
            .collect();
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
                has_children: parent_paths.contains(instance.occurrence_id.as_str()),
                bbox: m.bbox,
                centroid: m.centroid,
                volume: m.volume,
                translation: m.translation,
                rotation: m.rotation,
            });
        }
        Ok(Self {
            version,
            scope: scope.iter().map(|s| (*s).to_owned()).collect(),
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
/// 先按路径配对；路径对不上的旧/新实例再按零件名、包围盒尺寸与体积配对，同一指纹的候选全部
/// 列出，按 (质心距离, 旧路径, 新路径) 全局由近到远贪心配对，配上的记为疑似。
///
/// 两版必须出自同一引擎版本：跨版本测量的包围盒与体积口径可能不同，差异没有意义。
/// 两版范围也必须相同（前缀顺序不计）：范围不同时，范围差会被误报成新增、删除或疑似。
pub fn diff(old: &Snapshot, new: &Snapshot) -> Result<Vec<Change>, GeometryError> {
    if old.version.engine_version != new.version.engine_version {
        return Err(GeometryError::Invalid(format!(
            "两版 STEP 的引擎版本不同：{} 与 {}",
            old.version.engine_version, new.version.engine_version
        )));
    }
    let scope = |s: &Snapshot| -> BTreeSet<String> { s.scope.iter().cloned().collect() };
    if scope(old) != scope(new) {
        return Err(GeometryError::Invalid(format!(
            "两版快照的测量范围不同：[{}] 与 [{}]",
            old.scope.join(", "),
            new.scope.join(", ")
        )));
    }
    let old_by_path: HashMap<&str, &InstanceFacts> =
        old.instances.iter().map(|i| (i.path.as_str(), i)).collect();
    let new_by_path: HashMap<&str, &InstanceFacts> =
        new.instances.iter().map(|i| (i.path.as_str(), i)).collect();

    let mut changes = Vec::new();
    let mut removed: Vec<&InstanceFacts> = Vec::new();
    for item in &old.instances {
        match new_by_path.get(item.path.as_str()) {
            Some(matched) => {
                if let Some(kind) = kind_of(item, matched)? {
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

    // 同一指纹的全部候选按 (距离, 旧路径, 新路径) 排序后全局贪心配对，先抢占最近的。
    let mut candidates: Vec<(f64, &InstanceFacts, &InstanceFacts)> = Vec::new();
    for gone in &removed {
        for arrived in &added {
            if same_fingerprint(gone, arrived)? {
                candidates.push((centroid_distance(gone, arrived), gone, arrived));
            }
        }
    }
    candidates.sort_by(|(da, old_a, new_a), (db, old_b, new_b)| {
        da.total_cmp(db)
            .then(old_a.path.cmp(&old_b.path))
            .then(new_a.path.cmp(&new_b.path))
    });
    let mut taken_old: HashSet<&str> = HashSet::new();
    let mut taken_new: HashSet<&str> = HashSet::new();
    for (_, gone, arrived) in candidates {
        if taken_old.contains(gone.path.as_str()) || taken_new.contains(arrived.path.as_str()) {
            continue;
        }
        taken_old.insert(gone.path.as_str());
        taken_new.insert(arrived.path.as_str());
        changes.push(change(
            ChangeKind::Suspected,
            Some(gone),
            Some(arrived),
            old,
            new,
        ));
    }
    for gone in removed {
        if !taken_old.contains(gone.path.as_str()) {
            changes.push(change(ChangeKind::Removed, Some(gone), None, old, new));
        }
    }
    for arrived in added {
        if !taken_new.contains(arrived.path.as_str()) {
            changes.push(change(ChangeKind::Added, None, Some(arrived), old, new));
        }
    }

    changes.sort_by(|a, b| {
        reference_path(a)
            .cmp(reference_path(b))
            .then(a.kind.rank().cmp(&b.kind.rank()))
    });
    Ok(changes)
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

/// 同一个实例在两版快照里是否有可用的 placement（平移与旋转同时存在）。
fn placed(facts: &InstanceFacts) -> bool {
    facts.translation.is_some() && facts.rotation.is_some()
}

/// 同一路径的实例发生了什么变化。
///
/// 平移与旋转出自同一个 `placement.world.matrix`，任一侧只有其中之一即为测量错误；两侧 placement
/// 也必须同时有或同时没有。同一引擎版本下正常不会出现这两种情况。
fn kind_of(old: &InstanceFacts, new: &InstanceFacts) -> Result<Option<ChangeKind>, GeometryError> {
    for side in [old, new] {
        if side.translation.is_some() != side.rotation.is_some() {
            return Err(GeometryError::Invalid(format!(
                "实例 {} 的 placement 只有平移或只有旋转",
                side.path
            )));
        }
    }
    if placed(old) != placed(new) {
        return Err(GeometryError::Invalid(format!(
            "实例 {} 的 placement 两侧不一致：一侧有、一侧没有",
            old.path
        )));
    }
    if mirror_sign(old)? != mirror_sign(new)? {
        return Ok(Some(ChangeKind::ShapeChanged));
    }
    if old.has_children || new.has_children {
        // 装配实例的汇总量随子件变化，只看自己的 placement 姿态。镜像例外：左右件外形不同，
        // 上面已按外形变化报出。
        return Ok(pose_changed(old, new)?.then_some(ChangeKind::Moved));
    }
    leaf_kind(old, new)
}

/// 叶子实例的判定，按顺序命中一条即停。镜像已在 [`kind_of`] 里判过。
fn leaf_kind(
    old: &InstanceFacts,
    new: &InstanceFacts,
) -> Result<Option<ChangeKind>, GeometryError> {
    if old.component_name != new.component_name || volume_changed(old, new) {
        return Ok(Some(ChangeKind::ShapeChanged));
    }
    let posed = pose_changed(old, new)?;
    // 两侧都有旋转矩阵时夹角就是转动迹象；没有姿态时才看边长是否按 90° 整数倍互换。
    let turning = if old.rotation.is_some() && new.rotation.is_some() {
        rotation_exceeds_tolerance(old, new)?
    } else {
        dims_swapped(old, new)
    };
    if !posed && !turning && dims_differ(old, new) {
        return Ok(Some(ChangeKind::ShapeChanged));
    }
    // 放置没变而质心偏了：零件内部几何变了，比如孔挪了位置。
    if placed(old) && !posed && centroid_moved(old, new) {
        return Ok(Some(ChangeKind::ShapeChanged));
    }
    if posed {
        return Ok(Some(ChangeKind::Moved));
    }
    if !placed(old)
        && (centroid_moved(old, new) || box_center_moved(old, new) || dims_swapped(old, new))
    {
        return Ok(Some(ChangeKind::Moved));
    }
    Ok(None)
}

/// 姿态变化：转角超过 `ROTATION_TOL`，或 placement 平移超过 `POSITION_TOL`。
/// 两侧都有 placement 时才判断。
fn pose_changed(old: &InstanceFacts, new: &InstanceFacts) -> Result<bool, GeometryError> {
    let (Some(old_t), Some(new_t), Some(old_r), Some(new_r)) =
        (old.translation, new.translation, old.rotation, new.rotation)
    else {
        return Ok(false);
    };
    if (old_t - new_t).norm() > POSITION_TOL {
        return Ok(true);
    }
    Ok(rotation_angle(old_r, new_r)? > ROTATION_TOL)
}

/// 体积相对差超过 `VOLUME_REL_TOL`；缺一侧的体积时不算变化。
fn volume_changed(old: &InstanceFacts, new: &InstanceFacts) -> bool {
    match (old.volume, new.volume) {
        (Some(a), Some(b)) => (a - b).abs() > VOLUME_REL_TOL * a.abs().max(b.abs()),
        _ => false,
    }
}

/// 排序后的包围盒边长不同；一侧有包围盒、另一侧没有也算不同。
fn dims_differ(old: &InstanceFacts, new: &InstanceFacts) -> bool {
    match (old.bbox, new.bbox) {
        (Some(a), Some(b)) => !same_sorted_dims(a.extents(), b.extents()),
        (None, None) => false,
        _ => true,
    }
}

/// 包围盒边长按 90° 的整数倍互换：边长变了但排序后一致。
fn dims_swapped(old: &InstanceFacts, new: &InstanceFacts) -> bool {
    let (Some(a), Some(b)) = (old.bbox, new.bbox) else {
        return false;
    };
    let (ea, eb) = (a.extents(), b.extents());
    (ea - eb).norm() > SIZE_TOL && same_sorted_dims(ea, eb)
}

fn centroid_moved(old: &InstanceFacts, new: &InstanceFacts) -> bool {
    match (old.centroid, new.centroid) {
        (Some(a), Some(b)) => (a - b).norm() > POSITION_TOL,
        _ => false,
    }
}

fn box_center_moved(old: &InstanceFacts, new: &InstanceFacts) -> bool {
    match (old.bbox, new.bbox) {
        (Some(a), Some(b)) => (a.center() - b.center()).norm() > POSITION_TOL,
        _ => false,
    }
}

/// 两版都有旋转且转角大于容差。
fn rotation_exceeds_tolerance(
    old: &InstanceFacts,
    new: &InstanceFacts,
) -> Result<bool, GeometryError> {
    match (old.rotation, new.rotation) {
        (Some(a), Some(b)) => Ok(rotation_angle(a, b)? > ROTATION_TOL),
        _ => Ok(false),
    }
}

/// 两个旋转之间的夹角，弧度。
///
/// 矩阵可能带缩放或镜像，先按列归一化再比；用单位旋转的 Frobenius 距离
/// `‖A − B‖_F = 2√2·sin(θ/2)` 求角，两矩阵相同时差值恰为 0，不用反余弦在 1 附近放大误差。
fn rotation_angle(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> Result<f64, GeometryError> {
    let (a, b) = (normalized_columns(a)?, normalized_columns(b)?);
    let norm: f64 = a
        .iter()
        .zip(b.iter())
        .map(|(row_a, row_b)| {
            row_a
                .iter()
                .zip(row_b)
                .map(|(x, y)| (x - y).powi(2))
                .sum::<f64>()
        })
        .sum::<f64>()
        .sqrt();
    Ok(2.0 * (norm / (2.0 * std::f64::consts::SQRT_2)).min(1.0).asin())
}

/// 把方阵按列归一成旋转矩阵；任一列全零（无方向信息）时返回错误。
fn normalized_columns(m: [[f64; 3]; 3]) -> Result<[[f64; 3]; 3], GeometryError> {
    let mut out = [[0.0f64; 3]; 3];
    for col in 0..3 {
        let v = Vec3::new(m[0][col], m[1][col], m[2][col])
            .unit()
            .ok_or_else(|| GeometryError::Invalid("世界姿态矩阵有零列".into()))?;
        out[0][col] = v.x;
        out[1][col] = v.y;
        out[2][col] = v.z;
    }
    Ok(out)
}

/// 行列式。
fn determinant(m: [[f64; 3]; 3]) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

/// 3×3 的行列式符号：为负表示带镜像。先按列归一，去掉缩放的影响；没有姿态时为空。
fn mirror_sign(facts: &InstanceFacts) -> Result<Option<bool>, GeometryError> {
    match facts.rotation {
        Some(m) => Ok(Some(determinant(normalized_columns(m)?) < 0.0)),
        None => Ok(None),
    }
}

/// 两件实例质心的距离；指纹配对已保证两版都有包围盒与体积，质心缺失时排到最后。
fn centroid_distance(a: &InstanceFacts, b: &InstanceFacts) -> f64 {
    match (a.centroid, b.centroid) {
        (Some(x), Some(y)) => (x - y).norm(),
        _ => f64::INFINITY,
    }
}

/// 零件名与形状一致，可视为同一件换了路径。只对叶子实例做：两版都要有包围盒、体积大于 0，
/// 镜像符号相同。有非 90° 整数倍的转向时边长会变，只比零件名与体积，与 [`leaf_kind`] 的口径一致。
fn same_fingerprint(old: &InstanceFacts, new: &InstanceFacts) -> Result<bool, GeometryError> {
    if old.has_children || new.has_children || old.component_name != new.component_name {
        return Ok(false);
    }
    if !positive_volume(old) || !positive_volume(new) {
        return Ok(false);
    }
    let (Some(a), Some(b)) = (old.bbox, new.bbox) else {
        return Ok(false);
    };
    if mirror_sign(old)? != mirror_sign(new)? {
        return Ok(false);
    }
    if rotation_exceeds_tolerance(old, new)? {
        return Ok(same_volume(old, new));
    }
    Ok(same_sorted_dims(a.extents(), b.extents()) && same_volume(old, new))
}

fn positive_volume(facts: &InstanceFacts) -> bool {
    facts.volume.is_some_and(|v| v > 0.0)
}

fn same_volume(old: &InstanceFacts, new: &InstanceFacts) -> bool {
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

pub(crate) fn parse_properties(
    value: serde_json::Value,
) -> Result<OccurrenceProperties, GeometryError> {
    let raw: RawProperties = serde_json::from_value(value)?;
    if raw.path.is_empty() {
        return Err(GeometryError::Invalid(format!(
            "occurrence.properties 结果缺少 path：occurrence {}",
            raw.occurrence
        )));
    }
    let path = raw
        .path
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join("/");
    let (bbox, centroid, volume) = match raw.total {
        Some(total) => (
            total.bbox.and_then(valid_box),
            total.center_of_mass.and_then(finite),
            total.volume_mm3.filter(|v| v.is_finite()),
        ),
        None => (None, None, None),
    };
    let pose = raw.placement.and_then(|p| p.world);
    let rotation = pose.as_ref().and_then(rotation_of);
    let translation = pose.as_ref().and_then(translation_of);
    Ok(OccurrenceProperties {
        path,
        bbox,
        centroid,
        volume,
        translation,
        rotation,
    })
}

/// 取矩阵最后一列的平移；任一元素非有限时视为没有姿态。
fn translation_of(pose: &RawPose) -> Option<Vec3> {
    finite([pose.matrix[0][3], pose.matrix[1][3], pose.matrix[2][3]])
}

/// 取矩阵左上 3×3；任一元素非有限时视为没有姿态。
fn rotation_of(pose: &RawPose) -> Option<[[f64; 3]; 3]> {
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
