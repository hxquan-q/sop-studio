//! 事实查询：对已推导的几何事实做筛选与汇总。纯函数，不读取 SolidCraft。

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::GeometryError;
use crate::facts::{
    AXIS_COINCIDENT_TOL, AXIS_PARALLEL_TOL, CoaxialGroup, Feature, Fit, FitBands, FitRecord, Role,
    fits,
};
use crate::math::{Ray, Vec3};

/// 轴对齐包围盒，世界坐标。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    /// 两个角点按分量取小/取大，构造顺序无关。
    pub fn new(a: Vec3, b: Vec3) -> Self {
        Self {
            min: Vec3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)),
            max: Vec3::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)),
        }
    }

    pub fn contains(&self, p: Vec3) -> bool {
        p.x >= self.min.x
            && p.x <= self.max.x
            && p.y >= self.min.y
            && p.y <= self.max.y
            && p.z >= self.min.z
            && p.z <= self.max.z
    }

    pub fn center(&self) -> Vec3 {
        (self.min + self.max).scale(0.5)
    }

    /// 各轴边长。
    pub fn extents(&self) -> Vec3 {
        self.max - self.min
    }
}

/// 筛选条件，可任意组合。
#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    /// 全部满足；空列表视为真。
    All(Vec<Condition>),
    /// 任一满足；空列表视为假。
    Any(Vec<Condition>),
    Not(Box<Condition>),
    /// 实例路径以该字符串为前缀，按 `/` 分段：`101` 匹配 `101` 与 `101/201`，不匹配 `1011`。
    Instance(String),
    Role(Role),
    /// 半径闭区间，任一端可省略。
    Radius {
        min: Option<f64>,
        max: Option<f64>,
    },
    /// 与给定下标的事实共线。
    CoaxialWith(usize),
    /// 属于给定下标的同轴组。
    InGroup(usize),
    /// 轴线段落在包围盒内：有轴向区间时两端点都须在内，否则只检查原点。
    AxisInside(Aabb),
}

/// 下标为 `feature` 的事实是否满足条件。下标越界的引用一律不匹配。
pub fn matches(
    features: &[Feature],
    groups: &[CoaxialGroup],
    condition: &Condition,
    feature: usize,
) -> bool {
    let Some(current) = features.get(feature) else {
        return false;
    };
    match condition {
        Condition::All(conditions) => conditions
            .iter()
            .all(|c| matches(features, groups, c, feature)),
        Condition::Any(conditions) => conditions
            .iter()
            .any(|c| matches(features, groups, c, feature)),
        Condition::Not(inner) => !matches(features, groups, inner, feature),
        Condition::Instance(prefix) => path_matches(&current.provenance.occurrence, prefix),
        Condition::Role(role) => current.role() == Some(*role),
        Condition::Radius { min, max } => {
            min.is_none_or(|m| current.radius >= m) && max.is_none_or(|m| current.radius <= m)
        }
        Condition::CoaxialWith(other) => features.get(*other).is_some_and(|target| {
            current
                .axis
                .coincident(&target.axis, AXIS_PARALLEL_TOL, AXIS_COINCIDENT_TOL)
        }),
        Condition::InGroup(group) => groups
            .get(*group)
            .is_some_and(|g| g.features.contains(&feature)),
        Condition::AxisInside(box_) => axis_segment(current.axis, current.extent)
            .into_iter()
            .all(|p| box_.contains(p)),
    }
}

/// 满足条件的事实下标，升序；事实本身已按 [`crate::facts::sort_features`] 排序。
pub fn select(features: &[Feature], groups: &[CoaxialGroup], condition: &Condition) -> Vec<usize> {
    (0..features.len())
        .filter(|&i| matches(features, groups, condition, i))
        .collect()
}

/// 一组实例上的事实汇总。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// 范围内的孔数。
    pub holes: usize,
    /// 范围内的轴数。
    pub shafts: usize,
    /// 范围内凸凹判不出的圆柱数。
    pub unknown: usize,
    /// 至少有一个圆柱落在范围内的同轴组数。
    pub groups: usize,
    /// 范围内孔或轴参与的配合，按类型计数。
    pub fits: FitCounts,
    /// 紧固接头候选。
    pub joints: Vec<Joint>,
}

/// 各配合类型的计数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FitCounts {
    pub clearance: usize,
    pub line: usize,
    pub interference: usize,
    /// 缺轴向区间、未核对轴向重叠的配合。
    pub unverified: usize,
}

