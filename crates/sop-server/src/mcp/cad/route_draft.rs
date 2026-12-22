//! 从已核对的动作图起草，不改项目路线、工序页或已登记分料。
use super::*;
use assembly_materials::graph_route::{Registration, Route};
use std::collections::{BTreeMap, BTreeSet};

pub(super) mod parts;
mod workbook;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Query {
    graph_id: String,
    path_id: Option<String>,
    sequence_id: Option<String>,
    operation_id: Option<String>,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    export: bool,
    #[serde(default)]
    stage_sources: Vec<Value>,
}

pub(super) fn schema() -> Value {
    object(
        json!({"graphId":text("本项目最新 cad_assembly_graph 返回的 graphId"),
        "offset":{"type":"integer","minimum":0},"export":{"type":"boolean","description":"首页同时归档完整独立 Excel 草稿"},
        "pathId":text("可选，同一 graphId 最近一次 cad_insertion_path 的 pathId，翻页保持不变"),
        "sequenceId":text("可选，同一 graphId 的 cad_assembly_sequence 返回的 sequenceId，翻页保持不变，不与 pathId 同用"),
        "operationId":text("可选，只查此工序相关的编制依据；翻页保持不变，不与 export、pathId 或 sequenceId 同用"),
        "stageSources":process::draft_stages_schema()}),
        &["graphId"],
    )
}

pub(super) fn execute(app: &AppState, ctx: &Ctx, args: Value) -> ApiResult<Output> {
    let q: Query = parse(args)?;
    if q.operation_id.is_some() && (q.export || q.path_id.is_some() || q.sequence_id.is_some()) {
        return Err(ApiError::bad_request(
            "按工序查依据时不能同时导出整机草稿、带入试移报告或装配顺序",
        ));
    }
    // 两份依据的工作表合起来会超过单份草稿的上限。
    if q.path_id.is_some() && q.sequence_id.is_some() {
        return Err(ApiError::bad_request(
            "pathId 与 sequenceId 分两份草稿带入，一次只传一个",
        ));
    }
    if q.export {
        ctx.may_write()?;
        if q.offset != 0 {
            return Err(ApiError::bad_request("仅首页可导出完整草稿"));
        }
    }
    let pid = ctx.project()?;
    let stale = || ApiError::bad_request("装配图或路线已变化，请重新调用 cad_assembly_graph");
    let (sha, evidence, mut geometry, motion) = {
        let slot = app
            .render_session
            .session
            .try_lock()
            .map_err(|_| ApiError::bad_request("SolidCraft 正忙，请在当前检查结束后核对"))?;
        let session = slot
            .as_ref()
            .filter(|s| !s.renderer.is_broken())
            .ok_or_else(stale)?;
        let page = session
            .assembly_graph
            .as_ref()
            .filter(|p| p.project == pid)
            .ok_or_else(stale)?;
        (
            session.sha256.clone(),
            page.evidence.clone(),
            page.meta.clone(),
            q.path_id
                .as_ref()
                .map(|id| {
                    session
                        .insertion_path
                        .as_ref()
                        .filter(|m| m["pathId"] == *id && m["graphId"] == q.graph_id)
                        .cloned()
                        .ok_or_else(|| {
                            ApiError::bad_request("试移依据已切换，请重新核对 cad_insertion_path")
                        })
                })
                .transpose()?,
        )
    };
    let groups = geometry["groups"].as_array().ok_or_else(stale)?;
    let stages = process::draft_stages(app, ctx, q.stage_sources, groups)?;
    if !source(app, ctx)?.0.matches(&sha) {
        return Err(stale());
    }
    let key = graph_key(geometry["parts"].is_array());
    verify_fit(app, pid, &sha, (key, 0), &evidence)?;
    geometry["stepSha256"] = json!(sha);
    let checked = graph::check(app, ctx, geometry)?;
    if checked.id != q.graph_id {
        return Err(stale());
    }
    if let Some(operation_id) = q.operation_id.as_deref()
        && !checked
            .route
            .operations
            .iter()
            .any(|op| op.id == operation_id)
    {
        return Err(ApiError::bad_request("当前路线没有该可读工序"));
    }
    let mut draft = build(&checked, stages)?;
    if let Some(id) = &q.sequence_id {
        let soft = deformable::confirmed(app, ctx, &sha)?;
        let slot = app
            .render_session
            .session
            .try_lock()
            .map_err(|_| ApiError::bad_request("SolidCraft 正忙，请在当前检查结束后核对"))?;
        let report = slot
            .as_ref()
            .filter(|s| s.sha256 == sha)
            .and_then(|s| s.assembly_sequence.as_ref())
            .map(|scan| sequence::report(scan, &checked, &soft))
            .transpose()?
            .filter(|r| r.id == *id)
            .ok_or_else(|| {
                ApiError::bad_request("装配顺序依据已切换，请重新调用 cad_assembly_sequence")
            })?;
        draft.summary["sequence"] = report.summary;
        draft.summary["sequenceId"] = json!(id);
        draft.rows.extend(report.rows);
    }
    if let Some(report) = motion {
        draft.summary["pathId"] = report["pathId"].clone();
        draft.rows.insert(0, report);
    }
    if let Some(operation_id) = q.operation_id.as_deref() {
        scope_to_operation(
            &mut draft.rows,
            operation_id,
            checked.route.paths_by_operation.get(operation_id),
        );
    }
    let digest = serde_json::to_vec(&(&checked.id, &q.operation_id, &draft.rows))
        .map_err(|_| ApiError::internal("不能标识工序草稿"))?;
    let id = sop_store::sha256_hex(&digest);
    let mut output = Output::default();
    let mut artifact = Value::Null;
    if q.export {
        output = workbook::export(pid, &checked, &draft, &id)?;
        let file = &output.artifacts[0].0;
        artifact = json!({"sha256":file.sha256,"title":file.title,"size":file.size});
    }
    let mut page = chunk(draft.rows, q.offset);
    page["kind"] = json!("routeDraft");
    page["draft"] = json!(true);
    page["draftId"] = json!(id);
    page["graphId"] = json!(checked.id);
    page["stepSha256"] = json!(sha);
    page["summary"] = draft.summary;
    page["workbook"] = artifact;
    page["note"] = if let Some(operation_id) = q.operation_id {
        page["operationId"] = json!(operation_id);
        json!(
            "只列当前工序有登记或候选依据的动作、相邻关系和同组线索。组内候选可能归其他工序；没有结果不代表没有装配动作。核实前道产出、阶段和原格之后，通过 write_page 起草步骤，不将几何候选当成工艺裁定。翻页保持筛选及原格不变。"
        )
    } else {
        json!(
            "层级只表示已知动作的最早候选先后，同层无强制顺序。保留原工序，名称线索、模型数量、紧固阶段和力矩均待核。未写项目。翻页保持原格不变，同一 draftId 才能合并。"
        )
    };
    output.text = page.to_string();
    Ok(output)
}

