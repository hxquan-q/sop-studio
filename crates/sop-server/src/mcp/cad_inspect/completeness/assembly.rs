//! 按完整实例合并轴向命中的孔段。宿主顺序、孔径和杆头只提供装配对象线索。
use super::*;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Key<'a> {
    hosts: Vec<&'a str>,
    target: Option<&'a str>,
    receiver: Option<&'a str>,
    basis: &'static str,
    direction: [i64; 3],
}

#[derive(Default)]
struct Bundle<'a> {
    members: BTreeMap<&'a str, Vec<usize>>,
    points: Vec<[f64; 3]>,
    point_paths: Vec<&'a str>,
    example: &'a str,
    warnings: BTreeSet<&'static str>,
}

fn key<'a>(ids: &[usize], sites: &[Site<'a>], shaft: bool) -> Key<'a> {
    let first = &sites[ids[0]];
    let axis = first.stack.axis.map(|x| x * first.sign);
    let mut layers = Vec::new();
    let mut signs = BTreeSet::new();
    let mut uncertain = false;
    let mut tight = BTreeSet::new();
    let mut clear = BTreeSet::new();
    for &i in ids {
        let s = &sites[i];
        let dot: f64 = axis.iter().zip(s.stack.axis).map(|(a, b)| a * b).sum();
        let delta = [0, 1, 2].map(|k| s.point()[k] - first.point()[k]);
        let along = axis.iter().zip(delta).map(|(v, d)| v * d).sum::<f64>();
        let offset = axis
            .iter()
            .zip(delta)
            .map(|(v, d)| (d - v * along).powi(2))
            .sum::<f64>();
        if let Some(dir) = s.direction {
            signs.insert((f64::from(dir) * s.sign * dot).round() as i8);
        }
        let diameter = s.rods.first().and_then(|r| r["diameterMm"].as_f64());
        uncertain |= dot.abs() < 1. - 1e-6
            || offset > 0.1_f64.powi(2)
            || !s.comparable
            || s.rods.len() > 1
            || (shaft && diameter.is_none());
        let base: f64 = axis.iter().zip(s.stack.start).map(|(a, b)| a * b).sum();
        for &idx in &s.host_indices {
            let l = &s.stack.layers[idx];
            let path = s.paths[idx];
            let mut ends = l.t.map(|t| um(base + dot * t));
            ends.sort_unstable();
            layers.push((ends[0], ends[1], path));
            if let Some(d) = diameter {
                if l.d_mm + 0.001 < d {
                    tight.insert(path);
                } else {
                    clear.insert(path);
                }
            }
        }
    }
    let mut hosts: Vec<_> = layers
        .iter()
        .map(|l| l.2)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut target = None;
    let mut receiver = None;
    let mut basis = "undetermined";
    let sign = if signs.len() == 1 {
        f64::from(*signs.first().unwrap_or(&1))
    } else {
        1.
    };
    if !shaft {
        basis = "accessoryOnly";
    } else if uncertain || signs.len() > 1 {
        basis = "ambiguousGeometry";
    } else if hosts.len() == 1 {
        basis = "singleHost";
    } else if hosts.len() > 1 {
        // 只从杆头一端的唯一首层推测被装件。轴段重叠或反向时不推断承接端。
        if signs.len() == 1 {
            let entry = |l: &(i64, i64, &str)| if sign > 0. { l.0 } else { -l.1 };
            layers.sort_by_key(entry);
            let near = layers[0];
            let exit = if sign > 0. { near.1 } else { -near.0 };
            if !layers.iter().any(|l| l.2 != near.2 && entry(l) < exit - 1)
                && !tight.contains(near.2)
            {
                target = Some(near.2);
                basis = "headSide";
            }
        }
        // 两个宿主间仅一侧的孔径容纳此杆径时，保留尺寸线索；不据此认定螺纹或支承。
        if tight.len() == 1 {
            let far = tight.first().copied();
            if hosts.len() == 2 && target.is_none() && signs.is_empty() {
                target = hosts
                    .iter()
                    .copied()
                    .find(|p| Some(*p) != far && clear.contains(p));
                if target.is_some() {
                    basis = "diameterContrast";
                }
            }
            if target.is_some() && target != far {
                receiver = far;
            }
        }
    }
    if let Some(t) = target {
        hosts.sort_by_key(|p| *p != t);
    }
    Key {
        hosts,
        target,
        receiver,
        basis,
        direction: axis.map(|x| (x * sign * 1e6).round() as i64),
    }
}

pub(super) fn host_labels<'a>(
    scene: &'a SceneBodies,
    record: Option<&'a IngestRecord>,
) -> BTreeMap<&'a str, (Vec<u32>, Vec<&'a str>)> {
    let mut labels = BTreeMap::new();
    for (path, name) in scene.components() {
        labels.insert(path, (vec![], vec![name]));
    }
    if let Some(record) = record {
        for line in &record.bom {
            for (candidate, contested) in ranked_candidates(record, line.row) {
                if cad_choice::reliable(candidate, contested)
                    && let Some((rows, names)) = labels.get_mut(candidate.occurrence_id.as_str())
                {
                    rows.push(line.row);
                    names.push(&line.name);
                }
            }
        }
    }
    labels
}

