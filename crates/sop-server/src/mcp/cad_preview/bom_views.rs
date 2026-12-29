//! 按 BOM 行出图：对得上的行在整机里标出全部实例，对不上的只列差异，等工程师复核。

use std::collections::{BTreeSet, HashSet};

use sop_ingest::Occurrence;
use sop_model::{
    BomCandidateGroup, BomDifferenceField, BomLineReview, BomMatchState, BomReviewReport,
    BomReviewVerdict, Quantity,
};
use sop_render::{
    LABEL_GROUP_COLORS, MarkRequest, Marked, MarkedFigure, MarkedRow, SceneBodies, Surroundings,
};

use super::*;
use crate::mcp::cad_group::{read_component_occurrences, rollup_nested_targets, union};

/// 每行一种颜色。
pub const MAX_ROWS: usize = LABEL_GROUP_COLORS.len();
const MAX_CONTEXT: usize = 8;
/// 每件都逐个列出可见性，再多就超过单次结果的字节上限。
pub(crate) const MAX_TARGETS: usize = 512;
/// `cad_preview` 一张图最多收这么多个焦点和参照，超过就不给 `reuse`。
const MAX_REUSED: usize = 128;
pub(crate) const MAX_DETAILS: usize = 4;
/// 包围盒相距不超过它（毫米）的零件才可能承接目标。
const NEAR_MM: f64 = 0.05;
/// 一件最多看这么多个邻件是不是贴着它。
const MAX_AROUND: usize = 8;
/// 对不上的行最多列这么多个还没归属的组件定义。
const MAX_UNASSIGNED: usize = 20;
const REVIEW_NOTE: &str = "把 needsReview 各行的 differences 原样告诉工程师，请他在「项目设置 → 资料」里确认或否认。确认之前不要改用别的行或别的工具给这些行出图";

enum Selection {
    Rows(Vec<u32>),
    /// 工程师要看这一行的候选长什么样。
    Candidate(u32),
}

pub(crate) struct Args {
    selection: Selection,
    context: Vec<String>,
}

pub(in crate::mcp) type Placed = Vec<(String, CadCandidateBounds)>;

/// 出图前备好的判定、实例树和全部实体的位置。
pub(in crate::mcp) struct Prepared {
    report: BomReviewReport,
    occurrences: Vec<Occurrence>,
    placed: Placed,
    scene: SceneBodies,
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
    let input: Input =
        serde_json::from_value(args).map_err(|e| RenderError::Invalid(e.to_string()))?;
    Args::new(input.bom_rows, input.candidate_row, input.context)
}

impl Args {
    pub(crate) fn new(
        mut rows: Vec<u32>,
        candidate: Option<u32>,
        context: Vec<String>,
    ) -> Result<Self, RenderError> {
        let mut seen = HashSet::new();
        rows.retain(|row| seen.insert(*row));
        let selection = match (rows.len(), candidate) {
            (0, Some(row)) => Selection::Candidate(row),
            (1..=MAX_ROWS, None) => Selection::Rows(rows),
            _ => {
                return Err(RenderError::Invalid(format!(
                    "bomRows 一次指定 1 至 {MAX_ROWS} 行，或单独用 candidateRow 看一行的候选"
                )));
            }
        };
        if context.len() > MAX_CONTEXT {
            return Err(RenderError::Invalid(format!(
                "context 最多指定 {MAX_CONTEXT} 个实例"
            )));
        }
        Ok(Self {
            selection,
            context: canonical_paths(context)?,
        })
    }
}

struct Shown {
    occurrence: String,
    /// 定位图里有它的可见像素。
    visible: bool,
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
                visible: false,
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

