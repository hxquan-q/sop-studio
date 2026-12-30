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
const MAX_PREVIEW_FOCUS: usize = 128;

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
        // 全表计算竞争关系，统一先规范化实例路径，与 mcp.rs::bom 口径一致。
        let mut best: HashMap<String, (u32, Option<u32>)> = HashMap::new();
        for matched in &record.matches.lines {
            for c in &matched.candidates {
                if c.effective_body_count() == 0 {
                    continue;
                }
                let Ok(path) = canonical_occurrence_path(&c.occurrence_id) else {
                    continue;
                };
                let entry = best.entry(path).or_insert((c.rank, Some(matched.row)));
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
                let contested = !matches!(c.basis, sop_ingest::MatchBasis::Confirmed { .. })
                    && best
                        .get(&path)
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
        "exactDrawing" | "engineerConfirmed" => 1,
        "controlledAlias" => 2,
        "materialProposal" => 3,
        "partialDrawing" => 4,
        "nameOnly" => 5,
        "similarText" => 6,
        _ => 7,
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
pub(super) struct ClearancePair {
    pub a: String,
    pub b: String,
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

/// 从 SolidCraft `inspect.clearance` 返回值中抽取实体对（兼容 `overlaps` / `near` / `pairs` 字段），
/// 并按无序实体对去重，避免 SolidCraft 0.58+ 同时返回 `overlaps`/`near` 与 `pairs` 时产生重复边。
pub(super) fn extract_clearance_pairs(report: &Value) -> Vec<ClearancePair> {
    let mut dedup: BTreeMap<(String, String), (&'static str, Option<f64>)> = BTreeMap::new();
    let mut push = |a: String, b: String, kind: &'static str, distance_mm: Option<f64>| {
        if a == b {
            return;
        }
        let key = if a <= b { (a, b) } else { (b, a) };
        dedup
            .entry(key)
            .and_modify(|(cur_kind, cur_dist)| {
                let better_kind = (*cur_kind != "overlap") && (kind == "overlap");
                let better_dist = match (*cur_dist, distance_mm) {
                    (None, Some(_)) => true,
                    (Some(c), Some(n)) => n < c,
                    _ => false,
                };
                if better_kind {
                    *cur_kind = kind;
                    *cur_dist = distance_mm.or(*cur_dist);
                } else if kind == *cur_kind && better_dist {
                    *cur_dist = distance_mm;
                }
            })
            .or_insert((kind, distance_mm));
    };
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
                push(a, b, "overlap", Some(0.0));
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
                push(a, b, "near", dist);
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
                push(a, b, kind, dist);
            }
        }
    }
    dedup
        .into_iter()
        .map(|((a, b), (kind, distance_mm))| ClearancePair {
            a,
            b,
            kind,
            distance_mm,
        })
        .collect()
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

pub(super) fn union(a: CadCandidateBounds, b: CadCandidateBounds) -> CadCandidateBounds {
    CadCandidateBounds {
        min: [0, 1, 2].map(|i| a.min[i].min(b.min[i])),
        max: [0, 1, 2].map(|i| a.max[i].max(b.max[i])),
    }
}

fn union_bounds(
    a: Option<CadCandidateBounds>,
    b: Option<CadCandidateBounds>,
) -> Option<CadCandidateBounds> {
    match (a, b) {
        (Some(x), Some(y)) => Some(union(x, y)),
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
pub(crate) fn read_component_occurrences(
    renderer: &mut Renderer,
) -> Result<Vec<sop_ingest::Occurrence>, RenderError> {
    read_verified_occurrences(renderer, None)
}

pub(crate) fn read_verified_occurrences(
    renderer: &mut Renderer,
    expected: Option<&str>,
) -> Result<Vec<sop_ingest::Occurrence>, RenderError> {
    let components = renderer.tool(
        "call_command",
        json!({"id": "component.list", "params": {}}),
        std::time::Duration::from_secs(60),
    )?;
    if let Some(expected) = expected
        && sop_ingest::placement_transforms_sha256(&components)
            .map_err(|e| RenderError::Protocol(e.to_string()))?
            != expected
    {
        return Err(RenderError::Invalid(
            "出图内核的安装位置或方向与查看器不一致".into(),
        ));
    }
    let bytes =
        serde_json::to_vec(&components).map_err(|e| RenderError::Protocol(e.to_string()))?;
    let occurrences = sop_ingest::read_defined_occurrences(&bytes)
        .map_err(|e| RenderError::Protocol(e.to_string()))?;
    Ok(occurrences.into_iter().map(|(_, o)| o).collect())
}

/// 从整机 `inspect.clearance` 找出给定实体集与装配中其他实体（世界邻居）的接触对。
/// SolidCraft 契约：只传 `against` 时比较 `against` 与装配中其他所有实体；只传 `bodies` 时只比较 `bodies` 内部两两组合。
fn query_world_neighbors(
    renderer: &mut Renderer,
    bodies: &[String],
    tol_mm: f64,
) -> Result<Vec<ClearancePair>, RenderError> {
    if bodies.is_empty() {
        return Ok(Vec::new());
    }
    let report = renderer.inspect_clearance(json!({
        "against": bodies,
        "clearance": tol_mm,
    }))?;
    Ok(extract_clearance_pairs(&report))
}

/// 比较给定实体集内部两两之间的接触对（SolidCraft `inspect.clearance` 只传 `bodies`）。
fn query_internal_contacts(
    renderer: &mut Renderer,
    bodies: &[String],
    tol_mm: f64,
) -> Result<Vec<ClearancePair>, RenderError> {
    if bodies.len() < 2 {
        return Ok(Vec::new());
    }
    let report = renderer.inspect_clearance(json!({
        "bodies": bodies,
        "clearance": tol_mm,
    }))?;
    Ok(extract_clearance_pairs(&report))
}

/// 合并多组 `ClearancePair` 并按无序实体对去重，防止同时查询内部与世界邻居时重复建边。
fn merge_clearance_pairs(
    batches: impl IntoIterator<Item = Vec<ClearancePair>>,
) -> Vec<ClearancePair> {
    let mut dedup: BTreeMap<(String, String), (&'static str, Option<f64>)> = BTreeMap::new();
    for batch in batches {
        for pair in batch {
            if pair.a == pair.b {
                continue;
            }
            let key = if pair.a <= pair.b {
                (pair.a, pair.b)
            } else {
                (pair.b, pair.a)
            };
            dedup
                .entry(key)
                .and_modify(|(cur_kind, cur_dist)| {
                    let better_kind = (*cur_kind != "overlap") && (pair.kind == "overlap");
                    let better_dist = match (*cur_dist, pair.distance_mm) {
                        (None, Some(_)) => true,
                        (Some(c), Some(n)) => n < c,
                        _ => false,
                    };
                    if better_kind {
                        *cur_kind = pair.kind;
                        *cur_dist = pair.distance_mm.or(*cur_dist);
                    } else if pair.kind == *cur_kind && better_dist {
                        *cur_dist = pair.distance_mm;
                    }
                })
                .or_insert((pair.kind, pair.distance_mm));
        }
    }
    dedup
        .into_iter()
        .map(|((a, b), (kind, distance_mm))| ClearancePair {
            a,
            b,
            kind,
            distance_mm,
        })
        .collect()
}

/// 按 SolidCraft 场景实体命名约定（原名 / `原名 (路径)` / `"原名"@occ[path]`）
/// 把场景实体名反查回所属完整实例路径。
/// 必须在过滤 `exclude` 之前先用全机 `occurrences` 建立索引，避免排除实例上的通用实体名（如 `Body1`）
/// 因候选数降为 1 而被误归属到另一个同名非排除实例。
fn resolve_all_body_owners(
    occurrences: &[sop_ingest::Occurrence],
    bodies: &HashSet<String>,
    known: &HashMap<String, BodyEntry>,
) -> HashMap<String, String> {
    let mut resolved = HashMap::new();
    let missing: Vec<&String> = bodies.iter().filter(|b| !known.contains_key(*b)).collect();
    if missing.is_empty() {
        return resolved;
    }
    let mut by_direct_body: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut by_label: HashMap<String, Vec<&str>> = HashMap::new();
    for o in occurrences {
        for b in &o.bodies {
            by_direct_body
                .entry(b.as_str())
                .or_default()
                .push(o.occurrence_id.as_str());
            by_label
                .entry(format!("{b} ({})", o.path.join("/")))
                .or_default()
                .push(o.occurrence_id.as_str());
        }
    }
    for body_name in missing {
        if let Some(rest) = body_name
            .split_once("@occ[")
            .and_then(|(_, r)| r.strip_suffix(']'))
        {
            if let Ok(canon) = canonical_occurrence_path(rest) {
                resolved.insert(body_name.clone(), canon);
            }
            continue;
        }
        if let Some(list) = by_label.get(body_name.as_str())
            && list.len() == 1
        {
            resolved.insert(body_name.clone(), list[0].to_owned());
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

fn resolve_external_body_owners(
    occurrences: &[sop_ingest::Occurrence],
    external_bodies: &HashSet<String>,
    known: &HashMap<String, BodyEntry>,
    exclude: &[String],
) -> HashMap<String, String> {
    resolve_all_body_owners(occurrences, external_bodies, known)
        .into_iter()
        .filter(|(_, occ)| !within_any(occ, exclude))
        .collect()
}

/// 在同组目标里既命中父子装配节点又命中其多级后代时，始终保留最外层目标节点，
/// 并把所有后代对应的 BOM 行归并记入该最外层祖先节点的覆盖集合。
pub(super) fn rollup_nested_targets(
    raw_targets: &[String],
    assignments: &mut HashMap<String, Vec<u32>>,
) -> Vec<String> {
    let mut ordered: Vec<String> = raw_targets.to_vec();
    ordered.sort_by(|a, b| {
        let depth_a = a.bytes().filter(|&c| c == b'/').count();
        let depth_b = b.bytes().filter(|&c| c == b'/').count();
        depth_a.cmp(&depth_b).then_with(|| a.cmp(b))
    });
    let mut roots: Vec<String> = Vec::new();
    for path in ordered {
        if let Some(ancestor) = roots.iter().find(|root| {
            path.len() > root.len()
                && path
                    .strip_prefix(root.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        }) {
            if let Some(child_rows) = assignments.remove(&path) {
                let entry = assignments.entry(ancestor.clone()).or_default();
                for r in child_rows {
                    if !entry.contains(&r) {
                        entry.push(r);
                    }
                }
            }
        } else {
            roots.push(path);
        }
    }
    roots.sort_unstable();
    roots
}

/// 按全机 `component.list` 的预估实体数（`effective_body_count`）把待量测实例预算截断在 `MAX_BODIES` 内，
/// 避免先对超大规模实例逐个做 `occurrence.properties` RPC 再把未量测实例留成假单件组。
fn cap_occurrences_by_body_budget(
    candidates: Vec<String>,
    body_count_by_occ: &HashMap<&str, usize>,
    current_bodies: usize,
) -> (Vec<String>, Vec<String>, usize) {
    let mut accepted = Vec::new();
    let mut omitted = Vec::new();
    let mut used = current_bodies;
    for occ in candidates {
        let est = body_count_by_occ
            .get(occ.as_str())
            .copied()
            .unwrap_or(1)
            .max(1);
        if used + est > MAX_BODIES && (!accepted.is_empty() || current_bodies > 0) {
            omitted.push(occ);
        } else {
            used += est;
            accepted.push(occ);
        }
    }
    (accepted, omitted, used)
}

fn edge_kind_priority(kind: &str) -> u8 {
    match kind {
        "overlap" => 0,
        "near" => 1,
        "holeStack" => 2,
        _ => 3,
    }
}

/// 对无向边去重（按 `(min, max, kind)` 去重，同一对同类型保留最小距离），避免 `links` 重复。
fn dedup_edges(edges: Vec<Edge>) -> Vec<Edge> {
    let mut map: BTreeMap<(String, String, &'static str), Option<f64>> = BTreeMap::new();
    for e in edges {
        if e.from == e.to {
            continue;
        }
        let (a, b) = if e.from <= e.to {
            (e.from, e.to)
        } else {
            (e.to, e.from)
        };
        map.entry((a, b, e.kind))
            .and_modify(|cur| match (*cur, e.distance_mm) {
                (None, Some(_)) => *cur = e.distance_mm,
                (Some(c), Some(n)) if n < c => *cur = Some(n),
                _ => {}
            })
            .or_insert(e.distance_mm);
    }
    let mut out: Vec<Edge> = map
        .into_iter()
        .map(|((from, to, kind), distance_mm)| Edge {
            from,
            to,
            kind,
            distance_mm,
        })
        .collect();
    out.sort_by(|a, b| {
        a.from
            .cmp(&b.from)
            .then_with(|| a.to.cmp(&b.to))
            .then_with(|| edge_kind_priority(a.kind).cmp(&edge_kind_priority(b.kind)))
    });
    out
}

/// 把 `inspect.hole_stacks` 返回的对齐孔串转成成员间辅助连接边。
/// 先解析每一层对应的真实实例（含 `exclude` 实例）；遇被排除的大底板/机架层时断开当前连续段，
/// 防止同一孔串穿过公共底板把两套独立结构误桥接成一个组。
fn extract_hole_stack_edges(
    stacks_val: &Value,
    all_occurrences: &[sop_ingest::Occurrence],
    body_owner: &HashMap<String, BodyEntry>,
    member_set: &HashSet<&str>,
    exclude: &[String],
) -> Vec<Edge> {
    let Some(stacks) = stacks_val.get("stacks").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut stack_bodies = HashSet::new();
    for stack in stacks {
        if let Some(layers) = stack.get("layers").and_then(Value::as_array) {
            for layer in layers {
                if let Some(body) = layer.get("body").and_then(Value::as_str) {
                    stack_bodies.insert(body.to_owned());
                }
            }
        }
    }
    let resolved_all = resolve_all_body_owners(all_occurrences, &stack_bodies, body_owner);
    let mut edges = Vec::new();
    for stack in stacks {
        let Some(layers) = stack.get("layers").and_then(Value::as_array) else {
            continue;
        };
        let mut run: Vec<String> = Vec::new();
        let flush_run = |run: &mut Vec<String>, edges: &mut Vec<Edge>| {
            for pair in run.windows(2) {
                edges.push(Edge {
                    from: pair[0].clone(),
                    to: pair[1].clone(),
                    kind: "holeStack",
                    distance_mm: None,
                });
            }
            run.clear();
        };
        for layer in layers {
            let Some(body) = layer.get("body").and_then(Value::as_str) else {
                continue;
            };
            let owner = body_owner
                .get(body)
                .map(|e| e.occurrence.as_str())
                .or_else(|| resolved_all.get(body).map(String::as_str));
            let Some(occ) = owner else {
                // 未能确定归属的中间层同样截断，避免跨未知载体盲连。
                flush_run(&mut run, &mut edges);
                continue;
            };
            if within_any(occ, exclude) || !member_set.contains(occ) {
                flush_run(&mut run, &mut edges);
                continue;
            }
            if run.last().map(String::as_str) != Some(occ) {
                run.push(occ.to_owned());
            }
        }
        flush_run(&mut run, &mut edges);
    }
    edges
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
    let body_count_by_occ: HashMap<&str, usize> = all_occurrences
        .iter()
        .map(|o| (o.occurrence_id.as_str(), o.effective_body_count()))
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
            let raw_targets: Vec<String> = target_set.into_iter().collect();
            let targets = rollup_nested_targets(&raw_targets, &mut assignments);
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

    // 在调用 occurrence.properties 之前先按预估实体数截断目标预算，避免对超大规模实例逐个做 RPC，
    // 也防止未量测实例残留在 member_occurrences 里变成假单件组。
    let mut degraded_reasons: Vec<String> = Vec::new();
    let mut omitted_occurrences: Vec<String> = Vec::new();
    let (target_occurrences, initial_omitted, _) =
        cap_occurrences_by_body_budget(target_occurrences, &body_count_by_occ, 0);
    if !initial_omitted.is_empty() {
        degraded_reasons.push(format!(
            "bodyLimitExceeded(omitted {} target occurrences over {MAX_BODIES} bodies)",
            initial_omitted.len()
        ));
        omitted_occurrences.extend(initial_omitted);
    }

    // 采集预算内目标实例的实体和包围盒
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
            let mut pending_edges: Vec<Edge> = Vec::new();
            let mut candidate_new_occs: Vec<String> = Vec::new();
            let mut seen_new: HashSet<String> = HashSet::new();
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
                pending_edges.push(Edge {
                    from: oa.clone(),
                    to: ob.clone(),
                    kind: pair.kind,
                    distance_mm: pair.distance_mm,
                });
                for occ in [oa, ob] {
                    if !visited_occ.contains(&occ) && seen_new.insert(occ.clone()) {
                        candidate_new_occs.push(occ);
                    }
                }
            }
            candidate_new_occs.sort_unstable();
            let (new_occs, hop_omitted, _) = cap_occurrences_by_body_budget(
                candidate_new_occs,
                &body_count_by_occ,
                body_owner.len(),
            );
            if !hop_omitted.is_empty() {
                degraded_reasons.push(format!(
                    "bodyLimitExceeded(omitted {} expanded occurrences over {MAX_BODIES} bodies)",
                    hop_omitted.len()
                ));
                omitted_occurrences.extend(hop_omitted);
            }
            for occ in &new_occs {
                visited_occ.insert(occ.clone());
            }
            for edge in pending_edges {
                if visited_occ.contains(&edge.from) && visited_occ.contains(&edge.to) {
                    raw_edges.push(edge);
                }
            }
            if new_occs.is_empty() {
                break;
            }
            // 为新纳入的预算内实例补充实体和包围盒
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
            if body_owner.len() >= MAX_BODIES {
                break;
            }
            next_frontier.sort_unstable();
            next_frontier.dedup();
            if next_frontier.len() > MAX_BODIES {
                next_frontier.truncate(MAX_BODIES);
            }
            frontier = next_frontier;
        }
    } else if !all_target_bodies.is_empty() {
        // 2. bomRows 模式：分别查目标内部两两接触（`bodies`）和目标与整机其他实体的世界邻居（`against`），
        // 按无序对去重合并，既建齐内部连通边也识别漏列/未匹配的紧邻小件。
        let internal_pairs = query_internal_contacts(renderer, &all_target_bodies, tol_mm)?;
        let world_pairs = query_world_neighbors(renderer, &all_target_bodies, tol_mm)?;
        let pairs = merge_clearance_pairs([internal_pairs, world_pairs]);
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

    // 3. 合并同一孔串上的对齐层作为辅助连接边；
    // 会话已中断时必须上抛错误；仅超时或命令不可用时显式写入 degradedReasons，不静默吞错。
    if !all_target_bodies.is_empty() {
        match renderer.inspect_hole_stacks() {
            Ok(stacks_val) => {
                let member_set: HashSet<&str> =
                    member_occurrences.iter().map(String::as_str).collect();
                raw_edges.extend(extract_hole_stack_edges(
                    &stacks_val,
                    &all_occurrences,
                    &body_owner,
                    &member_set,
                    &args.exclude,
                ));
            }
            Err(err) => {
                if renderer.is_broken()
                    || matches!(err, RenderError::Broken | RenderError::Exited { .. })
                {
                    return Err(err);
                }
                let reason = match err {
                    RenderError::Timeout { seconds, .. } => {
                        format!("holeStacksTimeout({seconds}s)")
                    }
                    other => format!("holeStacksUnavailable({other})"),
                };
                degraded_reasons.push(reason);
            }
        }
    }

    // 4. 边去重并用并查集求物理连通分量
    let raw_edges = dedup_edges(raw_edges);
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

        let isolated_preview_reuse = if focus_targets.len() <= MAX_PREVIEW_FOCUS {
            json!({
                "purpose": "localAssembly",
                "style": "accentModel",
                "intent": "复合结构独立视图",
                "focus": focus_targets,
                "context": [],
            })
        } else {
            Value::Null
        };

        let mut group = json!({
            "groupId": group_id,
            "memberCount": members.len(),
            "bounds": group_bounds,
            "center": group_bounds.map(bounds_center),
            "members": members,
            "extraNeighbors": extra_neighbors,
            "isolatedPreviewReuse": isolated_preview_reuse,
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
    if !omitted_occurrences.is_empty() {
        response["omittedOccurrences"] = json!(omitted_occurrences);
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
    fn extract_clearance_pairs_deduplicates_across_overlaps_near_and_pairs() {
        let report = json!({
            "overlaps": [{"body_a": "A", "body_b": "B"}],
            "near": [{"body_a": "B", "body_b": "C", "distance": 0.2}],
            "pairs": [
                {"a": "B", "b": "A", "distance_mm": 0.1},
                {"a": "C", "b": "B", "distance_mm": 0.15},
                {"a": "C", "b": "D", "distance_mm": 0.0}
            ]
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
                distance_mm: Some(0.15),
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

    #[test]
    fn resolve_external_body_owners_does_not_misattribute_excluded_shared_body_name() {
        let occs = vec![
            sop_ingest::Occurrence {
                occurrence_id: "1".into(),
                path: vec!["Chassis:1".into()],
                component_name: "CHASSIS".into(),
                bodies: vec!["Body1".into()],
                subtree_body_count: 1,
            },
            sop_ingest::Occurrence {
                occurrence_id: "2".into(),
                path: vec!["Bracket:1".into()],
                component_name: "BRACKET".into(),
                bodies: vec!["Body1".into()],
                subtree_body_count: 1,
            },
            sop_ingest::Occurrence {
                occurrence_id: "3".into(),
                path: vec!["Pin:1".into()],
                component_name: "PIN".into(),
                bodies: vec!["UniquePin".into()],
                subtree_body_count: 1,
            },
        ];
        let ext: HashSet<String> = ["Body1".into(), "UniquePin".into()].into_iter().collect();
        let resolved =
            resolve_external_body_owners(&occs, &ext, &HashMap::new(), &["1".to_owned()]);
        // Body1 在排除实例 1 和非排除实例 2 中重名，不能因为排除 1 就误归属给 2。
        assert!(!resolved.contains_key("Body1"));
        assert_eq!(resolved.get("UniquePin").map(String::as_str), Some("3"));
    }

    #[test]
    fn hole_stack_edges_break_across_excluded_carrier_layer() {
        let occs = vec![
            sop_ingest::Occurrence {
                occurrence_id: "1".into(),
                path: vec!["Chassis:1".into()],
                component_name: "CHASSIS".into(),
                bodies: vec!["ChassisBody".into()],
                subtree_body_count: 1,
            },
            sop_ingest::Occurrence {
                occurrence_id: "2".into(),
                path: vec!["GroupA:1".into()],
                component_name: "A".into(),
                bodies: vec!["BodyA".into()],
                subtree_body_count: 1,
            },
            sop_ingest::Occurrence {
                occurrence_id: "3".into(),
                path: vec!["GroupA:2".into()],
                component_name: "A2".into(),
                bodies: vec!["BodyA2".into()],
                subtree_body_count: 1,
            },
            sop_ingest::Occurrence {
                occurrence_id: "4".into(),
                path: vec!["GroupB:1".into()],
                component_name: "B".into(),
                bodies: vec!["BodyB".into()],
                subtree_body_count: 1,
            },
        ];
        let body_owner: HashMap<String, BodyEntry> = [
            (
                "BodyA".into(),
                BodyEntry {
                    occurrence: "2".into(),
                },
            ),
            (
                "BodyA2".into(),
                BodyEntry {
                    occurrence: "3".into(),
                },
            ),
            (
                "BodyB".into(),
                BodyEntry {
                    occurrence: "4".into(),
                },
            ),
        ]
        .into_iter()
        .collect();
        let members: HashSet<&str> = ["2", "3", "4"].into_iter().collect();
        let stacks = json!({
            "stacks": [{
                "layers": [
                    {"body": "BodyA"},
                    {"body": "BodyA2"},
                    {"body": "ChassisBody"},
                    {"body": "BodyB"}
                ]
            }]
        });
        let edges = extract_hole_stack_edges(&stacks, &occs, &body_owner, &members, &["1".into()]);
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].from, "2");
        assert_eq!(edges[0].to, "3");
    }

    #[test]
    fn rollup_nested_targets_collapses_three_level_hierarchy_to_outermost() {
        let raw = vec!["1/2/3/4".into(), "1/2/3".into(), "1/2".into(), "1/9".into()];
        let mut assignments: HashMap<String, Vec<u32>> = [
            ("1/2".into(), vec![10]),
            ("1/2/3".into(), vec![11]),
            ("1/2/3/4".into(), vec![12]),
            ("1/9".into(), vec![20]),
        ]
        .into_iter()
        .collect();
        let roots = rollup_nested_targets(&raw, &mut assignments);
        assert_eq!(roots, vec!["1/2", "1/9"]);
        let mut covered = assignments.get("1/2").cloned().unwrap_or_default();
        covered.sort_unstable();
        assert_eq!(covered, vec![10, 11, 12]);
        assert!(!assignments.contains_key("1/2/3"));
        assert!(!assignments.contains_key("1/2/3/4"));
    }

    #[test]
    fn bom_index_canonicalizes_competition_and_prefers_material_proposal_over_name_only() {
        let record = IngestRecord {
            sources: Vec::new(),
            bom: vec![
                bom_line(10, "1", None, "支架"),
                bom_line(11, "2", None, "压板"),
            ],
            bom_fields: Vec::new(),
            bom_sheets: Vec::new(),
            matches: sop_ingest::MatchReport {
                lines: vec![
                    sop_ingest::BomMatch {
                        row: 10,
                        candidates: vec![sop_ingest::MatchCandidate {
                            occurrence_id: "01/02".into(),
                            path: vec!["Bracket:1".into()],
                            component: "BR".into(),
                            body_count: 1,
                            subtree_body_count: 1,
                            basis: sop_ingest::MatchBasis::Name {
                                name: "支架".into(),
                            },
                            rank: 4,
                        }],
                    },
                    sop_ingest::BomMatch {
                        row: 11,
                        candidates: vec![sop_ingest::MatchCandidate {
                            occurrence_id: "1/2".into(),
                            path: vec!["Bracket:1".into()],
                            component: "BR".into(),
                            body_count: 1,
                            subtree_body_count: 1,
                            basis: sop_ingest::MatchBasis::Name {
                                name: "压板".into(),
                            },
                            rank: 4,
                        }],
                    },
                ],
                unmatched_occurrences: Vec::new(),
                absorbed: Vec::new(),
            },
            allocations: Vec::new(),
            findings: Vec::new(),
            bom_source: None,
            reference_assessment: None,
        };
        let proposals = vec![MaterialProposal {
            id: "mp-1".into(),
            project_id: "proj-1".into(),
            bom_row: 11,
            bom_evidence_sha256: "sha-bom".into(),
            step_sha256: "sha-step".into(),
            occurrences: vec!["1/2".into()],
            reason: "经核对属于压板".into(),
            actor: sop_model::Actor::Studio,
            conversation_id: "conv-1".into(),
            at: "2026-01-01T00:00:00Z".into(),
        }];
        let index = BomIndex::build(Some(&record), &proposals);
        // 规范化前 "01/02" 与 "1/2" 指向同一实例，在自动候选表里应判为竞争。
        let row10_ev = &index.by_row[&10][0].1;
        assert!(row10_ev.contested);
        // materialProposal (rank 3) 应覆盖 nameOnly (rank 5) 成为该实例主归属。
        let ev = index.evidence_for("1/2");
        assert_eq!(ev.bom_row, Some(11));
        assert_eq!(ev.match_basis, "materialProposal");
    }
}
