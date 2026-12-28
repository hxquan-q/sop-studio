//! 按 BOM 行出图：对得上的行在整机里标出全部实例，对不上的只列差异，等工程师复核。

use std::collections::{BTreeMap, HashSet};

use sop_ingest::Occurrence;
use sop_model::{
    BomCandidateGroup, BomDifferenceField, BomLineReview, BomMatchState, BomReviewReport,
    BomReviewVerdict, Quantity,
};
use sop_render::LABEL_GROUP_COLORS;

use super::*;
use crate::mcp::cad_group::{read_component_occurrences, rollup_nested_targets, union};

/// 每行一种颜色。
const MAX_ROWS: usize = LABEL_GROUP_COLORS.len();
const MAX_CONTEXT: usize = 8;
/// 一张图的焦点与参照合计不超过 128 个实例。
const MAX_TARGETS: usize = 120;
/// 定位图每行最多抽查这么多个实例是否可见，合计不超过行数上限。
const CHECKED_PER_ROW: usize = 3;
const MAX_DETAILS: usize = 2;
/// 对不上的行最多列这么多个还没归属的组件定义。
const MAX_UNASSIGNED: usize = 20;
const LOCATION_SIZE: [u32; 2] = [1440, 1080];
/// 局部放大的画面高度，按中心件包围盒对角线的倍数。
const DETAIL_SPAN: f64 = 2.5;
const CANDIDATE_TITLE: &str = "候选，待复核";
const REVIEW_NOTE: &str = "把 needsReview 各行的 differences 原样告诉工程师，请他在「项目设置 → 资料」里确认或否认。确认之前不要改用别的行或别的工具给这些行出图";

enum Selection {
    Rows(Vec<u32>),
    /// 工程师要看这一行的候选长什么样。
    Candidate(u32),
}

pub(in crate::mcp) struct Args {
    selection: Selection,
    context: Vec<String>,
}

type Placed = Vec<(String, CadCandidateBounds)>;

/// 出图前备好的判定、实例树和全部实体的位置。
pub(in crate::mcp) struct Prepared {
    report: BomReviewReport,
    occurrences: Vec<Occurrence>,
    placed: Placed,
}

pub(in crate::mcp) fn schema() -> Value {
    object(
        json!({
            "bomRows": {
                "type": "array", "minItems": 1, "maxItems": MAX_ROWS, "uniqueItems": true,
                "items": {"type": "integer", "minimum": 1},
                "description": "生产 BOM 行号，每行一种颜色；与 candidateRow 二选一",
            },
            "candidateRow": {
                "type": "integer", "minimum": 1,
                "description": "只画这一行还没复核的候选，仅在工程师要求看候选时使用；与 bomRows 二选一",
            },
            "context": {
                "type": "array", "maxItems": MAX_CONTEXT, "items": {"type": "string"},
                "description": "可选：作白模参照的实例路径；省略时用整机里体积最大的零件",
            },
        }),
        &[],
    )
}

pub(in crate::mcp) fn parse(args: Value) -> Result<Args, RenderError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Input {
        #[serde(default)]
        bom_rows: Vec<u32>,
        candidate_row: Option<u32>,
        #[serde(default)]
        context: Vec<String>,
    }
    let mut input: Input =
        serde_json::from_value(args).map_err(|e| RenderError::Invalid(e.to_string()))?;
    let mut seen = HashSet::new();
    input.bom_rows.retain(|row| seen.insert(*row));
    let selection = match (input.bom_rows.len(), input.candidate_row) {
        (0, Some(row)) => Selection::Candidate(row),
        (1..=MAX_ROWS, None) => Selection::Rows(input.bom_rows),
        _ => {
            return Err(RenderError::Invalid(format!(
                "bomRows 一次指定 1 至 {MAX_ROWS} 行，或单独用 candidateRow 看一行的候选"
            )));
        }
    };
    if input.context.len() > MAX_CONTEXT {
        return Err(RenderError::Invalid(format!(
            "context 最多指定 {MAX_CONTEXT} 个实例"
        )));
    }
    Ok(Args {
        selection,
        context: canonical_paths(input.context)?,
    })
}

struct Shown {
    occurrence: String,
    /// 定位图里的视线命中了它；为空表示没有抽查到。
    visible: Option<bool>,
}

