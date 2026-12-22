//! 整机几何只查一次。先后关系落在具体动作上，组号仅供追溯。
use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn scan(renderer: &mut Renderer, mut inventory: Value) -> Result<Value, RenderError> {
    let mut groups = Vec::new();
    let mut edges = Vec::new();
    let mut reviews = Vec::new();
    let mut scanned = 0;
    let mut warnings = 0;
    let mut positions = 0;
    let mut placements = 0;
    let mut blocked = 0;
    let mut with_direction = 0;
    let mut unverified = 0;
    let host_groups = &inventory["hostGroups"];
    for row in inventory["items"]
        .as_array()
        .ok_or_else(|| RenderError::Protocol("缺少装配组清单".into()))?
    {
        let id = row["groupId"]
            .as_u64()
            .ok_or_else(|| RenderError::Protocol("缺少装配组号".into()))? as usize;
        let mut group = json!({"kind":"group","groupId":id,"basis":row["basis"],"target":row["target"],"receiverCandidate":row["receiverCandidate"],"hosts":row["hosts"],"members":row["members"],"memberCount":row["memberCount"],"pointCount":row["pointCount"],"materials":row["materials"],"targetBomRows":row["targetBomRows"],"warnings":row["warnings"],"access":"notEligible"});
        group["targetNames"] = row["targetNames"].clone();
        group["viewDirection"] = row["viewDirection"].clone();
        if row["basis"] == "headSide" {
            group["nominalDiameterMm"] = row["nominalDiameterMm"].clone();
            group["route"] = match tightening::summary(row, Strategy::CrossBalanced) {
                Ok(route) => route,
                Err(RenderError::Invalid(_)) => Value::Null,
                Err(e) => return Err(e),
            };
            with_direction += 1;
            // 就位依据来自孔层和杆头，不依赖编号或轴线检查成功。
            let mut by_path = BTreeMap::new();
            for path in row["pointOccurrences"].as_array().into_iter().flatten() {
                let path = path
                    .as_str()
                    .ok_or_else(|| RenderError::Protocol("缺少杆件路径".into()))?;
                by_path.insert(path, edges.len());
                edges.push(json!({"kind":"precedence","relation":"placeBeforeTighten","before":row["target"],"after":path,"groupId":id,"number":null,"access":"unchecked","partial":true}));
                placements += 1;
            }
            let mut offset = 0;
            loop {
                let query = access::Query::graph_page(id, offset);
                let batch = match access::inspect(renderer, row, host_groups, &query, None) {
                    Ok(v) => v,
                    Err(RenderError::Invalid(reason)) => {
                        group["access"] = json!("incomplete");
                        group["reason"] = json!(reason);
                        break;
                    }
                    Err(e) => return Err(e),
                };
                let page_warnings = batch["pageSummary"]["kernelWarnings"]
                    .as_u64()
                    .unwrap_or_default();
                warnings += page_warnings;
                for item in batch["items"].as_array().into_iter().flatten() {
                    let path = &item["occurrence"];
                    let index = path
                        .as_str()
                        .and_then(|p| by_path.remove(p))
                        .ok_or_else(|| RenderError::Protocol("轴线与装配组杆件不匹配".into()))?;
                    let placement = &mut edges[index];
                    placement["number"] = item["number"].clone();
                    if item["origin"].is_null() {
                        placement["reason"] = item["reason"].clone();
                        group["access"] = json!("incomplete");
                        continue;
                    }
                    positions += 1;
                    if item["status"] == "obstructionObserved" {
                        blocked += 1;
                    }
                    if page_warnings > 0 {
                        unverified += 1;
                    }
                    placement["access"] = item["status"].clone();
                    placement["partial"] = json!(page_warnings > 0);
                    for obstacle in item["obstacles"].as_array().into_iter().flatten() {
                        if obstacle["relation"] != "installAfterCandidate" {
                            reviews.push(json!({"kind":"review","groupId":id,"number":item["number"],"occurrence":path,"obstacle":obstacle}));
                            continue;
                        }
                        let other = obstacle["occurrence"]
                            .as_str()
                            .ok_or_else(|| RenderError::Protocol("遮挡实例缺少路径".into()))?;
                        let related = host_groups[other]
                            .as_array()
                            .map(Vec::as_slice)
                            .unwrap_or_default();
                        edges.push(json!({"kind":"precedence","relation":"tightenBeforeInstall","before":path,"after":other,"groupId":id,"number":item["number"],"distanceMm":obstacle["distanceMm"],"point":obstacle["point"],"relatedHostGroups":&related[..related.len().min(16)],"relatedHostGroupCount":related.len(),"partial":page_warnings>0}));
                    }
                }
                let Some(next) = batch["next"].as_u64() else {
                    if group["access"] != "incomplete" {
                        scanned += 1;
                        group["access"] = json!("axisOnly");
                    }
                    break;
                };
                offset = next as usize;
            }
        }
        groups.push(group);
    }
    let mut coverage = inventory["summary"].take();
    coverage["groups"] = json!(groups.len());
    coverage["headSideGroups"] = json!(with_direction);
    coverage["scannedGroups"] = json!(scanned);
    coverage["axisPositions"] = json!(positions);
    coverage["unscannedHeadPositions"] = json!(placements - positions);
    coverage["obstructedPositions"] = json!(blocked);
    coverage["positionsWithWarnings"] = json!(unverified);
    coverage["kernelWarnings"] = json!(warnings);
    coverage["reviewHits"] = json!(reviews.len());
    Ok(
        json!({"kind":"assemblyGraph","coverage":coverage,"groups":groups,"edges":edges,"reviews":reviews,"parts":inventory["parts"],"eligibleParts":inventory["eligibleParts"],"loose":inventory["loose"],"bom":inventory["bom"]}),
    )
}

