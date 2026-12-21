//! 同组各阶段独立取证，原格以外的内容不能为该阶段提供扭矩。
use super::*;
use cad_preview::tightening::Strategy;

pub(super) fn schema(mut source: Value) -> Value {
    source["cell"] = text("该阶段的扭矩原文格号，如 A3");
    source["stage"] = json!({"type":"string","enum":["initial","final","retighten"]});
    let stage = object(source, &["stage", "path", "sha256", "sheet", "cell"]);
    let route = cad::schema("cad_tightening_route");
    let props = &route["properties"];
    object(
        json!({
            "inspectionId":props["inspectionId"],"groupId":props["groupId"],"strategy":props["strategy"],
            "stages":{"type":"array","minItems":1,"maxItems":3,"items":stage,
                "description":"初紧、终紧、复紧各最多一条，只传所选阶段的原格出处"}
        }),
        &["inspectionId", "groupId", "stages"],
    )
}

#[derive(Deserialize, serde::Serialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
enum Stage {
    Initial,
    Final,
    Retighten,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    stage: Stage,
    path: String,
    member: Option<String>,
    sha256: String,
    sheet: String,
    cell: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    inspection_id: String,
    group_id: usize,
    #[serde(default)]
    strategy: Strategy,
    #[serde(deserialize_with = "stages")]
    stages: Vec<Source>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DraftGroup {
    group_id: usize,
    #[serde(deserialize_with = "stages")]
    stages: Vec<Source>,
}

fn stages<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Source>, D::Error> {
    use serde::de::Error;

    let raw = Value::deserialize(d)?;
    let items = raw
        .as_array()
        .filter(|s| (1..=3).contains(&s.len()))
        .ok_or_else(|| D::Error::custom("请提供一至三个紧固阶段"))?;
    if items
        .iter()
        .any(|s| !s["stage"].is_string() || s.get("member").is_some_and(|m| !m.is_string()))
    {
        return Err(D::Error::custom("请按约定提供阶段和原格出处"));
    }
    let mut sources = Vec::<Source>::deserialize(raw).map_err(D::Error::custom)?;
    if sources.iter().any(|s| {
        [&s.path, &s.sha256, &s.sheet, &s.cell]
            .into_iter()
            .chain(s.member.as_ref())
            .any(|v| v.trim().is_empty())
    }) {
        return Err(D::Error::custom("原格出处不能为空"));
    }
    sources.sort_by_key(|s| s.stage);
    if sources.windows(2).any(|s| s[0].stage == s[1].stage) {
        return Err(D::Error::custom("同一紧固阶段只能指定一次"));
    }
    Ok(sources)
}

fn request(args: Value) -> ApiResult<Request> {
    if !args.is_object() || args.get("strategy").is_some_and(|s| !s.is_string()) {
        return Err(invalid("请按约定提供策略、阶段和原格出处"));
    }
    let input: Request = parse(args)?;
    if input.inspection_id.trim().is_empty() {
        return Err(invalid("装配检查标识不能为空"));
    }
    Ok(input)
}

fn read_sources(root: &FsPath, stages: Vec<Source>) -> ApiResult<Vec<(Stage, Value)>> {
    let mut sources = Vec::new();
    for source in stages {
        let args = Args {
            path: Some(source.path),
            member: source.member,
            sha256: Some(source.sha256),
            sheet: Some(source.sheet),
            cell: Some(source.cell),
            query: None,
            offset: 0,
            book_offset: None,
        };
        sources.push((source.stage, read(root, args, false, true)?));
    }
    Ok(sources)
}

pub(super) fn draft(root: &FsPath, inputs: Vec<Value>, groups: &[Value]) -> ApiResult<Vec<Value>> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for args in inputs {
        if !args.is_object() {
            return Err(invalid("请按组提供 groupId 和 stages"));
        }
        let input: DraftGroup = parse(args)?;
        if !seen.insert(input.group_id) {
            return Err(invalid("同一紧固组只能指定一次"));
        }
        let group = groups
            .iter()
            .find(|g| g["groupId"] == input.group_id && g["basis"] == "headSide")
            .ok_or_else(|| invalid("请选择整机图中的 headSide 装配组"))?;
        let diameter = group["nominalDiameterMm"].as_f64();
        for (stage, evidence) in read_sources(root, input.stages)? {
            let checked = compare(stage, evidence, diameter, &group["route"])?;
            let source = &checked["evidence"];
            result.push(json!({
                "groupId":input.group_id,"stage":stage,"torque":checked["torque"],"issue":checked["issue"],
                "routeRequirement":checked["routeRequirement"],"memberSha256":source["memberSha256"],
                "path":source["path"],"member":source["member"],"sha256":source["sha256"],
                "sheet":source["sheet"],"cell":source["source"]["cell"],"applicability":"unconfirmed"
            }));
        }
    }
    Ok(result)
}

