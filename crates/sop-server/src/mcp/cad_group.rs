//! 按物理接触和装配关系把多个小 BOM 行（或种子实例）聚合成独立的复合结构实例簇，
//! 供 Agent 在 STEP 拍平或跨节点分布时精准定位整套组件并做无背景纯隔离渲染。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::Deserialize;
use serde_json::{Value, json};
use sop_ingest::BomLine;
use sop_model::{CadCandidateBounds, MaterialProposal};
use sop_render::{RenderError, Renderer, canonical_occurrence_path};
use sop_store::IngestRecord;

use super::assembly_materials::basis_name;
use super::{chunk, object, text};

const MAX_BOM_ROWS: usize = 32;
const MAX_EXCLUDE: usize = 64;
const MAX_TOL_MM: f64 = 20.0;
const DEFAULT_TOL_MM: f64 = 0.5;
const MAX_BODIES: usize = 256;
const MAX_EXTRA_NEIGHBORS: usize = 16;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct GroupArgs {
    #[serde(default)]
    bom_rows: Vec<u32>,
    #[serde(default = "default_true")]
    expand_children: bool,
    seed: Option<String>,
    #[serde(default = "default_hops")]
    hops: u32,
    #[serde(default)]
    exclude: Vec<String>,
    contact_tol_mm: Option<f64>,
    #[serde(default)]
    offset: usize,
}

fn default_true() -> bool {
    true
}

fn default_hops() -> u32 {
    1
}

pub(super) fn schema() -> Value {
    object(
        json!({
            "bomRows": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_BOM_ROWS,
                "uniqueItems": true,
                "items": {"type": "integer", "minimum": 1},
                "description": "组成该复合结构的生产 BOM 行号列表；与 seed 二选一。传父行时默认按 parentSequence 自动展开子行",
            },
            "expandChildren": {
                "type": "boolean",
                "default": true,
                "description": "仅用于 bomRows：是否按 BOM 的 parentSequence 递归展开子行，默认 true",
            },
            "seed": text("种子实例完整路径；与 bomRows 二选一，从该实例沿物理接触扩展邻居"),
            "hops": {
                "type": "integer",
                "minimum": 1,
                "maximum": 2,
                "default": 1,
                "description": "仅用于 seed：按物理接触向外扩展的跳数（1 或 2），默认 1",
            },
            "exclude": {
                "type": "array",
                "maxItems": MAX_EXCLUDE,
                "items": text("排除参与建边的整机壳体、腔体或大底板实例路径（含子树），防止全机连成一个簇"),
                "description": "可选：排除大基座/腔体等公共载体，让重复出现的同款复合结构自然拆成独立分组",
            },
            "contactTolMm": {
                "type": "number",
                "minimum": 0,
                "maximum": MAX_TOL_MM,
                "default": DEFAULT_TOL_MM,
                "description": "物理贴合/近邻建边容差（毫米），默认 0.5",
            },
            "offset": {"type": "integer", "minimum": 0, "description": "分组结果翻页偏移；按 next 续查"},
        }),
        &[],
    )
}

pub(super) fn parse(args: Value) -> Result<GroupArgs, RenderError> {
    let mut a: GroupArgs =
        serde_json::from_value(args).map_err(|e| RenderError::Invalid(e.to_string()))?;
    match (a.bom_rows.is_empty(), a.seed.is_some()) {
        (true, false) => {
            return Err(RenderError::Invalid(
                "cad_group 必须给出 bomRows 或 seed 之一".into(),
            ));
        }
        (false, true) => {
            return Err(RenderError::Invalid(
                "bomRows 与 seed 不能同时指定，请二选一".into(),
            ));
        }
        _ => {}
    }
    if a.bom_rows.len() > MAX_BOM_ROWS {
        return Err(RenderError::Invalid(format!(
            "bomRows 一次最多指定 {MAX_BOM_ROWS} 行"
        )));
    }
    if a.bom_rows.contains(&0) {
        return Err(RenderError::Invalid("bomRows 行号须从 1 起".into()));
    }
    let mut seen_rows = HashSet::new();
    a.bom_rows.retain(|row| seen_rows.insert(*row));
    if let Some(seed) = &mut a.seed {
        *seed = canonical_occurrence_path(seed)?;
    }
    if !(1..=2).contains(&a.hops) {
        return Err(RenderError::Invalid("hops 须为 1 或 2".into()));
    }
    if a.exclude.len() > MAX_EXCLUDE {
        return Err(RenderError::Invalid(format!(
            "exclude 最多指定 {MAX_EXCLUDE} 个路径"
        )));
    }
    let mut exclude = Vec::with_capacity(a.exclude.len());
    for raw in &a.exclude {
        let path = canonical_occurrence_path(raw)?;
        if !exclude.contains(&path) {
            exclude.push(path);
        }
    }
    a.exclude = exclude;
    if let Some(tol) = a.contact_tol_mm
        && (!tol.is_finite() || !(0.0..=MAX_TOL_MM).contains(&tol))
    {
        return Err(RenderError::Invalid(format!(
            "contactTolMm 须在 0 到 {MAX_TOL_MM} 毫米之间"
        )));
    }
    Ok(a)
}

