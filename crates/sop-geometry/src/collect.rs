//! 采集编排：经 SolidCraft 会话读实例树、圆柱面、凸凹与实例属性，汇总成可序列化的几何事实。
//!
//! 几何体按原名只取一次面数据。SolidCraft 世界状态里只有组件的首个放置沿用几何体原名，其余
//! 放置是改名副本；按原名取到的圆柱在首个放置的世界坐标里，再按两份实例的世界变换搬到各实例。
//! 这样不必推算副本名，重复件也只算一次。
//!
//! 根组件（id 0）直属的几何体不对应任何实例，不会被采集；真实 STEP 是否出现这种情况未实测。

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::GeometryError;
use crate::cylinder::{BodyCylinders, Cylinder, cylinders_from};
use crate::diff::{Snapshot, Version, parse_properties};
use crate::faces::{
    Classification, FacePoints, classification_from, convexities, face_points_from,
};
use crate::facts::{
    CoaxialGroup, Feature, FitBands, FitRecord, coaxial_groups, features, fits, sort_features,
};
use crate::math::Xf3;
use crate::query::path_matches;
use crate::tree::{Instance, instances_from};

/// `inspect.classify_points` 一次最多接受的点数。
pub const CLASSIFY_BATCH: usize = 256;

/// 采集用到的 SolidCraft 会话操作，由接入层实现；超时等传输细节归实现者。
///
/// `body_topology` 是 MCP 工具（内部跑 `model.edges` 与 `model.faces`，不能放进 batch），
/// 只经 [`Engine::tool`] 调用；`component.list`、`inspect.classify_points` 与
/// `occurrence.properties` 是引擎命令，经 [`Engine::command`]（即 `call_command`）调用。
pub trait Engine {
    type Error: std::error::Error + 'static;

    /// 调一条引擎命令，返回命令的结果对象。
    fn command(&mut self, id: &str, params: Value) -> Result<Value, Self::Error>;

    /// 调一个 MCP 工具，返回解包后的结构化结果。
    fn tool(&mut self, name: &str, arguments: Value) -> Result<Value, Self::Error>;
}

/// 一次采集的结果，出自同一份 STEP 与同一引擎版本；版本与采集范围记在 `snapshot` 上。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    /// 范围内实例的圆柱面事实，按 [`sort_features`] 排序。
    pub features: Vec<Feature>,
    /// `features` 上的同轴组。
    pub groups: Vec<CoaxialGroup>,
    /// 范围内孔轴的配合，按默认带宽分类。
    pub fits: Vec<FitRecord>,
    /// 范围内实例的属性测量，供换版差异使用。
    pub snapshot: Snapshot,
}

/// 采集的步骤。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// `component.list` 与实例树展开。
    Tree,
    /// 核对采集范围。
    Scope,
    /// `body_topology {faces:"cylinders"}`。
    Cylinders,
    /// `body_topology {faces:"all"}`。
    Faces,
    /// `inspect.classify_points` 与凸凹判定。
    Classify,
    /// 把圆柱搬到实例并推导事实、同轴组与配合。
    Facts,
    /// `occurrence.properties` 与实例快照。
    Properties,
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Tree => "component.list",
            Self::Scope => "采集范围",
            Self::Cylinders => "body_topology（cylinders）",
            Self::Faces => "body_topology（all）",
            Self::Classify => "inspect.classify_points",
            Self::Facts => "几何事实",
            Self::Properties => "occurrence.properties",
        })
    }
}

/// 出错的位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub step: Step,
    /// 实例路径。按几何体取面数据的步骤记该组件的首个放置，那是原名几何体所在的实例。
    pub occurrence: Option<String>,
    /// 几何体原名。
    pub body: Option<String>,
}

impl Site {
    fn new(step: Step, occurrence: Option<&str>, body: Option<&str>) -> Self {
        Self {
            step,
            occurrence: occurrence.map(str::to_owned),
            body: body.map(str::to_owned),
        }
    }

    fn engine<E: std::error::Error + 'static>(self) -> impl FnOnce(E) -> CollectError<E> {
        move |source| CollectError::Engine { site: self, source }
    }

    fn output<E: std::error::Error + 'static>(
        self,
    ) -> impl FnOnce(GeometryError) -> CollectError<E> {
        move |source| CollectError::Output { site: self, source }
    }
}

impl fmt::Display for Site {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.step)?;
        if let Some(occurrence) = &self.occurrence {
            write!(f, "，实例 {occurrence}")?;
        }
        if let Some(body) = &self.body {
            write!(f, "，几何体 {body}")?;
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CollectError<E: std::error::Error + 'static> {
    /// SolidCraft 调用失败，原错误原样保留。
    #[error("{site}：SolidCraft 调用失败：{source}")]
    Engine { site: Site, source: E },
    /// SolidCraft 的输出无法使用，或由它推导事实失败。
    #[error("{site}：{source}")]
    Output { site: Site, source: GeometryError },
}

impl<E: std::error::Error + 'static> CollectError<E> {
    pub fn site(&self) -> &Site {
        match self {
            Self::Engine { site, .. } | Self::Output { site, .. } => site,
        }
    }
}