pub(super) fn lookup(app: &AppState, ctx: &Ctx, root: &FsPath, args: Value) -> ApiResult<Value> {
    let input = request(args)?;
    let sources = read_sources(root, input.stages)?;
    let group = cad::checked_group(
        app,
        ctx,
        &input.inspection_id,
        input.group_id,
        input.strategy,
    )?;
    let diameter = group["nominalDiameterMm"].as_f64();
    let mut stages = Vec::new();
    for (stage, evidence) in sources {
        verify_source(root, &evidence)?;
        stages.push(compare(stage, evidence, diameter, &group["route"])?);
    }
    Ok(json!({"group":group,"stages":stages,"applicability":"unconfirmed"}))
}

fn compare(
    stage: Stage,
    mut evidence: Value,
    diameter: Option<f64>,
    route: &Value,
) -> ApiResult<Value> {
    let text = evidence["source"]["text"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid("该单元格没有可读原文"))?;
    let at =
        CellRef::parse(evidence["requestedCell"].as_str().unwrap_or_default()).map_err(invalid)?;
    let row = evidence["items"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["row"] == at.row));
    let text = text.trim().trim_end_matches('。').trim_end();
    let (clause, requirement) = match text.rsplit_once(['，', ',', '；', ';']) {
        Some((clause, suffix)) if matches!(suffix.trim(), "中心向外" | "从中心向外") => {
            (clause, Some("centerOut"))
        }
        Some((clause, suffix)) if suffix.trim() == "交叉紧固" => (clause, Some("cross")),
        _ => (text, None),
    };
    let candidate = if evidence["document"]["versionMismatch"] == true {
        Err("versionMismatch")
    } else if row.is_none_or(|r| {
        r["hiddenSheet"] == true || r["hiddenRow"] == true || !r["detailOmitted"].is_null()
    }) || evidence["source"]["hiddenRow"] == true
        || evidence["source"]["hiddenColumn"] == true
        || evidence["requestedHiddenColumn"] == true
        || evidence["source"]["formula"] == true
        || evidence["requestedFormula"] == true
    {
        Err("unverifiedContext")
    } else if requirement == Some("centerOut") && route.is_null() {
        Err("centerOrderUnverified")
    } else if requirement == Some("cross")
        && (route["strategy"] != "crossBalanced"
            || route["total"].as_u64().and_then(|n| n.checked_sub(1))
                != route["oppositeCount"].as_u64())
    {
        Err("crossOrderUnverified")
    } else {
        torque(clause, stage, diameter)
    };
    let context = row.map(|r| json!({"row":r["row"],"hiddenSheet":r["hiddenSheet"],"hiddenRow":r["hiddenRow"],"detailOmitted":r["detailOmitted"]}));
    evidence["context"] = json!(context);
    if let Some(map) = evidence.as_object_mut() {
        for key in ["items", "offset", "total", "next"] {
            map.remove(key);
        }
    }
    let (torque, issue) = match candidate {
        Ok(value) => (Some(value), None),
        Err(reason) => (None, Some(reason)),
    };
    Ok(
        json!({"stage":stage,"evidence":evidence,"torque":torque,"issue":issue,"routeRequirement":requirement}),
    )
}