    /// 图上只有行号，图名写明每种颜色是什么。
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
pub(in crate::mcp) fn placed_bodies(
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

pub(in crate::mcp) fn volume(bounds: &CadCandidateBounds) -> f64 {
    (0..3).map(|i| bounds.max[i] - bounds.min[i]).product()
}

/// 每个零件的世界包围盒。
pub(in crate::mcp) fn part_bounds(
    placed: &[(String, CadCandidateBounds)],
) -> BTreeMap<&str, CadCandidateBounds> {
    let mut parts = BTreeMap::<&str, CadCandidateBounds>::new();
    for (path, bounds) in placed {
        parts
            .entry(path)
            .and_modify(|all| *all = union(*all, *bounds))
            .or_insert(*bounds);
    }
    parts
}

/// `target` 周围比它大、图上还没有的零件。机身的面太多，从不参与查找，只记下没列全。
fn surroundings(
    parts: &BTreeMap<&str, CadCandidateBounds>,
    scene: &SceneBodies,
    target: &str,
    drawn: &[&str],
    largest: Option<&str>,
) -> Result<Surroundings, RenderError> {
    let own = parts
        .iter()
        .filter(|(path, _)| within(path, target))
        .map(|(_, bounds)| *bounds)
        .reduce(union)
        .ok_or_else(|| RenderError::Protocol(format!("实例 {target} 没有实体包围盒")))?;
    let mut near: Vec<(f64, &str)> = parts
        .iter()
        .filter(|(path, bounds)| {
            volume(bounds) > volume(&own)
                && (0..3).all(|i| {
                    bounds.min[i] <= own.max[i] + NEAR_MM && bounds.max[i] >= own.min[i] - NEAR_MM
                })
                && !drawn.iter().any(|root| within(path, root))
        })
        .map(|(path, bounds)| (volume(bounds), *path))
        .collect();
    let all = near.len();
    near.retain(|(_, path)| Some(*path) != largest);
    near.sort_by(|a, b| b.0.total_cmp(&a.0));
    near.truncate(MAX_AROUND);
    Ok(Surroundings {
        bodies: scene.bodies(target)?.to_vec(),
        partial: near.len() < all,
        around: near
            .into_iter()
            .map(|(_, path)| {
                let bodies = scene.direct_bodies(path).map(str::to_owned).collect();
                (path.to_owned(), bodies)
            })
            .collect(),
    })
}

fn legend<'a>(layers: impl Iterator<Item = &'a Layer<'a>>) -> String {
    layers.map(Layer::legend).collect::<Vec<_>>().join("、")
}

/// 一张图的归档记录和元数据。可见性逐件按像素数过，`risks` 只看这张图自己的结果。
fn publish(
    role: Role,
    figure: MarkedFigure,
    layers: &[Layer<'_>],
    context: &[String],
    origin: Origin<'_>,
) -> Result<(Value, StudioArtifact, Vec<u8>), RenderError> {
    if figure.png.len() as u64 > MAX_IMAGE_BYTES {
        return Err(RenderError::Image("按行出图的图片超过 5 MiB".into()));
    }
    let detail = role == Role::Detail;
    let included: Vec<&Layer<'_>> = layers
        .iter()
        .enumerate()
        .filter(|(row, _)| figure.parts.iter().any(|part| part.row == *row))
        .map(|(_, layer)| layer)
        .collect();
    let intent = legend(included.iter().copied());
    let kind = if detail {
        ArtifactKind::Detail
    } else if context.is_empty() && figure.parts.len() == 1 {
        ArtifactKind::Assembly
    } else {
        ArtifactKind::AssemblyPart
    };
    let focus: Vec<(&Layer<'_>, &str)> = figure
        .parts
        .iter()
        .map(|part| {
            let layer = &layers[part.row];
            (layer, layer.shown[part.index].occurrence.as_str())
        })
        .collect();
    let sources = focus
        .iter()
        .map(|(_, path)| ("焦点", *path))
        .chain(context.iter().map(|path| ("参照", path.as_str())))
        .map(|(role, path)| Source {
            kind: sop_model::SourceKind::Cad,
            reference: format!("{role} {path}"),
            note: Some(origin.sha256.to_owned()),
        })
        .collect();
    let mut artifact = StudioArtifact {
        project_id: origin.project.to_owned(),
        kind,
        title: format!(
            "{} · {intent}",
            if detail {
                "局部放大"
            } else {
                "整机定位"
            }
        ),
        sha256: sop_store::sha256_hex(&figure.png),
        size: figure.png.len() as u64,
        sources,
        warnings: Vec::new(),
    };
    warn(&mut artifact, included.iter().copied());
    let visible = figure.parts.iter().filter(|part| part.visible).count();
    let covered = visible < figure.parts.len();
    if covered {
        artifact.warnings.push(format!(
            "{} 件被挡住看不清，半透明的是它们的位置",
            figure.parts.len() - visible
        ));
    }
    origin
        .claims
        .mark_references(context, &[], &mut artifact.warnings);
    (artifact.warnings).extend(figure.support_note.map(str::to_owned));
    let mut meta = json!({
        "subject": kind,
        "role": role.as_str(),
        "bomRows": included.iter().map(|layer| layer.row.bom_row).collect::<BTreeSet<_>>(),
        "image": {"width": figure.size[0], "height": figure.size[1]},
        "turned": figure.turned,
        "composition": {
            "focusCount": figure.parts.len(),
            "visibleFocus": visible,
            "focusShare": round_share(figure.focus_share),
        },
        "risks": if covered { vec!["occluded"] } else { vec![] },
        "warnings": artifact.warnings,
        "sha256": artifact.sha256,
    });
    if focus.len() + context.len() <= MAX_REUSED {
        meta["reuse"] = json!({
            "purpose": ViewPurpose::LocalAssembly,
            "style": RenderStyle::AccentModel,
            "intent": intent,
            "focus": focus.iter().map(|(layer, path)| {
                json!({"occurrence": path, "label": layer.label()})
            }).collect::<Vec<_>>(),
            "context": context,
            "side": Side::Front,
            "viewDirection": figure.view_direction,
            "framing": {"target": figure.target, "distance": figure.distance},
        });
    }
    Ok((meta, artifact, figure.png))
}

/// 一行对不上的各项，可直接显示。
pub fn difference_text(row: &BomLineReview) -> String {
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
    flag_candidates(
        candidate.into_iter(),
        &mut artifact.title,
        &mut artifact.warnings,
    );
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
pub(crate) fn listing(args: &Args, report: &BomReviewReport) -> Result<Option<Value>, RenderError> {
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
    let scene = renderer.scene_bodies()?;
    Ok(Prepared {
        report,
        occurrences,
        placed,
        scene,
    })
}

type Drawn = (Value, Vec<(StudioArtifact, Vec<u8>)>);

/// 对话以外的调用方在自己打开的模型上出图，没有客户端在等，不限时。
pub(crate) fn draw(
    renderer: &mut Renderer,
    args: Args,
    report: BomReviewReport,
    project: &str,
    claims: &Claims,
    max_details: usize,
) -> Result<Drawn, RenderError> {
    let sha256 = report.step_sha256.clone();
    let prepared = prepare(renderer, report)?;
    run_with_options(
        renderer,
        args,
        &prepared,
        Origin {
            project,
            sha256: &sha256,
            claims,
        },
        false,
        max_details,
    )
}

pub(in crate::mcp) fn run(
    renderer: &mut Renderer,
    args: Args,
    prepared: &Prepared,
    origin: Origin<'_>,
    time_limited: bool,
) -> Result<Drawn, RenderError> {
    run_with_options(renderer, args, prepared, origin, time_limited, MAX_DETAILS)
}

fn run_with_options(
    renderer: &mut Renderer,
    args: Args,
    prepared: &Prepared,
    origin: Origin<'_>,
    time_limited: bool,
    max_details: usize,
) -> Result<Drawn, RenderError> {
    let Prepared {
        report,
        occurrences,
        placed,
        scene,
    } = prepared;
    let (rows, mut layers) = select(&args.selection, report)?;
    let targets: Vec<&str> = layers
        .iter()
        .flat_map(|layer| &layer.shown)
        .map(|shown| shown.occurrence.as_str())
        .collect();
    let automatic = args.context.is_empty();
    let parts = part_bounds(placed);
    let largest = parts
        .iter()
        .max_by(|(_, a), (_, b)| volume(a).total_cmp(&volume(b)))
        .map(|(path, _)| *path);
    let mut backdrop: Vec<String> = if automatic {
        largest.map(str::to_owned).into_iter().collect()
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
    if backdrop
        .iter()
        .any(|path| targets.iter().any(|target| within(path, target)))
    {
        backdrop.clear();
    }
    let request = MarkRequest {
        rows: layers
            .iter()
            .map(|layer| MarkedRow {
                number: layer.row.bom_row,
                occurrences: layer
                    .shown
                    .iter()
                    .map(|shown| shown.occurrence.clone())
                    .collect(),
            })
            .collect(),
        backdrop,
        max_details,
        time_limited,
    };
    let drawn: Vec<&str> = request
        .rows
        .iter()
        .flat_map(|row| &row.occurrences)
        .chain(&request.backdrop)
        .map(String::as_str)
        .collect();
    let Marked { location, details } = renderer.mark_rows(&request, &|row, index| {
        let target = &request.rows[row].occurrences[index];
        surroundings(&parts, scene, target, &drawn, largest)
    })?;
    let backdrop = request.backdrop;
    for part in &location.parts {
        layers[part.row].shown[part.index].visible = part.visible;
    }
    let mut without_detail: Vec<u32> = layers
        .iter()
        .enumerate()
        .filter(|(row, layer)| {
            !layer.shown.is_empty() && !details.iter().any(|(detailed, _)| detailed == row)
        })
        .map(|(_, layer)| layer.row.bom_row)
        .collect();
    without_detail.dedup();
    let mut views = Vec::new();
    let mut artifacts = Vec::new();
    for (role, figure) in std::iter::once((Role::Location, location)).chain(
        details
            .into_iter()
            .map(|(_, figure)| (Role::Detail, figure)),
    ) {
        let context = [backdrop.as_slice(), &figure.supports].concat();
        let (meta, artifact, png) = publish(role, figure, &layers, &context, origin)?;
        views.push(meta);
        artifacts.push((artifact, png));
    }
    let mut out = summary(&rows, &layers, report);
    if !backdrop.is_empty() {
        out["context"] = json!({
            "source": if automatic { "auto" } else { "given" }, "occurrences": backdrop,
        });
    }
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