fn material_key(path: &str, links: &BTreeMap<&str, Vec<&Value>>) -> (Option<u32>, &'static str) {
    let Some(rows) = links.get(path) else {
        return (None, "unresolved");
    };
    let [item] = rows.as_slice() else {
        return (None, "contested");
    };
    let row = item["bomRow"].as_u64().map(|n| n as u32);
    let status = match item["status"].as_str() {
        Some("contested") => "contested",
        _ if item["review"].as_array().is_some_and(|v| !v.is_empty()) => "conflict",
        Some("reliable") => "reliable",
        Some("candidate") => "candidate",
        _ => "conflict",
    };
    (row, status)
}

// 同组扭矩查表只接受全部杆件指向同一明确规格行；附件不参与公称直径判断。
fn shaft_spec(
    paths: &[&str],
    links: &BTreeMap<&str, Vec<&Value>>,
    record: Option<&IngestRecord>,
) -> Option<(u32, f64)> {
    let mut shared = None;
    for path in paths {
        let (row, status) = material_key(path, links);
        let row = row?;
        if !matches!(status, "candidate" | "reliable") || shared.is_some_and(|r| r != row) {
            return None;
        }
        shared = Some(row);
    }
    let row = shared?;
    let line = record?.bom.iter().find(|line| line.row == row)?;
    let spec = specification::Spec::bom(line)?;
    matches!(spec.role, Role::Screw | Role::ScrewAssembly | Role::Bolt)
        .then_some((row, spec.diameter_mm))
}

