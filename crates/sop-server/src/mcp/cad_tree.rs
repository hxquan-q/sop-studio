use super::*;
use sop_render::{RenderError, Renderer, canonical_occurrence_path};
use std::collections::{BTreeMap, HashSet};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct TreeArgs {
    parent: Option<String>,
    subtree: Option<String>,
    #[serde(default)]
    bodies_only: bool,
    query: Option<String>,
    #[serde(default)]
    group_by_definition: bool,
    #[serde(default, deserialize_with = "definition_id")]
    definition_id: Option<u64>,
    #[serde(default)]
    unmatched_only: bool,
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
}

impl TreeArgs {
    pub(super) fn unmatched_only(&self) -> bool {
        self.unmatched_only
    }
}

fn definition_id<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let text = String::deserialize(d)?;
    let invalid = || serde::de::Error::custom("definitionId 应为十进制无符号整数串");
    text.parse::<u64>()
        .ok()
        .filter(|id| id.to_string() == text)
        .map(Some)
        .ok_or_else(invalid)
}

pub(super) fn schema() -> Value {
    object(
        json!({
            "parent": text("仅列出这个完整实例路径的直接子级；与 subtree 互斥，两者都不填时查全树"),
            "subtree": text("按完整实例路径列出自身和所有后代，与 parent 互斥。明细 depth 从顶层实例 1 起；subtreeBodyCount、subtreeOccurrenceCount 分别统计该实例及全部后代的实体数、实例数，不受筛选和分页影响"),
            "bodiesOnly": {"type":"boolean","default":false,"description":"仅列出自身有直属实体的实例（bodyCount > 0），不计后代实体"},
            "query": text("空格分隔的路径、实例名或组件关键词"),
            "groupByDefinition": {"type":"boolean","default":false,"description":"过滤后按组件定义分页汇总，返回 definitionId、实例数和示例路径"},
            "definitionId": {"type":"string","pattern":"^(0|[1-9][0-9]*)$","maxLength":20,"description":"仅查此组件定义；不分组时分页列出具体实例路径"},
            "unmatchedOnly": {"type":"boolean","default":false,"description":"仅查当前归档中未匹配 BOM 的实例路径"},
            "offset": {"type":"integer","minimum":0},
            "limit": {"type":"integer","minimum":1,"maximum":100,"default":40},
        }),
        &[],
    )
}

pub(super) fn parse(args: Value) -> Result<TreeArgs, RenderError> {
    let mut args: TreeArgs =
        serde_json::from_value(args).map_err(|e| RenderError::Invalid(e.to_string()))?;
    if !(1..=100).contains(&args.limit.unwrap_or(40)) {
        return Err(RenderError::Invalid("limit 应为 1 到 100".into()));
    }
    if args.parent.is_some() && args.subtree.is_some() {
        return Err(RenderError::Invalid(
            "parent 与 subtree 不能同时指定".into(),
        ));
    }
    for path in [&mut args.parent, &mut args.subtree].into_iter().flatten() {
        *path = canonical_occurrence_path(path)?;
    }
    Ok(args)
}

pub(super) fn run(
    renderer: &mut Renderer,
    args: TreeArgs,
    unmatched: Option<&HashSet<String>>,
) -> Result<Value, RenderError> {
    let components = renderer.tool(
        "call_command",
        json!({"id":"component.list", "params":{}}),
        std::time::Duration::from_secs(60),
    )?;
    page(&components, args, unmatched)
}

