//! 一次核对整批 BOM 选件，只打开一个模型。命令行把图片和清单一起发布，对话里归档成预览图。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::error::Error;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};
use sop_model::{
    ArtifactKind, BomExportKind as Kind, BomExportPlan, BomExportSource, BomExportView,
    BomLineReview, BomReviewReport, CadCandidateBounds, Camera, Projection, RenderStyle,
    StudioArtifact, ViewPurpose, ViewerPlacement, ViewerSnapshot,
};
use sop_render::{
    FocusTarget, LABEL_GROUP_COLORS, RenderError, Renderer, canonical_occurrence_path,
};
use sop_store::{IngestRecord, Store};

use crate::bom_figures::verify_snapshot;
use crate::mcp::cad_choice;
use crate::mcp::cad_preview::{Claims, MAX_LOCAL_INSTANCES, Origin, Subject, bom_views, within};
use crate::renders::{self, RenderFailureCode};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// 包围盒相距超过它（毫米）的零件不算挨着。
const APART_MM: f64 = 1.0;
const MAX_VIEWS: usize = 16;

struct Selected {
    row: BomLineReview,
    paths: Vec<String>,
}

enum Drawing {
    Location(bom_views::Args),
    Local {
        subject: Box<Subject>,
        keep_side: bool,
    },
}

pub(crate) struct Prepared {
    kind: &'static str,
    pub(crate) title: String,
    selection_sha256: Option<String>,
    focus: Vec<Selected>,
    /// 局部装配的焦点实例在前，参照在后。只按装配原位判断是否分散。
    joined: Vec<String>,
    drawing: Drawing,
}

fn settled_row(rows: &[BomLineReview], n: u32) -> Result<&BomLineReview> {
    let row = rows
        .iter()
        .find(|r| r.bom_row == n)
        .ok_or_else(|| format!("归档 BOM 中没有第 {n} 行"))?;
    if !row.state.is_settled() {
        return Err(cad_choice::unsettled(row, "出图").into());
    }
    Ok(row)
}

fn select_path(used: &mut Vec<(String, String)>, path: &str, owner: &str) -> Result<String> {
    let path = canonical_occurrence_path(path).map_err(|e| format!("{owner}：{e}"))?;
    if let Some((other, previous)) = used
        .iter()
        .find(|(other, _)| within(&path, other) || within(other, &path))
    {
        return Err(format!("{owner} 实例 {path} 与 {previous} 实例 {other} 重复或嵌套").into());
    }
    used.push((path.clone(), owner.to_owned()));
    Ok(path)
}

fn prepare(
    mut view: BomExportView,
    rows: &[BomLineReview],
    known: &HashSet<&str>,
    location: &[u32],
) -> Result<Prepared> {
    if !(1..=bom_views::MAX_ROWS).contains(&view.focus.len()) {
        return Err(format!("focus 需指定 1 至 {} 个不同的 BOM 行", bom_views::MAX_ROWS).into());
    }
    if view.context.len() > 128 {
        return Err("每张图的焦点与参照合计不超过 128 个实例".into());
    }
    let mut focus: Vec<Selected> = Vec::new();
    let mut used = Vec::new();
    let mut count = 0;
    for item in view.focus {
        let n = item.row;
        let row = settled_row(rows, n)?;
        if focus.iter().any(|f| f.row.bom_row == n) {
            return Err(format!("BOM 第 {n} 行重复，请把实例放在同一项里").into());
        }
        let paths = item
            .occurrences
            .unwrap_or_else(|| row.occurrences().map(str::to_owned).collect());
        if paths.is_empty() {
            return Err(format!("BOM 第 {n} 行的实例不能为空").into());
        }
        count += paths.len();
        if count > bom_views::MAX_TARGETS {
            return Err(format!(
                "含 BOM 第 {n} 行共 {count} 个目标，最多 {} 个",
                bom_views::MAX_TARGETS
            )
            .into());
        }
        let owner = format!("BOM 第 {n} 行");
        let mut selected = Vec::new();
        for path in paths {
            let path = select_path(&mut used, &path, &owner)?;
            if !row.occurrences().any(|id| id == path) {
                return Err(format!("实例 {path} 不属于 {owner} 认定的实例").into());
            }
            selected.push(path);
        }
        focus.push(Selected {
            row: row.clone(),
            paths: selected,
        });
    }
    for path in &mut view.context {
        *path = select_path(&mut used, path, "context")?;
        if !known.contains(path.as_str()) {
            return Err(format!("归档 STEP 中没有参照实例 {path}").into());
        }
    }
    if view.kind == Kind::Exploded {
        if view.explode.is_none() || view.context.is_empty() {
            return Err("exploded 必须提供 explode 和不随焦点移动的 context 参照".into());
        }
    } else if view.explode.is_some() {
        return Err("只有 exploded 可以指定 explode".into());
    }
    let (kind, artifact) = match view.kind {
        Kind::Location => {
            if view.direction.is_some()
                || view.view_direction.is_some()
                || view.side.is_some()
                || view.framing.is_some()
                || view.section.is_some()
                || view.style.is_some()
                || view.size.is_some()
            {
                return Err("location 自动取景，只接受 kind、title、focus 和 context".into());
            }
            if view.title.trim().is_empty()
                || view.title.chars().count() > 120
                || view.title.chars().any(char::is_control)
            {
                return Err("图名请用 1 至 120 字的单行文字".into());
            }
            let numbers = focus.iter().map(|f| f.row.bom_row).collect();
            let args = bom_views::Args::new(numbers, None, view.context)?;
            return Ok(Prepared {
                kind: "location",
                title: view.title,
                selection_sha256: None,
                focus,
                joined: Vec::new(),
                drawing: Drawing::Location(args),
            });
        }
        Kind::Viewer | Kind::Assembly => ("assembly", ArtifactKind::Assembly),
        Kind::Pair => ("pair", ArtifactKind::AssemblyPair),
        Kind::Prefab => ("prefab", ArtifactKind::Prefab),
        Kind::Part => ("part", ArtifactKind::Part),
        Kind::Exploded => ("exploded", ArtifactKind::AssemblyPart),
        Kind::Foolproof => ("foolproof", ArtifactKind::Detail),
    };
    if view.section.is_some() && view.direction.is_some() {
        return Err("section 不能与 direction 同用，固定剖视机位请使用 viewDirection".into());
    }
    let style = view.style.unwrap_or(RenderStyle::AccentModel);
    let mut targets = Vec::new();
    for selected in &focus {
        let row = &selected.row;
        let prefix = location
            .iter()
            .position(|&n| n == row.bom_row)
            .filter(|_| style == RenderStyle::AccentModel)
            .map_or("", |slot| LABEL_GROUP_COLORS[slot].0);
        let label = format!("{prefix}第{}行 {}", row.bom_row, row.name);
        targets.extend(selected.paths.iter().map(|path| FocusTarget {
            occurrence: path.clone(),
            label: Some(label.clone()),
        }));
    }
    if style == RenderStyle::AccentModel {
        sop_render::group_assembly_targets(&mut targets);
    }
    let joined = if matches!(
        view.kind,
        Kind::Viewer
            | Kind::Assembly
            | Kind::Pair
            | Kind::Prefab
            | Kind::Exploded
            | Kind::Foolproof
    ) {
        let paths = targets.iter().map(|target| &target.occurrence);
        paths.chain(&view.context).cloned().collect()
    } else {
        Vec::new()
    };
    let purpose = if view.kind == Kind::Foolproof {
        ViewPurpose::Foolproof
    } else {
        ViewPurpose::LocalAssembly
    };
    let subject = Subject::checked(
        artifact,
        json!({
            "purpose": purpose, "style": style, "intent": view.title,
            "focus": targets, "context": view.context, "direction": view.direction,
            "viewDirection": view.view_direction, "side": view.side, "framing": view.framing,
            "section": view.section, "size": view.size, "explode": view.explode,
        }),
    )?;
    Ok(Prepared {
        kind,
        title: view.title,
        selection_sha256: view.selection_sha256,
        focus,
        joined,
        drawing: Drawing::Local {
            subject: Box::new(subject),
            keep_side: view.side.is_some(),
        },
    })
}

#[derive(Default)]
struct Places<'a> {
    focus: Vec<&'a str>,
    detached_context: Vec<&'a str>,
}

/// 包围盒只用于提示距离。保留通过底板等参照间接相连的焦点，每处取一个代表实例。
fn separate_places<'a>(
    paths: &'a [String],
    bounds: &[CadCandidateBounds],
    focus_count: usize,
) -> Places<'a> {
    let near = |a: &CadCandidateBounds, b: &CadCandidateBounds| {
        (0..3).all(|i| a.min[i] <= b.max[i] + APART_MM && b.min[i] <= a.max[i] + APART_MM)
    };
    let mut left: Vec<usize> = (0..bounds.len()).collect();
    let mut places = Places::default();
    while let Some(first) = left.first().copied() {
        // left 保留顺序，焦点先于任何参照。首件是参照即整处都不含焦点。
        if first < focus_count {
            places.focus.push(&paths[first]);
        } else {
            places.detached_context.push(&paths[first]);
        }
        let mut reached = vec![first];
        while let Some(at) = reached.pop() {
            left.retain(|&i| {
                let joins = near(&bounds[at], &bounds[i]);
                if joins && i != at {
                    reached.push(i);
                }
                !joins
            });
        }
    }
    places
}