/// 图上的一种颜色：对上的一整行，或待复核行里的一组候选。
struct Layer<'a> {
    row: &'a BomLineReview,
    candidate: Option<(usize, &'a BomCandidateGroup)>,
    prefix: &'static str,
    color: &'static str,
    color_name: &'static str,
    shown: Vec<Shown>,
    total: usize,
    omitted: usize,
    merged_into: Vec<u32>,
}

impl<'a> Layer<'a> {
    fn new(
        slot: usize,
        row: &'a BomLineReview,
        candidate: Option<(usize, &'a BomCandidateGroup)>,
    ) -> Self {
        let (prefix, color, color_name) = LABEL_GROUP_COLORS[slot];
        let shown: Vec<Shown> = candidate
            .map_or(row.candidates.as_slice(), |(_, group)| {
                std::slice::from_ref(group)
            })
            .iter()
            .flat_map(|group| &group.occurrences)
            .map(|occurrence| Shown {
                occurrence: occurrence.clone(),
                visible: None,
            })
            .collect();
        Self {
            row,
            candidate,
            prefix,
            color,
            color_name,
            total: shown.len(),
            shown,
            omitted: 0,
            merged_into: Vec::new(),
        }
    }

    fn label(&self) -> String {
        let name = self
            .candidate
            .map_or(&self.row.name, |(_, group)| &group.component);
        format!("{}第{}行 {name}", self.prefix, self.row.bom_row)
    }

    /// 图上没有文字，图名写明每种颜色是什么。
    fn legend(&self) -> String {
        let (row, color) = (self.row.bom_row, self.color_name);
        match self.candidate {
            Some((n, _)) => format!("第{row}行候选{}{color}", n + 1),
            None if self.row.state == BomMatchState::Confirmed => {
                format!("第{row}行{color}（工程师确认）")
            }
            None => format!("第{row}行{color}"),
        }
    }

    fn drawn(&self) -> Value {
        json!({
            "color": self.color,
            "colorName": self.color_name,
            "omitted": self.omitted,
            "mergedInto": self.merged_into,
            "instances": self.shown.iter().map(|shown| json!({
                "occurrence": shown.occurrence, "visible": shown.visible,
            })).collect::<Vec<_>>(),
        })
    }
}

fn row_json(row: &BomLineReview, layers: &[Layer<'_>], report: &BomReviewReport) -> Value {
    let mut layers = layers.iter().filter(|l| l.row.bom_row == row.bom_row);
    let mut out = json!({
        "bomRow": row.bom_row,
        "name": row.name,
        "drawingNo": row.drawing_no,
        "specification": row.specification,
        "qtyProduct": row.qty_product,
        "state": row.state,
        "count": row.count,
    });
    if row.state.is_settled() {
        if let Some(drawn) = layers.next() {
            out["drawn"] = drawn.drawn();
        }
        out["reason"] = json!(row.candidates.iter().map(|g| &g.reason).collect::<Vec<_>>());
        if !row.differences.is_empty() {
            out["differences"] = json!(row.differences);
        }
        return out;
    }
    if row.state == BomMatchState::NeedsReview {
        out["differences"] = json!(row.differences);
        out["candidates"] = row
            .candidates
            .iter()
            .map(|group| {
                let drawn = layers
                    .clone()
                    .find(|l| l.candidate.is_some_and(|(_, own)| std::ptr::eq(own, group)));
                json!({
                    "component": group.component, "count": group.count, "reason": group.reason,
                    "drawn": drawn.map(Layer::drawn),
                })
            })
            .collect();
    }
    let rejected = row
        .decisions
        .iter()
        .filter(|decision| decision.verdict == BomReviewVerdict::Rejected)
        .count();
    if rejected > 0 {
        out["rejectedByEngineer"] = json!(rejected);
    }
    out["unassigned"] = nearest_counts(row, report);
    out
}

/// 还没归到任何行的组件定义，件数接近的在前。
fn nearest_counts(row: &BomLineReview, report: &BomReviewReport) -> Value {
    let mut nearest: Vec<_> = report.unassigned.iter().collect();
    if let Some(Quantity::Count { value }) = row.qty_product {
        nearest.sort_by_key(|part| part.count.abs_diff(value));
    }
    nearest.truncate(MAX_UNASSIGNED);
    json!(nearest)
}

/// 同一实例归先请求的行，下级实例并入同时请求的上级；再按颜色分配出图额度。
fn assign(layers: &mut [Layer<'_>]) {
    let mut owners = HashMap::<String, Vec<u32>>::new();
    for (index, layer) in layers.iter().enumerate() {
        for shown in &layer.shown {
            owners
                .entry(shown.occurrence.clone())
                .or_default()
                .push(index as u32);
        }
    }
    let paths: Vec<String> = owners.keys().cloned().collect();
    let roots = rollup_nested_targets(&paths, &mut owners);
    let numbers: Vec<u32> = layers.iter().map(|layer| layer.row.bom_row).collect();
    for (index, layer) in layers.iter_mut().enumerate() {
        let index = index as u32;
        for claims in roots.iter().filter_map(|root| owners.get(root)) {
            let owner = numbers[claims[0] as usize];
            if claims[0] != index && claims.contains(&index) && !layer.merged_into.contains(&owner)
            {
                layer.merged_into.push(owner);
            }
        }
        layer.shown.retain(|shown| {
            owners
                .get(&shown.occurrence)
                .is_some_and(|claims| claims[0] == index)
        });
    }
    let counts: Vec<usize> = layers.iter().map(|layer| layer.shown.len()).collect();
    for (layer, quota) in layers.iter_mut().zip(share(&counts, MAX_TARGETS)) {
        layer.omitted = layer.shown.len() - quota;
        layer.shown.truncate(quota);
    }
}

/// 额度按行均分，用不完的让给还不够的行。
fn share(counts: &[usize], limit: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..counts.len()).collect();
    order.sort_by_key(|&i| counts[i]);
    let mut quotas = vec![0; counts.len()];
    let mut left = limit;
    for (done, i) in order.into_iter().enumerate() {
        quotas[i] = counts[i].min(left / (counts.len() - done));
        left -= quotas[i];
    }
    quotas
}

#[derive(Deserialize)]
struct PlacedBody {
    path: Vec<u64>,
    bbox: CadCandidateBounds,
}

/// 整机全部实体的所属实例和世界包围盒：从顶层实例各查一次，不逐个查零件。
fn placed_bodies(
    renderer: &mut Renderer,
    occurrences: &[Occurrence],
) -> Result<Placed, RenderError> {
    let mut placed = Vec::new();
    for top in occurrences
        .iter()
        .filter(|o| !o.occurrence_id.contains('/') && o.effective_body_count() > 0)
    {
        let (_, mut props) = renderer.placed_occurrence(&top.occurrence_id)?;
        let bodies: Vec<PlacedBody> = serde_json::from_value(props["bodies"].take())
            .map_err(|e| RenderError::Protocol(e.to_string()))?;
        placed.extend(bodies.into_iter().map(|body| {
            let path: Vec<String> = body.path.iter().map(u64::to_string).collect();
            (path.join("/"), body.bbox)
        }));
    }
    Ok(placed)
}

fn largest_part(placed: &[(String, CadCandidateBounds)]) -> Option<String> {
    let mut parts = BTreeMap::<&str, CadCandidateBounds>::new();
    for (path, bounds) in placed {
        parts
            .entry(path)
            .and_modify(|all| *all = union(*all, *bounds))
            .or_insert(*bounds);
    }
    let volume = |b: &CadCandidateBounds| (0..3).map(|i| b.max[i] - b.min[i]).product::<f64>();
    parts
        .into_iter()
        .max_by(|(_, a), (_, b)| volume(a).total_cmp(&volume(b)))
        .map(|(path, _)| path.to_owned())
}

fn diagonal(bounds: &CadCandidateBounds) -> f64 {
    (0..3)
        .map(|i| (bounds.max[i] - bounds.min[i]).powi(2))
        .sum::<f64>()
        .sqrt()
}

fn farthest_corner(bounds: &CadCandidateBounds, point: [f64; 3]) -> f64 {
    (0..3)
        .map(|i| {
            (bounds.min[i] - point[i])
                .abs()
                .max((bounds.max[i] - point[i]).abs())
                .powi(2)
        })
        .sum::<f64>()
        .sqrt()
}

fn legend<'a>(layers: impl Iterator<Item = &'a Layer<'a>>) -> String {
    layers.map(Layer::legend).collect::<Vec<_>>().join("、")
}

fn focus_json<'a>(targets: impl Iterator<Item = (&'a Layer<'a>, &'a Shown)>) -> Vec<Value> {
    targets
        .map(|(layer, shown)| json!({"occurrence": shown.occurrence, "label": layer.label()}))
        .collect()
}

