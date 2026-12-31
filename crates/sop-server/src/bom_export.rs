//! 一次核对整批 BOM 选件，只打开一个模型。命令行把图片和清单一起发布，对话里归档成预览图。

use std::collections::HashSet;
use std::error::Error;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sop_model::{
    ArtifactKind, BomExportKind as Kind, BomExportPlan, BomExportView, BomLineReview,
    BomReviewReport, CadCandidateBounds, RenderStyle, StudioArtifact, ViewPurpose,
};
use sop_render::{
    FocusTarget, LABEL_GROUP_COLORS, RenderError, Renderer, canonical_occurrence_path,
};
use sop_store::Store;

use crate::bom_figures::verify_snapshot;
use crate::mcp::cad_choice;
use crate::mcp::cad_preview::{Claims, Origin, Subject, bom_views, within};
use crate::renders::{self, RenderFailureCode};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// 包围盒相距超过它（毫米）的零件不算挨着。
const APART_MM: f64 = 1.0;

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
    focus: Vec<Selected>,
    /// 焦点和参照应当挨在一起的图，列出全部实例。
    joined: Vec<String>,
    drawing: Drawing,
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
    let mut used: Vec<(String, String)> = Vec::new();
    let mut select = |path: &str, owner: &str| -> Result<String> {
        let path = canonical_occurrence_path(path).map_err(|e| format!("{owner}：{e}"))?;
        if let Some((other, previous)) = used
            .iter()
            .find(|(other, _)| within(&path, other) || within(other, &path))
        {
            return Err(
                format!("{owner} 实例 {path} 与 {previous} 实例 {other} 重复或嵌套").into(),
            );
        }
        used.push((path.clone(), owner.to_owned()));
        Ok(path)
    };
    let mut count = 0;
    for item in view.focus {
        let n = item.row;
        let row = rows
            .iter()
            .find(|r| r.bom_row == n)
            .ok_or_else(|| format!("归档 BOM 中没有第 {n} 行"))?;
        if !row.state.is_settled() {
            return Err(cad_choice::unsettled(row, "出图").into());
        }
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
            let path = select(&path, &owner)?;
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
        *path = select(path, "context")?;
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
                focus,
                joined: Vec::new(),
                drawing: Drawing::Location(args),
            });
        }
        Kind::Viewer => return Err("当前出图入口尚不支持查看器图单（viewer）".into()),
        Kind::Assembly => ("assembly", ArtifactKind::Assembly),
        Kind::Pair => ("pair", ArtifactKind::AssemblyPair),
        Kind::Prefab => ("prefab", ArtifactKind::Prefab),
        Kind::Part => ("part", ArtifactKind::Part),
        Kind::Exploded => ("exploded", ArtifactKind::AssemblyPart),
        Kind::Foolproof => ("foolproof", ArtifactKind::Detail),
    };
    if view.section.is_some() && view.direction.is_some() {
        return Err("剖切面决定观察侧，section 不能与 direction 同用".into());
    }
    let mut targets = Vec::new();
    for selected in &focus {
        let row = &selected.row;
        let prefix = location
            .iter()
            .position(|&n| n == row.bom_row)
            .map_or("", |slot| LABEL_GROUP_COLORS[slot].0);
        let label = format!("{prefix}第{}行 {}", row.bom_row, row.name);
        targets.extend(selected.paths.iter().map(|path| FocusTarget {
            occurrence: path.clone(),
            label: Some(label.clone()),
        }));
    }
    sop_render::group_assembly_targets(&mut targets);
    let joined = if matches!(
        view.kind,
        Kind::Assembly | Kind::Pair | Kind::Prefab | Kind::Exploded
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
            "purpose": purpose, "style": RenderStyle::AccentModel, "intent": view.title,
            "focus": targets, "context": view.context, "direction": view.direction,
            "viewDirection": view.view_direction, "side": view.side, "framing": view.framing,
            "section": view.section, "size": view.size, "explode": view.explode,
        }),
    )?;
    Ok(Prepared {
        kind,
        title: view.title,
        focus,
        joined,
        drawing: Drawing::Local {
            subject: Box::new(subject),
            keep_side: view.side.is_some(),
        },
    })
}

