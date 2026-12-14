use super::*;
use sop_render::{RenderError, Renderer, canonical_occurrence_path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TreeArgs {
    parent: Option<String>,
    query: Option<String>,
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
}

pub(super) fn schema() -> Value {
    object(
        json!({
            "parent": text("仅列出这个完整实例路径的直接子级；不填时查全树"),
            "query": text("空格分隔的路径、实例名或组件关键词"),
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

pub(super) fn run(renderer: &mut Renderer, args: TreeArgs) -> Result<Value, RenderError> {
    let limit = args.limit.unwrap_or(40);
    let parent = args.parent;
    let components = renderer.tool(
        "call_command",
        json!({"id":"component.list", "params":{}}),
        std::time::Duration::from_secs(60),
    )?;
    let bytes =
        serde_json::to_vec(&components).map_err(|e| RenderError::Protocol(e.to_string()))?;
    let occurrences =
        sop_ingest::read_occurrences(&bytes).map_err(|e| RenderError::Protocol(e.to_string()))?;
    if let Some(path) = &parent
        && !occurrences.iter().any(|o| &o.occurrence_id == path)
    {
        return Err(RenderError::Invalid(
            "找不到父实例，请从装配树复制完整路径".into(),
        ));
    }
    let mut counts = HashMap::<&str, usize>::new();
    for item in &occurrences {
        if let Some((path, _)) = item.occurrence_id.rsplit_once('/') {
            *counts.entry(path).or_default() += 1;
        }
    }
    let query = terms(args.query.as_deref());
    let mut items = Vec::new();
    let mut total = 0;
    for o in &occurrences {
        let path = o.occurrence_id.as_str();
        let ancestor = path.rsplit_once('/').map(|(p, _)| p);
        if parent.is_some() && ancestor != parent.as_deref() {
            continue;
        }
        let row = json!({
            "occurrence": path, "parent": ancestor, "name": o.path.last(), "path": o.path,
            "component": o.component_name, "bodyCount": o.bodies.len(),
            "childCount": counts.get(path).copied().unwrap_or_default(),
        });
        if !query.is_empty() && !hit(&query, &row) {
            continue;
        }
        if total >= args.offset && items.len() < limit {
            items.push(row);
        }
        total += 1;
    }
    let end = args.offset + items.len();
    Ok(json!({"total":total,"offset":args.offset,"next":(end<total).then_some(end),"items":items}))
}