/// 去掉锚点、机位和逐件明细：上百个目标的三张图会超过单次结果的字节上限。
fn brief(mut meta: Value) -> Value {
    if let Some(fields) = meta.as_object_mut() {
        for key in ["anchors", "camera", "focus", "retake"] {
            fields.remove(key);
        }
    }
    meta
}

pub(in crate::mcp) fn difference_text(row: &BomLineReview) -> String {
    row.differences
        .iter()
        .map(|item| {
            let field = match item.field {
                BomDifferenceField::DrawingNo => "图号",
                BomDifferenceField::Revision => "版次",
                BomDifferenceField::Name => "名称",
                BomDifferenceField::Specification => "规格",
                BomDifferenceField::Count => "件数",
                BomDifferenceField::Contested => {
                    return format!(
                        "实例也是{}的候选",
                        item.model.as_deref().unwrap_or_default()
                    );
                }
            };
            let text = |value: &Option<String>| value.clone().unwrap_or_else(|| "无".into());
            format!(
                "{field} BOM {}，图纸 {}",
                text(&item.bom),
                text(&item.model)
            )
        })
        .collect::<Vec<_>>()
        .join("；")
}

fn warn<'a>(artifact: &mut StudioArtifact, layers: impl Iterator<Item = &'a Layer<'a>>) {
    let mut candidate = None;
    for layer in layers {
        if layer.candidate.is_some() {
            candidate = Some(layer.row);
        } else if !layer.row.differences.is_empty() {
            artifact.warnings.push(format!(
                "{}：{}",
                layer.legend(),
                difference_text(layer.row)
            ));
        }
        if layer.omitted > 0 {
            artifact.warnings.push(format!(
                "{}：共{}处，{}处未画",
                layer.legend(),
                layer.total,
                layer.omitted
            ));
        }
    }
    if let Some(row) = candidate {
        artifact.title = format!("{CANDIDATE_TITLE} · {}", artifact.title);
        artifact.warnings.insert(
            0,
            format!(
                "{CANDIDATE_TITLE}：第{}行{}",
                row.bom_row,
                difference_text(row)
            ),
        );
    }
}