// 强连通分量只列真正参与循环的节点，不把从循环可达的下游动作也报成环。
fn cycles(pairs: &[(String, String)]) -> BTreeMap<String, usize> {
    let mut forward = BTreeMap::<&str, Vec<&str>>::new();
    let mut reverse = BTreeMap::<&str, Vec<&str>>::new();
    for (a, b) in pairs {
        forward.entry(a).or_default().push(b);
        reverse.entry(b).or_default().push(a);
    }
    let mut visited = BTreeSet::new();
    let mut order = Vec::new();
    for &root in forward.keys() {
        let mut stack = vec![(root, false)];
        while let Some((node, exit)) = stack.pop() {
            if exit {
                order.push(node);
            } else if visited.insert(node) {
                stack.push((node, true));
                stack.extend(forward.get(node).into_iter().flatten().map(|&n| (n, false)));
            }
        }
    }
    visited.clear();
    let mut ids = BTreeMap::new();
    let mut count = 0;
    for root in order.into_iter().rev() {
        let mut component = Vec::new();
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            if visited.insert(node) {
                component.push(node);
                stack.extend(reverse.get(node).into_iter().flatten().copied());
            }
        }
        if component.len() > 1 {
            count += 1;
            for node in component {
                ids.insert(node.to_owned(), count);
            }
        }
    }
    ids
}

pub(super) fn actions(edge: &Value) -> (String, String) {
    let (first, last) = if edge["relation"] == "placeBeforeTighten" {
        ("install", "tighten")
    } else {
        ("tighten", "install")
    };
    (
        format!("{first}:{}", edge["before"].as_str().unwrap_or_default()),
        format!("{last}:{}", edge["after"].as_str().unwrap_or_default()),
    )
}

fn mark_cycles(edges: &mut [Value], operations: bool) -> usize {
    let mut pairs = Vec::new();
    let mut indexes = Vec::new();
    for (i, e) in edges.iter().enumerate() {
        let pair = if operations {
            if !matches!(e["routeStatus"].as_str(), Some("inOrder" | "inverted")) {
                continue;
            }
            let (Some(a), Some(b)) = (
                e["beforeOperation"]["id"].as_str(),
                e["afterOperation"]["id"].as_str(),
            ) else {
                continue;
            };
            if a == b {
                continue;
            }
            (a.to_owned(), b.to_owned())
        } else {
            actions(e)
        };
        indexes.push(i);
        pairs.push(pair);
    }
    if !operations {
        // 作为遮挡件的紧固件也需先就位才能紧固。该约束不单独参与工序投料比较。
        for e in edges
            .iter()
            .filter(|e| e["relation"] == "placeBeforeTighten")
        {
            if let Some(p) = e["after"].as_str() {
                pairs.push((format!("install:{p}"), format!("tighten:{p}")));
            }
        }
    }
    let ids = cycles(&pairs);
    for (i, (a, b)) in indexes.into_iter().zip(pairs) {
        if let Some(id) = ids.get(&a)
            && ids.get(&b) == Some(id)
        {
            edges[i][if operations {
                "operationCycle"
            } else {
                "actionCycle"
            }] = json!(id);
        }
    }
    ids.values().copied().max().unwrap_or_default()
}

pub(super) struct Checked {
    pub id: String,
    pub summary: Value,
    pub route: assembly_materials::graph_route::Route,
    pub edges: Vec<Value>,
    pub graph: Value,
}

