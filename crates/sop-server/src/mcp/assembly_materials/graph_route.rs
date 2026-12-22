use super::*;

#[derive(serde::Serialize)]
pub(in crate::mcp) enum Registration {
    At { position: usize, row: u32 },
    Unverified,
    Conflict,
}

fn check_rows(record: &IngestRecord, registrations: &mut HashMap<String, Registration>) {
    // 只用可靠匹配反证已有登记，不能把整行 BOM 候选当作本工序的实例。
    for line in &record.matches.lines {
        let mismatch = |c: &MatchCandidate| matches!(registrations.get(&c.occurrence_id), Some(Registration::At { row, .. }) if *row != line.row);
        if !line
            .candidates
            .iter()
            .any(|c| cad_choice::reliable(c, false) && mismatch(c))
        {
            continue;
        }
        for (c, contested) in ranked_candidates(record, line.row) {
            if cad_choice::reliable(c, contested)
                && let Some(entry) = registrations.get_mut(&c.occurrence_id)
                && matches!(entry, Registration::At { row, .. } if *row != line.row)
            {
                *entry = Registration::Conflict;
            }
        }
    }
}

pub(in crate::mcp) struct Route {
    pub operations: Vec<sop_model::Operation>,
    pub registrations: std::collections::BTreeMap<String, Registration>,
    pub paths_by_operation: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    pub summary: Value,
}

pub(in crate::mcp) fn check(
    store: &Store,
    ctx: &Ctx,
    edges: &mut [Value],
) -> sop_store::Result<Route> {
    let pid = ctx.project()?;
    ctx.still_open(store)?;
    let project = store.project(pid)?;
    let route: Vec<_> = project
        .route
        .iter()
        .filter(|op| may_read(&ctx.role, &op.id))
        .collect();
    let positions: HashMap<_, _> = route
        .iter()
        .enumerate()
        .filter(|(_, op)| {
            !op.no_new_material
                && !matches!(op.kind, OperationKind::Inspection | OperationKind::Testing)
        })
        .map(|(i, op)| (op.id.as_str(), i))
        .collect();
    let record = ingest(store, pid)?;
    let mut registrations = HashMap::new();
    let mut paths_by_operation =
        std::collections::BTreeMap::<_, std::collections::BTreeSet<_>>::new();
    for page in store.pages(pid)? {
        let Some(&position) = positions.get(page.operation_id.as_str()) else {
            continue;
        };
        let mut direct = page
            .materials
            .iter()
            .filter(|m| matches!(m.role, MaterialRole::Direct) && !m.occurrences.is_empty())
            .peekable();
        if direct.peek().is_none() {
            continue;
        }
        let drafts = store.page_drafts(pid, &page.id)?;
        for material in direct {
            if designation_draft(drafts.iter().map(|d| &d.target), &material.part_no) {
                continue;
            }
            let row = record
                .as_ref()
                .and_then(|r| archived_material(r, material))
                .map(|line| line.row);
            for path in registered_paths(material) {
                paths_by_operation
                    .entry(page.operation_id.clone())
                    .or_default()
                    .insert(path.clone());
                registrations
                    .entry(path)
                    .and_modify(|r| *r = Registration::Conflict)
                    .or_insert(match row {
                        Some(row) => Registration::At { position, row },
                        None => Registration::Unverified,
                    });
            }
        }
    }
    if let Some(record) = &record {
        check_rows(record, &mut registrations);
    }
    for edge in edges {
        let [before, after] = ["before", "after"]
            .map(|key| edge[key].as_str().and_then(|path| registrations.get(path)));
        for (key, entry) in [("beforeOperation", before), ("afterOperation", after)] {
            if let Some(Registration::At { position, .. }) = entry {
                let op = route[*position];
                edge[key] = json!({"id":op.id,"code":op.code,"name":op.name});
            } else if let Some(fields) = edge.as_object_mut() {
                fields.remove(key);
            }
        }
        edge["routeStatus"] = json!(order(before, after));
    }
    let summary = json!({
        "scope": if matches!(ctx.role, SeatRole::Main) { "project" } else { "assigned" },
        "readableOperations": route.len(),
        "registeredInstances": registrations.len(),
        "conflictingInstances": registrations.values().filter(|v| matches!(v, Registration::Conflict)).count(),
    });
    Ok(Route {
        operations: route.into_iter().cloned().collect(),
        registrations: registrations.into_iter().collect(),
        paths_by_operation,
        summary,
    })
}