/// 要列出的行和要画的颜色。
fn select<'a>(
    selection: &Selection,
    report: &'a BomReviewReport,
) -> Result<(Vec<&'a BomLineReview>, Vec<Layer<'a>>), RenderError> {
    let find = |number: u32| {
        report
            .rows
            .iter()
            .find(|row| row.bom_row == number)
            .ok_or_else(|| RenderError::Invalid(format!("归档生产 BOM 中没有第 {number} 行")))
    };
    let (rows, mut layers): (Vec<_>, Vec<_>) = match selection {
        Selection::Rows(numbers) => {
            let rows = numbers
                .iter()
                .map(|&number| find(number))
                .collect::<Result<Vec<_>, _>>()?;
            let layers = rows
                .iter()
                .filter(|row| row.state.is_settled())
                .enumerate()
                .map(|(slot, row)| Layer::new(slot, row, None))
                .collect();
            (rows, layers)
        }
        Selection::Candidate(number) => {
            let row = find(*number)?;
            if row.state != BomMatchState::NeedsReview {
                return Err(RenderError::Invalid(format!(
                    "第 {number} 行没有待复核的候选；对得上的行用 bomRows 出图"
                )));
            }
            let layers = row
                .candidates
                .iter()
                .enumerate()
                .take(MAX_ROWS)
                .map(|(slot, group)| Layer::new(slot, row, Some((slot, group))))
                .collect();
            (vec![row], layers)
        }
    };
    assign(&mut layers);
    Ok((rows, layers))
}

