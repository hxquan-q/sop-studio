//! 只在同一组实际宿主的重复孔位间比较；单独的空孔没有装配预期。
use super::*;
use sop_ingest::fastener::Role;
use std::collections::{BTreeMap, BTreeSet};

mod assembly;
mod inventory;
mod materials;
mod parts;

// 与孔层核对相同的 0.001 mm 分辨率。反向描述同一孔串时也按同一世界方向排序。
fn um(x: f64) -> i64 {
    (x * 1000.).round() as i64
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Pattern<'a> {
    axis: [i64; 3],
    // 起止平面、世界实体和直径；不把可拆的附件作为宿主。
    hosts: Vec<(i64, i64, &'a str, i64)>,
}

#[derive(Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Part {
    role: Role,
    bom_row: Option<u32>,
    // 在第几个宿主之后。保留同种附件重复出现和不同附件的顺序。
    after_hosts: usize,
}

struct Site<'a> {
    stack: &'a Stack,
    paths: Vec<&'a str>,
    rods: Vec<Value>,
    parts: Vec<Part>,
    part_paths: Vec<&'a str>,
    shaft_accessories: HashSet<&'a str>,
    host_paths: Vec<&'a str>,
    host_indices: Vec<usize>,
    sign: f64,
    direction: Option<i8>,
    pattern: Option<Pattern<'a>>,
    comparable: bool,
}

impl Site<'_> {
    fn rod(&self) -> Option<&str> {
        self.rods.first()?["occurrence"].as_str()
    }

    fn reference(&self) -> bool {
        self.pattern.is_some()
            && self.comparable
            && self.rods.len() == 1
            && self.rods[0]["coversHosts"] == true
            && self.rods[0]["diameterConflict"] == false
            && matches!(
                self.rods[0]["role"].as_str(),
                Some("screw" | "bolt" | "screwAssembly" | "stud")
            )
    }

    fn point(&self) -> [f64; 3] {
        [0, 1, 2].map(|i| (self.stack.start[i] + self.stack.end[i]) * 0.5)
    }

    fn axis_foot(&self) -> [i64; 3] {
        let p = self.stack.start;
        let a = self.stack.axis;
        let t =
            a.iter().zip(p).map(|(a, b)| a * b).sum::<f64>() / a.iter().map(|x| x * x).sum::<f64>();
        [0, 1, 2].map(|i| um(p[i] - t * a[i]))
    }

    fn row(&self, id: usize) -> Value {
        let mut focus = self.paths.clone();
        focus.extend(self.rods.iter().filter_map(|r| r["occurrence"].as_str()));
        focus.sort_unstable();
        focus.dedup();
        let diameter = self.stack.layers.iter().map(|l| l.d_mm).fold(0., f64::max);
        let axis = self.stack.axis.map(|x| x * self.sign);
        json!({"kind":"site","site":id,"source":if self.stack.layers.len()==1 {"singleBore"}else{"stack"},"start":self.stack.start,"point":self.point(),"axis":axis,
            "focus":focus,"spanMm":(diameter*10.).max(24.),"shafts":self.rods,"accessories":self.parts,
            "accessoryOccurrences":self.part_paths,"hosts":self.host_paths,
            "direction":self.direction,"status":if self.rods.is_empty(){"noRecognizedShaft"}else if self.reference(){"shaftObserved"}else{"unverifiedShaft"}})
    }
}

