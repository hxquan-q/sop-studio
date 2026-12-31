//! 场景实体几何查询：`cad_topology` 与 `cad_measure`。
//!
//! 组件定义名可能由多个实例共用，面、边的选择器只接受场景实体全名：照抄 `cad_pick` 返回的
//! `hit.body`，不按组件名或实例路径自己拼接。`cad_topology` 也可只给实例路径，由 Studio 对准
//! 该实例取得场景实体名。
//!
use std::time::Duration;

use sop_render::{RenderError, Renderer};

use super::*;

const TIMEOUT: Duration = Duration::from_secs(60);
/// 一次返回的面或边条数。
const PAGE: usize = 32;

/// `cad_topology` 的分页种类。
#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Faces,
    Edges,
    Cylinders,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TopologyArgs {
    body: Option<String>,
    occurrence: Option<String>,
    kind: Kind,
    #[serde(default)]
    offset: usize,
}

/// 查哪个实体：照抄的场景实体全名，或由 Studio 对准实例取得。
enum Target {
    Body(String),
    Occurrence(String),
}

pub(super) struct Topology {
    target: Target,
    kind: Kind,
    offset: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Measurement {
    items: Vec<Selection>,
}

/// 一个面或边选择器：场景实体全名、种类和在 `cad_topology` 里的序号。
#[derive(Deserialize, serde::Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct Selection {
    body: String,
    #[serde(rename = "type")]
    kind: Entity,
    index: u32,
}

#[derive(Deserialize, serde::Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Entity {
    Face,
    Edge,
}

/// 已校验的几何查询。参数解析与调用引擎分开，校验失败时不碰会话。
pub(super) enum Query {
    Measure(Measurement),
    Topology(Topology),
}

pub(super) fn schema(name: &str) -> Value {
    let body = text("照抄 cad_pick 返回的 hit.body 场景实体全名，不能代入组件名或路径");
    if name == "cad_topology" {
        return object(
            json!({
                "body":body,
                "occurrence":text("不给 body 时填完整实例路径，由 Studio 对准该实例取得场景实体"),
                "kind":{"type":"string","enum":["faces","edges","cylinders"]},
                "offset":{"type":"integer","minimum":0},
            }),
            &["kind"],
        );
    }
    let item = object(
        json!({
            "body":body, "type":{"type":"string","enum":["face","edge"]},
            "index":{"type":"integer","minimum":0,"description":"同一 STEP、同一场景实体在 cad_topology 中的面或边 index"}
        }),
        &["body", "type", "index"],
    );
    object(
        json!({"items":{"type":"array","items":item,"minItems":1,"maxItems":2}}),
        &["items"],
    )
}

/// 只接受已知工具和对应参数；未知字段由 `deny_unknown_fields` 挡下。
pub(super) fn parse(name: &str, args: Value) -> Result<Query, RenderError> {
    match name {
        "cad_measure" => parse_measure(args).map(Query::Measure),
        "cad_topology" => parse_topology(args).map(Query::Topology),
        other => Err(RenderError::Invalid(format!("没有几何查询工具 {other}"))),
    }
}

fn parse_measure(args: Value) -> Result<Measurement, RenderError> {
    let query: Measurement = serde_json::from_value(args)
        .map_err(|e| RenderError::Invalid(format!("测量参数无效：{e}")))?;
    if query.items.is_empty() || query.items.len() > 2 {
        return Err(RenderError::Invalid("测量一至两个面或边".into()));
    }
    for item in &query.items {
        check_body(&item.body)?;
    }
    Ok(query)
}

fn parse_topology(args: Value) -> Result<Topology, RenderError> {
    let args: TopologyArgs = serde_json::from_value(args)
        .map_err(|e| RenderError::Invalid(format!("拓扑参数无效：{e}")))?;
    let target = match (args.body, args.occurrence) {
        (Some(body), None) => {
            check_body(&body)?;
            Target::Body(body)
        }
        (None, Some(occurrence)) => {
            Target::Occurrence(sop_render::canonical_occurrence_path(&occurrence)?)
        }
        _ => {
            return Err(RenderError::Invalid("body 和 occurrence 只给一个".into()));
        }
    };
    Ok(Topology {
        target,
        kind: args.kind,
        offset: args.offset,
    })
}

fn check_body(name: &str) -> Result<(), RenderError> {
    if name.trim().is_empty() {
        return Err(RenderError::Invalid(
            "请照抄 cad_pick 命中的场景实体全名".into(),
        ));
    }
    Ok(())
}

impl Query {
    pub(super) fn run(self, renderer: &mut Renderer) -> Result<Value, RenderError> {
        match self {
            Self::Measure(query) => query.run(renderer),
            Self::Topology(query) => query.run(renderer),
        }
    }
}