struct Draft {
    rows: Vec<Value>,
    summary: Value,
}

fn scope_to_operation(
    rows: &mut Vec<Value>,
    operation_id: &str,
    registered_paths: Option<&BTreeSet<String>>,
) {
    let local = |row: &Value| {
        row["operationId"] == operation_id
            || row["beforeOperation"]["id"] == operation_id
            || row["afterOperation"]["id"] == operation_id
            || row["aRegistration"]["operationId"] == operation_id
            || row["bRegistration"]["operationId"] == operation_id
            || registered_paths.is_some_and(|paths| {
                ["before", "after", "occurrence", "a", "b"]
                    .into_iter()
                    .filter_map(|key| row[key].as_str())
                    .any(|path| paths.contains(path))
            })
    };
    let mut groups = BTreeSet::new();
    let mut interfaces = BTreeSet::new();
    let mut batches = BTreeSet::new();
    for row in rows.iter().filter(|row| local(row)) {
        batches.extend(row["batch"].as_str().map(str::to_owned));
        groups.extend(row["groupId"].as_u64());
        groups.extend(list(&row["groups"]).filter_map(Value::as_u64));
        interfaces.extend(row["interfaceId"].as_str().map(str::to_owned));
        interfaces.extend(
            list(&row["interfaces"])
                .filter_map(Value::as_str)
                .map(str::to_owned),
        );
    }
    rows.retain(|row| {
        local(row)
            || row["batch"].as_str().is_some_and(|id| batches.contains(id))
            || row["interfaceId"]
                .as_str()
                .is_some_and(|id| interfaces.contains(id))
            || (matches!(
                row["kind"].as_str(),
                Some("dependency" | "stage" | "material" | "deferred" | "review")
            ) && row["groupId"]
                .as_u64()
                .is_some_and(|id| groups.contains(&id)))
    });
}