fn site<'a>(
    stack: &'a Stack,
    scene: &'a SceneBodies,
    groups: &fasteners::Groups,
    unchecked: &HashSet<&str>,
) -> Result<Site<'a>, RenderError> {
    let mut paths = Vec::new();
    let mut comparable = stack.layers.len() <= fit::MAX_LAYERS;
    let mut hosts = Vec::new();
    let mut accessories = Vec::new();
    let mut host_indices = Vec::new();
    let sign = if stack
        .axis
        .iter()
        .find(|x| x.abs() > 1e-6)
        .is_some_and(|x| *x < 0.)
    {
        -1.
    } else {
        1.
    };
    let axis = stack.axis.map(|x| x * sign);
    let base: f64 = axis.iter().zip(stack.start).map(|(a, b)| a * b).sum();
    for (i, l) in stack.layers.iter().enumerate() {
        let path = scene.occurrence(&l.body)?;
        paths.push(path);
        comparable &=
            l.slot.is_none() && !unchecked.contains(l.body.as_str()) && !groups.conflicted(path);
        let mut t = l.t.map(|x| um(base + sign * x));
        t.sort_unstable();
        match groups.role(path) {
            Some(role @ (Role::Washer | Role::Nut | Role::Spacer)) => {
                accessories.push((t[0], t[1], role, path))
            }
            Some(_) => comparable = false,
            None => {
                hosts.push((t[0], t[1], l.body.as_str(), um(l.d_mm)));
                host_indices.push(i);
            }
        }
    }
    hosts.sort_unstable();
    accessories.sort_by_key(|p| (p.0, p.1));
    let mut seen = HashSet::new();
    let mut parts = Vec::new();
    let mut part_paths = Vec::new();
    host_indices.sort_by_key(|i| um(sign * stack.layers[*i].t[usize::from(sign < 0.)]));
    let host_paths = host_indices.iter().map(|i| paths[*i]).collect();
    for &(start, _, role, path) in &accessories {
        if seen.insert(path) {
            part_paths.push(path);
            parts.push(Part {
                role,
                bom_row: groups.bom_row(path),
                after_hosts: hosts.iter().filter(|h| h.0 < start).count(),
            });
        }
    }
    let pattern = (comparable && !hosts.is_empty()).then_some(Pattern {
        axis: axis.map(|x| (x * 1e6).round() as i64),
        hosts,
    });
    let mut rods = Vec::new();
    let mut shaft_accessories = HashSet::new();
    let mut direction = None;
    for c in groups.match_stack(stack, &HashSet::new()).candidates {
        let path = c["occurrence"]
            .as_str()
            .ok_or_else(|| RenderError::Protocol("杆件路径缺失".into()))?;
        let segments = c["segments"]
            .as_array()
            .ok_or_else(|| RenderError::Protocol("缺少杆段".into()))?;
        let covers = |s: &Value| {
            !host_indices.is_empty()
                && s["overlaps"].as_array().is_some_and(|v| {
                    host_indices
                        .iter()
                        .all(|i| v.iter().any(|e| e["layer"] == *i))
                })
        };
        let mut through = segments.iter().filter(|s| covers(s));
        let segment = through.next().filter(|_| through.next().is_none());
        // 同串不代表杆端到达附件；只采信覆盖宿主的同一杆段与附件层的正重叠。
        if let Some(overlaps) = segment.and_then(|s| s["overlaps"].as_array()) {
            for overlap in overlaps {
                if let Some(i) = overlap["layer"].as_u64()
                    && let Some(&p) = paths.get(i as usize)
                    && seen.contains(p)
                {
                    shaft_accessories.insert(p);
                }
            }
        }
        if let Some(body) = segment.and_then(|s| s["body"].as_str()) {
            comparable &= !unchecked.contains(body);
            if matches!(
                groups.role(path),
                Some(Role::Screw | Role::Bolt | Role::ScrewAssembly)
            ) {
                direction =
                    joint::head_direction(groups.profile(stack, body)).map(|d| (d * sign) as i8);
            }
        }
        rods.push(json!({"occurrence":path,"role":c["identity"]["role"],"bomRow":c["identity"]["bom"]["row"],
            "coversHosts":segment.is_some(),"diameterConflict":c["diameterConflict"],"diameterMm":segment.map(|s|&s["diameterMm"])}));
    }
    if rods.len() != 1 {
        direction = None;
    }
    Ok(Site {
        stack,
        paths,
        rods,
        parts,
        part_paths,
        shaft_accessories,
        host_paths,
        host_indices,
        sign,
        direction,
        pattern,
        comparable,
    })
}