impl Measurement {
    fn run(self, renderer: &mut Renderer) -> Result<Value, RenderError> {
        let result = renderer.tool("measure", json!({"items": self.items}), TIMEOUT)?;
        measure_reply(self.items, result)
    }
}

/// 拒绝显示网格的近似距离，再核对条目数，最后按原字段返回。
fn measure_reply(selections: Vec<Selection>, mut result: Value) -> Result<Value, RenderError> {
    reject_approximate(&result)?;
    // 原生最远距离来自采样，不能作为精确装配依据。
    if let Some(fields) = result.as_object_mut() {
        for key in ["max", "max_from", "max_to", "max_delta"] {
            fields.remove(key);
        }
        if let Some(local) = fields
            .get_mut("part_offsets")
            .and_then(Value::as_object_mut)
        {
            local.remove("max_delta");
        }
    }
    if result.get("items").and_then(Value::as_array).map(Vec::len) != Some(selections.len()) {
        return Err(RenderError::Protocol("测量结果与选择数量不符".into()));
    }
    Ok(
        json!({"selections":selections, "measurement":result, "units":"mm", "coordinateFrame":"world"}),
    )
}

/// `inspect.measure` 在精确求解失败、改用显示网格时给出 `closest_exact: false`，
/// 并带 `closest_note` 说明原因。这种距离只是网格近似，不能作为 B-Rep 证据交给模型。
fn reject_approximate(result: &Value) -> Result<(), RenderError> {
    let approximate = result.get("closest_exact") == Some(&Value::Bool(false))
        || result
            .get("closest_note")
            .is_some_and(|note| !note.is_null());
    if approximate {
        return Err(RenderError::Invalid(
            "这两件之间的距离只能由显示网格近似求得，不能作为精确几何依据".into(),
        ));
    }
    Ok(())
}

impl Topology {
    fn run(self, renderer: &mut Renderer) -> Result<Value, RenderError> {
        let (kind, faces) = match self.kind {
            Kind::Faces => ("faces", "all"),
            Kind::Edges => ("edges", "all"),
            Kind::Cylinders => ("cylinders", "cylinders"),
        };
        // 对准子装配时只会落到其中一个下级实体，回复写明实际量到的实例。
        let (body, measured) = match self.target {
            Target::Body(body) => (body, None),
            Target::Occurrence(requested) => {
                let Some((body, hit)) = renderer
                    .aim_at(&requested)?
                    .and_then(|aimed| Some((aimed.hit.body.clone()?, aimed.hit)))
                else {
                    return Err(RenderError::Invalid(
                        "没能对准该实例取得场景实体，请用 cad_pick 给出射线".into(),
                    ));
                };
                (body, Some((requested, hit)))
            }
        };
        let result = renderer.tool(
            "body_topology",
            json!({"body":body, "faces":faces}),
            TIMEOUT,
        )?;
        let mut reply = topology_reply(body, kind, self.offset, result)?;
        if let Some((requested, hit)) = measured {
            reply["requested"] = json!(requested);
            reply["occurrence"] = json!(hit.occurrence);
            reply["name"] = json!(hit.name);
        }
        Ok(reply)
    }
}