/// 不挨着的几处各取一个实例。装好的零件至少隔着别的件连在一起，分成几处多半是选件不在同一安装位。
fn separate_places(paths: &[String], bounds: &[CadCandidateBounds]) -> Vec<String> {
    let near = |a: &CadCandidateBounds, b: &CadCandidateBounds| {
        (0..3).all(|i| a.min[i] <= b.max[i] + APART_MM && b.min[i] <= a.max[i] + APART_MM)
    };
    let mut left: Vec<usize> = (0..bounds.len()).collect();
    let mut places = Vec::new();
    while let Some(first) = left.first().copied() {
        places.push(paths[first].clone());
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

fn apart_note(places: &[String]) -> Option<String> {
    const LISTED: usize = 4;
    if places.len() < 2 {
        return None;
    }
    let mut listed = places[..places.len().min(LISTED)].join("、");
    if places.len() > LISTED {
        listed.push_str(" 等");
    }
    Some(format!(
        "图中零件分在 {} 处互不挨着（{listed}），请核对选的是不是同一安装位",
        places.len()
    ))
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
        let apart = apart_note(&separate_places(&self.joined, &bounds));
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
                let (mut meta, mut artifact, png) =
                    subject.render_export(renderer, origin, keep_side)?;
                meta["instances"] = meta["focus"].take();
                meta["context"] = meta["reuse"]["context"].clone();
                if let Some(displacement) = meta["reuse"].get("explode") {
                    meta["explode"] = displacement.clone();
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
        let expected: usize = self.focus.iter().map(|f| f.paths.len()).sum();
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

fn verify_sources(
    store: &Store,
    project: &str,
    expected: &str,
) -> Result<(sop_store::IngestRecord, PathBuf)> {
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

fn prepare_batch(
    plan: BomExportPlan,
    rows: &[BomLineReview],
    known: &HashSet<&str>,
) -> Result<Vec<Prepared>> {
    if plan.source.is_some() {
        return Err("当前出图入口无法核对查看器图单的来源（source）".into());
    }
    if !(1..=16).contains(&plan.views.len()) {
        return Err("views 一次指定 1 至 16 张图".into());
    }
    let mut prepared = Vec::new();
    let mut location = Vec::new();
    for (number, view) in (1..).zip(plan.views) {
        if view.kind == Kind::Location {
            location = view.focus.iter().map(|item| item.row).collect();
        }
        prepared.push(
            prepare(view, rows, known, &location).map_err(|e| format!("第 {number} 张图：{e}"))?,
        );
    }
    Ok(prepared)
}

/// 已核对的图单。出图和发布前的复查都按这份判定。
pub(crate) struct Batch {
    pub(crate) views: Vec<Prepared>,
    pub(crate) step: PathBuf,
    pub(crate) sha256: String,
    rows: Vec<BomLineReview>,
    claims: Claims,
}

impl Batch {
    pub(crate) fn load(store: &Store, project: &str, plan: BomExportPlan) -> Result<Self> {
        let report = store.bom_review_report(project)?;
        let (record, step) = verify_sources(store, project, &report.step_sha256)?;
        // 参照允许未匹配的实例，不能只从已经对上的 BOM 行找。
        let matches = &record.matches;
        let known = matches
            .lines
            .iter()
            .flat_map(|line| &line.candidates)
            .map(|c| c.occurrence_id.as_str())
            .chain(
                matches
                    .unmatched_occurrences
                    .iter()
                    .map(|o| o.occurrence_id.as_str()),
            )
            .collect();
        Ok(Self {
            views: prepare_batch(plan, &report.rows, &known)?,
            step,
            sha256: report.step_sha256,
            claims: Claims::from_rows(&report.rows, store.reviewed_ingest(project)?.matches),
            rows: report.rows,
        })
    }

    pub(crate) fn origin<'a>(&'a self, project: &'a str) -> Origin<'a> {
        Origin {
            project,
            sha256: &self.sha256,
            claims: &self.claims,
        }
    }

    /// 出图期间归档原件和复核结论都没变。
    pub(crate) fn verify(
        &self,
        store: &Store,
        project: &str,
    ) -> std::result::Result<(), RenderFailureCode> {
        verify_sources(store, project, &self.sha256)
            .map_err(|_| RenderFailureCode::SourceChanged)?;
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
    let mut views = Vec::new();
    for (number, view) in (1..).zip(prepared) {
        stage(&format!("第 {number} 张图：{}", view.title));
        let file = format!("{number:02}-{}.png", view.kind);
        let (mut meta, _, png) = view
            .draw(&mut open.renderer, batch.origin(project))
            .map_err(|e| format!("第 {number} 张图：{e}"))?;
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

    #[test]
    fn viewer_plans_cannot_bypass_source_verification_as_ordinary_drawings() -> Result<()> {
        let rows = [cad_choice::judged(10, BomMatchState::Confirmed, &["2/4"])];
        let mut plan = json!({"views": [{"kind":"viewer","title":"定位","focus":[{"row":10}]}]});
        let reject = |plan: Value, field: &str| -> Result<()> {
            let error = prepare_batch(serde_json::from_value(plan)?, &rows, &HashSet::new())
                .err()
                .ok_or("误放行未经来源核对的图单")?;
            assert!(error.to_string().contains(field), "{error}");
            Ok(())
        };
        reject(plan.clone(), "viewer")?;
        plan["source"] = Value::Null;
        assert!(serde_json::from_value::<BomExportPlan>(plan.clone()).is_err());
        plan["source"] = json!({
            "stepSha256": "a".repeat(64), "bomSha256": "b".repeat(64), "selectionSha256": "c".repeat(64)
        });
        reject(plan.clone(), "source")?;
        plan["views"][0]["kind"] = json!("assembly");
        reject(plan, "source")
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
        assert_eq!(separate_places(&paths, &joined), ["2/1"]);
        assert_eq!(separate_places(&paths[..2], &screws), ["2/1", "2/2"]);
        assert!(separate_places(&[], &[]).is_empty());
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
