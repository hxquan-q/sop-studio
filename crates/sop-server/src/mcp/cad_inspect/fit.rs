//! 精查一条孔串。孔特征属于孔层，布尔交集与螺纹啮合只属于实体对。

use super::*;
use sop_render::BoreLayer;
use std::collections::{BTreeMap, BTreeSet};

// 原生命令逐孔分类，实测约 360 孔需 11 s，千孔级大件超出单命令时限。
const FULL_SCAN_LIMIT: usize = 400;
// 单个异常孔串不能让共享会话执行无界数量的慢命令。
pub(super) const MAX_LAYERS: usize = 12;
const MAX_PAIRS: usize = 8;

pub(super) fn inspect(
    renderer: &mut Renderer,
    scene: &SceneBodies,
    model: &HoleStacks,
    stack: &Stack,
    contacts: Vec<(String, usize)>,
    item: &mut Value,
) -> Result<(), RenderError> {
    let mut counts = HashMap::<&str, usize>::new();
    for body in model.lone.iter().map(|h| &h.body).chain(
        model
            .stacks
            .iter()
            .flat_map(|s| s.layers.iter().map(|l| &l.body)),
    ) {
        *counts.entry(body).or_default() += 1;
    }
    let mut reports = HashMap::new();
    for (i, layer) in stack.layers.iter().enumerate() {
        let body = layer.body.as_str();
        let bore = BoreLayer {
            start: stack.start,
            axis: stack.axis,
            t: layer.t,
            diameter_mm: layer.d_mm,
        };
        item["layers"][i]["bore"] = if layer.slot.is_some() {
            json!({"status":"slot","kind":"unknown","threadStatus":"unknown"})
        } else if i >= MAX_LAYERS {
            json!({"status":"unchecked","reason":"layerLimit","kind":"unknown","threadStatus":"unknown"})
        } else if counts[body] > FULL_SCAN_LIMIT {
            renderer.probe_bore_ends(body, &bore)?
        } else {
            if let std::collections::hash_map::Entry::Vacant(entry) = reports.entry(body) {
                entry.insert(renderer.inspect_holes(body)?);
            }
            bore.match_hole(body, &reports[body])?
        };
    }
    let mut pairs = BTreeMap::<_, BTreeSet<usize>>::new();
    for (shaft, i) in contacts {
        pairs
            .entry((shaft, &stack.layers[i].body))
            .or_default()
            .insert(i);
    }
    let mut checks = Vec::new();
    for ((shaft, host), layers) in pairs {
        let mut check = if checks.len() >= MAX_PAIRS {
            json!({"status":"unchecked","reason":"pairLimit"})
        } else {
            let report = renderer.inspect_interference(&shaft, host)?;
            pair_result(&shaft, host, report)?
        };
        check["shaft"] = json!({"body":shaft,"occurrence":scene.occurrence(&shaft)?});
        check["host"] = json!({"body":host,"occurrence":scene.occurrence(host)?});
        check["candidateLayers"] = json!(layers);
        checks.push(check);
    }
    item["bodyPairs"] = Value::Array(checks);
    Ok(())
}

#[derive(Deserialize)]
struct Report {
    checked: usize,
    count: usize,
    interferences: Vec<Value>,
    #[serde(default)]
    thread_engagements: Vec<Value>,
    unchecked: Vec<Value>,
    truncated: bool,
    budget_exceeded: bool,
    skipped_pairs: usize,
    pairs_candidate: usize,
    pairs_cleared: usize,
    pairs_intersected: usize,
    pairs_not_checked: usize,
    pairs_excluded: usize,
}

pub(in crate::mcp) fn pair_result(a: &str, b: &str, report: Value) -> Result<Value, RenderError> {
    let r: Report = serde_json::from_value(report)
        .map_err(|e| RenderError::Protocol(format!("inspect.interference: {e}")))?;
    let same = |v: &Value| (v["a"] == a && v["b"] == b) || (v["a"] == b && v["b"] == a);
    if r.count != r.interferences.len()
        || r.count > 1
        || r.thread_engagements.len() > 1
        || !r
            .interferences
            .iter()
            .chain(&r.thread_engagements)
            .all(same)
        || r.thread_engagements.iter().any(|e| {
            !e["designation"].is_string()
                || !e["engagement_length_mm"].as_f64().is_some_and(|x| x > 0.0)
        })
    {
        return Err(RenderError::Protocol(
            "inspect.interference 实体对或证据不符".into(),
        ));
    }
    if r.checked != 1
        || r.truncated
        || r.budget_exceeded
        || !r.unchecked.is_empty()
        || r.skipped_pairs != 0
        || r.pairs_excluded != 0
        || r.pairs_not_checked != 0
        || r.pairs_candidate > 1
        || r.pairs_cleared.checked_add(r.pairs_intersected) != Some(r.pairs_candidate)
        || r.count > r.pairs_intersected
        || r.thread_engagements.len() > r.count
    {
        return Ok(
            json!({"status":"unchecked","unchecked":r.unchecked,"truncated":r.truncated,
            "budgetExceeded":r.budget_exceeded,"skipped":r.skipped_pairs,"excluded":r.pairs_excluded,"notChecked":r.pairs_not_checked}),
        );
    }
    let Some(hit) = r.interferences.first() else {
        // 内核有随实体尺寸变化的体积阈值，不能据此推断正间隙。
        return Ok(json!({"status":"noOverlapReported"}));
    };
    if !hit["volume_mm3"].as_f64().is_some_and(|v| v > 0.0) {
        return Err(RenderError::Protocol(
            "inspect.interference 缺少正交集体积".into(),
        ));
    }
    Ok(
        json!({"status":"overlap","volumeMm3":hit["volume_mm3"],"center":hit["center"],
        "bbox":hit["bbox"],"intent":hit["intent"],"threadEngagement":r.thread_engagements.first()}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_overlap_requires_a_complete_pair_check() -> Result<(), RenderError> {
        let mut reply = json!({"checked":1,"count":0,"interferences":[],"unchecked":[],"truncated":false,
            "budget_exceeded":false,"skipped_pairs":0,"pairs_candidate":1,"pairs_cleared":1,
            "pairs_intersected":0,"pairs_not_checked":0,"pairs_excluded":0});
        assert_eq!(
            pair_result("s", "h", reply.clone())?["status"],
            "noOverlapReported"
        );
        for (key, value) in [
            ("truncated", json!(true)),
            ("budget_exceeded", json!(true)),
            ("unchecked", json!([{"a":"h","reason":"open"}])),
            ("pairs_excluded", json!(1)),
            ("checked", json!(0)),
        ] {
            let mut partial = reply.clone();
            partial[key] = value;
            assert_eq!(pair_result("s", "h", partial)?["status"], "unchecked");
        }
        reply["count"] = json!(1);
        reply["pairs_intersected"] = json!(1);
        reply["pairs_cleared"] = json!(0);
        reply["interferences"] = json!([{"a":"h","b":"s","volume_mm3":0.1}]);
        reply["thread_engagements"] =
            json!([{"a":"s","b":"h","designation":"M5","engagement_length_mm":3}]);
        let measured = pair_result("s", "h", reply.clone())?;
        assert_eq!(measured["status"], "overlap");
        assert_eq!(measured["threadEngagement"]["designation"], "M5");
        assert!(pair_result("other", "h", reply).is_err());
        Ok(())
    }
}