/// 从 `body_topology` 的结果里取出对应数组，按 `offset` 分页，保留原字段。
fn topology_reply(
    body: String,
    kind: &'static str,
    offset: usize,
    result: Value,
) -> Result<Value, RenderError> {
    let entries = result
        .get(kind)
        .and_then(Value::as_array)
        .ok_or_else(|| RenderError::Protocol("缺少拓扑数据".into()))?;
    let start = offset.min(entries.len());
    let end = (start + PAGE).min(entries.len());
    Ok(json!({
        "body":body,"kind":kind,"units":"mm","coordinateFrame":"world",
        "total":entries.len(),"offset":start,"next":(end<entries.len()).then_some(end),
        "items":&entries[start..end],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn selection(body: &str, kind: Entity, index: u32) -> Selection {
        Selection {
            body: body.to_owned(),
            kind,
            index,
        }
    }

    #[test]
    fn parse_rejects_an_empty_scene_name() -> TestResult {
        for args in [
            json!({"body":"  ","kind":"faces"}),
            json!({"items":[{"body":"","type":"face","index":0}]}),
        ] {
            let name = if args.get("items").is_some() {
                "cad_measure"
            } else {
                "cad_topology"
            };
            let error = parse(name, args).err().ok_or("empty name accepted")?;
            let RenderError::Invalid(reason) = error else {
                return Err("expected a whitelisted reason".into());
            };
            assert!(reason.contains("场景实体全名"), "{reason}");
        }
        Ok(())
    }

    #[test]
    fn parse_rejects_unknown_fields_and_other_tools() -> TestResult {
        let with_occurrence = json!({
            "items":[{"body":"B","type":"face","index":0,"occurrence":"2/4"}]
        });
        let error = parse("cad_measure", with_occurrence)
            .err()
            .ok_or("an occurrence selector was accepted")?;
        assert!(matches!(error, RenderError::Invalid(_)));

        let error = parse("cad_execute", json!({"path":"x"}))
            .err()
            .ok_or("an unknown tool was accepted")?;
        let RenderError::Invalid(reason) = error else {
            return Err("expected a whitelisted reason".into());
        };
        assert!(reason.contains("cad_execute"), "{reason}");
        Ok(())
    }

    #[test]
    fn topology_takes_either_a_scene_name_or_an_instance_path() -> TestResult {
        let Query::Topology(by_path) = parse(
            "cad_topology",
            json!({"occurrence":" 2/116 ","kind":"cylinders"}),
        )?
        else {
            return Err("topology parsed as measure".into());
        };
        assert!(matches!(by_path.target, Target::Occurrence(ref p) if p == "2/116"));
        for args in [
            json!({"kind":"cylinders"}),
            json!({"body":"B","occurrence":"2/116","kind":"cylinders"}),
            json!({"occurrence":"2//116","kind":"cylinders"}),
        ] {
            let error = parse("cad_topology", args)
                .err()
                .ok_or("an ambiguous target was accepted")?;
            assert!(matches!(error, RenderError::Invalid(_)));
        }
        Ok(())
    }

    #[test]
    fn parse_keeps_one_or_two_items_and_the_exact_scene_name() -> TestResult {
        let Query::Measure(one) = parse(
            "cad_measure",
            json!({"items":[{"body":" Body1 ","type":"face","index":3}]}),
        )?
        else {
            return Err("measure parsed as topology".into());
        };
        assert_eq!(one.items.len(), 1);
        assert_eq!(one.items[0].body, " Body1 ");
        assert_eq!(one.items[0].index, 3);

        let two = json!({
            "items":[
                {"body":"Body1","type":"face","index":0},
                {"body":"Body1","type":"edge","index":1},
            ]
        });
        assert!(matches!(parse("cad_measure", two)?, Query::Measure(_)));

        for count in [0usize, 3] {
            let items = (0..count)
                .map(|i| json!({"body":"Body1","type":"face","index":i}))
                .collect::<Vec<_>>();
            let error = parse("cad_measure", json!({"items":items}))
                .err()
                .ok_or("item count was accepted")?;
            assert!(matches!(error, RenderError::Invalid(_)));
        }
        Ok(())
    }

    #[test]
    fn topology_pages_32_entries_at_a_time() -> TestResult {
        let entries = (0..40).map(|i| json!(i)).collect::<Vec<_>>();
        let result = json!({"body":"Body1","faces":entries});
        let first = topology_reply("Body1".into(), "faces", 0, result.clone())?;
        assert_eq!(first["total"], 40);
        assert_eq!(first["offset"], 0);
        assert_eq!(first["next"], 32);
        assert_eq!(first["items"].as_array().map(Vec::len), Some(32));

        let last = topology_reply("Body1".into(), "faces", 32, result)?;
        assert_eq!(last["offset"], 32);
        assert_eq!(last["next"], Value::Null);
        assert_eq!(last["items"].as_array().map(Vec::len), Some(8));
        Ok(())
    }

    #[test]
    fn measure_refuses_a_display_mesh_distance() -> TestResult {
        let selections = vec![
            selection("Body1", Entity::Face, 0),
            selection("Body2", Entity::Face, 0),
        ];
        let approximate = json!({
            "items":[{"type":"face"},{"type":"face"}],
            "distance_mm":2.0,
            "closest_exact":false,
            "closest_note":"approximate, from the display mesh",
        });
        let error = measure_reply(selections.clone(), approximate)
            .err()
            .ok_or("an approximate distance was accepted")?;
        assert!(matches!(error, RenderError::Invalid(_)));

        let wrong_count = json!({"items":[{"type":"face"}]});
        let error = measure_reply(selections.clone(), wrong_count)
            .err()
            .ok_or("a short answer was accepted")?;
        assert!(matches!(error, RenderError::Protocol(_)));

        let exact = json!({"items":[{"type":"face"},{"type":"face"}],"distance_mm":2.0, "max":7,
        "part_offsets":{"path":[2],"delta":[2,0,0],"max_delta":[7,0,0]}});
        let reply = measure_reply(selections, exact)?;
        assert!(reply["measurement"].get("max").is_none());
        assert_eq!(
            reply["measurement"]["part_offsets"],
            json!({"path":[2],"delta":[2,0,0]})
        );
        assert_eq!(reply["units"], "mm");
        assert_eq!(reply["coordinateFrame"], "world");
        assert_eq!(reply["measurement"]["distance_mm"], 2.0);
        assert_eq!(reply["selections"].as_array().map(Vec::len), Some(2));
        Ok(())
    }
}
