use std::time::Duration;

use super::*;
use sop_render::{RenderError, Renderer};

const MAX_OCCURRENCES: usize = 1024;
const DEFAULT_LIMIT: usize = 40;
const MAX_LIMIT: usize = 100;

pub(super) struct PlacementArgs {
    definition_id: u64,
    offset: usize,
    limit: usize,
}

pub(super) fn schema() -> Value {
    object(
        json!({
            "definitionId": {"type":"string","pattern":"^(0|[1-9][0-9]*)$","maxLength":20,
                "description":"从 cad_tree 复制有直属实体的组件定义编号"},
            "offset": {"type":"integer","minimum":0,"description":"按实例路径分页，续查时传上页的 next"},
            "limit": {"type":"integer","minimum":1,"maximum":MAX_LIMIT,"default":DEFAULT_LIMIT,
                "description":"每页最多返回的路径数；同一位姿可跨页，count 为整组实例数"},
        }),
        &["definitionId"],
    )
}

pub(super) fn parse(args: Value) -> Result<PlacementArgs, RenderError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Input {
        definition_id: String,
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
    }
    let input: Input =
        serde_json::from_value(args).map_err(|e| RenderError::Invalid(e.to_string()))?;
    let definition_id = input
        .definition_id
        .parse::<u64>()
        .ok()
        .filter(|id| id.to_string() == input.definition_id)
        .ok_or_else(|| {
            RenderError::Invalid("请从 cad_tree 复制十进制字符串 definitionId".into())
        })?;
    let limit = input.limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(RenderError::Invalid(format!("limit 应为 1 到 {MAX_LIMIT}")));
    }
    Ok(PlacementArgs {
        definition_id,
        offset: input.offset,
        limit,
    })
}

fn paths(renderer: &mut Renderer, definition_id: u64) -> Result<Vec<String>, RenderError> {
    let components = renderer.tool(
        "call_command",
        json!({"id":"component.list", "params":{}}),
        Duration::from_secs(60),
    )?;
    let bytes =
        serde_json::to_vec(&components).map_err(|e| RenderError::Protocol(e.to_string()))?;
    let occurrences = sop_ingest::read_defined_occurrences(&bytes)
        .map_err(|e| RenderError::Protocol(e.to_string()))?;
    let mut paths = Vec::new();
    for (id, occurrence) in occurrences {
        if id != definition_id {
            continue;
        }
        if occurrence.bodies.is_empty() {
            return Err(RenderError::Invalid(
                "该定义没有直属实体，请选择零件定义".into(),
            ));
        }
        paths.push(occurrence.occurrence_id);
        if paths.len() > MAX_OCCURRENCES {
            return Err(RenderError::Invalid(format!(
                "该定义超过 {MAX_OCCURRENCES} 个实例，无法一次核实全部位姿"
            )));
        }
    }
    if paths.is_empty() {
        return Err(RenderError::Invalid(
            "当前 STEP 中没有该定义的实例，请核对 cad_tree 的 definitionId".into(),
        ));
    }
    paths.sort_unstable();
    Ok(paths)
}

// 原生仿射矩阵省略固定的末行 [0, 0, 0, 1]。
type Placement = [[f64; 4]; 3];

fn placement(props: &Value, definition_id: u64) -> Result<Placement, RenderError> {
    // placed_occurrence 已核实世界坐标和完整路径，但其实体列表也包含子级。
    let bodies = props["bodies"]
        .as_array()
        .ok_or_else(|| RenderError::Protocol("实例缺少实体列表".into()))?;
    let mut direct = bodies
        .iter()
        .filter(|body| body["path"] == props["path"])
        .peekable();
    if direct.peek().is_none()
        || direct.any(|body| body["component"].as_u64() != Some(definition_id))
    {
        return Err(RenderError::Protocol("实例直属实体与组件定义不符".into()));
    }
    let matrix = Placement::deserialize(&props["placement"]["world"]["matrix"])
        .map_err(|e| RenderError::Protocol(e.to_string()))?;
    if !matrix.iter().flatten().all(|v| v.is_finite()) {
        return Err(RenderError::Protocol("实例位姿含非有限数值".into()));
    }
    Ok(matrix)
}