/// 紧固接头候选：一根轴穿过两个及以上不同实例的孔。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Joint {
    /// 所在同轴组下标。
    pub group: usize,
    /// 轴的事实下标。
    pub shaft: usize,
    /// 该轴穿过的孔的事实下标，升序。
    pub holes: Vec<usize>,
}

/// 汇总一组实例路径前缀（空表示全部）上的事实。
///
/// 配合按全体事实计算：孔或轴任一方落在范围内就计入，因为工序里装的零件要与先前零件配合。
/// 同轴组与接头只在至少有一个圆柱落在范围内时计入。轴"穿过"的孔指轴向区间核对通过
/// （[`AxialCheck::Overlapping`](crate::facts::AxialCheck)）的配合；缺区间的不算穿过。
/// 同轴组引用了不存在的事实下标时返回错误。
pub fn summary(
    features: &[Feature],
    groups: &[CoaxialGroup],
    scope: &[&str],
    bands: FitBands,
) -> Result<Summary, GeometryError> {
    let in_scope = |i: usize| {
        scope.is_empty()
            || features.get(i).is_some_and(|feature| {
                scope
                    .iter()
                    .any(|p| path_matches(&feature.provenance.occurrence, p))
            })
    };

    let mut summary = Summary {
        holes: 0,
        shafts: 0,
        unknown: 0,
        groups: 0,
        fits: FitCounts::default(),
        joints: Vec::new(),
    };
    for (i, feature) in features.iter().enumerate() {
        if !in_scope(i) {
            continue;
        }
        match feature.role() {
            Some(Role::Hole) => summary.holes += 1,
            Some(Role::Shaft) => summary.shafts += 1,
            None => summary.unknown += 1,
        }
    }

    let records = fits(features, groups, bands)?;
    for record in &records {
        if !in_scope(record.hole) && !in_scope(record.shaft) {
            continue;
        }
        match record.fit {
            Fit::Clearance => summary.fits.clearance += 1,
            Fit::Line => summary.fits.line += 1,
            Fit::Interference => summary.fits.interference += 1,
        }
        if record.overlap.is_none() {
            summary.fits.unverified += 1;
        }
    }

    let group_of: HashMap<usize, usize> = groups
        .iter()
        .enumerate()
        .flat_map(|(g, group)| group.features.iter().map(move |&f| (f, g)))
        .collect();

    let mut touched: BTreeSet<usize> = BTreeSet::new();
    for (i, _) in features.iter().enumerate() {
        if in_scope(i)
            && let Some(&g) = group_of.get(&i)
        {
            touched.insert(g);
        }
    }
    summary.groups = touched.len();

    for &group_index in &touched {
        summary.joints.extend(joints_of(
            features,
            group_index,
            &groups[group_index],
            &records,
            in_scope,
        ));
    }
    Ok(summary)
}

/// 一个同轴组里的紧固接头候选，按轴下标排序。
fn joints_of(
    features: &[Feature],
    group: usize,
    members: &CoaxialGroup,
    records: &[FitRecord],
    in_scope: impl Fn(usize) -> bool,
) -> Vec<Joint> {
    let mut shafts: Vec<usize> = records
        .iter()
        .filter(|r| r.overlap.is_some() && members.features.contains(&r.shaft))
        .map(|r| r.shaft)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    shafts.sort_unstable();
    let mut out = Vec::new();
    for shaft in shafts {
        let holes: Vec<usize> = records
            .iter()
            .filter(|r| {
                r.shaft == shaft && r.overlap.is_some() && members.features.contains(&r.hole)
            })
            .map(|r| r.hole)
            .collect();
        let instances: BTreeSet<&str> = holes
            .iter()
            .map(|&h| features[h].provenance.occurrence.as_str())
            .collect();
        if instances.len() < 2 {
            continue;
        }
        if !in_scope(shaft) && !holes.iter().any(|&h| in_scope(h)) {
            continue;
        }
        out.push(Joint {
            group,
            shaft,
            holes,
        });
    }
    out
}

/// 实例路径按 `/` 分段的前缀匹配。
pub(crate) fn path_matches(occurrence: &str, prefix: &str) -> bool {
    occurrence == prefix
        || occurrence
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// 轴线段的两端。缺轴向区间时退化为原点。
fn axis_segment(axis: Ray, extent: Option<(f64, f64)>) -> Vec<Vec3> {
    match extent {
        Some((lo, hi)) => vec![axis.at(lo), axis.at(hi)],
        None => vec![axis.origin],
    }
}
