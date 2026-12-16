//! 通过 Studio 原生调用 SolidCraft 的只读检查：实例的孔特征，以及实体之间的干涉和最小间距。

use super::*;
use sop_render::{RenderError, Renderer, canonical_occurrence_path};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct HolesArgs {
    occurrence: String,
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

pub(super) enum Query {
    Holes(HolesArgs),
    Clearance(ClearanceArgs),
}

pub(super) fn schema(name: &str) -> Value {
    if name == "cad_holes" {
        return object(
            json!({"occurrence": text("从 cad_tree 或 render_targets 取得的完整实例路径")}),
            &["occurrence"],
        );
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
        "cad_holes" => {
            let a: HolesArgs = serde_json::from_value(args).map_err(invalid)?;
            canonical_occurrence_path(&a.occurrence)?;
            Ok(Query::Holes(a))
        }
        "cad_clearance" => {
            let a: ClearanceArgs = serde_json::from_value(args).map_err(invalid)?;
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
            for item in a.occurrences.iter().chain(&a.against) {
                canonical_occurrence_path(item)?;
            }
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

fn bodies_of(
    renderer: &mut Renderer,
    occurrences: &[String],
    role: &str,
) -> Result<(Vec<String>, Vec<Value>), RenderError> {
    let mut names = Vec::new();
    let mut scopes = Vec::new();
    for occurrence in occurrences {
        let found = renderer.occurrence_bodies(occurrence)?;
        for name in &found {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        scopes.push(json!({"role": role, "occurrence": occurrence, "bodies": found}));
    }
    Ok((names, scopes))
}

impl Query {
    pub(super) fn run(self, renderer: &mut Renderer) -> Result<Value, RenderError> {
        match self {
            Self::Holes(args) => {
                let occurrence = canonical_occurrence_path(&args.occurrence)?;
                let bodies = renderer.occurrence_bodies(&occurrence)?;
                let mut results = Vec::with_capacity(bodies.len());
                for body in &bodies {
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
                let occurrences = canonical(args.occurrences)?;
                let against = canonical(args.against)?;
                let (bodies, mut scopes) = bodies_of(renderer, &occurrences, "bodies")?;
                let (against_bodies, against_scopes) = bodies_of(renderer, &against, "against")?;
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
    fn schemas_and_arguments_are_bounded() {
        assert_eq!(schema("cad_holes")["required"], json!(["occurrence"]));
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
