//! 读取 `component.list`：按 `children` 的完整放置逐级展开实例，并累积世界变换。

use std::collections::{HashMap, HashSet};

use serde::Deserialize;

use crate::GeometryError;
use crate::first_result;
use crate::math::Xf3;

/// 一个沿装配树实际发生的实例，带从根装配累积到本实例的世界变换。
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    /// 由 SolidCraft 实例 ID 组成的完整路径（以 / 分隔）。
    pub occurrence_id: String,
    /// 供工程师识别的各级装配实例名。
    pub path: Vec<String>,
    pub component_name: String,
    /// 世界变换：把该实例的局部坐标映到根装配坐标。
    pub world: Xf3,
}

#[derive(Deserialize)]
struct Tree {
    components: Vec<Component>,
}

#[derive(Deserialize)]
struct Component {
    id: u64,
    name: String,
    parent: Option<u64>,
    /// 组件内部直接放置的子项，完整放置信息。
    #[serde(default)]
    children: Vec<Placement>,
}

/// `children` 的一项。`occurrences` 是同一批放置按被放置组件的归组，不是子项，不参与展开。
#[derive(Deserialize)]
struct Placement {
    id: u64,
    component: u64,
    #[serde(default)]
    name: Option<String>,
    transform: [[f64; 4]; 4],
}

/// 读取实例树。支持 `component.list` 本身，以及 CLI `run --results` 以它为首项的数组。
pub fn read_instances(json: &[u8]) -> Result<Vec<Instance>, GeometryError> {
    let tree: Tree = serde_json::from_value(first_result(json, "component.list")?)?;

    let mut definitions: HashMap<u64, &Component> = HashMap::new();
    for component in &tree.components {
        if definitions.insert(component.id, component).is_some() {
            return Err(GeometryError::Invalid(
                "SolidCraft 实例清单有重复的组件定义编号".into(),
            ));
        }
    }

    // 根：没有 parent，且没有出现在任何组件的 `children` 里。
    let placed: HashSet<u64> = tree
        .components
        .iter()
        .flat_map(|component| component.children.iter().map(|child| child.component))
        .collect();
    let mut pending = Vec::new();
    for root in tree
        .components
        .iter()
        .rev()
        .filter(|c| c.parent.is_none() && !placed.contains(&c.id))
    {
        for child in root.children.iter().rev() {
            pending.push(Pending {
                placement: child,
                parent_world: Xf3::IDENTITY,
                parent_ids: String::new(),
                parent_names: Vec::new(),
                ancestors: vec![root.id],
            });
        }
    }
    if pending.is_empty() {
        return Err(GeometryError::Invalid(
            "SolidCraft 实例清单没有可展开的根装配实例".into(),
        ));
    }

    let mut instances = Vec::new();
    let mut seen = HashSet::new();
    while let Some(Pending {
        placement,
        parent_world,
        parent_ids,
        mut parent_names,
        mut ancestors,
    }) = pending.pop()
    {
        let definition = definitions.get(&placement.component).ok_or_else(|| {
            GeometryError::Invalid(format!(
                "SolidCraft 实例 {} 引用不存在的组件 {}",
                placement.id, placement.component
            ))
        })?;
        if ancestors.contains(&definition.id) {
            return Err(GeometryError::Invalid(format!(
                "SolidCraft 实例 {} 的装配路径出现循环",
                placement.id
            )));
        }

        let occurrence_id = if parent_ids.is_empty() {
            placement.id.to_string()
        } else {
            format!("{parent_ids}/{}", placement.id)
        };
        if !seen.insert(occurrence_id.clone()) {
            return Err(GeometryError::Invalid(format!(
                "SolidCraft 实例路径重复：{occurrence_id}"
            )));
        }

        let world = parent_world.then(&Xf3(placement.transform));
        parent_names.push(
            placement
                .name
                .clone()
                .unwrap_or_else(|| definition.name.clone()),
        );
        ancestors.push(definition.id);
        for child in definition.children.iter().rev() {
            pending.push(Pending {
                placement: child,
                parent_world: world,
                parent_ids: occurrence_id.clone(),
                parent_names: parent_names.clone(),
                ancestors: ancestors.clone(),
            });
        }

        instances.push(Instance {
            occurrence_id,
            path: parent_names,
            component_name: definition.name.clone(),
            world,
        });
    }
    Ok(instances)
}

struct Pending<'a> {
    placement: &'a Placement,
    parent_world: Xf3,
    parent_ids: String,
    parent_names: Vec<String>,
    ancestors: Vec<u64>,
}
