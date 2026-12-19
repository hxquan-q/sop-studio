//! 读取 `component.list` 的定义与装配边，按实际实例路径展开重复子装配。

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::IngestError;

/// 一个沿装配树实际发生的实例；几何体只用于显示与查找，不是用量。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Occurrence {
    /// 由 SolidCraft 实例 ID 组成的完整路径（以 / 分隔）。
    pub occurrence_id: String,
    /// 供工程师识别的各级装配实例名。
    pub path: Vec<String>,
    pub component_name: String,
    /// 该定义的直属几何体，不把所有后代几何体记为本层用量。
    pub bodies: Vec<String>,
    /// 该实例及全部后代的几何体总数；旧归档缺此字段时为 0。
    #[serde(default)]
    pub subtree_body_count: usize,
}

impl Occurrence {
    /// 兼容旧归档的有效实体数：有子树统计时取子树数，否则回退到直属实体数。
    pub fn effective_body_count(&self) -> usize {
        self.subtree_body_count.max(self.bodies.len())
    }

    /// 自身没有直属实体但后代有实体的子装配容器节点。
    pub fn is_assembly(&self) -> bool {
        self.bodies.is_empty() && self.subtree_body_count > 0
    }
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
    bodies: Vec<String>,
    children: Vec<Placement>,
}

#[derive(Deserialize)]
struct Placement {
    id: u64,
    component: u64,
    name: String,
}

struct Pending<'a> {
    placement: &'a Placement,
    parent_ids: String,
    parent_names: Vec<String>,
    ancestors: Vec<u64>,
}

/// 支持 `component.list` 本身，以及 CLI `run --results` 以它为首项的数组。
pub fn read_occurrences(json: &[u8]) -> Result<Vec<Occurrence>, IngestError> {
    Ok(read_defined_occurrences(json)?
        .into_iter()
        .map(|(_, occurrence)| occurrence)
        .collect())
}

/// 按装配树顺序返回组件定义 ID 与每条完整实例路径，重复放置共享同一 ID。
pub fn read_defined_occurrences(json: &[u8]) -> Result<Vec<(u64, Occurrence)>, IngestError> {
    let value: serde_json::Value = serde_json::from_slice(json)?;
    let tree: Tree = match value {
        serde_json::Value::Array(results) => {
            serde_json::from_value(results.into_iter().next().ok_or_else(|| {
                IngestError::Invalid("SolidCraft 输出中缺少 component.list 结果".into())
            })?)?
        }
        value => serde_json::from_value(value)?,
    };
    let definitions: HashMap<_, _> = tree.components.iter().map(|c| (c.id, c)).collect();
    if definitions.len() != tree.components.len() {
        return Err(IngestError::Invalid(
            "SolidCraft 实例清单有重复的组件定义编号".into(),
        ));
    }
    let placed: HashSet<_> = tree
        .components
        .iter()
        .flat_map(|c| c.children.iter().map(|child| child.component))
        .collect();
    let mut pending: Vec<_> = tree
        .components
        .iter()
        .rev()
        .filter(|c| c.parent.is_none() && !placed.contains(&c.id))
        .flat_map(|root| {
            root.children.iter().rev().map(|placement| Pending {
                placement,
                parent_ids: String::new(),
                parent_names: Vec::new(),
                ancestors: vec![root.id],
            })
        })
        .collect();
    if pending.is_empty() {
        return Err(IngestError::Invalid(
            "SolidCraft 实例清单没有可展开的根装配实例".into(),
        ));
    }
    let mut occurrences = Vec::new();
    let mut seen = HashSet::new();
    while let Some(Pending {
        placement,
        parent_ids,
        mut parent_names,
        mut ancestors,
    }) = pending.pop()
    {
        let definition = definitions.get(&placement.component).ok_or_else(|| {
            IngestError::Invalid(format!(
                "SolidCraft 实例 {} 引用不存在的组件 {}",
                placement.id, placement.component
            ))
        })?;
        if ancestors.contains(&definition.id) {
            return Err(IngestError::Invalid(format!(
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
            return Err(IngestError::Invalid(format!(
                "SolidCraft 实例路径重复：{occurrence_id}"
            )));
        }
        parent_names.push(placement.name.clone());
        ancestors.push(definition.id);
        for child in definition.children.iter().rev() {
            pending.push(Pending {
                placement: child,
                parent_ids: occurrence_id.clone(),
                parent_names: parent_names.clone(),
                ancestors: ancestors.clone(),
            });
        }
        occurrences.push((
            definition.id,
            Occurrence {
                occurrence_id,
                path: parent_names,
                component_name: definition.name.clone(),
                bodies: definition.bodies.clone(),
                subtree_body_count: 0,
            },
        ));
    }
    // 列表顺序保证父实例先于子实例；逆序向直接父级累加后代实体数。
    let mut subtree_counts = HashMap::<String, usize>::with_capacity(occurrences.len());
    for (_, item) in occurrences.iter_mut().rev() {
        let total = item.bodies.len()
            + subtree_counts
                .get(&item.occurrence_id)
                .copied()
                .unwrap_or(0);
        item.subtree_body_count = total;
        if let Some((parent, _)) = item.occurrence_id.rsplit_once('/') {
            *subtree_counts.entry(parent.to_owned()).or_default() += total;
        }
    }
    Ok(occurrences)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtree_body_count_accumulates_nested_assemblies_and_keeps_empty_zero() {
        let json = br#"{
            "components": [
                {"id": 1, "name": "Root", "parent": null, "bodies": [], "children": [
                    {"id": 10, "component": 2, "name": "SubAsm:1"},
                    {"id": 20, "component": 5, "name": "EmptyAsm:1"}
                ]},
                {"id": 2, "name": "SubAsm", "parent": 1, "bodies": [], "children": [
                    {"id": 11, "component": 3, "name": "Bracket:1"},
                    {"id": 12, "component": 4, "name": "Screw:1"}
                ]},
                {"id": 3, "name": "Bracket", "parent": 2, "bodies": ["B1"], "children": []},
                {"id": 4, "name": "Screw", "parent": 2, "bodies": ["S1", "S2"], "children": []},
                {"id": 5, "name": "EmptyAsm", "parent": 1, "bodies": [], "children": []}
            ]
        }"#;
        let list = read_occurrences(json).expect("occurrences");
        let by_id: HashMap<&str, &Occurrence> = list
            .iter()
            .map(|o| (o.occurrence_id.as_str(), o))
            .collect();
        assert!(by_id["10"].is_assembly());
        assert_eq!(by_id["10"].bodies.len(), 0);
        assert_eq!(by_id["10"].subtree_body_count, 3);
        assert_eq!(by_id["10"].effective_body_count(), 3);
        assert!(!by_id["10/11"].is_assembly());
        assert_eq!(by_id["10/11"].subtree_body_count, 1);
        assert_eq!(by_id["10/12"].subtree_body_count, 2);
        assert!(!by_id["20"].is_assembly());
        assert_eq!(by_id["20"].effective_body_count(), 0);
    }
}