pub(in crate::mcp) fn order(
    before: Option<&Registration>,
    after: Option<&Registration>,
) -> &'static str {
    use Registration::{At, Conflict};
    match (before, after) {
        (Some(Conflict), _) | (_, Some(Conflict)) => "conflict",
        (Some(At { position: a, .. }), Some(At { position: b, .. })) => match a.cmp(b) {
            std::cmp::Ordering::Greater => "inverted",
            std::cmp::Ordering::Equal => "sameOperation",
            std::cmp::Ordering::Less => "inOrder",
        },
        _ => "unresolved",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sop_model::{ModelRef, Operation, SourceKind, SubAgentState, UserMessage};

    fn operation(id: &str, kind: OperationKind) -> Operation {
        Operation {
            id: id.into(),
            code: id.into(),
            name: format!("工序{id}"),
            kind,
            no_new_material: false,
            key_station: false,
            state: WorkState::Draft,
        }
    }

    fn page(id: &str, paths: &[&str]) -> serde_json::Result<Page> {
        serde_json::from_value(json!({
            "id":id,"operationId":id,"sheetName":id,"layoutId":"layout",
            "header":{"product":"","operationCode":id,"operationName":"","hsf":false,"esd":false,"keyStation":false},
            "materials":[{"seq":1,"partNo":"P1","name":"件","role":{"kind":"direct"},
                "qtyPage":{"kind":"count","value":paths.len()},"occurrences":paths,"sources":[]}],
            "steps":[],"mutualCheck":[],"selfCheck":[],"notes":[],"technicalRequirements":[],
            "parameters":[],"tools":[],"panels":[],"callouts":[],"overrides":[],
            "document":{"number":"","templateNo":"","page":1,"pages":1},"signoff":{},"history":[]
        }))
    }

    fn edge(before: &str, after: &str) -> Value {
        json!({"kind":"precedence","relation":"tightenBeforeInstall","before":before,"after":after})
    }

    #[test]
    fn only_visible_direct_registrations_determine_route_order()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let mut store = Store::open(root.path().join("data"))?;
        let mut project = store.open_folder(&root.path().join("input").to_string_lossy())?;
        project.route = vec![
            operation("Z", OperationKind::Assembly),
            operation("I", OperationKind::Inspection),
            operation("T", OperationKind::Testing),
            operation("N", OperationKind::Assembly),
            operation("A", OperationKind::Assembly),
        ];
        project.route[3].no_new_material = true;
        let source = Source {
            kind: SourceKind::Bom,
            reference: "第 1 行".into(),
            note: None,
        };
        let mut a = page("A", &["2/5", "2/6", "2/7", "2/8"])?;
        a.materials[0].sources.push(source.clone());
        let mut restated = a.materials[0].clone();
        restated.role = MaterialRole::Restated {
            from_operation: "Z".into(),
        };
        restated.occurrences = vec!["2/3".into()];
        a.materials.push(restated);
        let mut z = page("Z", &["2/3", "2/7"])?;
        z.materials[0].sources.push(source.clone());
        let mut unverified = z.materials[0].clone();
        unverified.seq = 2;
        unverified.sources.clear();
        unverified.occurrences = vec!["2/9".into()];
        z.materials.push(unverified);
        let pages = [
            a,
            page("I", &["2/3"])?,
            page("T", &["2/3"])?,
            page("N", &["2/3"])?,
            z,
        ];
        store.put_project(&project, &pages)?;
        let dir = store.project_dir(&project.id)?;
        std::fs::create_dir_all(&dir)?;
        let candidate = |path: &str| {
            json!({
                "occurrenceId":path,"path":[],"bodyCount":1,"rank":1,
                "basis":{"kind":"drawing","drawingNo":"D","needsConfirmation":false}
            })
        };
        let record = json!({
            "sources":[],"allocations":[],"findings":[],
            "bom":[
                {"row":1,"sequence":"1","partNo":"P1","name":"件","unit":"件","keyMaterial":false,"source":source},
                {"row":2,"sequence":"2","partNo":"P2","name":"件","unit":"件","keyMaterial":false,"source":source}
            ],
            "matches":{"unmatchedOccurrences":[],"lines":[
                {"row":1,"candidates":[candidate("3/5")]},
                {"row":2,"candidates":[candidate("2/8")]}
            ]}
        });
        std::fs::write(dir.join("ingest.json"), serde_json::to_vec(&record)?)?;
        let model = ModelRef {
            provider_id: "local".into(),
            model: "fixture".into(),
        };
        let chat = store.create_conversation(
            "检查",
            Some(&project.id),
            ChatMode::Dispatch,
            model.clone(),
        )?;
        store.start_turn(
            &chat.id,
            UserMessage {
                text: "工序顺序".into(),
                mentions: vec![],
                focus: None,
                attachments: vec![],
            },
            ChatMode::Dispatch,
            model,
        )?;
        let mut ctx = Ctx::resolve(&store, &chat.id, SeatRole::Main)?;
        let mut edges = [
            edge("2/5", "2/3"),
            edge("2/3", "2/5"),
            edge("2/5", "2/6"),
            edge("2/5", "3/5"),
            edge("2/7", "2/5"),
            edge("2/8", "2/5"),
            edge("2/9", "2/5"),
        ];
        edges[1]["relation"] = json!("placeBeforeTighten");
        let summary = check(&store, &ctx, &mut edges)?.summary;
        assert_eq!(summary["scope"], "project");
        assert_eq!(summary["registeredInstances"], 6);
        assert_eq!(summary["conflictingInstances"], 2);
        assert_eq!(edges[5]["routeStatus"], "conflict");
        assert_eq!(edges[6]["routeStatus"], "unresolved");
        assert!(edges[6].get("beforeOperation").is_none());
        assert_eq!(edges[6]["afterOperation"]["id"], "A");
        assert_eq!(edges[0]["routeStatus"], "inverted");
        assert_eq!(
            edges[0]["afterOperation"],
            json!({"id":"Z","code":"Z","name":"工序Z"})
        );
        assert_eq!(edges[1]["routeStatus"], "inOrder");
        assert_eq!(edges[2]["routeStatus"], "sameOperation");
        assert_eq!(edges[3]["routeStatus"], "unresolved");
        assert!(edges[3].get("afterOperation").is_none());
        assert_eq!(edges[4]["routeStatus"], "conflict");
        assert!(edges[4].get("beforeOperation").is_none());

        ctx.role = SeatRole::Sub(SubAgentInfo {
            id: "sub".into(),
            turn_id: ctx.turn_id.clone(),
            task_id: "task".into(),
            scope: SubAgentScope::Review {
                operation_ids: vec!["A".into()],
            },
            brief: String::new(),
            state: SubAgentState::Running,
        });
        let summary = check(&store, &ctx, &mut edges)?.summary;
        assert_eq!(
            summary,
            json!({"scope":"assigned","readableOperations":1,"registeredInstances":4,"conflictingInstances":1})
        );
        assert_eq!(edges[0]["routeStatus"], "unresolved");
        assert!(edges[0].get("afterOperation").is_none());
        assert!(edges[1].get("beforeOperation").is_none());
        assert_eq!(edges[4]["routeStatus"], "sameOperation");
        Ok(())
    }
}