fn compare(sites: &[Site<'_>], ids: &[usize], rows: &mut [Value]) -> (usize, usize) {
    let refs: Vec<_> = ids
        .iter()
        .copied()
        .filter(|i| sites[*i].reference())
        .collect();
    let Some(&first) = refs.first() else {
        return (0, 0);
    };
    let exemplar = &sites[first].rods[0];
    let mut shafts = HashSet::new();
    // 同一杆跨多串、同轴重复、不同类型或规格混用都不构成独立一致的参照。
    let mut positions = HashSet::new();
    if refs.len() < 2
        || !ids.iter().all(|i| positions.insert(sites[*i].axis_foot()))
        || !refs.iter().all(|i| {
            let s = &sites[*i];
            let r = &s.rods[0];
            shafts.insert(s.rod())
                && r["role"] == exemplar["role"]
                && r["bomRow"] == exemplar["bomRow"]
                && r["diameterMm"].as_f64().map(um) == exemplar["diameterMm"].as_f64().map(um)
        })
    {
        return (0, 0);
    }
    let mut total = 0;
    let mut compared = 0;
    for &i in ids {
        let s = &sites[i];
        let peers = || refs.iter().copied().filter(|j| *j != i);
        let n = refs.len() - usize::from(s.reference());
        if n < 2 || !s.comparable || (!s.rods.is_empty() && !s.reference()) {
            continue;
        }
        let Some(first) = peers().next() else {
            continue;
        };
        let other = &sites[first];
        compared += 1;
        let mut reasons = Vec::new();
        if s.rods.is_empty() {
            reasons.push("missingShaftCandidate");
        }
        if s.reference() && s.parts != other.parts && peers().all(|j| sites[j].parts == other.parts)
        {
            reasons.push("accessoryDifference");
        }
        if s.direction.is_some()
            && other.direction.is_some()
            && s.direction != other.direction
            && peers().all(|j| sites[j].direction == other.direction)
        {
            reasons.push("reversedCandidate");
        }
        if reasons.is_empty() {
            continue;
        }
        total += 1;
        rows[i]["review"] = json!({"reasons":reasons,"referenceCount":n,"examples":peers().take(2).map(|j|json!({"site":j,"shaft":sites[j].rods[0],"accessories":sites[j].parts,"direction":sites[j].direction})).collect::<Vec<_>>()});
    }
    (compared, total)
}

pub(super) fn run(
    renderer: &mut Renderer,
    scene: &SceneBodies,
    step: &FsPath,
    record: Option<&IngestRecord>,
    query: InventoryQuery,
) -> Result<Value, RenderError> {
    let InventoryQuery {
        offset,
        bom_row,
        assembly,
        ..
    } = query;
    if let Some(row) = bom_row
        && !record.is_some_and(|r| {
            r.bom
                .iter()
                .any(|l| l.row == row && specification::bom_role(l).is_some())
        })
    {
        return Err(RenderError::Invalid("未找到该紧固件生产 BOM 行".into()));
    }
    let mut model: HoleStacks = serde_json::from_value(renderer.inspect_hole_stacks()?)
        .map_err(|e| RenderError::Protocol(e.to_string()))?;
    let groups = fasteners::Groups::read(renderer, scene, step, record)?;
    let unchecked = model.unchecked.iter().map(|u| u.body.as_str()).collect();
    let raw_stacks = model.stacks.len();
    model.stacks.retain(|s| {
        !s.layers.is_empty() && s.layers.iter().all(|l| scene.occurrence(&l.body).is_ok())
    });
    let stack_count = model.stacks.len();
    let raw_lone = model.lone.len();
    // 固定版内核的 Lone.at 是孔口，axis 从孔口向内。单体孔不能用作跨件精查下标。
    for l in model.lone {
        if l.slot.is_some() || scene.occurrence(&l.body).is_err() {
            continue;
        }
        model.stacks.push(Stack {
            start: l.at,
            axis: l.axis,
            end: [0, 1, 2].map(|k| l.at[k] + l.axis[k] * l.depth_mm),
            grip_mm: l.depth_mm,
            layers: vec![Layer {
                body: l.body,
                d_mm: l.d_mm,
                t: [0., l.depth_mm],
                slot: None,
            }],
        });
    }
    let sites = model
        .stacks
        .iter()
        .map(|s| site(s, scene, &groups, &unchecked))
        .collect::<Result<Vec<_>, _>>()?;
    let mut patterns: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    let mut locations: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    let mut rows = Vec::new();
    for (id, s) in sites.iter().enumerate() {
        if let Some(pattern) = &s.pattern {
            patterns.entry(pattern).or_default().push(id);
        }
        // 附件自身的孔不能证明已经装到宿主或杆件上。
        for path in s
            .part_paths
            .iter()
            .copied()
            .filter(|_| !s.host_paths.is_empty() || !s.rods.is_empty())
            .chain(s.rods.iter().filter_map(|r| r["occurrence"].as_str()))
        {
            locations.entry(path.into()).or_default().insert(id);
        }
        if !assembly {
            rows.push(s.row(id));
        }
    }
    let mut matches = materials::identify(renderer, scene, &groups, record, &locations, &sites)?;
    if assembly {
        let include_parts = query.include_parts;
        let mut page = assembly::page(
            &sites,
            &matches,
            scene,
            record,
            query,
            model.unchecked.len() + raw_stacks - stack_count + raw_lone
                - (sites.len() - stack_count),
        )?;
        if include_parts {
            let (relations, mut coverage) = parts::scan(
                renderer, scene, &sites, &groups, &matches, &unchecked, record,
            )?;
            page["eligibleParts"] = coverage["instances"].take();
            page["parts"] = Value::Array(relations);
            page["summary"]["parts"] = coverage;
        }
        return Ok(page);
    }
    let (mut compared, mut reviews) = (0, 0);
    for ids in patterns.values() {
        let (count, flags) = compare(&sites, ids, &mut rows);
        compared += count;
        reviews += flags;
    }
    let singles = sites[stack_count..]
        .iter()
        .filter(|s| !s.rods.is_empty())
        .count();
    // 没有同组证据也没有轴段的单体孔不铺满列表。
    rows.retain(|r| {
        r["source"] == "stack" || !r["review"].is_null() || r["status"] != "noRecognizedShaft"
    });
    rows.sort_by_key(|r| r["review"].is_null());
    let mut items = inventory::rows(record, scene, &locations, stack_count, &matches);
    let inventory = items.len();
    if let Some(row) = bom_row {
        items.retain(|r| r["bomRow"] == row);
        let mut instances = matches.by_row.remove(&row).unwrap_or_default();
        instances.sort_by_key(|x| x["siteCount"] != 0);
        let selected: BTreeSet<_> = instances
            .iter()
            .filter_map(|x| x["occurrence"].as_str())
            .filter_map(|p| locations.get(p))
            .flatten()
            .copied()
            .collect();
        rows.retain(|r| {
            r["site"]
                .as_u64()
                .is_some_and(|id| selected.contains(&(id as usize)))
        });
        items.extend(instances);
    }
    for r in &mut rows {
        let links = r["focus"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let lines = matches.by_path.get(p.as_str()?)?;
                Some(json!({"occurrence":p,"possibleRows":lines}))
            })
            .collect::<Vec<_>>();
        if !links.is_empty() {
            r["materialLinks"] = json!(links);
        }
    }
    items.extend(rows);
    for item in &mut items {
        if item.to_string().len() > PAGE_BYTES / 2 {
            *item = json!({"kind":item["kind"],"site":item["site"],"bomRow":item["bomRow"],"detailOmitted":"groupTooLarge"});
        }
    }
    let mut page = chunk(items, offset);
    page["kind"] = json!("assemblyCompleteness");
    page["bomRow"] = json!(bom_row);
    page["summary"] = json!({"stacks":stack_count,"skippedStacks":raw_stacks-stack_count,
        "stacksWithShaft":sites[..stack_count].iter().filter(|s|!s.rods.is_empty()).count(),
        "singleBores":sites.len()-stack_count,"skippedSingleBores":raw_lone-(sites.len()-stack_count),
        "singleBoresWithShaft":singles,"comparedSites":compared,"reviewSites":reviews,"inventoryRows":inventory,
        "distinctShaftInstances":sites.iter().flat_map(|s|s.rods.iter()).filter_map(|r|r["occurrence"].as_str()).collect::<HashSet<_>>().len(),
        "hasBom":record.is_some_and(|r|!r.bom.is_empty()),"uncheckedBodies":model.unchecked.len()});
    page["note"] = json!(
        "matching 和 possibleRows 只作规格线索，不替代可靠图号、工程师确认或分料。samples 只量示例实例。位置为跨件孔串或单体圆孔，按整机可靠实例与孔位分别去重。单体孔只列有杆或待复核项。附件自身圆孔不单独作为安装证据。未识别、数量差与同组差异不判定漏装。坐标为世界毫米，direction 相对本项 axis，附件按该轴顺序。"
    );
    Ok(page)
}