fn apart_note(places: &Places<'_>) -> Option<String> {
    let listed = |paths: &[&str]| {
        let mut list = paths[..paths.len().min(4)].join("、");
        if paths.len() > 4 {
            list.push_str(" 等");
        }
        list
    };
    let mut notes = Vec::new();
    if places.focus.len() > 1 {
        notes.push(format!(
            "焦点件分在 {} 处互不挨着（{}），请核对是否选了同一安装位",
            places.focus.len(),
            listed(&places.focus)
        ));
    }
    if !places.detached_context.is_empty() {
        notes.push(format!(
            "参照件（{}）与焦点件未相连，请核对参照件的安装位置",
            listed(&places.detached_context)
        ));
    }
    (!notes.is_empty()).then(|| notes.join("。"))
}

fn representative_note(row: u32, count: usize) -> Option<String> {
    (count > sop_render::RINGED_PARTS)
        .then(|| format!("第{row}行本图选中{count}件，仅圈标1处，其余同色零件为同一物料"))
}

impl Prepared {
    pub(crate) fn draw(
        self,
        renderer: &mut Renderer,
        origin: Origin<'_>,
    ) -> Result<(Value, StudioArtifact, Vec<u8>)> {
        let bounds = (self.joined.iter())
            .map(|path| renderer.occurrence_bounds(path))
            .collect::<std::result::Result<Vec<_>, RenderError>>()?;
        let expected: usize = self.focus.iter().map(|f| f.paths.len()).sum();
        let apart = apart_note(&separate_places(&self.joined, &bounds, expected));
        let (mut meta, mut artifact, png) = match self.drawing {
            Drawing::Location(args) => {
                // 定位器只看这次点选的实例；复核与参照警告仍用原表。
                let rows = self
                    .focus
                    .iter()
                    .map(|selected| {
                        let mut row = selected.row.clone();
                        for group in &mut row.candidates {
                            group
                                .occurrences
                                .retain(|path| selected.paths.contains(path));
                        }
                        row
                    })
                    .collect();
                let report = BomReviewReport {
                    step_sha256: origin.sha256.to_owned(),
                    rows,
                    unassigned: Vec::new(),
                };
                let (mut summary, mut images) =
                    bom_views::draw(renderer, args, report, origin.project, origin.claims, 0)?;
                let (mut artifact, png) = images.pop().ok_or("没有生成定位图")?;
                artifact.warnings.extend(
                    self.focus
                        .iter()
                        .filter_map(|f| representative_note(f.row.bom_row, f.paths.len())),
                );
                let mut meta = summary["views"][0].take();
                meta["context"] = summary["context"]["occurrences"].take();
                meta["instances"] = summary["rows"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .flat_map(|row| {
                        row["drawn"]["instances"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .cloned()
                    })
                    .collect();
                artifact.title = format!("{} · {}", self.title, artifact.title);
                if meta["reuse"].is_object() {
                    meta["reuse"]["intent"] = json!(self.title);
                }
                (meta, artifact, png)
            }
            Drawing::Local { subject, keep_side } => {
                let rows = self
                    .focus
                    .iter()
                    .flat_map(|selected| {
                        std::iter::repeat_n(selected.row.bom_row, selected.paths.len())
                    })
                    .collect::<Vec<_>>();
                let (mut meta, mut artifact, png) =
                    subject.render_export(renderer, origin, keep_side, &rows)?;
                meta["instances"] = meta["focus"].take();
                meta["context"] = meta["reuse"]["context"].clone();
                for key in ["explode", "style", "section"] {
                    if let Some(value) = meta["reuse"].get(key) {
                        meta[key] = value.clone();
                    }
                }
                for selected in &self.focus {
                    if !selected.row.differences.is_empty() {
                        artifact.warnings.push(format!(
                            "第{}行：{}",
                            selected.row.bom_row,
                            bom_views::difference_text(&selected.row)
                        ));
                    }
                }
                (meta, artifact, png)
            }
        };
        let risks = meta["risks"].as_array().ok_or("出图结果缺少风险判定")?;
        if png.is_empty() || risks.iter().any(|risk| risk == "blank") {
            return Err(match apart {
                Some(apart) => format!("零件太小，图片近乎空白。{apart}"),
                None => "没有生成图片或图片空白".to_owned(),
            }
            .into());
        }
        let composition = &meta["composition"];
        if composition["focusCount"] != expected {
            return Err(format!("实际出图目标数与指定的 {expected} 个实例不符").into());
        }
        let visible = composition["visibleFocus"]
            .as_u64()
            .ok_or("出图结果缺少可见性判定")?;
        if visible == 0 {
            return Err("全部焦点不可见，请核对遮挡和取景".into());
        }
        if risks.iter().any(|risk| risk == "occluded") && self.kind != "location" {
            artifact
                .warnings
                .push("焦点存在遮挡，请核对各实例的 blockedBy".into());
        }
        if let Some(apart) = apart {
            artifact.warnings.push(apart);
            if let Some(risks) = meta["risks"].as_array_mut() {
                risks.push(json!("detached"));
            }
        }
        meta["kind"] = json!(self.kind);
        meta["title"] = json!(self.title);
        meta["focus"] = self
            .focus
            .iter()
            .map(|f| {
                json!({
                    "row": f.row.bom_row, "name": f.row.name, "state": f.row.state,
                    "bomEvidenceSha256": f.row.bom_evidence_sha256, "occurrences": f.paths,
                })
            })
            .collect();
        meta["warnings"] = json!(artifact.warnings);
        Ok((meta, artifact, png))
    }
}

fn verify_sources(store: &Store, project: &str, expected: &str) -> Result<(IngestRecord, PathBuf)> {
    let (record, sha256) = store.material_sources(project)?;
    let (step, file) = store.step_source(project)?;
    if sha256 != expected || file.sha256 != expected {
        return Err("核对出图计划期间图纸变了，请重新出图".into());
    }
    // 未记录 BOM 角色的归档不能靠文件名或顺序猜。STEP 已由 material_sources 核过。
    if record.bom_source.is_none() {
        for source in record.sources.iter().filter(|s| s.path != file.path) {
            let path = store.project_file(project, &source.path)?;
            if sop_ingest::file_sha256(&path)? != source.sha256 {
                return Err(format!("归档原件 {} 与登记摘要不一致", source.path).into());
            }
        }
    }
    Ok((record, step))
}

fn require_new_directory(out: &Path) -> Result<()> {
    match out.symlink_metadata() {
        Ok(_) => Err(format!("输出路径已存在：{}", out.display()).into()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// 严格解码失败后给首个格式错误补上视图序号和标题，二次解析仅用于定位。
pub fn bom_plan_error(input: &Value, error: &serde_json::Error) -> String {
    if let Some(views) = input["views"].as_array() {
        for (number, value) in (1..).zip(views).take(MAX_VIEWS) {
            if let Err(problem) = BomExportView::deserialize(value) {
                let title = value["title"].as_str().unwrap_or("未命名");
                return format!("第 {number} 张图「{title}」格式无效：{problem}");
            }
        }
    }
    error.to_string()
}

fn check_view_count(count: usize) -> Result<()> {
    if !(1..=MAX_VIEWS).contains(&count) {
        return Err(format!("一次指定 1 至 {MAX_VIEWS} 张图，当前有 {count} 张").into());
    }
    Ok(())
}

fn prepare_batch(
    plan: BomExportPlan,
    rows: &[BomLineReview],
    known: &HashSet<&str>,
) -> Result<Vec<Prepared>> {
    check_view_count(plan.views.len())?;
    let book = plan.source.is_some() && plan.views.len() > 1;
    if book
        && plan
            .source
            .as_ref()
            .is_some_and(|s| s.transform_sha256.is_none())
    {
        return Err("视图册缺少安装变换摘要，请重新转换".into());
    }
    let mut titles = HashSet::new();
    let mut prepared = Vec::with_capacity(plan.views.len());
    let mut location = Vec::new();
    for (number, view) in (1..).zip(plan.views) {
        if (view.kind == Kind::Viewer) != plan.source.is_some() {
            return Err(format!(
                "第 {number} 张图「{}」须完整转交 source 和全部 viewer 视图，不能混入手写图单",
                view.title
            )
            .into());
        }
        if book != view.selection_sha256.is_some() {
            let problem = if book {
                "未保留 selectionSha256，请重新转换视图册"
            } else {
                "只有多张查看器图单可以指定 selectionSha256"
            };
            return Err(format!("第 {number} 张图「{}」：{problem}", view.title).into());
        }
        if view.kind == Kind::Viewer && !titles.insert(view.title.trim().to_owned()) {
            return Err(format!("第 {number} 张图「{}」标题重复", view.title).into());
        }
        if view.kind == Kind::Location {
            location = view.focus.iter().map(|item| item.row).collect();
        }
        let title = view.title.clone();
        prepared.push(
            prepare(view, rows, known, &location)
                .map_err(|e| format!("第 {number} 张图「{title}」：{e}"))?,
        );
    }
    Ok(prepared)
}

fn archived_placements(record: &IngestRecord) -> impl Iterator<Item = (&str, &[String])> {
    placement_records(record).map(|(id, _, names)| (id, names))
}

fn placement_records(record: &IngestRecord) -> impl Iterator<Item = (&str, &str, &[String])> {
    let matches = &record.matches;
    matches
        .lines
        .iter()
        .flat_map(|line| &line.candidates)
        .map(|c| {
            (
                c.occurrence_id.as_str(),
                c.component.as_str(),
                c.path.as_slice(),
            )
        })
        .chain(matches.unmatched_occurrences.iter().map(|o| {
            (
                o.occurrence_id.as_str(),
                o.component_name.as_str(),
                o.path.as_slice(),
            )
        }))
}

fn generic_relationship(name: &str) -> bool {
    const LABEL: &str = "Next assembly relationship";
    let Some(prefix) = name.get(..LABEL.len()) else {
        return false;
    };
    let suffix = &name[LABEL.len()..];
    prefix.eq_ignore_ascii_case(LABEL)
        && (suffix.is_empty()
            || suffix
                .strip_prefix(" (")
                .and_then(|rest| rest.strip_suffix(')'))
                .is_some_and(|n| !n.starts_with('0') && n.parse::<u64>().is_ok_and(|i| i >= 2)))
}

/// 新版内核忽略通用装配关系名，按组件的实例创建次序命名。同一子装配展开多次，
/// 其子实例只占一个序号。只有整棵树逐项重建后的摘要吻合，才允许换用这套名称。
type ProjectedNames<'a> = Vec<(&'a str, Vec<String>)>;

fn viewer_names<'a>(
    record: &'a IngestRecord,
    snapshot: &ViewerSnapshot,
) -> Result<Option<ProjectedNames<'a>>> {
    let generic = placement_records(record)
        .any(|(_, _, names)| names.iter().any(|n| generic_relationship(n)));
    let Some(expected) = &snapshot.placement_index_sha256 else {
        if generic {
            return Err("该装配含通用关系名，请用新版查看器重新保存视图".into());
        }
        return Ok(None);
    };
    if *expected == sop_ingest::placement_index_sha256(placement_records(record))? {
        return Ok(None);
    }
    const CHANGED: &str = "视图的安装位索引与项目不一致，请核对装配版本";
    if !generic {
        return Err(CHANGED.into());
    }
    let mut definitions = BTreeMap::new();
    for (id, component, path) in placement_records(record) {
        let leaf = id.rsplit('/').next().ok_or(CHANGED)?.parse::<u64>()?;
        let name = path.last().ok_or(CHANGED)?.as_str();
        if component.is_empty()
            || definitions
                .insert(leaf, (component, name))
                .is_some_and(|pair| pair != (component, name))
        {
            return Err(CHANGED.into());
        }
    }
    let mut counts = HashMap::new();
    let mut labels = HashMap::new();
    for (id, (component, name)) in definitions {
        let count = counts.entry(component).or_insert(0_usize);
        *count += 1;
        let label = if generic_relationship(name) {
            format!("{component}:{count}")
        } else {
            name.to_owned()
        };
        labels.insert(id, label);
    }
    let mut projected = Vec::new();
    for (id, component, names) in placement_records(record) {
        let path = id
            .split('/')
            .map(|part| labels.get(&part.parse::<u64>().ok()?).cloned())
            .collect::<Option<Vec<_>>>()
            .ok_or(CHANGED)?;
        if path.len() != names.len()
            || names
                .iter()
                .zip(&path)
                .any(|(a, b)| a != b && !generic_relationship(a))
        {
            return Err(CHANGED.into());
        }
        projected.push((id, component, path));
    }
    let actual = sop_ingest::placement_index_sha256(
        projected
            .iter()
            .map(|(id, component, path)| (*id, *component, path.as_slice())),
    )?;
    if actual != *expected {
        return Err(CHANGED.into());
    }
    Ok(Some(
        projected
            .into_iter()
            .map(|(id, _, path)| (id, path))
            .collect(),
    ))
}

/// 同一个实例可以出现在多行的候选中。不同实例即使只有一个已认定，也不能共用名称链。
struct Placements<'a> {
    names: HashMap<&'a str, &'a [String]>,
    ids: HashMap<&'a [String], Option<&'a str>>,
}

impl<'a> Placements<'a> {
    fn index(items: impl Iterator<Item = (&'a str, &'a [String])>) -> Result<Self> {
        let mut names = HashMap::new();
        let mut ids = HashMap::new();
        for (id, path) in items {
            if names
                .insert(id, path)
                .is_some_and(|previous| previous != path)
            {
                return Err(format!("实例 {id} 的名称链不一致").into());
            }
            let entry = ids.entry(path).or_insert(Some(id));
            if *entry != Some(id) {
                *entry = None;
            }
        }
        Ok(Self { names, ids })
    }