pub(super) fn page(
    sites: &[Site<'_>],
    matches: &materials::Matches,
    scene: &SceneBodies,
    record: Option<&IngestRecord>,
    query: InventoryQuery,
    skipped: usize,
) -> Result<Value, RenderError> {
    let filter = query.bom_row;
    let mut shafts: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut parts: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (id, s) in sites.iter().enumerate() {
        for path in s.rods.iter().filter_map(|v| v["occurrence"].as_str()) {
            shafts.entry(path).or_default().push(id);
        }
        if !s.host_paths.is_empty() || !s.rods.is_empty() {
            for &path in &s.part_paths {
                parts.entry(path).or_default().push(id);
            }
        }
    }
    let mut bundles: BTreeMap<Key<'_>, Bundle<'_>> = BTreeMap::new();
    let mut owner = HashMap::new();
    for (&path, ids) in &shafts {
        let group = bundles.entry(key(ids, sites, true)).or_default();
        if group.members.is_empty() {
            group.example = path;
        }
        group.points.push(sites[ids[0]].point());
        group.point_paths.push(path);
        group.members.insert(path, ids.clone());
        for &i in ids {
            let s = &sites[i];
            if s.rods.len() == 1 {
                owner.insert(i, path);
            }
            if s.rods.len() > 1 {
                group.warnings.insert("multipleShafts");
            }
            if s.rods.iter().any(|r| r["diameterConflict"] == true) {
                group.warnings.insert("diameterConflict");
            }
            if s.direction.is_none() {
                group.warnings.insert("unverifiedDirection");
            }
        }
    }
    for (path, ids) in parts {
        if shafts.contains_key(path) {
            continue;
        }
        let sole = owner.get(&ids[0]).filter(|p| {
            ids.iter()
                .all(|i| owner.get(i) == Some(*p) && sites[*i].shaft_accessories.contains(path))
        });
        let group = if let Some(rod) = sole {
            bundles.entry(key(&shafts[rod], sites, true)).or_default()
        } else {
            let g = bundles.entry(key(&ids, sites, false)).or_default();
            if g.members.is_empty() {
                g.example = path;
            }
            g.points.push(sites[ids[0]].point());
            g.point_paths.push(path);
            g.warnings.insert("noUniqueShaft");
            g
        };
        group.members.insert(path, ids);
    }
    let mut links: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for item in matches.by_row.values().flatten() {
        if let Some(p) = item["occurrence"].as_str() {
            links.entry(p).or_default().push(item);
        }
    }
    let labels = host_labels(scene, record);
    let mut rows = Vec::new();
    let mut grouped = BTreeSet::new();
    let mut target_count = 0;
    // 先建整机索引。按物料筛选后，遮挡件所在的组可能不在本页。
    let mut host_groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (id, (key, group)) in bundles.into_iter().enumerate() {
        for path in &key.hosts {
            host_groups.entry(path).or_default().push(id);
        }
        grouped.extend(group.members.keys().copied());
        if let Some(row) = filter
            && !group.members.keys().any(|p| {
                matches
                    .by_path
                    .get(*p)
                    .is_some_and(|rows| rows.contains(&row))
            })
        {
            continue;
        }
        let mut counts: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for &path in group.members.keys() {
            let (row, status) = material_key(path, &links);
            // 无唯一物料行时不把不同规格的未识别件合为一种用料。
            counts
                .entry((row, status, row.is_none().then_some(path)))
                .or_default()
                .push(path);
        }
        let mut materials = Vec::new();
        for ((row, status, path), paths) in counts {
            let mut item =
                json!({"bomRow":row,"status":status,"quantity":paths.len(),"occurrences":paths});
            if let Some(rows) = path.and_then(|path| matches.by_path.get(path)) {
                item["possibleRows"] = json!(rows);
            }
            if matches!(status, "contested" | "conflict") {
                let mut reviews = Vec::new();
                for p in paths {
                    for entry in links.get(p).into_iter().flatten() {
                        if entry["review"].as_array().is_some_and(|v| !v.is_empty()) {
                            reviews.push(json!({"occurrence":p,"bomRow":entry["bomRow"],"reasons":entry["review"]}));
                        }
                    }
                }
                if !reviews.is_empty() {
                    item["reviews"] = json!(reviews);
                }
            }
            materials.push(item);
        }
        let (target_rows, names) = key
            .target
            .and_then(|t| labels.get(t))
            .cloned()
            .unwrap_or_default();
        let ids: BTreeSet<_> = group.members.values().flatten().copied().collect();
        let direction = key.direction.map(|v| v as f64 / 1e6);
        if key.target.is_some() {
            target_count += 1;
        }
        let members = group.members.keys().copied().collect::<Vec<_>>();
        let spec = shaft_spec(&group.point_paths, &links, record);
        let point_limit = if query.graph { group.points.len() } else { 999 };
        let mut row = json!({"kind":"assemblyGroup","groupId":id,"hosts":key.hosts,"target":key.target,"receiverCandidate":key.receiver,"basis":key.basis,
            "targetBomRows":target_rows,"targetNames":names,"materials":materials,"shaftBomRow":spec.map(|v|v.0),"nominalDiameterMm":spec.map(|v|v.1),"memberCount":members.len(),"members":members,"siteCount":ids.len(),"sites":ids.iter().take(12).collect::<Vec<_>>(),
            "exampleFastener":group.example,"viewDirection":direction,"pointCount":group.points.len(),"points":group.points.iter().take(point_limit).collect::<Vec<_>>(),"pointOccurrences":group.point_paths.iter().take(point_limit).collect::<Vec<_>>(),"warnings":group.warnings});
        if group
            .points
            .iter()
            .map(|p| p.map(um))
            .collect::<BTreeSet<_>>()
            .len()
            < group.points.len()
            && let Some(warnings) = row["warnings"].as_array_mut()
        {
            warnings.push(json!("coincidentPoints"));
        }
        rows.push(row);
    }
    let unlocated = matches
        .by_path
        .keys()
        .filter(|p| !grouped.contains(p.as_str()))
        .count();
    let mut page = if query.graph {
        let loose = matches
            .by_path
            .iter()
            .filter(|(p, _)| !grouped.contains(p.as_str()))
            .map(|(p, possible)| {
                let (row, status) = material_key(p, &links);
                json!({"occurrence":p,"bomRow":row,"status":status,"possibleRows":possible})
            })
            .collect::<Vec<_>>();
        let mut bom = Vec::new();
        for line in record
            .into_iter()
            .flat_map(|r| &r.bom)
            .filter(|l| specification::bom_role(l).is_some())
        {
            let expected = match line.qty_product {
                Some(sop_model::Quantity::Count { value }) => Some(value as usize),
                _ => None,
            };
            let entries = matches.by_row.get(&line.row).map_or(&[][..], Vec::as_slice);
            let matching = materials::summary(line, entries, expected);
            bom.push(json!({"bomRow":line.row,"expected":expected,"observed":entries.len(),"delta":matching["deltaVsExpected"],"contested":matching["contested"],"conflicts":matching["conflicts"],"reliable":matching["reliable"],"unlocated":matching["unlocated"]}));
        }
        json!({"items":rows,"loose":loose,"bom":bom})
    } else {
        chunk(rows, query.offset)
    };
    page["kind"] = json!("assemblyGroups");
    page["hostGroups"] = json!(host_groups);
    page["bomRow"] = json!(filter);
    page["summary"] = json!({"groupedInstances":grouped.len(),"unlocatedMatches":unlocated,"targetCandidateGroups":target_count,"skippedInputs":skipped});
    page["note"] = json!(
        "按完整实例去重，按相同宿主组合与轴向归组。被装件与承接端均为候选；孔径差不能证明螺纹、支承或实际紧固。数量是模型观察量，不是已批准的工序投料。点位不是紧固顺序。"
    );
    Ok(page)
}