pub(super) fn run(renderer: &mut Renderer, args: PlacementArgs) -> Result<Value, RenderError> {
    let paths = paths(renderer, args.definition_id)?;
    let total = paths.len();
    let mut groups = HashMap::new();
    for path in paths {
        let (_, props) = renderer.placed_occurrence(&path)?;
        let matrix = placement(&props, args.definition_id)?;
        // 有限数只合并数值相等的正负零，其他元素逐位相等才归为同组。
        let key = matrix.map(|row| row.map(|v| if v == 0.0 { 0 } else { v.to_bits() }));
        let (_, occurrences) = groups.entry(key).or_insert_with(|| (matrix, Vec::new()));
        occurrences.push(path);
    }
    let mut groups: Vec<_> = groups.into_values().collect();
    groups.sort_by(|(_, a), (_, b)| b.len().cmp(&a.len()).then_with(|| a[0].cmp(&b[0])));
    Ok(page(&args, total, &groups))
}

fn page(args: &PlacementArgs, total: usize, groups: &[(Placement, Vec<String>)]) -> Value {
    // 全量核实后再切路径；即使整页仅有同组中的一条路径，仍报告整组的数量。
    let end = args.offset.saturating_add(args.limit).min(total);
    let mut start = 0;
    let mut items = Vec::new();
    for (matrix, paths) in groups {
        if start >= end {
            break;
        }
        let from = args.offset.saturating_sub(start);
        let to = (end - start).min(paths.len());
        if from < to {
            items.push(json!({
                "placement":matrix, "count":paths.len(), "suspectedDuplicate":paths.len()>1,
                "offset":from, "occurrences":&paths[from..to],
            }));
        }
        start += paths.len();
    }
    json!({
        "definitionId":args.definition_id.to_string(), "coordinateFrame":"world", "units":"mm",
        "total":total, "distinctPlacements":groups.len(),
        "duplicateGroupCount":groups.iter().filter(|(_, paths)| paths.len()>1).count(),
        "offset":args.offset, "next":(end<total).then_some(end), "items":items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: Placement = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]];

    #[test]
    fn only_the_world_matrix_identifies_a_placement() -> Result<(), RenderError> {
        let mut props = json!({
            "path":[2,5], "bodies":[{"component":3,"path":[2,5]}],
            "placement":{
                "local":{"matrix":IDENTITY},
                "world":{"matrix":[[0,0,1,60],[1,0,0,0],[0,1,0,10]]}
            }
        });
        assert_eq!(placement(&props, 3)?[0], [0., 0., 1., 60.]);
        props["placement"]["world"] = Value::Null;
        assert!(placement(&props, 3).is_err());
        Ok(())
    }

    #[test]
    fn a_large_group_keeps_its_full_count_across_path_pages() -> Result<(), RenderError> {
        let mut args = parse(json!({"definitionId":"18446744073709551615","limit":100}))?;
        let mut other = IDENTITY;
        other[0][3] = 1.;
        let paths = (1..=301).map(|id| format!("2/{id}")).collect();
        let groups = [(IDENTITY, paths), (other, vec!["2/302".into()])];
        let first = page(&args, 302, &groups);
        assert_eq!(first["next"], 100);
        assert_eq!(first["items"][0]["count"], 301);
        assert_eq!(first["items"][0]["occurrences"], json!(&groups[0].1[..100]));
        args.offset = 300;
        let last = page(&args, 302, &groups);
        assert_eq!(last["total"], 302);
        assert_eq!(last["distinctPlacements"], 2);
        assert_eq!(last["duplicateGroupCount"], 1);
        assert_eq!(last["items"][0]["count"], 301);
        assert_eq!(last["items"][0]["occurrences"], json!(["2/301"]));
        assert_eq!(last["items"][1]["occurrences"], json!(["2/302"]));
        assert_eq!(last["next"], Value::Null);
        Ok(())
    }
}