/// 采集一份已在会话中打开的 STEP。
///
/// 依次：`component.list` 展开实例树；对范围内实例的几何体（按原名去重，在组件首个放置上）
/// 先取合并圆柱，有圆柱再取面级输出、每根圆柱取一个面上点按 [`CLASSIFY_BATCH`] 分批分类判凸凹；
/// 圆柱搬到各实例后推导事实、同轴组与配合；最后逐实例调 `occurrence.properties` 组成快照。
/// `scope` 是实例路径前缀（按 `/` 分段），空表示全部；任一前缀不匹配实例即报错。范围外的
/// 实例不参与配合。任一步失败立即返回，错误里带步骤、实例与几何体。
pub fn collect<E: Engine>(
    engine: &mut E,
    version: &Version,
    scope: &[&str],
) -> Result<Collection, CollectError<E::Error>> {
    let tree = engine
        .command("component.list", json!({}))
        .map_err(Site::new(Step::Tree, None, None).engine())?;
    let instances = instances_from(tree).map_err(Site::new(Step::Tree, None, None).output())?;

    for prefix in scope {
        if !instances
            .iter()
            .any(|i| path_matches(&i.occurrence_id, prefix))
        {
            return Err(CollectError::Output {
                site: Site::new(Step::Scope, Some(prefix), None),
                source: GeometryError::Invalid(format!("范围 {prefix} 不匹配任何实例")),
            });
        }
    }
    let selected: Vec<Instance> = instances
        .iter()
        .filter(|i| scope.is_empty() || scope.iter().any(|p| path_matches(&i.occurrence_id, p)))
        .cloned()
        .collect();
    let mut query = CylinderQuery::new(engine, &instances);
    let mut found = Vec::new();
    for instance in selected.iter().filter(|i| !i.bodies.is_empty()) {
        let bodies = query.at(&instance.occurrence_id)?;
        found.extend(
            features(
                instance,
                &bodies,
                &version.step_digest,
                &version.engine_version,
            )
            .map_err(Site::new(Step::Facts, Some(&instance.occurrence_id), None).output())?,
        );
    }
    sort_features(&mut found);
    let groups = coaxial_groups(&found);
    let fit_records = fits(&found, &groups, FitBands::default())
        .map_err(Site::new(Step::Facts, None, None).output())?;

    let mut properties = Vec::with_capacity(selected.len());
    for instance in &selected {
        let site = || Site::new(Step::Properties, Some(&instance.occurrence_id), None);
        let ids = instance
            .occurrence_id
            .split('/')
            .map(str::parse::<u64>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| CollectError::Output {
                site: site(),
                source: GeometryError::Invalid(format!("实例路径含非编号段：{e}")),
            })?;
        let value = engine
            .command(
                "occurrence.properties",
                json!({ "occurrence": ids.last(), "path": ids }),
            )
            .map_err(site().engine())?;
        properties.push(parse_properties(value).map_err(site().output())?);
    }
    let snapshot = Snapshot::new(version.clone(), scope, &selected, &properties)
        .map_err(Site::new(Step::Properties, None, None).output())?;

    Ok(Collection {
        features: found,
        groups,
        fits: fit_records,
        snapshot,
    })
}

/// 在一次查询中复用首个放置的面数据；实例树须包含未选中的首个放置。
pub struct CylinderQuery<'a, E> {
    engine: &'a mut E,
    by_path: HashMap<&'a str, &'a Instance>,
    measured: HashMap<&'a str, Vec<Cylinder>>,
    classify: bool,
}

impl<'a, E: Engine> CylinderQuery<'a, E> {
    pub fn new(engine: &'a mut E, instances: &'a [Instance]) -> Self {
        Self {
            engine,
            by_path: instances
                .iter()
                .map(|i| (i.occurrence_id.as_str(), i))
                .collect(),
            measured: HashMap::new(),
            classify: true,
        }
    }

    /// 只读合并圆柱，不取全量面或判凸凹。供按实际截面另行采样的查询使用。
    pub fn unclassified(engine: &'a mut E, instances: &'a [Instance]) -> Self {
        Self {
            classify: false,
            ..Self::new(engine, instances)
        }
    }

    /// 只取指定实例的直属几何体，保留定义名和顺序，圆柱已搬到该实例的世界坐标。
    pub fn at(&mut self, occurrence: &str) -> Result<Vec<BodyCylinders>, CollectError<E::Error>> {
        let at = |body: Option<&str>| Site::new(Step::Facts, Some(occurrence), body);
        let instance =
            self.by_path
                .get(occurrence)
                .copied()
                .ok_or_else(|| CollectError::Output {
                    site: at(None),
                    source: GeometryError::Invalid(format!("实例 {occurrence} 不在实例树里")),
                })?;
        if instance.bodies.is_empty() {
            return Ok(Vec::new());
        }
        let first = instance
            .first_placement
            .as_deref()
            .ok_or_else(|| CollectError::Output {
                site: at(None),
                source: GeometryError::Invalid(format!(
                    "组件 {} 的放置记录定不出首个放置",
                    instance.component_name
                )),
            })?;
        let source = self
            .by_path
            .get(first)
            .copied()
            .ok_or_else(|| CollectError::Output {
                site: at(None),
                source: GeometryError::Invalid(format!("首个放置 {first} 不在实例树里")),
            })?;
        let transform = relocation(source, instance).map_err(at(None).output())?;
        let mut bodies = Vec::with_capacity(instance.bodies.len());
        for body in &instance.bodies {
            let cylinders = match self.measured.entry(body.as_str()) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    entry.insert(body_cylinders(self.engine, first, body, self.classify)?)
                }
            };
            let cylinders = match &transform {
                Some(m) => relocate(cylinders, m).map_err(at(Some(body.as_str())).output())?,
                None => cylinders.clone(),
            };
            bodies.push(BodyCylinders {
                body: body.clone(),
                cylinders,
            });
        }
        Ok(bodies)
    }
}