// 只把实际出现的就位动作排入路线。成环及其下游不能获得可执行层级。
fn levels(edges: &[Value]) -> BTreeMap<String, usize> {
    let mut next = BTreeMap::<String, BTreeSet<String>>::new();
    let mut degree = BTreeMap::<String, usize>::new();
    for e in edges {
        let (a, b) = graph::actions(e);
        degree.entry(a.clone()).or_default();
        if next.entry(a).or_default().insert(b.clone()) {
            *degree.entry(b).or_default() += 1;
        }
    }
    for e in edges
        .iter()
        .filter(|e| e["relation"] == "placeBeforeTighten")
    {
        let (_, b) = graph::actions(e);
        let a = format!("install:{}", e["after"].as_str().unwrap_or_default());
        if degree.contains_key(&a) && next.entry(a).or_default().insert(b.clone()) {
            *degree.entry(b).or_default() += 1;
        }
    }
    let mut ready: Vec<_> = degree
        .iter()
        .filter(|(_, d)| **d == 0)
        .map(|(k, _)| k.clone())
        .collect();
    let mut result = BTreeMap::new();
    let mut level = 1;
    while !ready.is_empty() {
        for node in std::mem::take(&mut ready) {
            for child in next.get(&node).into_iter().flatten() {
                if let Some(d) = degree.get_mut(child) {
                    *d -= 1;
                    if *d == 0 {
                        ready.push(child.clone());
                    }
                }
            }
            result.insert(node, level);
        }
        level += 1;
    }
    result
}

#[derive(Ord, PartialOrd, Eq, PartialEq, Clone, Copy)]
struct Mapping {
    position: Option<usize>,
    basis: &'static str,
}

#[derive(Ord, PartialOrd, Eq, PartialEq)]
struct BatchKey<'a> {
    id: u64,
    level: Option<usize>,
    mapped: Mapping,
    review: bool,
    // 兼作遮挡件的杆件有独立就位前提，不与同层的普通杆件共用批次。
    rod_install: Option<&'a str>,
    partial: bool,
}

impl Mapping {
    fn fields(self, route: &Route, row: &mut Value) {
        row["mapping"] = json!(self.basis);
        if let Some(i) = self.position {
            row["operationId"] = json!(route.operations[i].id);
            row["operationName"] = json!(route.operations[i].name);
        }
    }
}

fn mapping(route: &Route, path: &str, hint: Option<usize>, row: Option<u64>) -> Mapping {
    let (position, basis) = match route.registrations.get(path) {
        Some(Registration::At {
            position,
            row: registered,
        }) if row.is_none_or(|r| r == u64::from(*registered)) => (Some(*position), "registered"),
        Some(Registration::At { .. } | Registration::Conflict) => (None, "conflict"),
        Some(Registration::Unverified) => (None, "unverified"),
        None if hint.is_some() => (hint, "nameCandidate"),
        None => (None, "proposed"),
    };
    Mapping { position, basis }
}