    fn unique(&self, path: &[String], owner: &str) -> Result<&'a str> {
        if path.is_empty() || path.iter().any(|name| name.trim().is_empty()) {
            return Err(format!("{owner} 缺少完整名称链").into());
        }
        match self.ids.get(path) {
            Some(Some(id)) => Ok(id),
            Some(None) => Err(format!("{owner} 的完整名称链有歧义，请核对全部安装位").into()),
            None => Err(format!("{owner} 的完整名称链未匹配任何实例").into()),
        }
    }

    fn check_transform(&self, transform_sha256: Option<&str>) -> Result<()> {
        if transform_sha256.is_some_and(|digest| {
            digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit())
        }) {
            return Err("安装变换的摘要无效".into());
        }
        if transform_sha256.is_none()
            && self
                .names
                .values()
                .any(|names| names.iter().any(|n| generic_relationship(n)))
        {
            return Err("通用关系名缺少安装变换，请在查看器重新保存".into());
        }
        Ok(())
    }

    fn check(&self, expected: &[ViewerPlacement]) -> Result<()> {
        for placement in expected {
            if self.unique(&placement.path, &placement.id)? != placement.id {
                return Err(format!("实例 {} 的安装位置已改变，请重新核对", placement.id).into());
            }
        }
        Ok(())
    }
}

struct BoundView {
    source: BomExportSource,
    entries: Vec<String>,
    placements: Vec<ViewerPlacement>,
    archived_names: Option<String>,
}

fn bind_view(
    views: &[Prepared],
    record: &IngestRecord,
    step: &str,
    index: &Placements<'_>,
    transform_sha256: Option<&str>,
) -> Result<BoundView> {
    check_view_count(views.len())?;
    let archived_names = if transform_sha256.is_some() || views.len() > 1 {
        Some(sop_ingest::placement_index_sha256(placement_records(
            record,
        ))?)
    } else {
        None
    };
    let mut placements = Vec::new();
    let mut entries = Vec::new();
    let mut ordered = Vec::with_capacity(views.len());
    for (index_in_book, view) in views.iter().enumerate() {
        let (digest, positions) =
            bind_selection(view, index, transform_sha256, archived_names.as_deref())
                .map_err(|e| format!("第 {} 张图「{}」：{e}", index_in_book + 1, view.title))?;
        if views.len() > 1 {
            let number = index_in_book + 1;
            let hash = sop_store::sha256_hex(&serde_json::to_vec(&(number, &view.title, &digest))?);
            if view
                .selection_sha256
                .as_ref()
                .is_some_and(|expected| *expected != hash)
            {
                return Err(format!(
                    "第 {number} 张图「{}」与原图单的顺序、标题或选件不一致，请重新转换",
                    view.title
                )
                .into());
            }
            entries.push(hash);
        }
        ordered.push((&view.title, digest));
        placements.extend(positions);
    }
    // 单张沿用旧摘要。多张按标题和每张的选件、参照分别绑定，不能跨图重排或抹去分界。
    let selection_sha256 = match ordered.as_slice() {
        [(_, digest)] => digest.clone(),
        _ => sop_store::sha256_hex(&serde_json::to_vec(&(
            "viewbook/v1",
            &ordered,
            &archived_names,
        ))?),
    };
    let bom = record.bom_source.as_ref().ok_or("项目未记录 BOM 原件")?;
    Ok(BoundView {
        entries,
        source: BomExportSource {
            step_sha256: step.to_owned(),
            bom_sha256: bom.sha256.clone(),
            selection_sha256,
            transform_sha256: transform_sha256.map(str::to_owned),
        },
        placements,
        archived_names,
    })
}

fn bind_selection(
    view: &Prepared,
    index: &Placements<'_>,
    transform_sha256: Option<&str>,
    archived_names: Option<&str>,
) -> Result<(String, Vec<ViewerPlacement>)> {
    let count: usize = view.focus.iter().map(|selected| selected.paths.len()).sum();
    let mut evidence = Vec::new();
    let mut placements = Vec::new();
    for selected in &view.focus {
        for id in &selected.paths {
            let names = index
                .names
                .get(id.as_str())
                .ok_or_else(|| format!("归档中没有实例 {id}"))?;
            evidence.push((selected.row.bom_row, &selected.row.part_no, id, names));
            placements.push(ViewerPlacement {
                id: id.clone(),
                path: names.to_vec(),
            });
        }
    }
    for id in &view.joined[count..] {
        let path = index
            .names
            .get(id.as_str())
            .ok_or_else(|| format!("归档中没有参照实例 {id}"))?;
        placements.push(ViewerPlacement {
            id: id.clone(),
            path: path.to_vec(),
        });
    }
    index.check(&placements)?;
    let selection = if let Some(transforms) = transform_sha256 {
        serde_json::to_vec(&(evidence, &placements[count..], transforms, archived_names))?
    } else if placements.len() == count {
        serde_json::to_vec(&evidence)?
    } else {
        serde_json::to_vec(&(evidence, &placements[count..]))?
    };
    Ok((sop_store::sha256_hex(&selection), placements))
}

