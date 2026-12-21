//! 只比较指定原文的数值条件，不推断该条款适用于哪个客户或工位。
use super::engagement_rule::parse_rule;
use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    path: String,
    member: Option<String>,
    sha256: String,
    sheet: String,
    cell: String,
    fit_id: String,
    pair_index: usize,
}

impl Request {
    pub(super) fn into_args(self) -> (Args, Option<(String, usize)>) {
        (
            Args {
                path: Some(self.path),
                member: self.member,
                sha256: Some(self.sha256),
                sheet: Some(self.sheet),
                cell: Some(self.cell),
                query: None,
                offset: 0,
                book_offset: None,
            },
            Some((self.fit_id, self.pair_index)),
        )
    }
}

fn meets(actual: f64, minimum: f64, operator: &str) -> bool {
    // 同值的十进制乘法和引擎浮点输出不应改变严格/非严格边界。
    let equal = (actual - minimum).abs() <= f64::EPSILON * actual.max(minimum) * 4.;
    if equal {
        operator == ">="
    } else {
        actual > minimum
    }
}

// 实体对取完整头下长度作为乐观上限；扣夹持和孔深只适用于这个已核实的承接层。
fn feasibility(pair: &Value, group: &Value, minimum: f64, operator: &str) -> Value {
    let joint = &pair["joint"];
    let dimensions = &joint["length"];
    let check = |v: Option<f64>| match v {
        Some(max) => {
            json!({"upperBoundMm":max,"status":if meets(max,minimum,operator){"notExcluded"}else{"insufficient"}})
        }
        None => json!({"status":"unknown"}),
    };
    let model = dimensions["underHeadLengthMm"].as_f64();
    let bom = dimensions["nominalLengthMm"].as_f64();
    let mut result = json!({"scope":"underHead","model":check(model),"nominal":check(bom)});
    if let (Some(grip), Some(i)) = (
        joint["clampThicknessMm"].as_f64(),
        pair["candidateLayers"][0].as_u64(),
    ) {
        let bore = &group["layers"][i as usize]["bore"];
        let depth = bore["feature"]["depth"].as_f64().filter(|_| {
            bore["kind"] == "through" || dimensions["blindFloor"]["floorT"].is_number()
        });
        let available = |l: f64| {
            let rest = (l - grip).max(0.);
            depth.map_or(rest, |d| rest.min(d))
        };
        result["receivingLayer"] = json!({"layer":i,"clampThicknessMm":grip,"depthLimitMm":depth,"model":check(model.map(available)),"nominal":check(bom.map(available))});
    }
    result
}

pub(super) fn compare(mut evidence: Value, fit: &Value, index: usize) -> ApiResult<Value> {
    let group = &fit["items"][0];
    let pair = group["bodyPairs"]
        .get(index)
        .ok_or_else(|| ApiError::bad_request("目标安装组没有这个实体对，请核对 bodyPairs 下标"))?;
    let joint = &pair["joint"];
    let rule = evidence["source"]["text"].as_str().and_then(parse_rule);
    let diameter = joint["nominalDiameterMm"].as_f64();
    let length = joint["effectiveEngagementMm"].as_f64();
    let threshold = rule
        .as_ref()
        .zip(diameter)
        .map(|(r, d)| r.multiple * d)
        .filter(|t| t.is_finite() && *t > 0.);
    let at =
        CellRef::parse(evidence["requestedCell"].as_str().unwrap_or_default()).map_err(invalid)?;
    let context = evidence["items"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["row"] == at.row));
    let issue = if evidence["document"]["versionMismatch"] == true {
        Some("versionMismatch")
    } else if context.is_none_or(|r| {
        r["hiddenSheet"] == true || r["hiddenRow"] == true || !r["detailOmitted"].is_null()
    }) || evidence["source"]["hiddenRow"] == true
    {
        Some("unverifiedContext")
    } else if rule.is_none() {
        Some("unsupportedClause")
    } else if pair["status"] == "unchecked" {
        Some("uncheckedPair")
    } else if let Some(reason) = joint["engagementIssue"].as_str() {
        Some(reason)
    } else if threshold.is_none() {
        Some("missingNominalDiameter")
    } else if length.is_none() {
        Some("noThreadEngagement")
    } else {
        None
    };
    let comparison = match (&rule, threshold, length, issue) {
        (Some(rule), Some(minimum), Some(actual), None) => {
            if meets(actual, minimum, rule.operator) {
                "satisfies"
            } else {
                "belowRequirement"
            }
        }
        _ => "unknown",
    };
    let feasibility = match (&rule, threshold, issue) {
        (Some(r), Some(minimum), None | Some("noThreadEngagement")) => {
            feasibility(pair, group, minimum, r.operator)
        }
        _ => {
            json!({"status":"unknown","reason":if threshold.is_none() && issue==Some("noThreadEngagement") {Some("missingNominalDiameter")} else {issue}})
        }
    };
    let row = context.cloned();
    if let Some(m) = evidence.as_object_mut() {
        for key in ["items", "offset", "total", "next"] {
            m.remove(key);
        }
    }
    evidence["context"] = json!(row);
    Ok(
        json!({"comparison":comparison,"issue":issue,"scope":"bodyPair","applicability":"unconfirmed",
        "rule":rule.map(|r|json!({"operator":r.operator,"multiple":r.multiple,"thresholdMm":threshold})),
        "evidence":evidence,"fitId":fit["fitId"],"stepSha256":fit["stepSha256"],"occurrence":fit["occurrence"],"offset":fit["offset"],
        "start":group["start"],"axis":group["axis"],"candidateLayers":pair["candidateLayers"],"feasibility":feasibility,"pairIndex":index,"shaft":pair["shaft"],"host":pair["host"],"joint":joint,"threadEngagement":pair["threadEngagement"]}),
    )
}