fn summary(rows: &[&BomLineReview], layers: &[Layer<'_>], report: &BomReviewReport) -> Value {
    let mut out = json!({
        "rows": rows.iter().map(|row| row_json(row, layers, report)).collect::<Vec<_>>(),
        "context": {"source": "none", "occurrences": []},
        "views": [],
        "detailOmittedRows": [],
        "previewOnly": true,
    });
    if rows
        .iter()
        .any(|row| row.state == BomMatchState::NeedsReview)
    {
        out["reviewNote"] = json!(REVIEW_NOTE);
    }
    out
}

/// 一行都没对上时只有清单，不用打开模型。
pub(in crate::mcp) fn listing(
    args: &Args,
    report: &BomReviewReport,
) -> Result<Option<Value>, RenderError> {
    let (rows, layers) = select(&args.selection, report)?;
    Ok(layers.is_empty().then(|| summary(&rows, &layers, report)))
}

/// 引擎头一次算整机包围盒要十几秒，之后有缓存。赶在就绪通知之前算好，出图本身才不会超时。
pub(in crate::mcp) fn prepare(
    renderer: &mut Renderer,
    report: BomReviewReport,
) -> Result<Prepared, RenderError> {
    let occurrences = read_component_occurrences(renderer)?;
    let placed = placed_bodies(renderer, &occurrences)?;
    Ok(Prepared {
        report,
        occurrences,
        placed,
    })
}

/// 每种颜色按等步长抽几件。序号与定位图的焦点顺序一致。
fn checked_indexes(layers: &[Layer<'_>]) -> Vec<usize> {
    let counts: Vec<usize> = layers.iter().map(|layer| layer.shown.len()).collect();
    let mut start = 0;
    let mut indexes = Vec::new();
    let wanted: Vec<usize> = counts.iter().map(|n| *n.min(&CHECKED_PER_ROW)).collect();
    for (&count, quota) in counts.iter().zip(share(&wanted, MAX_ROWS)) {
        indexes.extend((0..quota).map(|n| start + n * count / quota));
        start += count;
    }
    indexes
}

type Drawn = (Value, Vec<(StudioArtifact, Vec<u8>)>);

pub(in crate::mcp) fn run(
    renderer: &mut Renderer,
    args: Args,
    prepared: &Prepared,
    (pid, sha): (&str, &str),
) -> Result<Drawn, RenderError> {
    let Prepared {
        report,
        occurrences,
        placed,
    } = prepared;
    let (rows, mut layers) = select(&args.selection, report)?;
    let mut context = json!({"source": "none", "occurrences": []});
    let mut views = Vec::new();
    let mut artifacts = Vec::new();
    let mut without_detail = Vec::new();
    let targets: Vec<&str> = layers
        .iter()
        .flat_map(|layer| &layer.shown)
        .map(|shown| shown.occurrence.as_str())
        .collect();
    let automatic = args.context.is_empty();
    let references = if automatic {
        largest_part(placed).into_iter().collect()
    } else {
        for path in &args.context {
            if !occurrences.iter().any(|o| &o.occurrence_id == path) {
                return Err(RenderError::Invalid(format!("STEP 中没有实例 {path}")));
            }
            if targets.iter().any(|target| within(path, target)) {
                return Err(RenderError::Invalid(format!(
                    "context 不能是目标实例本身或其下级：{path}"
                )));
            }
        }
        args.context
    };
    // 目标自身就是最大的零件时没有可衬托它的参照。
    let backdrop: &[String] = if references
        .iter()
        .any(|path| targets.iter().any(|target| within(path, target)))
    {
        &[]
    } else {
        &references
    };
    if !backdrop.is_empty() {
        context = json!({
            "source": if automatic { "auto" } else { "given" }, "occurrences": backdrop,
        });
    }
    let bounds_of = |path: &str| {
        placed
            .iter()
            .filter(|(body, _)| within(body, path))
            .map(|(_, bounds)| *bounds)
            .reduce(union)
            .ok_or_else(|| RenderError::Protocol(format!("实例 {path} 没有实体包围盒")))
    };
    let frame = targets
        .iter()
        .copied()
        .chain(backdrop.iter().map(String::as_str))
        .map(bounds_of)
        .reduce(|a, b| Ok(union(a?, b?)))
        .transpose()?
        .map_or(0.0, |all| diagonal(&all));

    let drawn = || layers.iter().filter(|layer| !layer.shown.is_empty());
    let mut location = subjects(json!({"views": [{
        "subject": if backdrop.is_empty() && targets.len() == 1 { "assembly" } else { "assemblyPart" },
        "intent": legend(drawn()),
        "focus": focus_json(drawn().flat_map(|layer| layer.shown.iter().map(move |s| (layer, s)))),
        "context": backdrop,
        "size": {"width": LOCATION_SIZE[0], "height": LOCATION_SIZE[1]},
    }]}))?
    .remove(0);
    location.role = Some(Role::Location);
    let indexes = checked_indexes(&layers);
    let checked: Vec<String> = indexes
        .iter()
        .map(|&index| targets[index].to_owned())
        .collect();
    let view = renderer.render_sampled(&location.request, &indexes)?;
    let (meta, mut artifact, png) = location.artifact(renderer, pid, sha, view)?;
    warn(&mut artifact, layers.iter());
    artifacts.push((artifact, png));
    let hits: Vec<String> = meta["anchors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|anchor| anchor["occurrence"].as_str().map(str::to_owned))
        .collect();
    for shown in layers.iter_mut().flat_map(|layer| &mut layer.shown) {
        shown.visible = checked
            .contains(&shown.occurrence)
            .then(|| hits.iter().any(|hit| within(hit, &shown.occurrence)));
    }

    let mut detailed = HashSet::new();
    for layer in layers.iter().filter(|layer| !layer.shown.is_empty()) {
        if detailed.contains(layer.color) {
            continue;
        }
        let seen = layer
            .shown
            .iter()
            .find(|shown| shown.visible == Some(true))
            .map(|shown| Ok::<_, RenderError>((shown, bounds_of(&shown.occurrence)?)))
            .transpose()?;
        let Some((seen, center)) = seen
            .filter(|(_, b)| views.len() < MAX_DETAILS && DETAIL_SPAN * diagonal(b) < 0.5 * frame)
        else {
            without_detail.push(layer.row.bom_row);
            continue;
        };
        let point = [0, 1, 2].map(|i| (center.min[i] + center.max[i]) / 2.0);
        let span = DETAIL_SPAN * diagonal(&center);
        let mut near = Vec::new();
        let mut centered = 0;
        for layer in &layers {
            for shown in &layer.shown {
                if farthest_corner(&bounds_of(&shown.occurrence)?, point) <= span / 2.0 {
                    if std::ptr::eq(shown, seen) {
                        centered = near.len();
                    }
                    near.push((layer, shown));
                }
            }
        }
        let around: Vec<&String> = references
            .iter()
            .filter(|path| {
                !near
                    .iter()
                    .any(|(_, shown)| within(path, &shown.occurrence))
            })
            .collect();
        let covered: HashSet<&str> = near.iter().map(|(layer, _)| layer.color).collect();
        let included = || layers.iter().filter(|layer| covered.contains(layer.color));
        let mut detail = subjects(json!({"views": [{
            "subject": "detail",
            "intent": legend(included()),
            "focus": focus_json(near.iter().copied()),
            "context": around,
            "viewDirection": meta["reuse"]["viewDirection"],
            "framing": {"target": point, "distance": span / 0.8},
        }]}))?
        .remove(0);
        detail.role = Some(Role::Detail);
        // 机位和参照同定位图，遮挡情况不变，只核对放大的这一件。
        let view = renderer.render_sampled(&detail.request, &[centered])?;
        let (meta, mut artifact, png) = detail.artifact(renderer, pid, sha, view)?;
        warn(&mut artifact, included());
        views.push(brief(meta));
        artifacts.push((artifact, png));
        detailed.extend(covered);
    }
    views.insert(0, brief(meta));
    without_detail.dedup();
    let mut out = summary(&rows, &layers, report);
    out["context"] = context;
    out["views"] = json!(views);
    out["detailOmittedRows"] = json!(without_detail);
    Ok((out, artifacts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quota_left_by_small_rows_goes_to_the_large_ones() {
        assert_eq!(share(&[466, 13, 2], 120), [105, 13, 2]);
        assert_eq!(share(&[100, 100], 120), [60, 60]);
        assert_eq!(share(&[3, 0], 120), [3, 0]);
    }

    #[test]
    fn rows_are_limited_to_the_colors_and_exclude_a_candidate_row() {
        let rows: Vec<usize> = (1..=MAX_ROWS + 1).collect();
        assert!(parse(json!({"bomRows": rows})).is_err());
        assert!(parse(json!({"bomRows": rows[1..]})).is_ok());
        assert!(parse(json!({"bomRows": []})).is_err());
        assert!(parse(json!({"candidateRow": 3})).is_ok());
        assert!(parse(json!({"bomRows": [2], "candidateRow": 3})).is_err());
    }
}