fn within_any(path: &str, roots: &[String]) -> bool {
    roots.iter().any(|root| {
        path == root
            || path
                .strip_prefix(root.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// 递归按 BOM `parent_sequence` 展开子行；保留原始输入行顺序并去重。
fn expand_bom_rows(
    bom: &[BomLine],
    input: &[u32],
    expand_children: bool,
) -> Result<(Vec<u32>, Vec<u32>), RenderError> {
    let by_row: HashMap<u32, &BomLine> = bom.iter().map(|line| (line.row, line)).collect();
    for &row in input {
        if !by_row.contains_key(&row) {
            return Err(RenderError::Invalid(format!(
                "归档生产 BOM 中没有第 {row} 行"
            )));
        }
    }
    let mut resolved = input.to_vec();
    let mut expanded_from = Vec::new();
    if !expand_children {
        return Ok((resolved, expanded_from));
    }
    let mut children_of: HashMap<&str, Vec<u32>> = HashMap::new();
    for line in bom {
        if let Some(parent) = line.parent_sequence.as_deref()
            && !parent.trim().is_empty()
        {
            children_of.entry(parent).or_default().push(line.row);
        }
    }
    let mut seen: HashSet<u32> = resolved.iter().copied().collect();
    let mut stack: Vec<u32> = input.iter().rev().copied().collect();
    while let Some(row) = stack.pop() {
        let Some(line) = by_row.get(&row) else {
            continue;
        };
        if let Some(kids) = children_of.get(line.sequence.as_str()) {
            let mut added = false;
            for &kid in kids {
                if seen.insert(kid) {
                    resolved.push(kid);
                    stack.push(kid);
                    added = true;
                }
            }
            if added && !expanded_from.contains(&row) {
                expanded_from.push(row);
            }
        }
    }
    Ok((resolved, expanded_from))
}

#[derive(Clone)]
struct OccurrenceEvidence {
    bom_row: Option<u32>,
    match_basis: &'static str,
    contested: bool,
    label: Option<String>,
}

struct BomIndex {
    /// 每个实例路径的最佳（或并列）归属依据，供成员和邻居反查。
    by_occurrence: HashMap<String, OccurrenceEvidence>,
    /// 每条 BOM 行对应的候选实例路径与依据。
    by_row: HashMap<u32, Vec<(String, OccurrenceEvidence)>>,
    names_by_row: HashMap<u32, String>,
    qty_by_row: HashMap<u32, Option<u32>>,
}

impl BomIndex {
    fn build(record: Option<&IngestRecord>, proposals: &[MaterialProposal]) -> Self {
        let mut index = Self {
            by_occurrence: HashMap::new(),
            by_row: HashMap::new(),
            names_by_row: HashMap::new(),
            qty_by_row: HashMap::new(),
        };
        let Some(record) = record else {
            return index;
        };
        for line in &record.bom {
            index.names_by_row.insert(line.row, line.name.clone());
            let qty = match line.qty_product {
                Some(sop_model::Quantity::Count { value }) => Some(value),
                _ => None,
            };
            index.qty_by_row.insert(line.row, qty);
        }
        // 全表计算竞争关系，与 mcp.rs::bom 口径一致。
        let mut best: HashMap<&str, (u32, Option<u32>)> = HashMap::new();
        for matched in &record.matches.lines {
            for c in &matched.candidates {
                if c.effective_body_count() == 0 {
                    continue;
                }
                let entry = best
                    .entry(c.occurrence_id.as_str())
                    .or_insert((c.rank, Some(matched.row)));
                if c.rank < entry.0 {
                    *entry = (c.rank, Some(matched.row));
                } else if c.rank == entry.0 && entry.1 != Some(matched.row) {
                    entry.1 = None;
                }
            }
        }
        for matched in &record.matches.lines {
            let label = index.names_by_row.get(&matched.row).cloned();
            for c in &matched.candidates {
                if c.effective_body_count() == 0 {
                    continue;
                }
                let Ok(path) = canonical_occurrence_path(&c.occurrence_id) else {
                    continue;
                };
                let contested = best
                    .get(c.occurrence_id.as_str())
                    .is_some_and(|(_, owner)| *owner != Some(matched.row));
                let ev = OccurrenceEvidence {
                    bom_row: Some(matched.row),
                    match_basis: basis_name(&c.basis),
                    contested,
                    label: label.clone(),
                };
                index
                    .by_row
                    .entry(matched.row)
                    .or_default()
                    .push((path.clone(), ev.clone()));
                index
                    .by_occurrence
                    .entry(path)
                    .and_modify(|cur| {
                        if rank_of(ev.match_basis) < rank_of(cur.match_basis) {
                            *cur = ev.clone();
                        }
                    })
                    .or_insert(ev);
            }
        }
        for draft in proposals {
            let label = index.names_by_row.get(&draft.bom_row).cloned();
            for raw in &draft.occurrences {
                let Ok(path) = canonical_occurrence_path(raw) else {
                    continue;
                };
                let ev = OccurrenceEvidence {
                    bom_row: Some(draft.bom_row),
                    match_basis: "materialProposal",
                    contested: false,
                    label: label.clone(),
                };
                let list = index.by_row.entry(draft.bom_row).or_default();
                if !list.iter().any(|(existing, _)| existing == &path) {
                    list.push((path.clone(), ev.clone()));
                }
                index.by_occurrence.entry(path).or_insert(ev);
            }
        }
        index
    }

    fn evidence_for(&self, path: &str) -> OccurrenceEvidence {
        if let Some(ev) = self.by_occurrence.get(path) {
            return ev.clone();
        }
        // 实体隶属于已匹配的子装配时，沿祖先查找。
        let mut cursor = path;
        while let Some((parent, _)) = cursor.rsplit_once('/') {
            if let Some(ev) = self.by_occurrence.get(parent) {
                return ev.clone();
            }
            cursor = parent;
        }
        OccurrenceEvidence {
            bom_row: None,
            match_basis: "unmatched",
            contested: false,
            label: None,
        }
    }
}

fn rank_of(basis: &str) -> u8 {
    match basis {
        "exactDrawing" => 1,
        "controlledAlias" => 2,
        "materialProposal" => 3,
        "partialDrawing" => 4,
        "nameOnly" => 5,
        _ => 6,
    }
}

struct BodyEntry {
    occurrence: String,
}

struct MappedBodies {
    body_owner: HashMap<String, BodyEntry>,
    occ_bodies: HashMap<String, Vec<String>>,
    occ_bounds: HashMap<String, CadCandidateBounds>,
}

#[derive(Debug, PartialEq)]
struct ClearancePair {
    a: String,
    b: String,
    kind: &'static str,
    distance_mm: Option<f64>,
}

struct NeighborLink {
    occurrence: String,
    kind: &'static str,
    distance_mm: Option<f64>,
}

#[derive(Clone)]
struct Edge {
    from: String,
    to: String,
    kind: &'static str,
    distance_mm: Option<f64>,
}

/// 从 SolidCraft `inspect.clearance` 返回值中抽取实体对（兼容 `overlaps` / `near` / `pairs` 字段）。
fn extract_clearance_pairs(report: &Value) -> Vec<ClearancePair> {
    let mut out = Vec::new();
    let pair_names = |entry: &Value| -> Option<(String, String)> {
        let a = entry
            .get("body_a")
            .or_else(|| entry.get("a"))
            .or_else(|| entry.get("body"))
            .and_then(Value::as_str)?;
        let b = entry
            .get("body_b")
            .or_else(|| entry.get("b"))
            .or_else(|| entry.get("other"))
            .and_then(Value::as_str)?;
        Some((a.to_owned(), b.to_owned()))
    };
    if let Some(overlaps) = report.get("overlaps").and_then(Value::as_array) {
        for entry in overlaps {
            if let Some((a, b)) = pair_names(entry) {
                out.push(ClearancePair {
                    a,
                    b,
                    kind: "overlap",
                    distance_mm: Some(0.0),
                });
            }
        }
    }
    if let Some(near) = report.get("near").and_then(Value::as_array) {
        for entry in near {
            if let Some((a, b)) = pair_names(entry) {
                let dist = entry
                    .get("distance")
                    .or_else(|| entry.get("distance_mm"))
                    .and_then(Value::as_f64);
                out.push(ClearancePair {
                    a,
                    b,
                    kind: "near",
                    distance_mm: dist,
                });
            }
        }
    }
    if let Some(pairs) = report.get("pairs").and_then(Value::as_array) {
        for entry in pairs {
            if let Some((a, b)) = pair_names(entry) {
                let dist = entry
                    .get("distance")
                    .or_else(|| entry.get("distance_mm"))
                    .and_then(Value::as_f64);
                let kind = if entry.get("overlap").and_then(Value::as_bool) == Some(true)
                    || dist.is_some_and(|d| d <= 0.0)
                {
                    "overlap"
                } else {
                    "near"
                };
                out.push(ClearancePair {
                    a,
                    b,
                    kind,
                    distance_mm: dist,
                });
            }
        }
    }
    out
}

/// 并查集，把同一物理连通分量聚为一个复合结构副本。
struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
}

fn union_bounds(
    a: Option<CadCandidateBounds>,
    b: Option<CadCandidateBounds>,
) -> Option<CadCandidateBounds> {
    match (a, b) {
        (Some(x), Some(y)) => Some(CadCandidateBounds {
            min: [0, 1, 2].map(|i| x.min[i].min(y.min[i])),
            max: [0, 1, 2].map(|i| x.max[i].max(y.max[i])),
        }),
        (x, y) => x.or(y),
    }
}

fn bounds_center(bounds: CadCandidateBounds) -> [f64; 3] {
    [0, 1, 2].map(|i| ((bounds.min[i] + bounds.max[i]) * 0.5 * 1000.0).round() / 1000.0)
}

/// 建立场景实体名 -> 所属实例路径的映射（复用一次 `component.list` 结果），按需查 `occurrence.properties`。
fn map_occurrence_bodies(
    renderer: &mut Renderer,
    occurrences: &[String],
) -> Result<MappedBodies, RenderError> {
    let mut body_owner = HashMap::new();
    let mut occ_bodies = HashMap::new();
    let mut occ_bounds = HashMap::new();
    for occ in occurrences {
        let (bounds, props) = renderer.placed_occurrence(occ)?;
        occ_bounds.insert(occ.clone(), bounds);
        let mut names = Vec::new();
        for body in props
            .get("bodies")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(name) = body.get("name").and_then(Value::as_str) else {
                continue;
            };
            names.push(name.to_owned());
            body_owner.entry(name.to_owned()).or_insert(BodyEntry {
                occurrence: occ.clone(),
            });
        }
        occ_bodies.insert(occ.clone(), names);
    }
    Ok(MappedBodies {
        body_owner,
        occ_bodies,
        occ_bounds,
    })
}

/// 一次 `component.list` 拿到全机所有实例的展开结果，供元数据与外部邻居实体名反查复用。
fn read_component_occurrences(
    renderer: &mut Renderer,
) -> Result<Vec<sop_ingest::Occurrence>, RenderError> {
    let components = renderer.tool(
        "call_command",
        json!({"id": "component.list", "params": {}}),
        std::time::Duration::from_secs(60),
    )?;
    let bytes =
        serde_json::to_vec(&components).map_err(|e| RenderError::Protocol(e.to_string()))?;
    let occurrences = sop_ingest::read_defined_occurrences(&bytes)
        .map_err(|e| RenderError::Protocol(e.to_string()))?;
    Ok(occurrences.into_iter().map(|(_, o)| o).collect())
}

/// 从整机 `inspect.clearance` 找出与给定实体集接触的实体对。
fn query_world_neighbors(
    renderer: &mut Renderer,
    bodies: &[String],
    tol_mm: f64,
) -> Result<Vec<ClearancePair>, RenderError> {
    if bodies.is_empty() {
        return Ok(Vec::new());
    }
    let report = renderer.inspect_clearance(json!({
        "bodies": bodies,
        "clearance": tol_mm,
    }))?;
    Ok(extract_clearance_pairs(&report))
}

/// 按 SolidCraft 场景实体命名约定（原名 / `原名 (路径)` / `"原名"@occ[path]`）
/// 把外部邻居的场景实体名反查回所属完整实例路径。
fn resolve_external_body_owners(
    occurrences: &[sop_ingest::Occurrence],
    external_bodies: &HashSet<String>,
    known: &HashMap<String, BodyEntry>,
    exclude: &[String],
) -> HashMap<String, String> {
    let mut resolved = HashMap::new();
    let missing: Vec<&String> = external_bodies
        .iter()
        .filter(|b| !known.contains_key(*b))
        .collect();
    if missing.is_empty() {
        return resolved;
    }
    let mut by_direct_body: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut by_label: HashMap<String, &str> = HashMap::new();
    for o in occurrences {
        if within_any(&o.occurrence_id, exclude) {
            continue;
        }
        for b in &o.bodies {
            by_direct_body
                .entry(b.as_str())
                .or_default()
                .push(o.occurrence_id.as_str());
            by_label.insert(
                format!("{b} ({})", o.path.join("/")),
                o.occurrence_id.as_str(),
            );
        }
    }
    for body_name in missing {
        if let Some(rest) = body_name
            .split_once("@occ[")
            .and_then(|(_, r)| r.strip_suffix(']'))
        {
            if let Ok(canon) = canonical_occurrence_path(rest)
                && !within_any(&canon, exclude)
            {
                resolved.insert(body_name.clone(), canon);
            }
            continue;
        }
        if let Some(&occ) = by_label.get(body_name.as_str()) {
            resolved.insert(body_name.clone(), occ.to_owned());
            continue;
        }
        if let Some(list) = by_direct_body.get(body_name.as_str())
            && list.len() == 1
        {
            resolved.insert(body_name.clone(), list[0].to_owned());
        }
    }
    resolved
}

pub(super) fn run(
    renderer: &mut Renderer,
    args: GroupArgs,
    record: Option<&IngestRecord>,
    proposals: &[MaterialProposal],
) -> Result<Value, RenderError> {
    let tol_mm = args.contact_tol_mm.unwrap_or(DEFAULT_TOL_MM);
    let bom_index = BomIndex::build(record, proposals);
    let all_occurrences = read_component_occurrences(renderer)?;
    let comp_map: HashMap<String, (String, Vec<String>)> = all_occurrences
        .iter()
        .map(|o| {
            (
                o.occurrence_id.clone(),
                (o.component_name.clone(), o.path.clone()),
            )
        })
        .collect();

    let (mode, resolved_rows, expanded_from, target_occurrences, row_assignments) =
        if !args.bom_rows.is_empty() {
            let record = record.ok_or_else(|| {
                RenderError::Invalid("项目没有导入 BOM，无法按 bomRows 聚合复合结构".into())
            })?;
            let (rows, expanded) =
                expand_bom_rows(&record.bom, &args.bom_rows, args.expand_children)?;
            let mut target_set: BTreeSet<String> = BTreeSet::new();
            let mut assignments: HashMap<String, Vec<u32>> = HashMap::new();
            for &row in &rows {
                if let Some(cands) = bom_index.by_row.get(&row) {
                    for (path, _) in cands {
                        if within_any(path, &args.exclude) {
                            continue;
                        }
                        if comp_map.contains_key(path) {
                            target_set.insert(path.clone());
                            assignments.entry(path.clone()).or_default().push(row);
                        }
                    }
                }
            }
            // 同组内如果既命中父子装配节点又命中其后代，保留最外层目标节点以避免重复渲染同一实体，
            // 同时把后代对应的 BOM 行归并记入父节点的覆盖集合。
            let raw_targets: Vec<String> = target_set.into_iter().collect();
            let mut targets = Vec::new();
            for path in &raw_targets {
                if let Some(parent) = raw_targets.iter().find(|other| {
                    other.len() < path.len()
                        && path
                            .strip_prefix(other.as_str())
                            .is_some_and(|rest| rest.starts_with('/'))
                }) {
                    if let Some(child_rows) = assignments.remove(path) {
                        let entry = assignments.entry(parent.clone()).or_default();
                        for r in child_rows {
                            if !entry.contains(&r) {
                                entry.push(r);
                            }
                        }
                    }
                } else {
                    targets.push(path.clone());
                }
            }
            ("bomRows", rows, expanded, targets, assignments)
        } else {
            let seed = args.seed.clone().unwrap_or_default();
            if within_any(&seed, &args.exclude) {
                return Err(RenderError::Invalid(
                    "seed 不能位于 exclude 排除范围内".into(),
                ));
            }
            if !comp_map.contains_key(&seed) {
                return Err(RenderError::Invalid(format!(
                    "找不到装配实例 {seed}，请从 cad_tree 复制完整路径"
                )));
            }
            ("seed", Vec::new(), Vec::new(), vec![seed], HashMap::new())
        };

    // 采集目标实例的实体和包围盒
    let MappedBodies {
        mut body_owner,
        mut occ_bodies,
        mut occ_bounds,
    } = map_occurrence_bodies(renderer, &target_occurrences)?;

    let mut all_target_bodies: Vec<String> = occ_bodies
        .values()
        .flatten()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    let mut degraded_reasons: Vec<String> = Vec::new();
    if all_target_bodies.len() > MAX_BODIES {
        degraded_reasons.push(format!(
            "bodyLimitExceeded({} > {MAX_BODIES})",
            all_target_bodies.len()
        ));
        all_target_bodies.truncate(MAX_BODIES);
    }

    // 1. 若是 seed 模式，做 hops 跳物理扩展
    let mut member_occurrences: Vec<String> = target_occurrences.clone();
    let mut raw_edges: Vec<Edge> = Vec::new();
    let mut external_neighbor_edges: HashMap<String, Vec<NeighborLink>> = HashMap::new();

    if mode == "seed" {
        let mut frontier: Vec<String> = all_target_bodies.clone();
        let mut visited_occ: HashSet<String> = member_occurrences.iter().cloned().collect();
        for _hop in 0..args.hops {
            if frontier.is_empty() {
                break;
            }
            let pairs = query_world_neighbors(renderer, &frontier, tol_mm)?;
            let mut ext_bodies = HashSet::new();
            for pair in &pairs {
                ext_bodies.insert(pair.a.clone());
                ext_bodies.insert(pair.b.clone());
            }
            let ext_owners = resolve_external_body_owners(
                &all_occurrences,
                &ext_bodies,
                &body_owner,
                &args.exclude,
            );
            let mut new_occs = Vec::new();
            for pair in pairs {
                let oa = body_owner
                    .get(&pair.a)
                    .map(|e| e.occurrence.clone())
                    .or_else(|| ext_owners.get(&pair.a).cloned());
                let ob = body_owner
                    .get(&pair.b)
                    .map(|e| e.occurrence.clone())
                    .or_else(|| ext_owners.get(&pair.b).cloned());
                let (Some(oa), Some(ob)) = (oa, ob) else {
                    continue;
                };
                if oa == ob || within_any(&oa, &args.exclude) || within_any(&ob, &args.exclude) {
                    continue;
                }
                raw_edges.push(Edge {
                    from: oa.clone(),
                    to: ob.clone(),
                    kind: pair.kind,
                    distance_mm: pair.distance_mm,
                });
                for occ in [oa, ob] {
                    if visited_occ.insert(occ.clone()) {
                        new_occs.push(occ);
                    }
                }
            }
            if new_occs.is_empty() {
                break;
            }
            // 为新纳入的实例补充实体和包围盒
            let mapped = map_occurrence_bodies(renderer, &new_occs)?;
            let mut next_frontier = Vec::new();
            for (k, v) in mapped.body_owner {
                next_frontier.push(k.clone());
                body_owner.entry(k).or_insert(v);
            }
            for (k, v) in mapped.occ_bodies {
                occ_bodies.entry(k).or_insert(v);
            }
            for (k, v) in mapped.occ_bounds {
                occ_bounds.entry(k).or_insert(v);
            }
            member_occurrences.extend(new_occs);
            if body_owner.len() > MAX_BODIES {
                degraded_reasons.push(format!(
                    "bodyLimitExceeded({} > {MAX_BODIES})",
                    body_owner.len()
                ));
                break;
            }
            frontier = next_frontier;
        }
    } else if !all_target_bodies.is_empty() {
        // 2. bomRows 模式：一次调用 inspect.clearance(bodies, clearance=tol_mm)
        // 同时获得目标内部接触边和紧邻的外部邻居（用来提示漏列或未匹配小件）。
        let pairs = query_world_neighbors(renderer, &all_target_bodies, tol_mm)?;
        let mut ext_bodies = HashSet::new();
        for pair in &pairs {
            if !body_owner.contains_key(&pair.a) {
                ext_bodies.insert(pair.a.clone());
            }
            if !body_owner.contains_key(&pair.b) {
                ext_bodies.insert(pair.b.clone());
            }
        }
        let ext_owners =
            resolve_external_body_owners(&all_occurrences, &ext_bodies, &body_owner, &args.exclude);
        let member_set: HashSet<&str> = member_occurrences.iter().map(String::as_str).collect();
        for pair in pairs {
            let oa = body_owner
                .get(&pair.a)
                .map(|e| e.occurrence.clone())
                .or_else(|| ext_owners.get(&pair.a).cloned());
            let ob = body_owner
                .get(&pair.b)
                .map(|e| e.occurrence.clone())
                .or_else(|| ext_owners.get(&pair.b).cloned());
            let (Some(oa), Some(ob)) = (oa, ob) else {
                continue;
            };
            if oa == ob || within_any(&oa, &args.exclude) || within_any(&ob, &args.exclude) {
                continue;
            }
            let a_in = member_set.contains(oa.as_str());
            let b_in = member_set.contains(ob.as_str());
            if a_in && b_in {
                raw_edges.push(Edge {
                    from: oa,
                    to: ob,
                    kind: pair.kind,
                    distance_mm: pair.distance_mm,
                });
            } else if a_in && !b_in {
                external_neighbor_edges
                    .entry(oa)
                    .or_default()
                    .push(NeighborLink {
                        occurrence: ob,
                        kind: pair.kind,
                        distance_mm: pair.distance_mm,
                    });
            } else if b_in && !a_in {
                external_neighbor_edges
                    .entry(ob)
                    .or_default()
                    .push(NeighborLink {
                        occurrence: oa,
                        kind: pair.kind,
                        distance_mm: pair.distance_mm,
                    });
            }
        }
    }

    // 3. 合并同一孔串上的对齐层作为辅助连接边（可选容错：引擎不支持或超时不阻塞主结果）
    if !all_target_bodies.is_empty()
        && let Ok(stacks_val) = renderer.inspect_hole_stacks()
        && let Some(stacks) = stacks_val.get("stacks").and_then(Value::as_array)
    {
        let member_set: HashSet<&str> = member_occurrences.iter().map(String::as_str).collect();
        for stack in stacks {
            let Some(layers) = stack.get("layers").and_then(Value::as_array) else {
                continue;
            };
            let mut layer_occs: Vec<String> = Vec::new();
            for layer in layers {
                let Some(body) = layer.get("body").and_then(Value::as_str) else {
                    continue;
                };
                if let Some(entry) = body_owner.get(body)
                    && member_set.contains(entry.occurrence.as_str())
                    && !layer_occs.contains(&entry.occurrence)
                {
                    layer_occs.push(entry.occurrence.clone());
                }
            }
            for pair in layer_occs.windows(2) {
                raw_edges.push(Edge {
                    from: pair[0].clone(),
                    to: pair[1].clone(),
                    kind: "holeStack",
                    distance_mm: None,
                });
            }
        }
    }

    // 4. 并查集求物理连通分量
    member_occurrences.sort_unstable();
    member_occurrences.dedup();
    let idx_of: HashMap<&str, usize> = member_occurrences
        .iter()
        .enumerate()
        .map(|(i, p)| (p.as_str(), i))
        .collect();
    let mut uf = UnionFind::new(member_occurrences.len());
    for edge in &raw_edges {
        if let (Some(&ia), Some(&ib)) =
            (idx_of.get(edge.from.as_str()), idx_of.get(edge.to.as_str()))
        {
            uf.union(ia, ib);
        }
    }

    let mut buckets: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..member_occurrences.len() {
        buckets.entry(uf.find(i)).or_default().push(i);
    }

    // 按成员数降序、首实例路径升序稳定排序，完整组排在前面
    let mut components: Vec<Vec<String>> = buckets
        .into_values()
        .map(|indices| {
            let mut paths: Vec<String> = indices
                .into_iter()
                .map(|i| member_occurrences[i].clone())
                .collect();
            paths.sort_unstable();
            paths
        })
        .collect();
    components.sort_by(|a, b| {
        b.len()
            .cmp(&a.len())
            .then_with(|| a.first().cmp(&b.first()))
    });

    let mut group_items = Vec::with_capacity(components.len());
    for (group_id, paths) in components.into_iter().enumerate() {
        let group_set: HashSet<&str> = paths.iter().map(String::as_str).collect();
        let mut group_bounds: Option<CadCandidateBounds> = None;
        let mut members = Vec::with_capacity(paths.len());
        let mut matched_row_counts: BTreeMap<u32, usize> = BTreeMap::new();
        let mut focus_targets = Vec::with_capacity(paths.len());

        for path in &paths {
            let bounds = occ_bounds.get(path).copied();
            group_bounds = union_bounds(group_bounds, bounds);
            let ev = bom_index.evidence_for(path);
            let assigned = row_assignments.get(path);
            let primary_row = assigned
                .and_then(|rows| rows.first().copied())
                .or(ev.bom_row);
            if let Some(rows) = assigned {
                for &r in rows {
                    *matched_row_counts.entry(r).or_default() += 1;
                }
            } else if let Some(r) = primary_row {
                *matched_row_counts.entry(r).or_default() += 1;
            }
            let (component, display_path) = comp_map
                .get(path)
                .cloned()
                .unwrap_or_else(|| (String::new(), Vec::new()));
            let links: Vec<Value> = raw_edges
                .iter()
                .filter_map(|e| {
                    if e.from == *path && group_set.contains(e.to.as_str()) {
                        Some(json!({"to": e.to, "contact": e.kind, "distanceMm": e.distance_mm}))
                    } else if e.to == *path && group_set.contains(e.from.as_str()) {
                        Some(json!({"to": e.from, "contact": e.kind, "distanceMm": e.distance_mm}))
                    } else {
                        None
                    }
                })
                .collect();
            let label = primary_row
                .and_then(|r| bom_index.names_by_row.get(&r).cloned())
                .or_else(|| ev.label.clone())
                .or_else(|| display_path.last().cloned())
                .unwrap_or_else(|| component.clone());
            focus_targets.push(json!({
                "occurrence": path,
                "label": label,
            }));
            members.push(json!({
                "occurrence": path,
                "component": component,
                "path": display_path.join(" / "),
                "bomRow": primary_row,
                "coveredBomRows": assigned.cloned().unwrap_or_else(|| primary_row.into_iter().collect()),
                "matchBasis": ev.match_basis,
                "contested": ev.contested,
                "bodyCount": occ_bodies.get(path).map_or(0, Vec::len),
                "links": links,
            }));
        }

        // 汇总本组未纳入目标的直接物理邻居
        let mut extras: BTreeMap<String, (&'static str, Option<f64>, String)> = BTreeMap::new();
        for path in &paths {
            if let Some(list) = external_neighbor_edges.get(path) {
                for link in list {
                    if !group_set.contains(link.occurrence.as_str()) {
                        extras.entry(link.occurrence.clone()).or_insert((
                            link.kind,
                            link.distance_mm,
                            path.clone(),
                        ));
                    }
                }
            }
        }
        let extra_neighbors: Vec<Value> = extras
            .into_iter()
            .take(MAX_EXTRA_NEIGHBORS)
            .map(|(other, (kind, dist, via))| {
                let ev = bom_index.evidence_for(&other);
                let (component, display_path) = comp_map
                    .get(&other)
                    .cloned()
                    .unwrap_or_else(|| (String::new(), Vec::new()));
                json!({
                    "occurrence": other,
                    "component": component,
                    "path": display_path.join(" / "),
                    "bomRow": ev.bom_row,
                    "matchBasis": ev.match_basis,
                    "contact": kind,
                    "distanceMm": dist,
                    "touchingMember": via,
                })
            })
            .collect();

        let missing_rows: Vec<u32> = resolved_rows
            .iter()
            .copied()
            .filter(|r| !expanded_from.contains(r) && !matched_row_counts.contains_key(r))
            .collect();
        let matched_rows: Vec<Value> = matched_row_counts
            .iter()
            .map(|(&row, &count)| {
                json!({
                    "bomRow": row,
                    "name": bom_index.names_by_row.get(&row),
                    "instanceCount": count,
                    "qtyProduct": bom_index.qty_by_row.get(&row).copied().flatten(),
                })
            })
            .collect();

        let mut group = json!({
            "groupId": group_id,
            "memberCount": members.len(),
            "bounds": group_bounds,
            "center": group_bounds.map(bounds_center),
            "members": members,
            "extraNeighbors": extra_neighbors,
            "isolatedPreviewReuse": {
                "purpose": "localAssembly",
                "style": "accentModel",
                "focus": focus_targets,
                "context": [],
            },
        });
        if mode == "bomRows" {
            group["coverage"] = json!({
                "matchedRows": matched_rows,
                "missingRows": missing_rows,
                "complete": missing_rows.is_empty(),
            });
        }
        group_items.push(group);
    }

    let mut response = chunk(group_items, args.offset);
    response["mode"] = json!(mode);
    response["units"] = json!("mm");
    response["coordinateFrame"] = json!("world");
    response["contactTolMm"] = json!(tol_mm);
    response["exclude"] = json!(args.exclude);
    if mode == "bomRows" {
        response["resolvedBomRows"] = json!(resolved_rows);
        if !expanded_from.is_empty() {
            response["expandedParentRows"] = json!(expanded_from);
        }
    } else {
        response["seed"] = json!(args.seed);
        response["hops"] = json!(args.hops);
    }
    if !degraded_reasons.is_empty() {
        response["degraded"] = json!(true);
        response["degradedReasons"] = json!(degraded_reasons);
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sop_model::{Quantity, Source, SourceKind};

    fn bom_line(row: u32, seq: &str, parent: Option<&str>, name: &str) -> BomLine {
        BomLine {
            row,
            sequence: seq.into(),
            parent_sequence: parent.map(String::from),
            part_no: format!("P-{row}"),
            drawing_no: None,
            name: name.into(),
            specification: None,
            quantity: Some(Quantity::Count { value: 1 }),
            unit: "件".into(),
            position: None,
            key_material: false,
            qty_product: Some(Quantity::Count { value: 1 }),
            remark: None,
            source: Source {
                kind: SourceKind::Bom,
                reference: format!("第 {row} 行"),
                note: None,
            },
        }
    }

    #[test]
    fn parse_validates_mutual_exclusion_and_bounds() -> Result<(), RenderError> {
        assert!(parse(json!({})).is_err());
        assert!(parse(json!({"bomRows": [2], "seed": "1/2"})).is_err());
        assert!(parse(json!({"bomRows": [0]})).is_err());
        assert!(parse(json!({"seed": "1/2", "hops": 3})).is_err());
        assert!(parse(json!({"seed": "1/2", "contactTolMm": -0.1})).is_err());
        assert!(parse(json!({"seed": "1/2", "contactTolMm": 21.0})).is_err());
        let parsed = parse(json!({"bomRows": [2, 3], "exclude": ["1/1"], "contactTolMm": 1.0}))?;
        assert_eq!(parsed.bom_rows, vec![2, 3]);
        assert!(parsed.expand_children);
        assert_eq!(parsed.exclude, vec!["1/1"]);
        Ok(())
    }

    #[test]
    fn expand_bom_rows_recurses_over_parent_sequence() -> Result<(), RenderError> {
        let bom = vec![
            bom_line(2, "1", None, "支架组件"),
            bom_line(3, "1.1", Some("1"), "支架本体"),
            bom_line(4, "1.2", Some("1"), "衬套"),
            bom_line(5, "1.2.1", Some("1.2"), "密封圈"),
            bom_line(6, "2", None, "其他件"),
        ];
        let (rows, expanded) = expand_bom_rows(&bom, &[2], true)?;
        assert_eq!(rows, vec![2, 3, 4, 5]);
        assert_eq!(expanded, vec![2, 4]);
        let (flat, no_exp) = expand_bom_rows(&bom, &[2], false)?;
        assert_eq!(flat, vec![2]);
        assert!(no_exp.is_empty());
        Ok(())
    }

    #[test]
    fn extract_clearance_pairs_supports_overlaps_near_and_pairs() {
        let report = json!({
            "overlaps": [{"body_a": "A", "body_b": "B"}],
            "near": [{"body_a": "B", "body_b": "C", "distance": 0.2}],
            "pairs": [{"a": "C", "b": "D", "distance_mm": 0.0}]
        });
        let pairs = extract_clearance_pairs(&report);
        assert_eq!(pairs.len(), 3);
        assert_eq!(
            pairs[0],
            ClearancePair {
                a: "A".into(),
                b: "B".into(),
                kind: "overlap",
                distance_mm: Some(0.0),
            }
        );
        assert_eq!(
            pairs[1],
            ClearancePair {
                a: "B".into(),
                b: "C".into(),
                kind: "near",
                distance_mm: Some(0.2),
            }
        );
        assert_eq!(
            pairs[2],
            ClearancePair {
                a: "C".into(),
                b: "D".into(),
                kind: "overlap",
                distance_mm: Some(0.0),
            }
        );
    }
}