fn in_subtree(path: &str, root: &str) -> bool {
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[derive(Default)]
struct Counts {
    children: usize,
    subtree_bodies: usize,
    subtree_occurrences: usize,
}

fn page(
    components: &Value,
    args: TreeArgs,
    unmatched: Option<&HashSet<String>>,
) -> Result<Value, RenderError> {
    let limit = args.limit.unwrap_or(40);
    let parent = args.parent;
    let bytes = serde_json::to_vec(components).map_err(|e| RenderError::Protocol(e.to_string()))?;
    let occurrences = sop_ingest::read_defined_occurrences(&bytes)
        .map_err(|e| RenderError::Protocol(e.to_string()))?;
    // sop_ingest 先列父实例再列子实例；逆序按完整路径向直接父级累加一次。
    let mut counts = HashMap::<&str, Counts>::with_capacity(occurrences.len());
    for (_, item) in occurrences.iter().rev() {
        let path = item.occurrence_id.as_str();
        let here = counts.entry(path).or_default();
        here.subtree_bodies += item.bodies.len();
        here.subtree_occurrences += 1;
        if let Some((ancestor, _)) = path.rsplit_once('/') {
            let (bodies, instances) = (here.subtree_bodies, here.subtree_occurrences);
            let above = counts.entry(ancestor).or_default();
            above.children += 1;
            above.subtree_bodies += bodies;
            above.subtree_occurrences += instances;
        }
    }
    if let Some(path) = parent.as_deref().or(args.subtree.as_deref())
        && !counts.contains_key(path)
    {
        return Err(RenderError::Invalid(
            "找不到装配实例，请从装配树复制完整路径".into(),
        ));
    }
    let query = terms(args.query.as_deref());
    let mut groups = BTreeMap::new();
    let mut items = Vec::new();
    let mut total = 0;
    for (id, o) in &occurrences {
        let path = o.occurrence_id.as_str();
        let ancestor = path.rsplit_once('/').map(|(p, _)| p);
        if (parent.is_some() && ancestor != parent.as_deref())
            || args
                .subtree
                .as_deref()
                .is_some_and(|root| !in_subtree(path, root))
            || (args.bodies_only && o.bodies.is_empty())
            || args.definition_id.is_some_and(|wanted| wanted != *id)
            || unmatched.is_some_and(|paths| !paths.contains(path))
        {
            continue;
        }
        let detail = !args.group_by_definition && total >= args.offset && items.len() < limit;
        if detail || !query.is_empty() {
            let count = &counts[path];
            let mut row = json!({
                "occurrence": path, "parent": ancestor, "name": o.path.last(), "path": o.path,
                "component": o.component_name, "bodyCount": o.bodies.len(),
                "childCount": count.children,
            });
            if !query.is_empty() && !hit(&query, &row) {
                continue;
            }
            if detail {
                row["definitionId"] = json!(id.to_string());
                row["depth"] = json!(o.path.len());
                row["subtreeBodyCount"] = json!(count.subtree_bodies);
                row["subtreeOccurrenceCount"] = json!(count.subtree_occurrences);
                items.push(row);
            }
        }
        if args.group_by_definition {
            groups.entry(*id).or_insert((o, 0usize)).1 += 1;
        } else {
            total += 1;
        }
    }
    if args.group_by_definition {
        total = groups.len();
        for (id, (o, count)) in groups.into_iter().skip(args.offset).take(limit) {
            items.push(json!({
                "definitionId": id.to_string(), "component": o.component_name,
                "occurrenceCount": count, "sampleOccurrence": o.occurrence_id,
                "bodyCount": o.bodies.len(),
                "childCount": counts[o.occurrence_id.as_str()].children,
            }));
        }
    }
    let end = args.offset + items.len();
    Ok(json!({"total":total,"offset":args.offset,"next":(end<total).then_some(end),"items":items}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> Value {
        json!({"components":[
            {"id":0,"name":"Root","bodies":[],"children":[
                {"id":2,"component":80,"name":"Group:1"},
                {"id":3,"component":80,"name":"Group:2"},
                {"id":4,"component":81,"name":"Group:3"}
            ]},
            {"id":80,"name":"Group","bodies":[],"children":[
                {"id":6,"component":89,"name":"Ring:1"}
            ]},
            {"id":81,"name":"Group","bodies":[],"children":[
                {"id":6,"component":u64::MAX,"name":"Ring:1"}
            ]},
            {"id":89,"name":"Ring","bodies":["solid"],"children":[]},
            {"id":u64::MAX,"name":"Ring","bodies":["solid"],"children":[]}
        ]})
    }

    fn nested_tree() -> Value {
        json!({"components":[
            {"id":0,"name":"Root","bodies":[],"children":[
                {"id":2,"component":1,"name":"Frame"}
            ]},
            {"id":1,"name":"Frame","bodies":["base"],"children":[
                {"id":6,"component":2,"name":"Group:1"},
                {"id":60,"component":2,"name":"Group:2"},
                {"id":9,"component":3,"name":"Empty"}
            ]},
            {"id":2,"name":"Group","bodies":[],"children":[
                {"id":7,"component":4,"name":"Insert"}
            ]},
            {"id":3,"name":"Empty","bodies":[],"children":[]},
            {"id":4,"name":"Insert","bodies":["inner","outer"],"children":[]}
        ]})
    }

    #[test]
    fn subtree_matches_whole_segments_and_keeps_absolute_depth() -> Result<(), RenderError> {
        let tree = nested_tree();
        let result = page(&tree, parse(json!({"subtree":"02 / 6"}))?, None)?;
        assert_eq!(result["total"], 2);
        let group = &result["items"][0];
        assert_eq!(group["occurrence"], "2/6");
        assert_eq!(group["parent"], "2");
        assert_eq!(group["depth"], 2);
        assert_eq!(group["bodyCount"], 0);
        assert_eq!(group["subtreeBodyCount"], 2);
        assert_eq!(group["subtreeOccurrenceCount"], 2);
        let leaf = &result["items"][1];
        assert_eq!(leaf["occurrence"], "2/6/7");
        assert_eq!(leaf["depth"], 3);
        assert_eq!(leaf["subtreeBodyCount"], 2);
        assert_eq!(leaf["subtreeOccurrenceCount"], 1);
        Ok(())
    }

    #[test]
    fn subtree_counts_include_self_and_repeated_placements() -> Result<(), RenderError> {
        let tree = nested_tree();
        let args = parse(json!({"subtree":"2","bodiesOnly":true,"limit":1}))?;
        let result = page(&tree, args, None)?;
        assert_eq!(result["total"], 3);
        assert_eq!(result["next"], 1);
        let frame = &result["items"][0];
        assert_eq!(frame["occurrence"], "2");
        assert_eq!(frame["depth"], 1);
        assert_eq!(frame["childCount"], 3);
        assert_eq!(frame["bodyCount"], 1);
        assert_eq!(frame["subtreeBodyCount"], 5);
        assert_eq!(frame["subtreeOccurrenceCount"], 6);

        let args = parse(json!({"subtree":"2/9"}))?;
        let empty = page(&tree, args, None)?;
        assert_eq!(empty["items"][0]["subtreeOccurrenceCount"], 1);
        assert_eq!(empty["items"][0]["subtreeBodyCount"], 0);
        let args = parse(json!({"subtree":"2/9","bodiesOnly":true}))?;
        assert_eq!(page(&tree, args, None)?["total"], 0);
        Ok(())
    }

    #[test]
    fn bodies_only_filters_before_grouping_and_expanding_paths() -> Result<(), RenderError> {
        let tree = nested_tree();
        let args = parse(json!({"subtree":"2/60","bodiesOnly":true,"groupByDefinition":true}))?;
        let result = page(&tree, args, None)?;
        assert_eq!(result["total"], 1);
        let group = &result["items"][0];
        assert_eq!(group["occurrenceCount"], 1);
        assert_eq!(group["sampleOccurrence"], "2/60/7");
        let args = parse(json!({"subtree":"2/60","definitionId":group["definitionId"]}))?;
        let details = page(&tree, args, None)?;
        assert_eq!(details["total"], 1);
        assert_eq!(details["items"][0]["occurrence"], "2/60/7");
        Ok(())
    }

    #[test]
    fn subtree_rejects_parent_and_invalid_or_missing_paths() -> Result<(), RenderError> {
        assert!(parse(json!({"parent":"2","subtree":"2/6"})).is_err());
        for path in ["", "2//6", "2/Group"] {
            assert!(parse(json!({"subtree":path})).is_err());
        }
        let args = parse(json!({"subtree":"2/7","bodiesOnly":true}))?;
        assert!(matches!(
            page(&nested_tree(), args, None),
            Err(RenderError::Invalid(_))
        ));
        Ok(())
    }

    #[test]
    fn same_name_and_leaf_id_do_not_merge_definitions() -> Result<(), RenderError> {
        let tree = tree();
        let mut args = json!({"query":"ring", "groupByDefinition":true, "limit":1});
        let first = page(&tree, parse(args.clone())?, None)?;
        assert_eq!(first["total"], 2);
        assert_eq!(first["next"], 1);
        let group = &first["items"][0];
        assert_eq!(group["definitionId"], "89");
        assert_eq!(group["occurrenceCount"], 2);
        assert_eq!(group["sampleOccurrence"], "2/6");
        args["offset"] = first["next"].clone();
        let second = page(&tree, parse(args)?, None)?;
        assert_eq!(second["items"][0]["definitionId"], u64::MAX.to_string());
        assert_eq!(second["items"][0]["occurrenceCount"], 1);
        assert!(second["next"].is_null());

        let mut args = json!({"definitionId":group["definitionId"], "limit":1});
        let first = page(&tree, parse(args.clone())?, None)?;
        assert_eq!(first["total"], 2);
        assert_eq!(first["items"][0]["occurrence"], "2/6");
        args["offset"] = first["next"].clone();
        let second = page(&tree, parse(args)?, None)?;
        assert_eq!(second["items"][0]["occurrence"], "3/6");
        assert_eq!(second["items"][0]["definitionId"], "89");
        assert!(second["next"].is_null());
        Ok(())
    }

    #[test]
    fn unmatched_filter_uses_full_paths_before_grouping() -> Result<(), RenderError> {
        let tree = tree();
        let paths = HashSet::from(["3/6".to_owned()]);
        let args = parse(json!({"unmatchedOnly":true, "groupByDefinition":true}))?;
        assert!(args.unmatched_only());
        let groups = page(&tree, args, Some(&paths))?;
        assert_eq!(groups["total"], 1);
        assert_eq!(groups["items"][0]["occurrenceCount"], 1);
        assert_eq!(groups["items"][0]["sampleOccurrence"], "3/6");
        let args = parse(json!({"unmatchedOnly":true,"definitionId":"89","parent":"2"}))?;
        assert_eq!(page(&tree, args, Some(&paths))?["total"], 0);
        let args = parse(json!({"unmatchedOnly":true,"definitionId":"89","parent":"3"}))?;
        let result = page(&tree, args, Some(&paths))?;
        assert_eq!(result["items"][0]["occurrence"], "3/6");
        Ok(())
    }

    #[test]
    fn definition_id_requires_a_decimal_string_before_opening_step() {
        for id in [
            json!(89),
            json!(""),
            json!("+89"),
            json!("2/6"),
            json!("18446744073709551616"),
        ] {
            assert!(parse(json!({"definitionId":id})).is_err());
        }
        assert!(parse(json!({"definitionId":u64::MAX.to_string()})).is_ok());
    }
}