/// 一个几何体在首个放置世界坐标下的合并圆柱，按需标注凸凹。
fn body_cylinders<E: Engine>(
    engine: &mut E,
    occurrence: &str,
    body: &str,
    classify: bool,
) -> Result<Vec<Cylinder>, CollectError<E::Error>> {
    let site = |step| Site::new(step, Some(occurrence), Some(body));
    let check = |step, value: &Value, field: &str| {
        if value["body"] != body || !value[field].is_array() {
            return Err(CollectError::Output {
                site: site(step),
                source: GeometryError::Invalid(format!("未返回指定几何体的 {field} 数组")),
            });
        }
        Ok(())
    };
    let value = engine
        .tool(
            "body_topology",
            json!({ "body": body, "faces": "cylinders" }),
        )
        .map_err(site(Step::Cylinders).engine())?;
    check(Step::Cylinders, &value, "cylinders")?;
    let mut cylinders = cylinders_from(value)
        .map_err(site(Step::Cylinders).output())?
        .cylinders;
    if !classify || cylinders.is_empty() {
        return Ok(cylinders);
    }

    let value = engine
        .tool("body_topology", json!({ "body": body, "faces": "all" }))
        .map_err(site(Step::Faces).engine())?;
    check(Step::Faces, &value, "faces")?;
    let faces = face_points_from(value).map_err(site(Step::Faces).output())?;
    // `face` 参数会让一次调用里所有 `on` 点都取同一个面的法向，批量时不传：各点取含它的首个面，
    // 返回的面名与采样面名对不上的样本在判凸凹时不计。
    let samples = FacePoints {
        body: body.to_owned(),
        points: cylinders
            .iter()
            .filter_map(|c| {
                faces
                    .points
                    .iter()
                    .find(|p| c.names.contains(&p.face))
                    .cloned()
            })
            .collect(),
    };
    let mut results = Vec::with_capacity(samples.points.len());
    for chunk in samples.points.chunks(CLASSIFY_BATCH) {
        let points: Vec<[f64; 3]> = chunk
            .iter()
            .map(|p| [p.point.x, p.point.y, p.point.z])
            .collect();
        let value = engine
            .command(
                "inspect.classify_points",
                json!({ "body": body, "points": points }),
            )
            .map_err(site(Step::Classify).engine())?;
        check(Step::Classify, &value, "results")?;
        let classified = classification_from(value).map_err(site(Step::Classify).output())?;
        if classified.results.len() != chunk.len() {
            return Err(CollectError::Output {
                site: site(Step::Classify),
                source: GeometryError::Invalid(format!(
                    "分类请求 {} 个点，返回 {} 个结果",
                    chunk.len(),
                    classified.results.len()
                )),
            });
        }
        results.extend(classified.results);
    }
    let found = convexities(
        &cylinders,
        &samples,
        &Classification {
            body: body.to_owned(),
            results,
        },
    )
    .map_err(site(Step::Classify).output())?;
    for (cylinder, convexity) in cylinders.iter_mut().zip(found) {
        cylinder.convexity = convexity;
    }
    Ok(cylinders)
}

/// 从首个放置搬到 `instance` 的变换 `instance.world · source.world⁻¹`；本身就是首个放置时为空。
fn relocation(source: &Instance, instance: &Instance) -> Result<Option<Xf3>, GeometryError> {
    if source.occurrence_id == instance.occurrence_id {
        return Ok(None);
    }
    let inverse = source.world.inverse().ok_or_else(|| {
        GeometryError::Invalid(format!(
            "首个放置 {} 的世界变换不可逆",
            source.occurrence_id
        ))
    })?;
    Ok(Some(instance.world.then(&inverse)))
}

/// 按刚体变换（可含镜像）搬动圆柱；沿轴区间相对原点，不随之改变。
fn relocate(cylinders: &[Cylinder], m: &Xf3) -> Result<Vec<Cylinder>, GeometryError> {
    cylinders
        .iter()
        .map(|c| {
            let axis = m
                .direction(c.axis)
                .unit()
                .ok_or_else(|| GeometryError::Invalid("搬到实例后圆柱轴向为零向量".into()))?;
            Ok(Cylinder {
                origin: m.point(c.origin),
                axis,
                ..c.clone()
            })
        })
        .collect()
}