fn decimal(s: &str) -> Option<f64> {
    let s = s.trim();
    if !s
        .split('.')
        .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    s.parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.)
}

fn torque(text: &str, stage: Stage, diameter: Option<f64>) -> Result<Value, &'static str> {
    const UNSUPPORTED: &str = "unsupportedClause";
    let start = text.find('M').ok_or(UNSUPPORTED)?;
    let label = text[..start]
        .trim()
        .trim_end_matches(['：', ':', '，', ','])
        .trim_end();
    let label = label
        .strip_suffix("螺钉力矩")
        .or_else(|| label.strip_suffix("力矩"))
        .unwrap_or(label)
        .trim_end();
    let actual = match label {
        "初紧" | "一次紧固" | "盖板一次紧固" => Stage::Initial,
        "终紧" | "最终紧固" => Stage::Final,
        "复紧" | "老化后复紧" | "老化后二次紧固" | "二次紧固" => Stage::Retighten,
        _ => return Err(UNSUPPORTED),
    };
    if actual != stage {
        return Err("stageMismatch");
    }
    let diameter = diameter.ok_or("missingNominalDiameter")?;
    let mut chosen = None;
    let mut sizes = std::collections::HashSet::new();
    // 校验整列规格后才返回匹配项，不能因第一项匹配而遗漏后面的重复值或限制条件。
    for entry in text[start..].split('、') {
        let spec = entry.trim().strip_prefix('M').ok_or(UNSUPPORTED)?;
        let (size, setting) = spec
            .split_once(['=', '＝'])
            .or_else(|| spec.split_once("要求"))
            .ok_or(UNSUPPORTED)?;
        let size = decimal(size).ok_or(UNSUPPORTED)?;
        let (number, unit) = ["kgf.cm", "kgf·cm", "N·m", "N.m", "Nm"]
            .into_iter()
            .find_map(|unit| setting.trim_end().strip_suffix(unit).map(|v| (v, unit)))
            .ok_or(UNSUPPORTED)?;
        let value = decimal(number).ok_or(UNSUPPORTED)?;
        if !sizes.insert(size.to_bits()) {
            return Err(UNSUPPORTED);
        }
        if size == diameter {
            chosen = Some(json!({"value":value,"unit":unit}));
        }
    }
    chosen.ok_or("diameterMismatch")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(text: &str) -> Value {
        json!({"requestedCell":"A2","source":{"cell":"A2","text":text},
            "items":[{"row":1,"cells":[{"text":"一次紧固 M3=99 kgf.cm"}]},{"row":2}]})
    }

    #[test]
    fn each_stage_uses_only_its_own_cell() -> ApiResult<()> {
        for (stage, text, value, unit) in [
            (
                Stage::Initial,
                "一次紧固 M3=12 kgf.cm，中心向外",
                12.,
                "kgf.cm",
            ),
            (Stage::Final, "终紧 M3=1.5 N·m", 1.5, "N·m"),
            (Stage::Retighten, "老化后复紧 M3=16 kgf.cm", 16., "kgf.cm"),
        ] {
            let result = compare(
                stage,
                cell(text),
                Some(3.),
                &json!({"strategy":"centerOut"}),
            )?;
            assert_eq!(result["torque"], json!({"value":value,"unit":unit}));
            assert!(result["issue"].is_null());
            assert_eq!(result["evidence"]["source"]["text"], text);
            assert!(!result.to_string().contains("99 kgf.cm"));
        }
        Ok(())
    }

    #[test]
    fn uncertain_or_unrelated_cells_keep_evidence_without_torque() -> ApiResult<()> {
        for (text, reason) in [
            ("初紧 M3=8 Nm、M4=6 Nm、M4.0=7 Nm", "unsupportedClause"),
            ("初紧 M3=8 Nm，交叉紧固", "crossOrderUnverified"),
            ("初紧 M3要求8kgf.cm、M3要求9kgf.cm", "unsupportedClause"),
            ("初紧 M3要求8kgf.cm、M4要求≥9kgf.cm", "unsupportedClause"),
            ("初紧 M3=12–16 kgf.cm", "unsupportedClause"),
            ("初紧 M3>=12 kgf.cm", "unsupportedClause"),
            ("初紧 M3=12 kgf.cm，复紧 M3=16 kgf.cm", "unsupportedClause"),
            ("禁止初紧 M3=12 kgf.cm", "unsupportedClause"),
            ("初紧 M3=12 kgf.cm，不适用", "unsupportedClause"),
            ("初紧 M3=1 2 kgf.cm", "unsupportedClause"),
            ("M3=12 kgf.cm", "unsupportedClause"),
            ("复紧 M3=16 kgf.cm", "stageMismatch"),
            ("初紧 M3.5=12 kgf.cm", "diameterMismatch"),
        ] {
            let result = compare(
                Stage::Initial,
                cell(text),
                Some(3.),
                &json!({"strategy":"centerOut"}),
            )?;
            assert_eq!(result["issue"], reason, "{result}");
            assert!(result["torque"].is_null());
            assert_eq!(result["evidence"]["source"]["text"], text);
        }
        let mut source = cell("初紧 M3=12 kgf.cm");
        let no_size = compare(Stage::Initial, source.clone(), None, &Value::Null)?;
        assert_eq!(no_size["issue"], "missingNominalDiameter");
        assert!(no_size["torque"].is_null());
        source["source"]["hiddenRow"] = json!(true);
        let hidden = compare(
            Stage::Initial,
            source.clone(),
            Some(3.),
            &json!({"strategy":"centerOut"}),
        )?;
        assert_eq!(hidden["issue"], "unverifiedContext");
        assert!(hidden["torque"].is_null());
        source["document"] = json!({"versionMismatch":true});
        let mismatch = compare(
            Stage::Initial,
            source,
            Some(3.),
            &json!({"strategy":"centerOut"}),
        )?;
        assert_eq!(mismatch["issue"], "versionMismatch");
        assert!(mismatch["torque"].is_null());
        Ok(())
    }

    #[test]
    fn cross_requirement_needs_opposite_transitions_not_just_a_strategy_name() -> ApiResult<()> {
        let input = cell("初紧 M3=8 Nm，交叉紧固");
        for n in [2, 3] {
            let route = json!({"strategy":"crossBalanced","total":4,"oppositeCount":n});
            let v = compare(Stage::Initial, input.clone(), Some(3.), &route)?;
            assert_eq!(v["routeRequirement"], "cross");
            assert_eq!(v["torque"]["value"].is_number(), n == 3);
        }
        Ok(())
    }

    #[test]
    fn orders_unique_stages_and_rejects_injected_or_blank_sources() -> ApiResult<()> {
        let stage = |name: &str| json!({"stage":name,"path":"标准.xlsx","sha256":"a".repeat(64),"sheet":"要求","cell":"A2"});
        let input = |stages: Value| json!({"inspectionId":"id","groupId":0,"stages":stages});
        let stages = json!([stage("retighten"), stage("initial"), stage("final")]);
        let sorted = request(input(stages))?;
        assert_eq!(
            json!(sorted.stages.iter().map(|s| s.stage).collect::<Vec<_>>()),
            json!(["initial", "final", "retighten"])
        );
        assert!(request(input(json!([]))).is_err());
        assert!(request(input(json!([stage("final"), stage("final")]))).is_err());
        for (key, value) in [
            ("sheet", json!("  ")),
            ("member", Value::Null),
            ("torque", json!(12)),
        ] {
            let mut forged = stage("initial");
            forged[key] = value;
            assert!(request(input(json!([forged]))).is_err());
        }
        Ok(())
    }
}