fn name_candidates(g: &Value, route: &Route, hints: &mut Vec<Value>) -> Option<usize> {
    let names: Vec<_> = g["targetNames"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut exact = Vec::new();
    for (i, op) in route
        .operations
        .iter()
        .enumerate()
        .filter(|(_, o)| !o.no_new_material)
    {
        if let Some(h) = assembly_materials::group_route::name_hint(op, &names) {
            if h["kind"] == "targetName" {
                exact.push(i);
            }
            hints.push(json!({"kind":"hint","groupId":g["groupId"],"target":g["target"],"operationId":op.id,"operationName":op.name,"basis":h["kind"],"term":h["term"],"operationQualifier":h["operationQualifier"],"targetQualifier":h["targetQualifier"]}));
        }
    }
    match exact.as_slice() {
        [i] if g["basis"] == "headSide" => Some(*i),
        _ => None,
    }
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn path(v: &Value) -> ApiResult<&str> {
    v.as_str()
        .ok_or_else(|| ApiError::internal("装配图缺少实例路径"))
}
fn group_id(v: &Value) -> ApiResult<u64> {
    v["groupId"]
        .as_u64()
        .ok_or_else(|| ApiError::internal("装配图缺少组号"))
}

fn build(c: &graph::Checked, mut stages: Vec<Value>) -> ApiResult<Draft> {
    let route = &c.route;
    let rank = levels(&c.edges);
    let mut installs = BTreeMap::<&str, BTreeSet<u64>>::new();
    let mut shafts = BTreeMap::new();
    let mut blocked = BTreeSet::new();
    let mut constraints = Vec::new();
    let mut issues = BTreeSet::new();
    for e in &c.edges {
        let id = group_id(e)?;
        let (a, b) = (path(&e["before"])?, path(&e["after"])?);
        if matches!(e["routeStatus"].as_str(), Some("conflict" | "inverted"))
            || e["operationCycle"].is_number()
            || e["actionCycle"].is_number()
        {
            let (before, after) = graph::actions(e);
            issues.extend([before, after]);
        }
        if e["relation"] == "placeBeforeTighten" {
            installs.entry(a).or_default().insert(id);
            shafts.insert(b, e);
        } else {
            installs.entry(b).or_default().insert(id);
            blocked.insert(b);
        }
        let mut r = e.clone();
        r["kind"] = json!("dependency");
        constraints.push(r);
    }
    let mut hints = Vec::new();
    let mut targets = BTreeMap::new();
    let mut materials = Vec::new();
    let mut deferred = Vec::new();
    let mut batches = BTreeMap::<BatchKey<'_>, Vec<usize>>::new();
    for g in list(&c.graph["groups"]) {
        let id = group_id(g)?;
        let hint = name_candidates(g, route, &mut hints);
        let eligible = g["basis"] == "headSide";
        if eligible {
            targets.insert(path(&g["target"])?, (g, hint));
        } else {
            deferred.push(json!({"kind":"deferred","groupId":id,"basis":g["basis"],"target":g["target"],"hosts":g["hosts"],"count":g["memberCount"],"warnings":g["warnings"]}));
        }
        for m in list(&g["materials"]) {
            for p in list(&m["occurrences"]) {
                let p = path(p)?;
                let edge = shafts.get(p).copied();
                let level = rank.get(&format!("tighten:{p}")).copied();
                let mut mapped = mapping(
                    route,
                    p,
                    None,
                    (m["status"] == "reliable")
                        .then(|| m["bomRow"].as_u64())
                        .flatten(),
                );
                if !matches!(m["status"].as_str(), Some("reliable" | "candidate")) {
                    mapped = Mapping {
                        position: None,
                        basis: "materialReview",
                    };
                }
                let mut item = json!({"kind":"material","groupId":id,"occurrence":p,"bomRow":m["bomRow"],"status":m["status"],"possibleRows":m["possibleRows"],"level":level,"target":g["target"],"role":if edge.is_some(){"shaft"}else if eligible{"accessory"}else{"deferred"}});
                if let Some(e) = edge {
                    let review = issues.contains(&format!("tighten:{p}"));
                    batches
                        .entry(BatchKey {
                            id,
                            level,
                            mapped,
                            review,
                            rod_install: installs.contains_key(p).then_some(p),
                            partial: e["partial"] == true,
                        })
                        .or_default()
                        .push(materials.len());
                    item["number"] = e["number"].clone();
                    item["access"] = e["access"].clone();
                }
                mapped.fields(route, &mut item);
                materials.push(item);
            }
        }
    }
    for m in list(&c.graph["loose"]) {
        let mut item = m.clone();
        item["kind"] = json!("material");
        item["role"] = json!("unlocated");
        mapping(route, path(&m["occurrence"])?, None, None).fields(route, &mut item);
        materials.push(item);
    }
    let mut steps = Vec::new();
    for (p, ids) in installs {
        let level = rank.get(&format!("install:{p}"));
        let target = targets.get(p);
        let hint = target.and_then(|(_, hint)| *hint);
        let after = blocked.contains(p);
        let check = if after {
            "逐颗核对前置紧固及后续复紧通道，确认后再装入"
        } else {
            "核对方向、承接端和配合面，确认零件身份"
        };
        let mut row = json!({"kind":"step","action":"install","level":level,"occurrence":p,"groups":ids,"targetBomRows":target.map(|(g,_)|&g["targetBomRows"]),"afterTightening":after,"instruction":format!("核对实例 {p} 的安装位置并就位"),"check":check,"routeReview":issues.contains(&format!("install:{p}"))});
        mapping(route, p, hint, None).fields(route, &mut row);
        steps.push(row);
    }
    let mut batch_counts = BTreeMap::<u64, usize>::new();
    for key in batches.keys() {
        *batch_counts.entry(key.id).or_default() += 1;
    }
    for stage in &mut stages {
        if batch_counts.get(&group_id(stage)?).copied() != Some(1)
            && stage["routeRequirement"].is_string()
            && !stage["torque"].is_null()
        {
            stage["torque"] = Value::Null;
            stage["issue"] = json!("splitOrderUnverified");
        }
    }
    for (index, (key, members)) in batches.into_iter().enumerate() {
        let BatchKey {
            id,
            level,
            mapped,
            review,
            rod_install,
            partial,
        } = key;
        let batch = format!("G{id}-B{}", index + 1);
        for &i in &members {
            materials[i]["batch"] = json!(batch);
        }
        let g = list(&c.graph["groups"])
            .find(|g| g["groupId"] == id)
            .ok_or_else(|| ApiError::internal("紧固动作缺少装配组"))?;
        let target = path(&g["target"])?;
        let geometry_review = partial || list(&g["warnings"]).next().is_some();
        let check = if members
            .iter()
            .any(|&i| materials[i]["access"] == "obstructionObserved")
        {
            "复核遮挡件安装时点与复紧通道，逐颗核销"
        } else {
            "核对工具空间、紧固阶段与力矩，逐颗核销"
        };
        let mut row = json!({"kind":"step","action":"tighten","groupId":id,"batch":batch,"level":level,"occurrence":target,"count":members.len(),"split":batch_counts[&id]>1,"instruction":format!("核对 {target} 就位后，仅紧固候选用料中批次 {batch} 的杆件"),"check":check,"routeReview":review,"geometryReview":geometry_review,"partial":partial,"warnings":g["warnings"],"numbered":members.iter().all(|&i|materials[i]["number"].is_number())});
        row["rodInstall"] = json!(rod_install);
        mapped.fields(route, &mut row);
        steps.push(row);
    }
    steps.sort_by_key(|r| {
        (
            r["level"].as_u64().unwrap_or(u64::MAX),
            r["groupId"].as_u64(),
        )
    });
    let mut held = 0;
    let mut held_installs = BTreeSet::new();
    let mut held_batches = BTreeSet::new();
    let batch_by_rod: BTreeMap<_, _> = materials
        .iter()
        .filter_map(|m| Some((m["occurrence"].as_str()?, m["batch"].as_str()?)))
        .collect();
    let mut prerequisites = BTreeMap::<&str, BTreeSet<&str>>::new();
    for e in c
        .edges
        .iter()
        .filter(|e| e["relation"] == "tightenBeforeInstall")
    {
        if let Some(&batch) = batch_by_rod.get(path(&e["before"])?) {
            prerequisites
                .entry(path(&e["after"])?)
                .or_default()
                .insert(batch);
        }
    }
    for step in &mut steps {
        let p = path(&step["occurrence"])?.to_owned();
        let mut reasons = Vec::new();
        if step["level"].is_null() {
            reasons.push("循环或受循环制约");
        }
        if step["routeReview"] == true {
            reasons.push("核对登记先后或循环");
        }
        if step["geometryReview"] == true {
            reasons.push("核对组内警告或未查位置");
        }
        if matches!(
            step["mapping"].as_str(),
            Some("conflict" | "unverified" | "materialReview")
        ) {
            reasons.push("核对物料与登记");
        }
        if step["action"] == "install" {
            let pre = prerequisites.get(p.as_str());
            let waiting = pre.is_some_and(|ids| ids.iter().any(|b| held_batches.contains(*b)));
            if pre.is_some() {
                step["prerequisiteBatches"] = json!(pre);
            }
            if waiting {
                reasons.push("前置紧固暂缓");
            }
            if step["level"].is_null()
                || matches!(step["mapping"].as_str(), Some("conflict" | "unverified"))
                || waiting
            {
                held_installs.insert(p);
            }
        } else {
            if step["rodInstall"]
                .as_str()
                .is_some_and(|rod| held_installs.contains(rod))
            {
                reasons.push("杆件自身就位暂缓");
            }
            if held_installs.contains(&p) {
                reasons.push("被装件就位暂缓");
            }
            if !reasons.is_empty() {
                held_batches.insert(path(&step["batch"])?.to_owned());
            }
        }
        if !reasons.is_empty() {
            held += 1;
            step["hold"] = json!(true);
            step["holdReasons"] = json!(reasons);
        }
    }
    let mut summary = json!({"graph":c.summary,"steps":steps.len(),"heldSteps":held,"levels":rank.values().max(),"installations":steps.iter().filter(|s|s["action"]=="install").count(),"tighteningPositions":shafts.len(),"deferredGroups":deferred.len(),"materialInstances":materials.len(),"stageEvidence":stages.len(),"nameHints":hints.len()});
    let mut rows:Vec<_>=route.operations.iter().enumerate().map(|(i,op)|json!({"kind":"existing","position":i+1,"operationId":op.id,"code":op.code,"operationName":op.name,"noNewMaterial":op.no_new_material})).collect();
    let interfaces = parts::actions(c, &mut steps)?;
    if c.graph["parts"].is_array() {
        summary["insertionTasks"] = json!(parts::queue_len(&interfaces));
    }
    rows.extend(steps);
    rows.extend(interfaces);
    for s in &mut stages {
        s["kind"] = json!("stage");
    }
    rows.extend(stages);
    rows.extend(list(&c.graph["bom"]).cloned().map(|mut r| {
        r["kind"] = json!("bom");
        r
    }));
    rows.extend(hints);
    rows.extend(deferred);
    rows.extend(materials);
    rows.extend(constraints);
    rows.extend(list(&c.graph["reviews"]).cloned());
    Ok(Draft { rows, summary })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operation_scope_keeps_conflict_without_resolved_operations_and_its_group_reviews() {
        let mut rows = vec![
            json!({"kind":"dependency","groupId":1,"routeStatus":"conflict","before":"2","after":"3"}),
            json!({"kind":"review","groupId":1,"occurrence":"4","obstacle":{"occurrence":"5"}}),
            json!({"kind":"review","groupId":2,"occurrence":"6","obstacle":{"occurrence":"7"}}),
            json!({"kind":"material","groupId":1,"occurrence":"3","batch":"G1-B1"}),
            json!({"kind":"step","groupId":1,"occurrence":"2","batch":"G1-B1","hold":true,"holdReasons":["核对物料与登记"]}),
            json!({"kind":"step","groupId":1,"occurrence":"9","batch":"G1-B2"}),
        ];
        let paths = BTreeSet::from(["3".into()]);
        scope_to_operation(&mut rows, "op", Some(&paths));
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0]["routeStatus"], "conflict");
        assert_eq!(rows[1]["obstacle"]["occurrence"], "5");
        assert_eq!(rows[3]["holdReasons"][0], "核对物料与登记");
    }

    #[test]
    fn held_predecessor_only_blocks_the_rod_it_obstructs() -> ApiResult<()> {
        let group = |id: u64, target: &str, rods: &[&str]| json!({"groupId":id,"target":target,"basis":"headSide","materials":[{"status":"candidate","occurrences":rods}]} );
        let place = |g: u64, target: &str, rod: &str| json!({"relation":"placeBeforeTighten","groupId":g,"before":target,"after":rod});
        let block = |g: u64, a: &str, b: &str| json!({"relation":"tightenBeforeInstall","groupId":g,"before":a,"after":b});
        let mut prior = group(0, "10", &["1"]);
        prior["warnings"] = json!(["diameterConflict"]);
        let graph = graph::Checked {
            id: String::new(),
            summary: json!({}),
            route: Route {
                operations: vec![],
                registrations: Default::default(),
                paths_by_operation: Default::default(),
                summary: json!({}),
            },
            edges: vec![
                place(0, "10", "1"),
                place(1, "11", "2"),
                block(0, "1", "3"),
                block(1, "2", "4"),
                place(2, "12", "3"),
                place(2, "12", "4"),
            ],
            graph: json!({"groups":[prior,group(1,"11",&["2"]),group(2,"12",&["3","4"])]}),
        };
        let draft = build(
            &graph,
            vec![
                json!({"groupId":2,"stage":"initial","routeRequirement":"cross","torque":{"value":8,"unit":"Nm"}}),
            ],
        )?;
        let batches: Vec<_> = draft
            .rows
            .iter()
            .filter(|r| r["action"] == "tighten" && r["groupId"] == 2)
            .collect();
        assert_eq!(batches.len(), 2);
        for (rod, held) in [("3", true), ("4", false)] {
            assert!(
                batches.iter().any(|r| r["rodInstall"] == rod
                    && r["level"] == 4
                    && (r["hold"] == true) == held)
            );
        }
        assert!(draft.rows.iter().any(|r| r["kind"] == "stage"
            && r["torque"].is_null()
            && r["issue"] == "splitOrderUnverified"));
        Ok(())
    }
}
