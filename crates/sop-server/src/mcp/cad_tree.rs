use super::*;
use sop_render::{RenderError, Renderer, canonical_occurrence_path};
use std::collections::{BTreeMap, HashSet};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct TreeArgs {
    parent: Option<String>,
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
            "parent": text("仅列出这个完整实例路径的直接子级；不填时查全树"),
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
    args.parent = args
        .parent
        .as_deref()
        .map(canonical_occurrence_path)
        .transpose()?;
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
    if let Some(path) = &parent
        && !occurrences.iter().any(|(_, o)| &o.occurrence_id == path)
    {
        return Err(RenderError::Invalid(
            "找不到父实例，请从装配树复制完整路径".into(),
        ));
    }
    let mut counts = HashMap::<&str, usize>::new();
    for (_, item) in &occurrences {
        if let Some((path, _)) = item.occurrence_id.rsplit_once('/') {
            *counts.entry(path).or_default() += 1;
        }
    }
    let query = terms(args.query.as_deref());
    let mut groups = BTreeMap::new();
    let mut items = Vec::new();
    let mut total = 0;
    for (id, o) in &occurrences {
        let path = o.occurrence_id.as_str();
        let ancestor = path.rsplit_once('/').map(|(p, _)| p);
        if (parent.is_some() && ancestor != parent.as_deref())
            || args.definition_id.is_some_and(|wanted| wanted != *id)
            || unmatched.is_some_and(|paths| !paths.contains(path))
        {
            continue;
        }
        let detail = !args.group_by_definition && total >= args.offset && items.len() < limit;
        if detail || !query.is_empty() {
            let mut row = json!({
                "occurrence": path, "parent": ancestor, "name": o.path.last(), "path": o.path,
                "component": o.component_name, "bodyCount": o.bodies.len(),
                "childCount": counts.get(path).copied().unwrap_or_default(),
            });
            if !query.is_empty() && !hit(&query, &row) {
                continue;
            }
            if detail {
                row["definitionId"] = json!(id.to_string());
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
                "childCount": counts.get(o.occurrence_id.as_str()).copied().unwrap_or_default(),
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
