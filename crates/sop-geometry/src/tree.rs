//! 读取 `component.list`：按实际实例路径展开重复子装配，并累积世界变换。

use std::collections::{HashMap, HashSet};

use serde::Deserialize;

use crate::GeometryError;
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
    #[serde(default)]
    occurrences: Vec<PlacementEntry>,
    #[serde(default)]
    children: Vec<ChildEntry>,
}

/// `occurrences` 的条目：完整放置信息，或只带编号的简写。
#[derive(Deserialize)]
#[serde(untagged)]
enum PlacementEntry {
    Full(Placement),
    Compact(CompactPlacement),
}

/// 简写条目没有变换，由同编号的完整条目补全。
#[derive(Deserialize)]
struct CompactPlacement {
    id: u64,
    #[serde(default)]
    component: Option<u64>,
}

/// `children` 的条目：完整放置信息，或指向同组件 `occurrences` 的编号。
#[derive(Deserialize)]
#[serde(untagged)]
enum ChildEntry {
    Full(Placement),
    Id(u64),
}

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
    let value: serde_json::Value = serde_json::from_slice(json)?;
    let tree: Tree = match value {
        serde_json::Value::Array(results) => {
            let first = results.into_iter().next().ok_or_else(|| {
                GeometryError::Invalid("SolidCraft 输出中缺少 component.list 结果".into())
            })?;
            serde_json::from_value(first)?
        }
        value => serde_json::from_value(value)?,
    };

    let mut definitions: HashMap<u64, &Component> = HashMap::new();
    for component in &tree.components {
        if definitions.insert(component.id, component).is_some() {
            return Err(GeometryError::Invalid(
                "SolidCraft 实例清单有重复的组件定义编号".into(),
            ));
        }
    }

    // 放置边按实例编号索引。完整条目优先；简写与 `children` 里的编号由同编号的完整条目补全。
    let mut placements: HashMap<u64, &Placement> = HashMap::new();
    let mut edge_ids: Vec<u64> = Vec::new();
    let mut placed_components = HashSet::new();
    for component in &tree.components {
        for entry in &component.occurrences {
            match entry {
                PlacementEntry::Full(p) => {
                    placements.entry(p.id).or_insert(p);
                    edge_ids.push(p.id);
                    placed_components.insert(p.component);
                }
                PlacementEntry::Compact(c) => {
                    edge_ids.push(c.id);
                    if let Some(component) = c.component {
                        placed_components.insert(component);
                    }
                }
            }
        }
        for entry in &component.children {
            match entry {
                ChildEntry::Full(p) => {
                    placements.entry(p.id).or_insert(p);
                    edge_ids.push(p.id);
                    placed_components.insert(p.component);
                }
                ChildEntry::Id(id) => edge_ids.push(*id),
            }
        }
    }
    for id in &edge_ids {
        if let Some(placement) = placements.get(id) {
            placed_components.insert(placement.component);
        }
    }

    // 根：没有 parent，且没有被任何组件当作子组件放置。
    let mut pending = Vec::new();
    for root in tree
        .components
        .iter()
        .rev()
        .filter(|c| c.parent.is_none() && !placed_components.contains(&c.id))
    {
        for id in node_edges(root) {
            pending.push(Pending {
                placement_id: id,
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
        placement_id,
        parent_world,
        parent_ids,
        mut parent_names,
        mut ancestors,
    }) = pending.pop()
    {
        let placement = placements.get(&placement_id).copied().ok_or_else(|| {
            GeometryError::Invalid(format!("SolidCraft 实例 {placement_id} 缺少变换数据"))
        })?;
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
        for id in node_edges(definition) {
            pending.push(Pending {
                placement_id: id,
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

/// 一个组件节点下所有放置边的实例编号，按出现顺序去重：`occurrences` 与 `children`
/// 可能以不同详细程度列出同一批子项。
fn node_edges(component: &Component) -> Vec<u64> {
    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    let candidates = component
        .occurrences
        .iter()
        .map(|entry| match entry {
            PlacementEntry::Full(p) => p.id,
            PlacementEntry::Compact(c) => c.id,
        })
        .chain(component.children.iter().map(|entry| match entry {
            ChildEntry::Full(p) => p.id,
            ChildEntry::Id(id) => *id,
        }));
    for id in candidates {
        if seen.insert(id) {
            ids.push(id);
        }
    }
    ids
}

struct Pending {
    placement_id: u64,
    parent_world: Xf3,
    parent_ids: String,
    parent_names: Vec<String>,
    ancestors: Vec<u64>,
}