pub(super) fn check(app: &AppState, ctx: &Ctx, mut graph: Value) -> ApiResult<Checked> {
    let mut edges = graph["edges"].take();
    let edges = edges
        .as_array_mut()
        .ok_or_else(|| ApiError::internal("装配依赖数据缺失"))?;
    let mut route = {
        let store = app
            .store
            .lock()
            .map_err(|_| ApiError::internal("项目存储不可用"))?;
        assembly_materials::graph_route::check(&store, ctx, edges)?
    };
    let actions = mark_cycles(edges, false);
    let operations = mark_cycles(edges, true);
    let mut counts = BTreeMap::<&str, usize>::new();
    for e in edges.iter() {
        if let Some(status) = e["routeStatus"].as_str() {
            *counts.entry(status).or_default() += 1;
        }
    }
    route.summary["comparableEdges"] = json!(
        counts.get("inOrder").copied().unwrap_or_default()
            + counts.get("inverted").copied().unwrap_or_default()
    );
    route.summary["counts"] = json!(counts);
    let blockers = edges
        .iter()
        .filter(|e| e["relation"] == "tightenBeforeInstall")
        .count();
    let summary = json!({"coverage":graph["coverage"],"route":route.summary,"precedenceEdges":edges.len(),"obstructionEdges":blockers,"actionCycles":actions,"operationCycles":operations});
    let digest = serde_json::to_vec(&(
        &graph["inspectionId"],
        &summary,
        &route.operations,
        &route.registrations,
        &route.paths_by_operation,
        &edges,
    ))
    .map_err(|_| ApiError::internal("无法标识装配图"))?;
    Ok(Checked {
        id: sop_store::sha256_hex(&digest),
        summary,
        route,
        edges: std::mem::take(edges),
        graph,
    })
}

pub(super) fn stale() -> ApiError {
    ApiError::bad_request(
        "请先用 cad_assembly_graph({includeParts:true}) 获取当前装配图，再用其 graphId 核对",
    )
}

/// 会话中本项目含非紧固件的装配图。
pub(super) fn with_parts<'a>(
    ctx: &Ctx,
    page: Option<&'a renders::FitPage>,
) -> ApiResult<&'a renders::FitPage> {
    let pid = ctx.project()?;
    page.filter(|p| p.project == pid && p.meta["parts"].is_array())
        .ok_or_else(stale)
}

/// 重核原件、BOM 与工序登记，确认调用方持有的仍是当前装配图。
pub(super) fn current(
    app: &AppState,
    ctx: &Ctx,
    sha: &str,
    page: &renders::FitPage,
    id: &str,
) -> ApiResult<Checked> {
    if !source(app, ctx)?.0.matches(sha) {
        return Err(stale());
    }
    verify_fit(
        app,
        ctx.project()?,
        sha,
        (graph_key(true), 0),
        &page.evidence,
    )?;
    let checked = check(app, ctx, page.meta.clone())?;
    if checked.id != id {
        return Err(stale());
    }
    Ok(checked)
}

pub(super) fn page(app: &AppState, ctx: &Ctx, graph: Value, offset: usize) -> ApiResult<Output> {
    let Checked {
        id,
        summary,
        mut graph,
        mut edges,
        ..
    } = check(app, ctx, graph)?;
    edges.sort_by_key(|e| {
        (
            !matches!(e["routeStatus"].as_str(), Some("conflict" | "inverted")),
            e["actionCycle"].is_null() && e["operationCycle"].is_null(),
            e["relation"] != "tightenBeforeInstall",
        )
    });
    let mut rows = edges;
    for key in ["parts", "reviews", "groups"] {
        if let Some(items) = graph[key].as_array_mut() {
            rows.append(items);
        }
    }
    for row in &mut rows {
        if row.to_string().len() > 32_000 {
            *row = json!({"kind":row["kind"],"groupId":row["groupId"],"routeStatus":row["routeStatus"],"detailOmitted":"rowTooLarge"});
        }
    }
    let mut page = chunk(rows, offset);
    page["kind"] = json!("assemblyGraph");
    page["stepSha256"] = graph["stepSha256"].take();
    page["graphId"] = json!(id);
    page["summary"] = summary;
    page["strategy"] = json!("crossBalanced");
    page["note"] = json!(
        "先后关系均为候选。就位指被装件到位，紧固指具体杆件。仅核对可读直接分料的实例登记顺序，不证明工序实际动作、工具可达或复紧可行。关联宿主组不等于整组前置。partInterface 仅指孔口或截面四向实测，不证明直接配合、装入方向或先后。未检查组、未定位件和无登记均待核。翻页时 graphId 变化须从头重查。"
    );
    Ok(Output::json(page))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cycles_exclude_downstream_and_keep_same_operation_local() {
        let mut edges = vec![
            json!({"relation":"placeBeforeTighten","before":"2","after":"3","routeStatus":"inOrder","beforeOperation":{"id":"A"},"afterOperation":{"id":"B"}}),
            json!({"relation":"tightenBeforeInstall","before":"3","after":"4","routeStatus":"inverted","beforeOperation":{"id":"B"},"afterOperation":{"id":"A"}}),
            json!({"relation":"placeBeforeTighten","before":"4","after":"5","routeStatus":"sameOperation"}),
            json!({"relation":"tightenBeforeInstall","before":"5","after":"2"}),
            json!({"relation":"tightenBeforeInstall","before":"5","after":"6"}),
        ];
        assert_eq!(mark_cycles(&mut edges, false), 1);
        assert_eq!(mark_cycles(&mut edges, true), 1);
        assert!(edges[..4].iter().all(|e| e["actionCycle"] == 1));
        assert!(edges[4]["actionCycle"].is_null());
        assert!(edges[..2].iter().all(|e| e["operationCycle"] == 1));
        assert!(edges[2]["operationCycle"].is_null());
    }
}