fn plan_sources(store: &Store, project: &str) -> Result<(IngestRecord, BomReviewReport)> {
    let (record, step) = store.material_sources(project)?;
    let report = store.bom_review_report(project)?;
    if step != report.step_sha256 {
        return Err("核对快照期间 STEP 原件变了，请重新核对".into());
    }
    Ok((record, report))
}

/// 只核对原件、选件和相机，返回可直接交给 BOM 导出的局部图图单。
pub fn plan_bom_view(store: &Store, project: &str, snapshot: &ViewerSnapshot) -> Result<Value> {
    let (record, report) = plan_sources(store, project)?;
    snapshot_plan(snapshot, &record, &report)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ViewBook {
    #[serde(rename = "version")]
    _version: u32,
    step_sha256: String,
    bom_sha256: Option<String>,
    entries: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ViewEntry {
    id: String,
    name: String,
    #[serde(rename = "note", default)]
    _note: String,
    #[serde(rename = "updatedAtMs", alias = "updated_at_ms", default)]
    _updated_at_ms: u64,
    snapshot: ViewerSnapshot,
}

/// 按查看器中的工位顺序转换完整视图册，不接受批量存图生成的图片索引。
pub fn plan_bom_viewbook(store: &Store, project: &str, value: Value) -> Result<Value> {
    let (record, report) = plan_sources(store, project)?;
    viewbook_plan(value, &record, &report)
}

fn viewbook_plan(value: Value, record: &IngestRecord, report: &BomReviewReport) -> Result<Value> {
    if value.get("version").and_then(Value::as_u64) != Some(1) {
        return Err("不支持的视图册版本，需要版本 1".into());
    }
    if let Some(entries) = value["entries"].as_array() {
        check_view_count(entries.len())?;
        if value.get("step_sha256").is_none()
            && entries.iter().all(|entry| entry.get("snapshot").is_none())
        {
            return Err(
                "这是批量存图的图片索引，缺少原件摘要和快照，请使用查看器保存的完整工位视图册"
                    .into(),
            );
        }
    }
    if serde_json::to_vec(&value)?.len() as u64 > ViewerSnapshot::MAX_BYTES {
        return Err("视图册超过 16 MiB，请减少视图或选件".into());
    }
    let book: ViewBook =
        serde_json::from_value(value).map_err(|e| format!("视图册格式无效：{e}"))?;
    if book.step_sha256 != report.step_sha256 {
        return Err("视图册与项目的 STEP 原件摘要不一致".into());
    }
    let bom = record.bom_source.as_ref().ok_or("项目未记录 BOM 原件")?;
    if book.bom_sha256.as_deref() != Some(bom.sha256.as_str()) {
        return Err("视图册没有绑定项目的生产 BOM 原件，请核对 BOM 摘要".into());
    }
    let mut ids = HashSet::new();
    let mut snapshots = Vec::with_capacity(book.entries.len());
    for (number, value) in (1..).zip(book.entries) {
        let name = value["name"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("未命名");
        let tag = format!("视图册第 {number} 项「{name}」");
        let entry: ViewEntry =
            serde_json::from_value(value).map_err(|e| format!("{tag}格式无效：{e}"))?;
        if entry.id.trim().is_empty() || !ids.insert(entry.id.trim().to_owned()) {
            return Err(format!("{tag}编号为空或重复").into());
        }
        if entry.name.trim().is_empty() || entry.name.chars().any(char::is_control) {
            return Err(format!("{tag}标题须为非空单行文字").into());
        }
        let mut view = entry.snapshot;
        if view.transform_sha256.is_none() {
            return Err(format!("{tag}没有安装变换摘要，请用查看器重新保存").into());
        }
        // 查看器重命名只更新条目，快照内仍可能是保存时的旧标题。
        view.title = entry.name.trim().to_owned();
        snapshots.push(view);
    }
    snapshots_plan(&snapshots, record, report)
}

fn snapshot_plan(
    snapshot: &ViewerSnapshot,
    record: &IngestRecord,
    report: &BomReviewReport,
) -> Result<Value> {
    snapshots_plan(std::slice::from_ref(snapshot), record, report)
}

fn snapshots_plan(
    snapshots: &[ViewerSnapshot],
    record: &IngestRecord,
    report: &BomReviewReport,
) -> Result<Value> {
    check_view_count(snapshots.len())?;
    let index = Placements::index(archived_placements(record))?;
    let known = index.names.keys().copied().collect();
    let transform = snapshots[0].transform_sha256.as_deref();
    index
        .check_transform(transform)
        .map_err(|e| format!("第 1 张图「{}」：{e}", snapshots[0].title))?;
    let mut titles = HashSet::new();
    let mut prepared = Vec::with_capacity(snapshots.len());
    let mut views = Vec::with_capacity(snapshots.len());
    for (number, snapshot) in (1..).zip(snapshots) {
        let tag = format!("第 {number} 张图「{}」", snapshot.title);
        if !titles.insert(snapshot.title.trim()) {
            return Err(format!("{tag}标题重复").into());
        }
        if snapshot.transform_sha256.as_deref() != transform {
            return Err(
                format!("{tag}安装变换摘要与第 1 张图不一致，请在同一装配下重新保存").into(),
            );
        }
        let view =
            snapshot_view(snapshot, record, report, &index).map_err(|e| format!("{tag}：{e}"))?;
        let typed = serde_json::from_value(view.clone()).map_err(|e| format!("{tag}：{e}"))?;
        prepared
            .push(prepare(typed, &report.rows, &known, &[]).map_err(|e| format!("{tag}：{e}"))?);
        views.push(view);
    }
    let bound = bind_view(&prepared, record, &report.step_sha256, &index, transform)?;
    for (view, digest) in views.iter_mut().zip(bound.entries) {
        view["selectionSha256"] = json!(digest);
    }
    Ok(json!({"source":bound.source,"views":views}))
}

fn snapshot_view(
    snapshot: &ViewerSnapshot,
    record: &IngestRecord,
    report: &BomReviewReport,
    index: &Placements<'_>,
) -> Result<Value> {
    if snapshot.version != ViewerSnapshot::VERSION {
        return Err(format!("不支持查看器快照版本 {}", snapshot.version).into());
    }
    let revision = &snapshot.engine_revision;
    if revision.len() != 40 || !revision.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("engineRevision 须为 40 位十六进制提交标识".into());
    }
    if snapshot.step_sha256 != report.step_sha256 {
        return Err("快照与项目的 STEP 原件摘要不一致".into());
    }
    let bom = record.bom_source.as_ref().ok_or("项目未记录 BOM 原件")?;
    if snapshot.bom_sha256.as_deref().ok_or("快照未加载 BOM")? != bom.sha256 {
        return Err("快照与项目的 BOM 原件摘要不一致".into());
    }

    if snapshot
        .display
        .as_ref()
        .is_some_and(|display| !display.extra_selection.is_empty())
    {
        return Err(
            "清单外选件没有已认定的 BOM 行，不能作为出图焦点。请先核对 BOM 或移除清单外选件".into(),
        );
    }
    if !(1..=bom_views::MAX_ROWS).contains(&snapshot.focus.len()) {
        return Err(format!("局部图需选择 1 至 {} 个不同的 BOM 行", bom_views::MAX_ROWS).into());
    }
    let projected = viewer_names(record, snapshot)?;
    let modern = projected
        .as_ref()
        .map(|items| Placements::index(items.iter().map(|(id, path)| (*id, path.as_slice()))))
        .transpose()?;
    let lookup = modern.as_ref().unwrap_or(index);
    let resolve = |place: &ViewerPlacement, owner: &str| -> Result<&str> {
        let id = lookup.unique(&place.path, owner)?;
        if snapshot.placement_index_sha256.is_some() && id != place.id {
            return Err(format!("{owner} 的编号与完整名称链不一致").into());
        }
        Ok(id)
    };
    let mut used = Vec::new();
    let mut focus = Vec::new();
    for item in &snapshot.focus {
        let row = settled_row(&report.rows, item.row)?;
        let owner = format!("快照 BOM 第 {} 行", item.row);
        if item.part_no.trim().is_empty() || item.part_no != row.part_no {
            return Err(format!("{owner} 料号与项目不符").into());
        }
        let mut occurrences = Vec::new();
        for place in &item.occurrences {
            if used.len() == MAX_LOCAL_INSTANCES {
                return Err(format!("每张局部图最多选择 {MAX_LOCAL_INSTANCES} 个实例").into());
            }
            select_path(&mut used, &place.id, &owner)?;
            let id = resolve(place, &format!("{owner} 实例 {}", place.id))?;
            if !row.occurrences().any(|candidate| candidate == id) {
                return Err(format!("{owner} 未认定安装位 {id}").into());
            }
            occurrences.push(id);
        }
        focus.push(json!({"row": item.row, "occurrences": occurrences}));
    }

    let camera = &snapshot.camera;
    let direction = snapshot_direction(camera)?;
    let [w, h] = snapshot.viewport;
    let min = 320.0 / f64::from(w.min(h));
    let max = 1600.0 / f64::from(w.max(h));
    if w == 0 || h == 0 || min > max {
        return Err("视口宽高须为正，且能等比缩放到每边 320 至 1600 像素".into());
    }
    let scale = 1.0_f64.clamp(min, max);
    let [width, height] = snapshot
        .viewport
        .map(|v| (f64::from(v) * scale).round() as u32);
    let mut view = json!({
        "kind": "viewer", "title": snapshot.title, "focus": focus,
        "viewDirection": direction,
        "framing": {"target": camera.target, "distance": camera.scale / 0.8},
        "size": {"width": width, "height": height},
    });
    if let Some(display) = &snapshot.display {
        use sop_model::{ViewerOthers, ViewerScope};
        if display.scope == ViewerScope::Assembly || display.others != ViewerOthers::Hidden {
            return Err("请切到仅选件或局部关系，并隐藏未选零件后保存视图".into());
        }
        if !display.hidden.is_empty() {
            return Err("请先恢复手动隐藏的遮挡件，按需重新选择参照件".into());
        }
        match display.sections.as_slice() {
            [] => {}
            [plane] => {
                let normal = normalized_section(plane.normal)?;
                if !plane.origin.iter().all(|x| x.is_finite()) {
                    return Err("剖切面原点必须是有限的世界坐标".into());
                }
                view["section"] = json!({"origin":plane.origin,"normal":normal});
            }
            _ => return Err("每张图只能保留一个剖切面，请关闭其余剖切面再保存".into()),
        }
        if display
            .explode_factor
            .is_some_and(|factor| !factor.is_finite() || factor != 0.0)
        {
            return Err(
                "查看器按组件分别拆解，图单无法记录多组位移，请将拆解比例归零后保存视图".into(),
            );
        }
        if display.white_model {
            view["style"] = json!(RenderStyle::WhiteModel);
        }
        if display.scope == ViewerScope::Detail && !display.references.is_empty() {
            if display.references.len() > MAX_LOCAL_INSTANCES - used.len() {
                return Err(
                    format!("选件和参照件合计不能超过 {MAX_LOCAL_INSTANCES} 个实例").into(),
                );
            }
            let mut context = Vec::new();
            for place in &display.references {
                select_path(&mut used, &place.id, "快照参照件")?;
                context.push(resolve(place, "快照参照件")?);
            }
            view["context"] = json!(context);
        }
    }
    Ok(view)
}

fn normalized_section(normal: [f64; 3]) -> Result<[f64; 3]> {
    let max = normal.iter().map(|v| v.abs()).fold(0., f64::max);
    if max == 0. || !normal.iter().all(|v| v.is_finite()) {
        return Err("剖切面法向必须是有限的非零向量".into());
    }
    // 先缩至最大分量为 1，极大或极小的有限向量也能保留方向。
    let scaled = normal.map(|v| v / max);
    let length = scaled[0].hypot(scaled[1]).hypot(scaled[2]);
    Ok(scaled.map(|v| v / length))
}

fn snapshot_direction(camera: &Camera) -> Result<[f64; 3]> {
    if camera.projection != Projection::Orthographic {
        return Err("局部图不支持透视相机，请切换为正交投影".into());
    }
    let unit = |v: [f64; 3]| -> Result<[f64; 3]> {
        let length = v[0].hypot(v[1]).hypot(v[2]);
        if !length.is_finite() || length == 0.0 {
            return Err("相机视线和屏幕上方向须为有效的非零向量".into());
        }
        Ok(v.map(|x| x / length))
    };
    let offset = [0, 1, 2].map(|i| camera.target[i] - camera.eye[i]);
    let distance = offset[0].hypot(offset[1]).hypot(offset[2]);
    if !camera.scale.is_finite()
        || camera.scale <= 0.0
        || (distance * 0.8 - camera.scale).abs() > camera.scale * 1e-6
    {
        return Err("正交取景高度与相机距离不符".into());
    }
    let direction = unit(offset)?;
    let up = unit(camera.up)?;
    // Orbit 相机可记录世界上方向，比较的是它在屏幕上的投影。
    let along = up
        .into_iter()
        .zip(direction)
        .map(|(a, b)| a * b)
        .sum::<f64>();
    let up = unit([0, 1, 2].map(|i| up[i] - direction[i] * along))?;
    let [_, expected] = sop_render::view_axes(direction);
    if up
        .into_iter()
        .zip(expected)
        .any(|(a, b)| (a - b).abs() > 1e-6)
    {
        return Err("图单无法保留相机翻转或滚转，请在查看器中恢复默认上方向".into());
    }
    Ok(direction)
}

/// 已核对的图单。出图和发布前的复查都按这份判定。
pub(crate) struct Batch {
    pub(crate) views: Vec<Prepared>,
    pub(crate) step: PathBuf,
    pub(crate) sha256: String,
    bound: Option<BoundView>,
    rows: Vec<BomLineReview>,
    claims: Claims,
}

impl Batch {
    pub(crate) fn load(store: &Store, project: &str, plan: BomExportPlan) -> Result<Self> {
        let report = store.bom_review_report(project)?;
        let (record, step) = verify_sources(store, project, &report.step_sha256)?;
        // 参照允许未匹配的实例，不能只从已经对上的 BOM 行找。
        let known = archived_placements(&record).map(|(id, _)| id).collect();
        let source = plan.source.clone();
        let views = prepare_batch(plan, &report.rows, &known)?;
        let bound = if let Some(expected) = source {
            let index = Placements::index(archived_placements(&record))?;
            index.check_transform(expected.transform_sha256.as_deref())?;
            let current = bind_view(
                &views,
                &record,
                &report.step_sha256,
                &index,
                expected.transform_sha256.as_deref(),
            )?;
            if expected != current.source {
                return Err("图单与项目的原件或选件不一致，请重新转换视图".into());
            }
            Some(current)
        } else {
            None
        };
        Ok(Self {
            views,
            bound,
            step,
            sha256: report.step_sha256,
            claims: Claims::from_rows(&report.rows, store.reviewed_ingest(project)?.matches),
            rows: report.rows,
        })
    }

    pub(crate) fn is_viewer_plan(&self) -> bool {
        self.bound.is_some()
    }

    pub(crate) fn origin<'a>(&'a self, project: &'a str) -> Origin<'a> {
        Origin {
            project,
            sha256: &self.sha256,
            claims: &self.claims,
        }
    }

    pub(crate) fn verify_renderer(
        &self,
        renderer: &mut Renderer,
    ) -> std::result::Result<(), RenderError> {
        let Some(bound) = &self.bound else {
            return Ok(());
        };
        let actual = crate::mcp::read_verified_occurrences(
            renderer,
            bound.source.transform_sha256.as_deref(),
        )?;
        if let Some(expected) = &bound.archived_names {
            let names = sop_ingest::placement_index_sha256(actual.iter().map(|o| {
                (
                    o.occurrence_id.as_str(),
                    o.component_name.as_str(),
                    o.path.as_slice(),
                )
            }))
            .map_err(|e| RenderError::Protocol(e.to_string()))?;
            if names != *expected {
                return Err(RenderError::Invalid(
                    "出图内核的组件和实例名称与项目归档不一致".into(),
                ));
            }
        }
        Placements::index(
            actual
                .iter()
                .map(|o| (o.occurrence_id.as_str(), o.path.as_slice())),
        )
        .and_then(|index| index.check(&bound.placements))
        .map_err(|e| RenderError::Invalid(format!("出图内核的装配树与图单不一致：{e}")))
    }

    /// 出图期间归档原件和复核结论都没变。
    pub(crate) fn verify(
        &self,
        store: &Store,
        project: &str,
    ) -> std::result::Result<(), RenderFailureCode> {
        let (record, _) = verify_sources(store, project, &self.sha256)
            .map_err(|_| RenderFailureCode::SourceChanged)?;
        if let Some(bound) = &self.bound {
            if record
                .bom_source
                .as_ref()
                .is_none_or(|bom| bom.sha256 != bound.source.bom_sha256)
            {
                return Err(RenderFailureCode::SourceChanged);
            }
            if let Some(expected) = &bound.archived_names
                && sop_ingest::placement_index_sha256(placement_records(&record))
                    .map_err(|_| RenderFailureCode::SelectionChanged)?
                    != *expected
            {
                return Err(RenderFailureCode::SelectionChanged);
            }
            Placements::index(archived_placements(&record))
                .and_then(|index| index.check(&bound.placements))
                .map_err(|_| RenderFailureCode::SelectionChanged)?;
        }
        verify_snapshot(store, project, &self.sha256, &self.rows)
            .map_err(|_| RenderFailureCode::SelectionChanged)
    }
}

pub fn export_bom_views(
    store: &Store,
    solidcraft: &Path,
    project: &str,
    plan: BomExportPlan,
    out: &Path,
    stage: &dyn Fn(&str),
) -> Result<Value> {
    let out = std::path::absolute(out)?;
    require_new_directory(&out)?;
    let mut batch = Batch::load(store, project, plan)?;
    let prepared = std::mem::take(&mut batch.views);
    let parent = out.parent().ok_or("请指定新目录")?;
    fs::create_dir_all(parent)?;
    let temp = tempfile::Builder::new()
        .prefix(".sop-")
        .tempdir_in(parent)?;
    let mut slot = None;
    let open = renders::acquire(
        &mut slot,
        solidcraft,
        &batch.step,
        &batch.sha256,
        &renders::work_dir(store),
        stage,
        &|| None,
    )
    .map_err(|e| e.to_string())?;
    batch.verify_renderer(&mut open.renderer)?;
    let mut views = Vec::new();
    for (number, view) in (1..).zip(prepared) {
        let title = view.title.clone();
        stage(&format!("第 {number} 张图：{title}"));
        let file = format!("{number:02}-{}.png", view.kind);
        let (mut meta, _, png) = view
            .draw(&mut open.renderer, batch.origin(project))
            .map_err(|e| format!("第 {number} 张图「{title}」：{e}"))?;
        fs::write(temp.path().join(&file), png)?;
        meta["index"] = json!(number);
        meta["file"] = json!(file);
        views.push(meta);
    }
    let manifest = json!({
        "projectId": project, "stepSha256": batch.sha256,
        "solidcraftVersion": open.renderer.version(), "views": views,
    });
    let mut bytes = serde_json::to_vec_pretty(&manifest)?;
    bytes.push(b'\n');
    fs::write(temp.path().join("manifest.json"), bytes)?;
    batch
        .verify(store, project)
        .map_err(|_| "出图期间图纸或复核结果变了，图片没有保存，请重新出图")?;
    require_new_directory(&out)?;
    fs::rename(temp.path(), out)?;
    let _ = temp.keep();
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sop_model::{BomDifference, BomDifferenceField, BomMatchState};

    fn snapshot_fixture() -> Result<(ViewerSnapshot, IngestRecord, BomReviewReport)> {
        let snapshot = serde_json::from_value(json!({
            "version": 1, "title": "右侧销的位置", "engineRevision": "c".repeat(40),
            "stepSha256": "a".repeat(64), "bomSha256": "b".repeat(64),
            "camera": {
                "eye": [-59, -78, 3], "target": [1, 2, 3], "up": [0, 0, 1],
                "projection": "orthographic", "scale": 80
            },
            "viewport": [1920, 1080],
            "focus": [{"row": 10, "partNo": "P10", "state": "matched",
                "occurrences": [{"id": "2/4", "path": ["右座", "销"]}]}]
        }))?;
        let record = serde_json::from_value(json!({
            "sources": [], "bom": [], "allocations": [], "findings": [],
            "bomSource": {"path": "bom.xls", "sha256": "b".repeat(64), "declarations": {}},
            "matches": {
                "lines": [{"row": 10, "candidates": [{
                    "occurrenceId": "2/4", "path": ["左座", "销"], "bodyCount": 1,
                    "basis": {"kind": "name", "name": "销"}, "rank": 3
                }]}],
                "unmatchedOccurrences": [{
                    "occurrenceId": "3/4", "path": ["右座", "销"],
                    "componentName": "销", "bodies": ["1"]
                }]
            }
        }))?;
        let report = BomReviewReport {
            step_sha256: "a".repeat(64),
            rows: vec![cad_choice::judged(
                10,
                BomMatchState::Confirmed,
                &["2/4", "3/4"],
            )],
            unassigned: Vec::new(),
        };
        Ok((snapshot, record, report))
    }

    #[test]
    fn projection_of_generic_relationships_requires_the_whole_tree_and_the_same_position()
    -> Result<()> {
        let (mut snapshot, mut record, mut report) = snapshot_fixture()?;
        let first = &mut record.matches.lines[0].candidates[0];
        first.component = "销".into();
        first.path = vec!["座".into(), "Next assembly relationship".into()];
        let second = &mut record.matches.unmatched_occurrences[0];
        second.occurrence_id = "2/5".into();
        second.path = vec!["座".into(), "Next assembly relationship (2)".into()];
        record
            .matches
            .unmatched_occurrences
            .push(serde_json::from_value(json!({
                "occurrenceId":"2", "path":["座"],"componentName":"座","bodies":[]
            }))?);
        report.rows[0] = cad_choice::judged(10, BomMatchState::Confirmed, &["2/4", "2/5"]);
        let whole = ["座".to_owned()];
        let a = ["座".to_owned(), "销:1".to_owned()];
        let b = ["座".to_owned(), "销:2".to_owned()];
        snapshot.focus[0].occurrences[0] = ViewerPlacement {
            id: "2/5".into(),
            path: b.to_vec(),
        };
        assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        snapshot.placement_index_sha256 = Some(sop_ingest::placement_index_sha256([
            ("2/5", "销", b.as_slice()),
            ("2", "座", whole.as_slice()),
            ("2/4", "销", a.as_slice()),
        ])?);
        assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        snapshot.transform_sha256 = Some("d".repeat(64));
        let plan = snapshot_plan(&snapshot, &record, &report)?;
        assert_eq!(plan["source"]["transformSha256"], "d".repeat(64));
        assert_eq!(plan["views"][0]["focus"][0]["occurrences"], json!(["2/5"]));
        snapshot.focus[0].occurrences[0].path = a.to_vec();
        assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        snapshot.focus[0].occurrences[0].id = "2/4".into();
        assert!(snapshot_plan(&snapshot, &record, &report).is_ok());
        record.matches.unmatched_occurrences[0].component_name = "另一种销".into();
        assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        record.matches.unmatched_occurrences[0].component_name = "销".into();
        record.matches.unmatched_occurrences[0].path = a.to_vec();
        // An explicit label in another slot would otherwise turn a valid name into a wrong pick.
        assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        Ok(())
    }

    #[test]
    fn snapshot_relocates_only_the_selected_instance_and_keeps_the_camera() -> Result<()> {
        let (snapshot, record, report) = snapshot_fixture()?;
        let mut plan = snapshot_plan(&snapshot, &record, &report)?;
        let parsed: BomExportPlan = serde_json::from_value(plan.clone())?;
        let expected = parsed.source.clone().ok_or("图单缺少原件依据")?;
        assert_eq!(expected.step_sha256, report.step_sha256);
        assert_eq!(Some(expected.bom_sha256.clone()), snapshot.bom_sha256);
        let views = prepare_batch(parsed, &report.rows, &HashSet::new())?;
        let index = Placements::index(archived_placements(&record))?;
        let binding = bind_view(&views, &record, &report.step_sha256, &index, None)?;
        assert_eq!(expected, binding.source);
        let mut reindexed = record.clone();
        reindexed.matches.unmatched_occurrences[0].occurrence_id = "9/4".into();
        let actual = Placements::index(archived_placements(&reindexed))?;
        assert!(actual.check(&binding.placements).is_err());
        let mut different = report.clone();
        different.rows[0].part_no = "P11".into();
        let parsed: BomExportPlan = serde_json::from_value(plan.clone())?;
        let other = prepare_batch(parsed, &different.rows, &HashSet::new())?;
        assert_ne!(
            expected,
            bind_view(&other, &record, &report.step_sha256, &index, None)?.source
        );
        plan.as_object_mut().ok_or("图单应为对象")?.remove("source");
        let stripped: BomExportPlan = serde_json::from_value(plan.clone())?;
        assert!(prepare_batch(stripped, &report.rows, &HashSet::new()).is_err());
        assert_eq!(
            plan,
            json!({"views": [{
                "kind": "viewer", "title": "右侧销的位置",
                "focus": [{"row": 10, "occurrences": ["3/4"]}],
                "viewDirection": [0.6, 0.8, 0.0],
                "framing": {"target": [1.0, 2.0, 3.0], "distance": 100.0},
                "size": {"width": 1600, "height": 900}
            }]})
        );
        Ok(())
    }

    #[test]
    fn snapshot_relocates_references_and_binds_them_to_the_export() -> Result<()> {
        let (mut snapshot, record, report) = snapshot_fixture()?;
        let before = snapshot_plan(&snapshot, &record, &report)?;
        snapshot.display = Some(serde_json::from_value(json!({
            "scope": "detail", "references": [{"id":"3/4", "path":["左座", "销"]}],
            "hidden": [], "opacity": 35, "locator": true, "others": "hidden", "style": 0,
            "autoColors": true, "summaries": false, "rows": [], "notes": []
        }))?);
        let plan = snapshot_plan(&snapshot, &record, &report)?;
        assert_eq!(plan["views"][0]["context"], json!(["2/4"]));
        assert_ne!(
            plan["source"]["selectionSha256"],
            before["source"]["selectionSha256"]
        );
        let mut changed = record.clone();
        let mut alternative = record.matches.unmatched_occurrences[0].clone();
        alternative.occurrence_id = "8/4".into();
        alternative.path[0] = "后座".into();
        changed.matches.unmatched_occurrences.push(alternative);
        snapshot.display.as_mut().ok_or("缺少参照件")?.references[0].path[0] = "后座".into();
        let other = snapshot_plan(&snapshot, &changed, &report)?;
        assert_eq!(other["views"][0]["context"], json!(["8/4"]));
        assert_ne!(
            plan["source"]["selectionSha256"],
            other["source"]["selectionSha256"]
        );
        snapshot.display.as_mut().ok_or("缺少参照件")?.references[0].path[0] = "右座".into();
        assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        Ok(())
    }

    fn display() -> Value {
        json!({
            "scope": "parts", "references": [], "hidden": [], "opacity": 35,
            "locator": true, "others": "hidden", "style": 0,
            "autoColors": false, "summaries": false, "rows": [], "notes": []
        })
    }

    #[test]
    fn snapshot_keeps_one_world_plane_and_white_model() -> Result<()> {
        let (mut snapshot, record, report) = snapshot_fixture()?;
        let mut raw = display();
        raw["explodeFactor"] = json!(0.0);
        raw["whiteModel"] = json!(false);
        raw["labelOffsets"] = json!([{"kind": "row", "row": 10, "offset": [4.0, -2.0]}]);
        raw["insetOffset"] = json!([8.0, 12.0]);
        snapshot.display = Some(serde_json::from_value(raw.clone())?);
        let before = snapshot_plan(&snapshot, &record, &report)?;
        assert!(before["views"][0].get("style").is_none());
        assert!(before["views"][0].get("section").is_none());
        raw["whiteModel"] = json!(true);
        for length in [0.5, 1e-200, 1e200] {
            raw["sections"] = json!([{"origin":[1.,-3.,0.5], "normal":[0.,-length,0.]}]);
            snapshot.display = Some(serde_json::from_value(raw.clone())?);
            let plan = snapshot_plan(&snapshot, &record, &report)?;
            let view = &plan["views"][0];
            assert_eq!(view["style"], "whiteModel");
            assert_eq!(
                view["section"],
                json!({"origin":[1.,-3.,0.5],"normal":[0.,-1.,0.]})
            );
            for field in ["viewDirection", "framing", "size"] {
                assert_eq!(view[field], before["views"][0][field]);
            }
            assert_eq!(plan["source"], before["source"]);
        }
        for (origin, normal) in [
            ([f64::NAN, 0., 0.], [0., 0., 1.]),
            ([0.; 3], [0., f64::INFINITY, 0.]),
            ([0.; 3], [0.; 3]),
        ] {
            let mut d: sop_model::ViewerDisplay = serde_json::from_value(display())?;
            d.sections
                .push(sop_model::ViewerSectionPlane { origin, normal });
            snapshot.display = Some(d);
            assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        }
        Ok(())
    }

    #[test]
    fn unsupported_viewer_state_never_becomes_a_different_view() -> Result<()> {
        let (mut snapshot, record, report) = snapshot_fixture()?;
        let plane = json!({"origin":[0.,0.,0.], "normal":[0.,0.,1.]});
        for (key, v, why) in [
            ("sections", json!([plane, plane]), "一个剖切面"),
            (
                "extraSelection",
                json!([{"id":"2/4","path":["左座","销"]}]),
                "清单外",
            ),
            ("explodeFactor", json!(0.5), "拆解"),
            ("explodeFactor", json!(-0.5), "拆解"),
            ("explodeFactor", json!(1.1), "拆解"),
        ] {
            let mut d = display();
            d[key] = v;
            snapshot.display = Some(serde_json::from_value(d)?);
            assert!(
                snapshot_plan(&snapshot, &record, &report)
                    .is_err_and(|e| e.to_string().contains(why)),
                "{key}"
            );
        }
        Ok(())
    }

    fn two_views(snapshot: &ViewerSnapshot) -> Result<Value> {
        let mut first = serde_json::to_value(snapshot)?;
        first["display"] = display();
        first["display"]["sections"] = json!([{"origin":[1.,2.,3.],"normal":[-5.,0.,0.]}]);
        let mut second = serde_json::to_value(snapshot)?;
        second["display"] = display();
        second["display"]["whiteModel"] = json!(true);
        second["display"]["scope"] = json!("detail");
        second["display"]["references"] = json!([{"id":"4/2","path":["左座","销"]}]);
        Ok(
            json!({"version":1,"step_sha256":snapshot.step_sha256,"bom_sha256":snapshot.bom_sha256,"entries":[
                {"id":"one","name":"第一处剖视","note":"","updatedAtMs":1000,"snapshot":first},
                {"id":"two","name":"第二处白模","note":"核对","updated_at_ms":1001,"snapshot":second}
            ]}),
        )
    }

    #[test]
    fn book_binds_each_focus_and_reference_in_order() -> Result<()> {
        let (mut snapshot, record, report) = snapshot_fixture()?;
        snapshot.transform_sha256 = Some("8".repeat(64));
        let book = two_views(&snapshot)?;
        let plan = viewbook_plan(book.clone(), &record, &report)?;
        let views = &plan["views"];
        assert_eq!(views[0]["title"], "第一处剖视");
        assert_eq!(views[0]["section"]["normal"], json!([-1., 0., 0.]));
        assert_eq!(views[1]["title"], "第二处白模");
        assert_eq!(views[1]["style"], "whiteModel");
        assert_eq!(views[1]["context"], json!(["2/4"]));
        assert_eq!(plan["source"]["transformSha256"], "8".repeat(64));
        let index = Placements::index(archived_placements(&record))?;
        let bind = |input: Value| -> Result<BomExportSource> {
            let parsed: BomExportPlan = serde_json::from_value(input)?;
            let items =
                prepare_batch(parsed, &report.rows, &index.names.keys().copied().collect())?;
            Ok(bind_view(
                &items,
                &record,
                &report.step_sha256,
                &index,
                snapshot.transform_sha256.as_deref(),
            )?
            .source)
        };
        let bound = bind(plan.clone())?;
        assert_eq!(json!(bound), plan["source"]);
        let mut removed = plan.clone();
        removed["views"][1]["context"] = json!([]);
        assert!(bind(removed).is_err_and(|e| e.to_string().contains("第 2 张图「第二处白模」")));
        let reordered = json!({"source":plan["source"],"views":[views[1],views[0]]});
        assert!(bind(reordered).is_err_and(|e| e.to_string().contains("第 1 张图「第二处白模」")));
        let mut missing = plan.clone();
        missing["views"][1]
            .as_object_mut()
            .ok_or("view")?
            .remove("selectionSha256");
        assert!(bind(missing).is_err_and(|e| e.to_string().contains("第 2 张图「第二处白模」")));
        let mut swapped = book.clone();
        swapped["entries"]
            .as_array_mut()
            .ok_or("entries")?
            .reverse();
        assert_ne!(
            viewbook_plan(swapped, &record, &report)?["source"],
            plan["source"]
        );
        let mut mixed = plan.clone();
        mixed["views"][1]["kind"] = json!("assembly");
        assert!(bind(mixed).is_err());
        let mut changed = record.clone();
        changed.matches.unmatched_occurrences[0].component_name = "新定义".to_owned();
        assert_ne!(
            viewbook_plan(book, &changed, &report)?["source"],
            plan["source"]
        );
        Ok(())
    }

    #[test]
    fn book_rejects_malformed_or_mismatched_entries_by_number_and_name() -> Result<()> {
        let (mut snapshot, record, report) = snapshot_fixture()?;
        snapshot.transform_sha256 = Some("8".repeat(64));
        let book = two_views(&snapshot)?;
        let check = |input: Value, needle: &str| -> Result<()> {
            let error = viewbook_plan(input, &record, &report)
                .err()
                .ok_or("不应转换成功")?;
            assert!(error.to_string().contains(needle), "{error}");
            Ok(())
        };
        for (field, value, needle) in [
            ("version", json!(2), "版本"),
            ("entries", json!([]), "1 至 16"),
            (
                "entries",
                json!(vec![book["entries"][0].clone(); 17]),
                "1 至 16",
            ),
            ("step_sha256", json!("c".repeat(64)), "STEP"),
            ("bom_sha256", Value::Null, "BOM"),
            ("unknown", json!(1), "格式"),
        ] {
            let mut invalid = book.clone();
            invalid[field] = value;
            check(invalid, needle)?;
        }
        check(
            json!({"version":1,"entries":[{"file":"01.png","saved":true}]}),
            "图片索引",
        )?;
        let mut missing = book.clone();
        for entry in missing["entries"].as_array_mut().ok_or("entries")? {
            entry["snapshot"]
                .as_object_mut()
                .ok_or("snapshot")?
                .remove("transformSha256");
        }
        check(missing, "第 1 项「第一处剖视」没有安装变换摘要")?;
        let mut extra_only = book.clone();
        extra_only["entries"][1]["snapshot"]["focus"] = json!([]);
        extra_only["entries"][1]["snapshot"]["display"]["extraSelection"] =
            json!([{"id":"2/4","path":["左座","销"]}]);
        check(extra_only, "第 2 张图「第二处白模」：清单外选件")?;
        let mut bad_digest = book.clone();
        bad_digest["entries"][0]["snapshot"]["transformSha256"] = json!("bad");
        check(bad_digest, "第 1 张图「第一处剖视」：安装变换的摘要无效")?;
        for (field, value) in [
            ("stepSha256", json!("3".repeat(64))),
            ("bomSha256", json!("4".repeat(64))),
            ("transformSha256", json!("7".repeat(64))),
            ("placementIndexSha256", json!("8".repeat(64))),
            ("engineRevision", json!("bad")),
            ("focus", json!([])),
            ("camera", json!({})),
            ("version", json!(5)),
            ("extra", json!("bad")),
        ] {
            let mut invalid = book.clone();
            invalid["entries"][1]["snapshot"][field] = value;
            let err = viewbook_plan(invalid, &record, &report)
                .err()
                .ok_or("未整册拒绝")?
                .to_string();
            assert!(
                err.contains("第 2 ") && err.contains("第二处白模"),
                "{field}: {err}"
            );
        }
        for (key, value, why) in [
            ("name", json!("   "), "标题"),
            ("name", json!(" 第一处剖视 "), "标题重复"),
            ("id", json!("one"), "编号"),
            ("updatedAtMs", json!(-1), "格式"),
            ("snapshot", Value::Null, "格式"),
        ] {
            let mut invalid = book.clone();
            invalid["entries"][1][key] = value;
            check(invalid, why)?;
        }
        Ok(())
    }

    #[test]
    fn snapshot_requires_the_same_originals_and_a_current_review() -> Result<()> {
        let (snapshot, mut record, mut report) = snapshot_fixture()?;
        for (field, value) in [
            ("version", json!(2)),
            ("engineRevision", json!("g".repeat(40))),
            ("stepSha256", json!("d".repeat(64))),
            ("bomSha256", json!("e".repeat(64))),
            ("bomSha256", Value::Null),
            ("focus", json!([])),
        ] {
            let mut input = serde_json::to_value(&snapshot)?;
            input[field] = value;
            let invalid = serde_json::from_value(input)?;
            assert!(
                snapshot_plan(&invalid, &record, &report).is_err(),
                "{field}"
            );
        }
        report.rows[0].state = BomMatchState::NeedsReview;
        assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        report.rows[0] = cad_choice::judged(10, BomMatchState::Matched, &["2/4"]);
        assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        report.rows[0] = cad_choice::judged(10, BomMatchState::Matched, &["3/4"]);
        snapshot_plan(&snapshot, &record, &report)?;
        record.bom_source = None;
        assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        Ok(())
    }

    #[test]
    fn snapshot_never_uses_an_old_id_to_break_a_tie_or_fill_a_gap() -> Result<()> {
        let (snapshot, mut record, report) = snapshot_fixture()?;
        for (field, value) in [
            ("row", json!(11)),
            ("partNo", json!("P11")),
            ("occurrences", json!([])),
            ("occurrences", json!([{"id":"2/4", "path":["销"]}])),
            (
                "occurrences",
                json!([
                    {"id":"2/4", "path":["右座","销"]}, {"id":"2/5", "path":["右座","销"]}
                ]),
            ),
            (
                "occurrences",
                json!([
                    {"id":"2/4", "path":["右座","销"]}, {"id":"2/4/1", "path":["左座","销"]}
                ]),
            ),
        ] {
            let mut input = serde_json::to_value(&snapshot)?;
            input["focus"][0][field] = value;
            let invalid = serde_json::from_value(input)?;
            assert!(
                snapshot_plan(&invalid, &record, &report).is_err(),
                "{field}"
            );
        }
        record.matches.lines[0].candidates[0].path = vec!["右座".into(), "销".into()];
        assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        Ok(())
    }

    #[test]
    fn ambiguity_is_checked_across_the_whole_tree_before_reviewed_rows() -> Result<()> {
        let (mut snapshot, mut record, mut report) = snapshot_fixture()?;
        report.rows[0] = cad_choice::judged(10, BomMatchState::Confirmed, &["3/4"]);
        snapshot.camera.eye = [1., -58., 83.];
        assert!(snapshot_plan(&snapshot, &record, &report).is_ok());
        record.matches.lines[0].candidates[0].path = vec!["右座".into(), "销".into()];
        let error = snapshot_plan(&snapshot, &record, &report)
            .err()
            .ok_or("应拒绝重名位置")?;
        assert!(error.to_string().contains("歧义"));
        Ok(())
    }

    #[test]
    fn snapshot_rejects_perspective_flip_roll_and_degenerate_views() -> Result<()> {
        let (mut snapshot, record, report) = snapshot_fixture()?;
        snapshot.viewport = [200, 100];
        snapshot.camera.eye = [1.0, 2.0, 8.0];
        snapshot.camera.up = [0.0, 1.0, 0.0];
        assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        snapshot.camera.scale = 4.0;
        let plan = snapshot_plan(&snapshot, &record, &report)?;
        assert_eq!(plan["views"][0]["viewDirection"], json!([0.0, 0.0, -1.0]));
        assert_eq!(plan["views"][0]["size"], json!({"width":640, "height":320}));
        for viewport in [[0, 720], [1920, 320]] {
            snapshot.viewport = viewport;
            assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        }
        snapshot.viewport = [800, 600];
        for up in [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0; 3]] {
            snapshot.camera.up = up;
            assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        }
        snapshot.camera.up = [0.0, 1.0, 0.0];
        snapshot.camera.projection = Projection::Perspective;
        assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        snapshot.camera.projection = Projection::Orthographic;
        snapshot.camera.eye = snapshot.camera.target;
        assert!(snapshot_plan(&snapshot, &record, &report).is_err());
        Ok(())
    }

    #[test]
    fn mixed_batch_reports_the_view_and_unsettled_row() -> Result<()> {
        let good = cad_choice::judged(10, BomMatchState::Matched, &["2/4"]);
        let mut pending = cad_choice::judged(11, BomMatchState::NeedsReview, &["2/6"]);
        pending.differences.push(BomDifference {
            field: BomDifferenceField::Count,
            bom: Some("2".into()),
            model: Some("1".into()),
        });
        let plan = serde_json::from_value(json!({"views": [
            {"kind":"location", "title":"位置", "focus":[{"row":10}]},
            {"kind":"pair", "title":"配合", "focus":[{"row":10},{"row":11}]},
        ]}))?;
        let error = prepare_batch(plan, &[good, pending], &HashSet::new())
            .err()
            .ok_or("误放行待复核行")?;
        let text = error.to_string();
        assert!(
            text.contains("第 2 张图") && text.contains("第 11 行") && text.contains("件数"),
            "{text}"
        );
        Ok(())
    }

    #[test]
    fn parts_joined_through_others_are_one_place() {
        let at = |x: f64, width: f64| CadCandidateBounds {
            min: [x, 0.0, 0.0],
            max: [x + width, 5.0, 5.0],
        };
        let paths = ["2/1", "2/2", "2/3"].map(str::to_owned);
        // 两颗螺钉隔着底板连在一起；去掉底板就是两处。
        let screws = [at(0.0, 5.0), at(90.0, 5.0)];
        let joined = [screws[0], screws[1], at(-10.0, 120.0)];
        assert!(apart_note(&separate_places(&paths, &joined, 2)).is_none());
        assert_eq!(
            separate_places(&paths[..2], &screws, 2).focus,
            ["2/1", "2/2"]
        );
        assert!(apart_note(&separate_places(&[], &[], 0)).is_none());
    }

    #[test]
    fn detached_focus_and_detached_references_have_separate_reasons() -> Result<()> {
        let paths = ["2/10", "2/11", "2/12", "2/13"].map(str::to_owned);
        let bounds = [0., 4., 20., 24.].map(|x| CadCandidateBounds {
            min: [x, 0., 0.],
            max: [x + 3., 3., 3.],
        });
        let note = |n| apart_note(&separate_places(&paths, &bounds, n)).ok_or("需要分散提示");
        let context = note(2)?;
        assert!(
            context.contains("参照件（2/12）与焦点件未相连"),
            "{context}"
        );
        assert!(!context.contains("焦点件分在"));
        let focus = note(3)?;
        assert!(
            focus.contains("焦点件分在 2 处互不挨着（2/10、2/12）"),
            "{focus}"
        );
        assert!(!focus.contains("参照件"));
        let mut split = bounds;
        split[3].min[0] += 20.;
        split[3].max[0] += 20.;
        let both = apart_note(&separate_places(&paths, &split, 3)).ok_or("两种原因")?;
        assert!(
            both.contains("焦点件分在") && both.contains("参照件（2/13）"),
            "{both}"
        );
        Ok(())
    }

    #[test]
    fn location_explains_one_ring_only_above_the_renderers_limit() {
        let limit = sop_render::RINGED_PARTS;
        assert!(representative_note(18, limit).is_none());
        assert_eq!(
            representative_note(18, limit + 1),
            Some(format!(
                "第18行本图选中{}件，仅圈标1处，其余同色零件为同一物料",
                limit + 1
            ))
        );
    }

    #[test]
    fn explicit_selection_is_not_an_implicit_first_instance() -> Result<()> {
        let rows = [cad_choice::judged(
            10,
            BomMatchState::Confirmed,
            &["2/4", "2/5"],
        )];
        let view =
            json!({"kind":"part", "title":"单件", "focus":[{"row":10,"occurrences":["2/5"]}]});
        let check = |input| -> Result<()> {
            prepare(
                serde_json::from_value(input)?,
                &rows,
                &HashSet::from(["2/6"]),
                &[],
            )?;
            Ok(())
        };
        check(view.clone())?;
        for style in ["whiteModel", "accentModel"] {
            let mut styled = view.clone();
            styled["style"] = json!(style);
            check(styled.clone())?;
            styled["kind"] = json!("location");
            assert!(check(styled).is_err());
        }
        for style in [Value::Null, json!("white"), json!(true)] {
            let mut invalid = view.clone();
            invalid["style"] = style;
            assert!(check(invalid).is_err());
        }
        for selected in [
            json!({"row":10}),
            json!({"row":10,"occurrences":[]}),
            json!({"row":10,"occurrences":null}),
            json!({"row":10,"occurrences":["2/6"]}),
        ] {
            let mut invalid = view.clone();
            invalid["focus"][0] = selected;
            assert!(check(invalid).is_err());
        }
        let mut exploded = view;
        exploded["kind"] = json!("exploded");
        exploded["explode"] = json!({"direction":[0,0,1],"distance":15});
        exploded["context"] = json!(["2/6"]);
        check(exploded.clone())?;
        for (key, value) in [
            ("context", json!([])),
            ("context", json!(["2"])),
            ("context", json!(["02/5"])),
            ("context", json!(["2/5/1"])),
            ("explode", json!({"distnace":15})),
            ("explode", json!({"direction":[0,0,0]})),
            ("kind", json!("assembly")),
            ("direciton", json!("front")),
        ] {
            let mut invalid = exploded.clone();
            invalid[key] = value;
            assert!(check(invalid).is_err(), "{key}");
        }
        Ok(())
    }
}
