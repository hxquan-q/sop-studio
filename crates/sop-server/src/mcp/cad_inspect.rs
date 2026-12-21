//! 通过 SolidCraft 原生检查读取实际放置的孔特征、孔串与间距。

use super::*;
use sop_render::{RenderError, Renderer, SceneBodies, canonical_occurrence_path};
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HolesArgs {
    occurrence: String,
}

mod completeness;
mod fasteners;
mod fit;
pub(super) use fit::pair_result;
mod joint;
mod specification;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Mode {
    #[default]
    Holes,
    Fasteners,
    Fit,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RelationsArgs {
    occurrence: String,
    #[serde(default)]
    mode: Mode,
    #[serde(default)]
    offset: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ClearanceArgs {
    #[serde(default)]
    occurrences: Vec<String>,
    #[serde(default)]
    against: Vec<String>,
    clearance: Option<f64>,
    nearest: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct InventoryQuery {
    #[serde(default)]
    pub offset: usize,
    pub bom_row: Option<u32>,
    #[serde(skip)]
    pub assembly: bool,
    #[serde(skip)]
    pub graph: bool,
    #[serde(default)]
    pub include_parts: bool,
}

pub(super) enum Query {
    Completeness(InventoryQuery),
    Holes(String),
    Relations(RelationsArgs),
    Clearance(ClearanceArgs),
}

pub(super) fn schema(name: &str) -> Value {
    if name == "cad_assembly_graph" {
        return object(
            json!({"offset":{"type":"integer","minimum":0,"description":"按 next 翻页；路线登记变化后从 0 重取"},"includeParts":{"type":"boolean","description":"同时核对非紧固件孔口贴合、同轴嵌套与中间件。翻页保持一致"}}),
            &[],
        );
    }
    if name == "cad_assembly_groups" {
        return object(
            json!({"offset":{"type":"integer","minimum":0,"description":"按 next 翻页"},"bomRow":{"type":"integer","minimum":1,"description":"只列包含此生产紧固件行的完整组，不截掉其他用料"}}),
            &[],
        );
    }
    if name == "cad_completeness" {
        return object(
            json!({"offset":{"type":"integer","minimum":0,"description":"当前列表下标，按 next 翻页"},"bomRow":{"type":"integer","minimum":1,"description":"生产 BOM 原件行号；仅列该行的可靠匹配、规格候选、争用实例及安装位置"}}),
            &[],
        );
    }
    if matches!(name, "cad_holes" | "cad_relations") {
        let mut properties = json!({"occurrence": text("从 cad_tree 或 render_targets 取得的完整实例路径（含子树）")});
        if name == "cad_relations" {
            properties["offset"] = json!({"type":"integer","minimum":0});
            properties["mode"] = json!({"type":"string","enum":["holes","fasteners","fit"],"description":"默认 holes 查对齐孔串；fasteners 查紧固件候选。fit 按相同 occurrence 和 fasteners 的绝对 offset 精查一组孔型、螺纹证据和杆件实体对交集。"});
        }
        return object(properties, &["occurrence"]);
    }
    object(
        json!({
            "occurrences": ids("要检查的实例路径；与 against 成对检查"),
            "against": ids("与 occurrences 对照的实例路径；只给 against 时检查它与装配中的其他实体"),
            "clearance": {"type": "number", "minimum": 0, "maximum": 1000000, "description": "报告间距小于此值的实体对，毫米；省略或 0 只看重叠"},
            "nearest": {"type": "integer", "minimum": 0, "maximum": 1000, "description": "每个实体再报告最近几个其他实体；须配合 occurrences，只给 against 时不用"},
        }),
        &[],
    )
}

pub(super) fn parse(name: &str, args: Value) -> Result<Query, RenderError> {
    let invalid = |e: serde_json::Error| RenderError::Invalid(e.to_string());
    match name {
        "cad_completeness" | "cad_assembly_groups" | "cad_assembly_graph" => {
            if name != "cad_assembly_graph" && args.get("includeParts").is_some() {
                return Err(RenderError::Invalid("仅全机图可指定 includeParts".into()));
            }
            if name == "cad_assembly_graph" && args.get("bomRow").is_some() {
                return Err(RenderError::Invalid("全机图不能按单行物料截取".into()));
            }
            let mut a: InventoryQuery = serde_json::from_value(args).map_err(invalid)?;
            a.graph = name == "cad_assembly_graph";
            a.assembly = a.graph || name == "cad_assembly_groups";
            if a.bom_row == Some(0) {
                return Err(RenderError::Invalid("bomRow 从 1 开始".into()));
            }
            Ok(Query::Completeness(a))
        }
        "cad_holes" => {
            let a: HolesArgs = serde_json::from_value(args).map_err(invalid)?;
            canonical_occurrence_path(&a.occurrence).map(Query::Holes)
        }
        "cad_relations" => {
            let mut a: RelationsArgs = serde_json::from_value(args).map_err(invalid)?;
            a.occurrence = canonical_occurrence_path(&a.occurrence)?;
            Ok(Query::Relations(a))
        }
        "cad_clearance" => {
            let mut a: ClearanceArgs = serde_json::from_value(args).map_err(invalid)?;
            if a.occurrences.is_empty() && a.against.is_empty() {
                return Err(RenderError::Invalid(
                    "cad_clearance 至少要给 occurrences 或 against 里的一个实例".into(),
                ));
            }
            if let Some(value) = a.clearance
                && (!value.is_finite() || !(0.0..=1_000_000.0).contains(&value))
            {
                return Err(RenderError::Invalid(
                    "clearance 须在 0 到 1000000 毫米之间".into(),
                ));
            }
            if let Some(value) = a.nearest {
                if value > 1000 {
                    return Err(RenderError::Invalid("nearest 最大 1000".into()));
                }
                if a.occurrences.is_empty() {
                    return Err(RenderError::Invalid(
                        "只给 against 时不能指定 nearest，请给出 occurrences 限制参与比较的实例"
                            .into(),
                    ));
                }
            }
            a.occurrences = canonical(a.occurrences)?;
            a.against = canonical(a.against)?;
            Ok(Query::Clearance(a))
        }
        _ => Err(RenderError::Invalid("未知的 SolidCraft 检查".into())),
    }
}

fn canonical(list: Vec<String>) -> Result<Vec<String>, RenderError> {
    let mut out = Vec::new();
    for item in list {
        let path = canonical_occurrence_path(&item)?;
        if !out.contains(&path) {
            out.push(path);
        }
    }
    Ok(out)
}

fn bodies_of<'a>(
    scene: &'a SceneBodies,
    occurrences: &[String],
    role: &str,
) -> Result<(Vec<&'a str>, Vec<Value>), RenderError> {
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    let mut scopes = Vec::new();
    for occurrence in occurrences {
        let found = scene.bodies(occurrence)?;
        for name in found {
            if seen.insert(name) {
                names.push(name.as_str());
            }
        }
        scopes.push(json!({"role": role, "occurrence": occurrence, "bodies": found}));
    }
    Ok((names, scopes))
}

#[derive(Deserialize)]
struct HoleStacks {
    stacks: Vec<Stack>,
    lone: Vec<Lone>,
    unchecked: Vec<Unchecked>,
}

#[derive(Deserialize)]
struct Lone {
    body: String,
    at: [f64; 3],
    axis: [f64; 3],
    depth_mm: f64,
    d_mm: f64,
    slot: Option<Value>,
}

#[derive(Deserialize)]
struct Stack {
    axis: [f64; 3],
    start: [f64; 3],
    end: [f64; 3],
    grip_mm: f64,
    layers: Vec<Layer>,
}

#[derive(Deserialize)]
struct Layer {
    body: String,
    d_mm: f64,
    t: [f64; 2],
    slot: Option<Value>,
}

#[derive(Deserialize)]
struct Unchecked {
    body: String,
    reason: String,
}

// chunk 至少保留一项。单条孔串超出整页预算时，不交给客户端截断成半个 JSON。
fn bounded_group(item: Value) -> Value {
    if item.to_string().len() <= PAGE_BYTES {
        return item;
    }
    json!({
        "start":item["start"],"end":item["end"],"axis":item["axis"],
        "detailOmitted":"groupTooLarge",
        "layerCount":item["layers"].as_array().map(Vec::len),
        "shaftCandidateCount":item["shaftCandidates"].as_array().map(Vec::len),
    })
}

fn relations(
    renderer: &mut Renderer,
    scene: &SceneBodies,
    args: RelationsArgs,
    step: &FsPath,
    record: Option<&IngestRecord>,
) -> Result<Value, RenderError> {
    let RelationsArgs {
        occurrence,
        mode,
        offset,
    } = args;
    let targets: HashSet<_> = scene.bodies(&occurrence)?.iter().collect();
    let result: HoleStacks = serde_json::from_value(renderer.inspect_hole_stacks()?)
        .map_err(|e| RenderError::Protocol(e.to_string()))?;
    let groups = match mode {
        Mode::Holes => None,
        Mode::Fasteners | Mode::Fit => {
            Some(fasteners::Groups::read(renderer, scene, step, record)?)
        }
    };
    let detailed = matches!(mode, Mode::Fit);
    let mut total = 0;
    let mut items = Vec::new();
    for stack in &result.stacks {
        let on_layer = stack
            .layers
            .iter()
            .any(|layer| targets.contains(&layer.body));
        let members = groups.as_ref().map(|g| g.match_stack(stack, &targets));
        if !on_layer && !members.as_ref().is_some_and(|m| m.includes_target) {
            continue;
        }
        let index = total;
        total += 1;
        if detailed && index != offset {
            continue;
        }
        let mut layers = Vec::with_capacity(stack.layers.len());
        for layer in &stack.layers {
            let path = scene.occurrence(&layer.body)?;
            let mut item = json!({
                "occurrence": path, "body": layer.body,
                "diameterMm": layer.d_mm, "t": layer.t,
            });
            if let Some(slot) = &layer.slot {
                item["slot"] = slot.clone();
            }
            if let Some(g) = &groups {
                item["identity"] = g.identity(path);
            }
            layers.push(item);
        }
        let mut item = json!({
            "axis": stack.axis, "start": stack.start, "end": stack.end,
            "gripMm": stack.grip_mm, "layers": layers,
        });
        if let (Some(m), Some(groups)) = (members, groups.as_ref()) {
            item["shaftCandidates"] = Value::Array(m.candidates);
            if detailed {
                fit::inspect(renderer, scene, &result, stack, m.contacts, &mut item)?;
                joint::measure(renderer, groups, stack, record, &mut item)?;
            }
        }
        items.push(bounded_group(item));
    }
    let mut unchecked = Vec::new();
    let mut target_count = 0;
    for entry in &result.unchecked {
        if targets.contains(&entry.body) {
            target_count += 1;
            if unchecked.len() < 8 {
                unchecked.push(json!({
                    "occurrence": scene.occurrence(&entry.body)?, "body": entry.body, "reason": entry.reason,
                }));
            }
        }
    }
    let mut page = if detailed {
        let end = offset + items.len();
        json!({"offset":offset,"total":total,"next":(end < total).then_some(end),"items":items})
    } else {
        chunk(items, offset)
    };
    if let Some(g) = &groups {
        page["targetIdentity"] = g.identity(&occurrence);
    }
    page["occurrence"] = json!(occurrence);
    page["units"] = json!("mm");
    page["coordinateFrame"] = json!("world");
    page["kind"] = if detailed {
        json!("fitInspection")
    } else if groups.is_some() {
        json!("fastenerCandidates")
    } else {
        json!("holeAlignmentCandidates")
    };
    page["unchecked"] = json!({"worldTotal":result.unchecked.len(), "targetTotal":target_count, "examples":unchecked});
    Ok(page)
}

impl Query {
    pub(super) fn fit_key(&self) -> Option<(&str, usize)> {
        match self {
            Self::Relations(RelationsArgs {
                occurrence,
                mode: Mode::Fit,
                offset,
            }) => Some((occurrence, *offset)),
            _ => None,
        }
    }

    pub(super) fn fasteners(&self) -> bool {
        matches!(
            self,
            Self::Completeness(_)
                | Self::Relations(RelationsArgs {
                    mode: Mode::Fasteners | Mode::Fit,
                    ..
                })
        )
    }

    pub(super) fn run(
        self,
        renderer: &mut Renderer,
        step: &FsPath,
        record: Option<&IngestRecord>,
    ) -> Result<Value, RenderError> {
        let scene = renderer.scene_bodies()?;
        match self {
            Self::Completeness(offset) => completeness::run(renderer, &scene, step, record, offset),
            Self::Relations(args) => relations(renderer, &scene, args, step, record),
            Self::Holes(occurrence) => {
                let bodies = scene.bodies(&occurrence)?;
                let mut results = Vec::with_capacity(bodies.len());
                for body in bodies {
                    let value = renderer.inspect_holes(body)?;
                    results.push(json!({
                        "body": body,
                        "holes": value.get("holes").cloned().unwrap_or_else(|| json!([])),
                        "groups": value.get("groups").cloned().unwrap_or_else(|| json!([])),
                        "unchecked": value.get("unchecked").cloned().unwrap_or_else(|| json!([])),
                    }));
                }
                Ok(json!({"occurrence": occurrence, "bodies": results, "units": "mm"}))
            }
            Self::Clearance(args) => {
                let (bodies, mut scopes) = bodies_of(&scene, &args.occurrences, "bodies")?;
                let (against_bodies, against_scopes) = bodies_of(&scene, &args.against, "against")?;
                scopes.extend(against_scopes);
                let mut params = serde_json::Map::new();
                if !bodies.is_empty() {
                    params.insert("bodies".into(), json!(bodies));
                }
                if !against_bodies.is_empty() {
                    params.insert("against".into(), json!(against_bodies));
                }
                if let Some(value) = args.clearance {
                    params.insert("clearance".into(), json!(value));
                }
                if let Some(value) = args.nearest {
                    params.insert("nearest".into(), json!(value));
                }
                let mut result = renderer.inspect_clearance(Value::Object(params))?;
                if let Some(object) = result.as_object_mut() {
                    object.insert("occurrences".into(), json!(scopes));
                    object.insert("units".into(), json!("mm"));
                }
                Ok(result)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_group_remains_visible_and_the_next_group_is_readable() {
        let big = bounded_group(
            json!({"layers":[{}],"shaftCandidates":[{"segments":["x".repeat(100_001)]}]}),
        );
        let page = chunk(vec![big, json!({"layers":[{}]})], 0);
        assert_eq!(page["items"][0]["detailOmitted"], "groupTooLarge");
        assert_eq!(page["items"][0]["shaftCandidateCount"], 1);
        assert_eq!(page["items"][1]["layers"], json!([{}]));
        assert!(page.to_string().len() < PAGE_BYTES);
    }

    #[test]
    fn schemas_and_arguments_are_bounded() {
        assert_eq!(schema("cad_holes")["required"], json!(["occurrence"]));
        assert_eq!(schema("cad_relations")["required"], json!(["occurrence"]));
        for invalid in [
            json!({}),
            json!({"occurrence":""}),
            json!({"occurrence":"2//4"}),
            json!({"occurrence":"2/4","offset":-1}),
            json!({"occurrence":"2/4","mode":"assign"}),
            json!({"occurrence":"2/4","extra":1}),
        ] {
            assert!(parse("cad_relations", invalid).is_err());
        }
        assert_eq!(
            schema("cad_clearance")["additionalProperties"],
            json!(false)
        );
        assert!(matches!(
            parse("cad_holes", json!({"occurrence": "2/4"})),
            Ok(Query::Holes(_))
        ));
        assert!(matches!(
            parse(
                "cad_clearance",
                json!({"occurrences": ["2/4"], "against": ["2/6"]})
            ),
            Ok(Query::Clearance(_))
        ));
        assert!(parse("cad_holes", json!({})).is_err());
        assert!(parse("cad_holes", json!({"occurrence": "2/4", "extra": 1})).is_err());
        assert!(parse("cad_clearance", json!({"occurrences": "2/4"})).is_err());
        assert!(parse("cad_clearance", json!({})).is_err());
        assert!(
            parse(
                "cad_clearance",
                json!({"occurrences": ["2/4"], "clearance": -1})
            )
            .is_err()
        );
        assert!(
            parse(
                "cad_clearance",
                json!({"occurrences": ["2/4"], "nearest": 1001})
            )
            .is_err()
        );
        assert!(parse("cad_clearance", json!({"against": ["2/4"], "nearest": 1})).is_err());
        assert!(
            parse(
                "cad_clearance",
                json!({"occurrences": ["2/4"], "nearest": 1})
            )
            .is_ok()
        );
        assert!(parse("cad_holes", json!({"occurrence": "  "})).is_err());
    }
}
