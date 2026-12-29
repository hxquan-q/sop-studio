//! Agent 在正式出图使用的同一份 STEP 快照上探索。等待引擎时不持有项目存储锁。

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sop_render::{RenderError, Renderer};
use tokio::sync::oneshot;

use super::*;
use crate::renders::RenderFailureCode;
use cad_preview::tightening::{self, Options, Strategy};

mod access;
mod deformable;
mod graph;
mod motion;
mod route_draft;
mod sequence;
use process::tool_envelope;
pub(crate) use sequence::Scan as SequenceScan;

pub(super) fn schema(name: &str) -> Value {
    if name == "cad_insertion_path" {
        return motion::schema();
    }
    if name == "cad_assembly_sequence" {
        return sequence::schema();
    }
    if name == "cad_deformable" {
        return deformable::schema();
    }
    if name == "cad_route_draft" {
        return route_draft::schema();
    }
    if name == "cad_tool_access" {
        return access::schema();
    }
    if name == "cad_tightening_route" {
        return object(
            json!({"inspectionId":text("最近一页 cad_assembly_groups 的检查标识"),"groupId":{"type":"integer","minimum":0},"strategy":{"type":"string","enum":["centerOut","crossBalanced"],"default":"centerOut"},"page":{"type":"integer","minimum":0,"description":"从 0 起，按 next 取下一张局部编号图，保持策略不变"}}),
            &["inspectionId", "groupId"],
        );
    }
    if name == "cad_group_views" {
        return object(
            json!({"inspectionId":text("最近一页 cad_assembly_groups 的检查标识"),"groupId":{"type":"integer","minimum":0,"description":"本页装配组 groupId"}}),
            &["inspectionId", "groupId"],
        );
    }
    if name == "cad_review_site" {
        return object(
            json!({"inspectionId":text("cad_completeness 最近一页的检查标识"),"site":{"type":"integer","minimum":0,"description":"该页 site 项的位置编号，不是数组下标"}}),
            &["inspectionId", "site"],
        );
    }
    if name == "cad_properties" {
        return object(
            json!({
                "occurrence": text("从 cad_tree 或 render_targets 取得的完整实例路径"),
                "nearby": {"type": "boolean", "default": false, "description": "同时列出挨着它的零件和所属 BOM 行，用来在同款多件里选同一安装位"},
            }),
            &["occurrence"],
        );
    }
    let xyz = json!({"type":"array", "minItems":3, "maxItems":3, "items":{"type":"number"}});
    object(
        json!({"origin":xyz,"direction":xyz,
            "occurrence":text("只取这条完整实例路径（含下级）的第一处命中，可穿过挡在前面的零件；同时返回 blockedBy。只给它不给射线时由 Studio 对准该实例")}),
        &[],
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ray {
    origin: Option<[f64; 3]>,
    direction: Option<[f64; 3]>,
    occurrence: Option<String>,
}

enum Pick {
    Nearest {
        origin: [f64; 3],
        direction: [f64; 3],
    },
    Through {
        origin: [f64; 3],
        direction: [f64; 3],
        occurrence: String,
    },
    /// 只给实例路径，由 Studio 对准。
    Aimed(String),
}

impl Pick {
    fn parse(args: Value) -> Result<Self, RenderError> {
        let ray: Ray =
            serde_json::from_value(args).map_err(|e| RenderError::Invalid(e.to_string()))?;
        let occurrence = ray
            .occurrence
            .as_deref()
            .map(sop_render::canonical_occurrence_path)
            .transpose()?;
        match (ray.origin, ray.direction, occurrence) {
            (Some(origin), Some(direction), occurrence) => {
                let norm = direction.iter().map(|n| n * n).sum::<f64>();
                if !norm.is_finite() || norm == 0.0 {
                    return Err(RenderError::Invalid("射线方向必须是非零向量".into()));
                }
                Ok(match occurrence {
                    None => Self::Nearest { origin, direction },
                    Some(occurrence) => Self::Through {
                        origin,
                        direction,
                        occurrence,
                    },
                })
            }
            (None, None, Some(occurrence)) => Ok(Self::Aimed(occurrence)),
            _ => Err(RenderError::Invalid(
                "同时给出 origin 和 direction，或只给 occurrence 由 Studio 对准".into(),
            )),
        }
    }

    fn run(self, renderer: &mut Renderer) -> Result<Value, RenderError> {
        Ok(match self {
            Self::Nearest { origin, direction } => {
                json!({"hit":renderer.pick_ray(origin, direction)?,"units":"mm","coordinateFrame":"world"})
            }
            Self::Through {
                origin,
                direction,
                occurrence,
            } => {
                let (hit, blocked_by) =
                    renderer.pick_ray_through(origin, direction, &occurrence)?;
                json!({"occurrence":occurrence,"hit":hit,"blockedBy":blocked_by,"units":"mm","coordinateFrame":"world"})
            }
            Self::Aimed(occurrence) => match renderer.aim_at(&occurrence)? {
                Some(aimed) => {
                    json!({"occurrence":occurrence,"origin":aimed.origin,"direction":aimed.direction,
                        "hit":aimed.hit,"blockedBy":aimed.blocked_by,"units":"mm","coordinateFrame":"world"})
                }
                None => {
                    json!({"occurrence":occurrence,"hit":null,"units":"mm","coordinateFrame":"world"})
                }
            },
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ReviewSite {
    inspection_id: String,
    site: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct GroupViews {
    inspection_id: String,
    group_id: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Tightening {
    inspection_id: String,
    group_id: usize,
    #[serde(default)]
    page: usize,
    #[serde(default)]
    strategy: Strategy,
}

enum Request {
    Access(Box<access::Query>),
    Group(GroupViews, Option<Options>),
    Review(ReviewSite),
    Tree(cad_tree::TreeArgs),
    Placements(cad_placements::PlacementArgs),
    Properties {
        path: String,
        nearby: bool,
    },
    Pick(Pick),
    Geometry(cad_query::Query),
    Inspect(cad_inspect::Query),
    Cluster(cad_group::GroupArgs),
    BomViews(
        cad_preview::bom_views::Args,
        Option<cad_preview::bom_views::Prepared>,
    ),
    Preview(Box<cad_preview::Prepared>),
    Gallery(Vec<cad_preview::Subject>),
}

#[derive(Default)]
struct Inspection {
    meta: Value,
    preview: Option<Vec<u8>>,
    artifacts: Vec<(StudioArtifact, Vec<u8>)>,
}

impl Request {
    /// 结果里要写明 BOM 行判定的请求。
    fn needs_claims(&self) -> bool {
        matches!(
            self,
            Self::Preview(_)
                | Self::Gallery(_)
                | Self::Group(..)
                | Self::Review(_)
                | Self::BomViews(..)
                | Self::Properties { nearby: true, .. }
        )
    }

    fn inspection_key(&self) -> Option<(String, usize)> {
        match self {
            Self::Inspect(cad_inspect::Query::Completeness(a)) if a.graph => {
                Some((graph_key(a.include_parts).into(), 0))
            }
            Self::Inspect(cad_inspect::Query::Completeness(a)) => {
                Some((inventory_key(a.bom_row, a.assembly), a.offset))
            }
            Self::Inspect(query) => query
                .fit_key()
                .map(|(path, offset)| (path.to_owned(), offset)),
            _ => None,
        }
    }

    // 无效参数不能触发耗时的整机冷开，也不能挤掉已打开的其他项目。
    fn parse(name: &str, args: Value) -> Result<Self, RenderError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Instance {
            occurrence: String,
            #[serde(default)]
            nearby: bool,
        }
        let invalid = |e: serde_json::Error| RenderError::Invalid(e.to_string());
        match name {
            "cad_tree" => cad_tree::parse(args).map(Self::Tree),
            "cad_placements" => cad_placements::parse(args).map(Self::Placements),
            "cad_properties" => {
                let instance: Instance = serde_json::from_value(args).map_err(invalid)?;
                let path = sop_render::canonical_occurrence_path(&instance.occurrence)?;
                Ok(Self::Properties {
                    path,
                    nearby: instance.nearby,
                })
            }
            "cad_pick" => Pick::parse(args).map(Self::Pick),
            "cad_preview" => cad_preview::request(args).map(Box::new).map(Self::Preview),
            "cad_gallery" => cad_preview::subjects(args).map(Self::Gallery),
            "cad_assembly_views" => cad_preview::assembly_subjects(args).map(Self::Gallery),
            "cad_topology" | "cad_measure" => cad_query::parse(name, args).map(Self::Geometry),
            "cad_tool_access" => serde_json::from_value(args)
                .map(Self::Access)
                .map_err(invalid),
            "cad_tightening_route" => serde_json::from_value(args)
                .map(
                    |Tightening {
                         inspection_id,
                         group_id,
                         page,
                         strategy,
                     }| {
                        Self::Group(
                            GroupViews {
                                inspection_id,
                                group_id,
                            },
                            Some(Options { page, strategy }),
                        )
                    },
                )
                .map_err(invalid),
            "cad_group_views" => serde_json::from_value(args)
                .map(|g| Self::Group(g, None))
                .map_err(invalid),
            "cad_review_site" => serde_json::from_value(args)
                .map(Self::Review)
                .map_err(invalid),
            "cad_holes"
            | "cad_clearance"
            | "cad_relations"
            | "cad_completeness"
            | "cad_assembly_groups"
            | "cad_assembly_graph" => cad_inspect::parse(name, args).map(Self::Inspect),
            "cad_group" => cad_group::parse(args).map(Self::Cluster),
            "cad_bom_views" => {
                cad_preview::bom_views::parse(args).map(|args| Self::BomViews(args, None))
            }
            _ => Err(RenderError::Invalid("未知的几何查询".into())),
        }
    }

    fn run(
        self,
        renderer: &mut Renderer,
        record: Option<&IngestRecord>,
        step: &FsPath,
        proposals: &[sop_model::MaterialProposal],
        origin: cad_preview::Origin<'_>,
        evidence: (Option<&Value>, Option<&tool_envelope::Envelope>),
    ) -> Result<Inspection, RenderError> {
        let (review, envelope) = evidence;
        let result = match self {
            Self::Access(q) => {
                let page = review.ok_or_else(|| RenderError::Invalid("请先查询装配组".into()))?;
                let group = assembly_group(page, q.group_id).ok_or_else(|| {
                    RenderError::Invalid("当前页没有此装配组，请核对 groupId".into())
                })?;
                let meta = access::inspect(renderer, group, &page["hostGroups"], &q, envelope)?;
                if meta.to_string().len() > PAGE_BYTES {
                    return Err(RenderError::Invalid(
                        "阻挡明细过多，请用 occurrence 单独核对组内杆件".into(),
                    ));
                }
                return Ok(Inspection {
                    meta,
                    ..Default::default()
                });
            }
            Self::Group(request, route_page) => {
                let group = review
                    .and_then(|p| assembly_group(p, request.group_id))
                    .ok_or_else(|| {
                        RenderError::Invalid("当前页没有此装配组，请核对 groupId".into())
                    })?;
                if let Some(page) = route_page {
                    let (meta, artifact, png) = cad_preview::tightening::render(
                        renderer,
                        origin,
                        group,
                        &request.inspection_id,
                        page,
                    )?;
                    return Ok(Inspection {
                        meta,
                        artifacts: vec![(artifact, png)],
                        preview: None,
                    });
                }
                if group["hosts"].as_array().is_none_or(Vec::is_empty) {
                    return Err(RenderError::Invalid("缺少可用的宿主实例".into()));
                }
                let mut views = Vec::new();
                let mut artifacts = Vec::new();
                for (meta, artifact, png) in cad_preview::group_views(renderer, origin, group)? {
                    views.push(meta);
                    artifacts.push((artifact, png));
                }
                return Ok(Inspection {
                    meta: json!({"previewOnly":true,"inspectionId":request.inspection_id,"groupId":request.group_id,"views":views}),
                    artifacts,
                    preview: None,
                });
            }
            Self::Review(request) => {
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct Target {
                    focus: Vec<String>,
                    point: [f64; 3],
                    axis: [f64; 3],
                    direction: Option<i8>,
                    span_mm: f64,
                }
                let row = review
                    .and_then(|page| page["items"].as_array())
                    .and_then(|items| {
                        items.iter().find(|v| {
                            v["kind"] == "site"
                                && v["site"] == request.site
                                && v["detailOmitted"].is_null()
                        })
                    })
                    .ok_or_else(|| {
                        RenderError::Invalid("当前检查页没有这个位置，请核对 site".into())
                    })?;
                let target =
                    Target::deserialize(row).map_err(|e| RenderError::Protocol(e.to_string()))?;
                let direction = target
                    .axis
                    .map(|v| v * f64::from(target.direction.unwrap_or(1)));
                let (mut meta, artifact, png) = cad_preview::review_site(
                    renderer,
                    origin,
                    &target.focus,
                    target.point,
                    direction,
                    target.span_mm,
                )?;
                meta["site"] = json!(request.site);
                meta["inspectionId"] = json!(request.inspection_id);
                meta["review"] = row["review"].clone();
                return Ok(Inspection {
                    meta: json!({"previewOnly":true,"views":[meta]}),
                    artifacts: vec![(artifact, png)],
                    preview: None,
                });
            }
            Self::Tree(tree) => {
                let unmatched = record.map(|r| {
                    r.matches
                        .unmatched_occurrences
                        .iter()
                        .map(|o| o.occurrence_id.clone())
                        .collect()
                });
                cad_tree::run(renderer, tree, unmatched.as_ref())?
            }
            Self::Placements(args) => cad_placements::run(renderer, args)?,
            Self::Pick(pick) => pick.run(renderer)?,
            Self::Properties { path, nearby } => {
                let (bounds, props) = renderer.placed_occurrence(&path)?;
                let mut meta = json!({"occurrence":path,"name":props["name"],"coordinateFrame":"world","units":"mm",
                    "bounds":bounds,"placement":props["placement"],"bodyCount":props["body_count"],
                    "centerOfMass":props["total"]["center_of_mass"],"unmeasuredBodies":props["unmeasured_bodies"]});
                if nearby {
                    meta["nearby"] =
                        cad_nearby::Places::read(renderer)?.near(&path, origin.claims)?;
                }
                meta
            }
            Self::Geometry(query) => query.run(renderer)?,
            Self::Inspect(query) => {
                let graph = matches!(&query,cad_inspect::Query::Completeness(a) if a.graph);
                let result = query.run(renderer, step, record)?;
                if graph {
                    graph::scan(renderer, result)?
                } else {
                    result
                }
            }
            Self::Cluster(args) => cad_group::run(renderer, args, record, proposals)?,
            Self::BomViews(args, prepared) => {
                let prepared = prepared
                    .ok_or_else(|| RenderError::Invalid("没有读到生产 BOM 的复核结果".into()))?;
                let (meta, artifacts) =
                    cad_preview::bom_views::run(renderer, args, &prepared, origin, true)?;
                return Ok(Inspection {
                    meta,
                    artifacts,
                    preview: None,
                });
            }
            Self::Preview(prepared) => {
                let (meta, png) = cad_preview::run(renderer, &prepared, origin.claims)?;
                return Ok(Inspection {
                    meta,
                    preview: Some(png),
                    ..Inspection::default()
                });
            }
            Self::Gallery(subjects) => {
                let mut entries = Vec::with_capacity(subjects.len());
                let mut artifacts = Vec::with_capacity(subjects.len());
                for subject in subjects {
                    let (meta, artifact, png) = subject.render(renderer, origin)?;
                    entries.push(meta);
                    artifacts.push((artifact, png));
                }
                return Ok(Inspection {
                    meta: json!({"views": entries, "previewOnly":true}),
                    artifacts,
                    preview: None,
                });
            }
        };
        Ok(Inspection {
            meta: result,
            ..Inspection::default()
        })
    }
}

fn source(state: &AppState, ctx: &Ctx) -> ApiResult<(crate::viewer::InspectionSource, PathBuf)> {
    let store = state
        .store
        .lock()
        .map_err(|_| ApiError::internal("项目存储不可用"))?;
    ctx.still_open(&store)?;
    if store.conversation(&ctx.cid)?.project_id != ctx.project_id {
        return Err(ApiError::bad_request("对话项目已变更，请重新查询"));
    }
    let work = renders::work_dir(&store);
    drop(store);
    Ok((
        crate::viewer::inspection_source(state, ctx.project()?)?,
        work,
    ))
}

fn fastener_record(app: &AppState, pid: &str, sha: &str) -> ApiResult<Option<IngestRecord>> {
    let store = app
        .store
        .lock()
        .map_err(|_| ApiError::internal("项目存储不可用"))?;
    match store.step_source(pid) {
        Ok((_, file)) if file.sha256 == sha => Ok(Some(require_ingest(&store, pid)?)),
        Err(StoreError::NotFound(_)) => Ok(None),
        Ok(_) => Err(ApiError::bad_request("STEP 已变更，请重新查询")),
        Err(e) => Err(e.into()),
    }
}

fn graph_key(parts: bool) -> &'static str {
    if parts {
        "assemblyGraph:parts"
    } else {
        "assemblyGraph"
    }
}

fn inventory_key(row: Option<u32>, assembly: bool) -> String {
    let kind = if assembly {
        "assemblyGroups"
    } else {
        "assemblyCompleteness"
    };
    format!("{kind}:{}", row.unwrap_or_default())
}

fn fit_key(pid: &str, target: (&str, usize), record: Option<&IngestRecord>) -> ApiResult<String> {
    let evidence = record.map(|r| (&r.bom, &r.matches, &r.bom_source));
    let bytes = serde_json::to_vec(&(pid, target, evidence))
        .map_err(|_| ApiError::internal("不能核对精查依据"))?;
    Ok(sop_store::sha256_hex(&bytes))
}

fn verify_fit(
    app: &AppState,
    pid: &str,
    sha: &str,
    target: (&str, usize),
    expected: &str,
) -> ApiResult<()> {
    let current = fastener_record(app, pid, sha)?;
    if fit_key(pid, target, current.as_ref())? != expected {
        return Err(ApiError::bad_request("精查依据已变更，请重新查询安装组"));
    }
    if let Some(record) = &current {
        let archive = app
            .store
            .lock()
            .map_err(|_| ApiError::internal("项目存储不可用"))?
            .bom_source_file(pid, record)?;
        if let Some((path, expected)) = archive
            && sop_ingest::file_sha256(&path).ok() != Some(expected)
        {
            return Err(ApiError::bad_request("精查依据已变更，请核对归档 BOM"));
        }
    }
    Ok(())
}

/// 只取同一项目最近一组已经核验的精查事实，不接受调用方提供的测量值。
pub(super) fn checked_fit(app: &AppState, ctx: &Ctx, fit_id: &str) -> ApiResult<Value> {
    let pid = ctx.project()?;
    let stale = || {
        ApiError::bad_request(
            "精查结果不可用或已切换，请对目标安装组重新调用 cad_relations(mode=fit)",
        )
    };
    let (sha, evidence, mut meta) = {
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
            .fit
            .as_ref()
            .filter(|p| p.project == pid && p.meta["fitId"] == fit_id)
            .ok_or_else(stale)?;
        (
            session.sha256.clone(),
            page.evidence.clone(),
            page.meta.clone(),
        )
    };
    if !source(app, ctx)?.0.matches(&sha) {
        return Err(ApiError::bad_request(
            "精查后 STEP 已变更，请重新查询安装组",
        ));
    }
    let path = meta["occurrence"].as_str().ok_or_else(stale)?;
    let offset = meta["offset"].as_u64().ok_or_else(stale)? as usize;
    verify_fit(app, pid, &sha, (path, offset), &evidence)?;
    meta["stepSha256"] = json!(sha);
    Ok(meta)
}

fn assembly_group(meta: &Value, group_id: usize) -> Option<&Value> {
    meta["items"]
        .as_array()?
        .iter()
        .find(|r| r["kind"] == "assemblyGroup" && r["groupId"] == group_id)
}

pub(super) fn checked_group(
    app: &AppState,
    ctx: &Ctx,
    id: &str,
    group_id: usize,
    strategy: Strategy,
) -> ApiResult<Value> {
    let pid = ctx.project()?;
    let stale = || ApiError::bad_request("装配组已切换，请重新调用 cad_assembly_groups");
    let (sha, evidence, key, offset, group) = {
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
            .completeness
            .as_ref()
            .filter(|p| {
                p.project == pid
                    && p.meta["kind"] == "assemblyGroups"
                    && p.meta["inspectionId"] == id
            })
            .ok_or_else(stale)?;
        let key = inventory_key(page.meta["bomRow"].as_u64().map(|r| r as u32), true);
        let offset = page.meta["offset"].as_u64().ok_or_else(stale)? as usize;
        (
            session.sha256.clone(),
            page.evidence.clone(),
            key,
            offset,
            assembly_group(&page.meta, group_id)
                .ok_or_else(stale)?
                .clone(),
        )
    };
    if !source(app, ctx)?.0.matches(&sha) {
        return Err(stale());
    }
    verify_fit(app, pid, &sha, (&key, offset), &evidence)?;
    let route = tightening::summary(&group, strategy).map_err(engine_error)?;
    let mut result = json!({"groupId":group_id,"inspectionId":id,"stepSha256":sha,"route":route});
    for field in [
        "target",
        "targetNames",
        "targetBomRows",
        "materials",
        "warnings",
        "shaftBomRow",
        "nominalDiameterMm",
    ] {
        result[field] = group[field].clone();
    }
    Ok(result)
}

fn engine_error(error: RenderError) -> ApiError {
    match error {
        RenderError::Invalid(reason) => ApiError::bad_request(reason),
        RenderError::Timeout { .. } => ApiError::new(
            StatusCode::GATEWAY_TIMEOUT,
            "SolidCraft 超时，请缩小查询范围",
        ),
        RenderError::Command { .. } => {
            ApiError::bad_request("SolidCraft 未能处理请求，请核对实例路径、实体和几何参数")
        }
        _ => ApiError::new(
            StatusCode::BAD_GATEWAY,
            "SolidCraft 未能返回可靠的几何结果，请检查模型与引擎",
        ),
    }
}

/// 请求 Future 在等待阻塞线程期间被取消（如 MCP 客户端超时断连）时通知引擎中止并释放会话锁。
struct AbortOnDrop(Option<Arc<AtomicBool>>);

impl AbortOnDrop {
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if let Some(flag) = self.0.take() {
            flag.store(true, Ordering::Release);
        }
    }
}

struct CallSignals {
    handed_off: Arc<AtomicBool>,
    aborted: Arc<AtomicBool>,
}

/// 本次调用应否中断。移交后台后只看对话是否仍开着，此前还核对调用方席位。
fn watch_call(
    app: &AppState,
    ctx: &Ctx,
    seat: ToolCaller,
    signals: CallSignals,
) -> Arc<impl Fn() -> bool + Send + Sync + 'static> {
    let (state, scope) = (app.clone(), ctx.clone());
    Arc::new(move || {
        signals.aborted.load(Ordering::Acquire)
            || !state.store.lock().is_ok_and(|store| {
                if signals.handed_off.load(Ordering::Acquire) {
                    scope.still_open(&store).is_ok()
                        && store
                            .conversation(&scope.cid)
                            .is_ok_and(|c| c.project_id == scope.project_id)
                } else {
                    seat.is_current(&state, &store, &scope)
                }
            })
    })
}

// 只缩减发给 Agent 的副本，登记冲突必须按缓存中的完整成员判定。
fn limit_group_details(result: &mut Value) {
    if let Some(page) = result.as_object_mut() {
        page.remove("hostGroups");
    }
    for group in result["items"].as_array_mut().into_iter().flatten() {
        for key in ["points", "pointOccurrences"] {
            if let Some(values) = group[key].as_array_mut() {
                values.truncate(256);
            }
        }
        if group.to_string().len() <= 40_000 {
            continue;
        }
        for key in ["members", "points", "pointOccurrences"] {
            if let Some(values) = group[key].as_array_mut() {
                values.truncate(16);
            }
        }
        let members = group["members"].clone();
        for material in group["materials"].as_array_mut().into_iter().flatten() {
            if let Some(paths) = material["occurrences"].as_array_mut() {
                paths.retain(|p| members.as_array().is_some_and(|kept| kept.contains(p)));
            }
        }
        group["truncated"] = json!(true);
        if group.to_string().len() > 40_000 {
            *group = json!({"kind":"omittedGroup","groupId":group["groupId"],"memberCount":group["memberCount"],"operationStatus":group["operationStatus"],"detailOmitted":"groupTooLarge"});
        }
    }
}

fn attach_allocation(app: &AppState, ctx: &Ctx, result: &mut Value) -> ApiResult<()> {
    if result["kind"] == "assemblyGroups" {
        let store = app
            .store
            .lock()
            .map_err(|_| ApiError::internal("项目存储不可用"))?;
        assembly_materials::group_route::attach(&store, ctx, result)?;
        drop(store);
        limit_group_details(result);
    } else if let Some(row) = result["bomRow"].as_u64() {
        let store = app
            .store
            .lock()
            .map_err(|_| ApiError::internal("项目存储不可用"))?;
        result["allocation"] =
            assembly_materials::allocation(&store, ctx, row as u32, &result["items"])?;
    }
    Ok(())
}

fn explore(
    app: AppState,
    scope: Ctx,
    seat: ToolCaller,
    request: Request,
    exe: PathBuf,
    ready: oneshot::Sender<()>,
    signals: CallSignals,
) -> ApiResult<Output> {
    let CallSignals {
        handed_off,
        aborted,
    } = signals;
    let mut request = request;
    let envelope = if let Request::Access(q) = &mut request {
        q.tool
            .take()
            .map(|r| tool_envelope::load(&app, &scope, r))
            .transpose()?
    } else {
        None
    };
    let mut slot = app.render_session.session.try_lock().map_err(|_| {
        ApiError::new(
            StatusCode::CONFLICT,
            "SolidCraft 正忙，先处理其他资料，等当前查询或出图结束后再试",
        )
    })?;
    let pid = scope.project()?;
    let completeness = matches!(
        &request,
        Request::Inspect(cad_inspect::Query::Completeness(_))
    );
    let target = request.inspection_key();
    let (row, assembly, graph_offset) = match &request {
        Request::Inspect(cad_inspect::Query::Completeness(a)) => {
            (a.bom_row, a.assembly, a.graph.then_some(a.offset))
        }
        _ => (None, false, None),
    };
    // 命中时先结束移交计时，再校验当前原件。独立 STEP 的 source 自身就会通读文件。
    if let Some((path, offset)) = &target
        && let Some(session) = slot.as_mut().filter(|s| !s.renderer.is_broken())
        && let cache = if graph_offset.is_some() {
            &mut session.assembly_graph
        } else if completeness {
            &mut session.completeness
        } else {
            &mut session.fit
        }
        && let Some(page) = cache.take_if(|p| {
            p.project == pid
                && if graph_offset.is_some() {
                    path == graph_key(p.meta["parts"].is_array())
                } else {
                    (if completeness {
                        p.meta["bomRow"] == json!(row)
                            && (p.meta["kind"] == "assemblyGroups") == assembly
                    } else {
                        p.meta["occurrence"] == *path
                    }) && p.meta["offset"] == *offset
                }
        })
    {
        let _ = ready.send(());
        let (source, _) = source(&app, &scope)?;
        if !source.matches(&session.sha256) {
            return Err(ApiError::bad_request(
                "精查后 STEP 已变更，请重新查询安装组",
            ));
        }
        let current = source.sha256;
        verify_fit(&app, pid, &current, (path, *offset), &page.evidence)?;
        let mut result = page.meta.clone();
        *cache = Some(page);
        result["stepSha256"] = json!(current);
        drop(slot);
        if let Some(offset) = graph_offset {
            return graph::page(&app, &scope, result, offset);
        }
        if completeness {
            attach_allocation(&app, &scope, &mut result)?;
        }
        return Ok(Output::json(result));
    }
    let (original, work) = source(&app, &scope)?;
    let (step, sha) = (original.path, original.sha256);
    // 已打开时直接进入校验和查询。大文件的摘要计算不能导致每次重试都只得到预热通知。
    let cold = !slot
        .as_ref()
        .is_some_and(|s| s.sha256 == sha && !s.renderer.is_broken());
    let requested = match &request {
        Request::Review(r) => Some((&r.inspection_id, false)),
        Request::Group(r, _) => Some((&r.inspection_id, true)),
        Request::Access(r) => Some((&r.inspection_id, true)),
        _ => None,
    };
    let review = if let Some((id, group)) = requested {
        let page = slot
            .as_ref()
            .filter(|_| !cold)
            .and_then(|s| s.completeness.as_ref())
            .filter(|p| {
                p.project == pid
                    && p.meta["inspectionId"] == *id
                    && (p.meta["kind"] == "assemblyGroups") == group
            })
            .ok_or_else(|| {
                ApiError::bad_request(if group {
                    "装配组已切换，请重新调用 cad_assembly_groups"
                } else {
                    "装配核对页不可用，请重新调用 cad_completeness"
                })
            })?;
        let offset = page.meta["offset"]
            .as_u64()
            .ok_or_else(|| ApiError::internal("缺少检查页码"))? as usize;
        let key = inventory_key(page.meta["bomRow"].as_u64().map(|r| r as u32), group);
        verify_fit(&app, pid, &sha, (&key, offset), &page.evidence)?;
        Some((key, offset, page.evidence.clone()))
    } else {
        None
    };
    // 精查的就绪信号延迟到结果缓存后，冷开和求交合用一次后台通知。
    let fit = target.is_some();
    let bom_report = if let Request::BomViews(args, _) = &request {
        let report = app
            .store
            .lock()
            .map_err(|_| ApiError::internal("项目存储不可用"))?
            .bom_review_report(pid)?;
        if let Some(mut listed) =
            cad_preview::bom_views::listing(args, &report).map_err(engine_error)?
        {
            listed["stepSha256"] = json!(sha);
            return Ok(Output::json(listed));
        }
        Some(report)
    } else {
        None
    };
    let ready = if cold || fit || bom_report.is_some() {
        Some(ready)
    } else {
        let _ = ready.send(());
        None
    };
    let cancelled = || {
        if app
            .renders
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .any(|entry| {
                entry.job.project_id != pid
                    && matches!(entry.job.state, renders::RenderJobState::Running { .. })
            })
        {
            return Some(RenderFailureCode::Superseded);
        }
        let active = app.store.lock().is_ok_and(|store| {
            // 延迟打开移交给对话，派出的子 Agent 自己交差不会取消主轮次的预热。
            if handed_off.load(Ordering::Acquire) {
                scope.still_open(&store).is_ok()
                    && store
                        .conversation(&scope.cid)
                        .is_ok_and(|c| c.project_id == scope.project_id)
            } else {
                !aborted.load(Ordering::Acquire)
                    && !ready.as_ref().is_some_and(oneshot::Sender::is_closed)
                    && seat.is_current(&app, &store, &scope)
            }
        });
        (!active).then_some(RenderFailureCode::TurnStopped)
    };
    let open = renders::acquire(&mut slot, &exe, &step, &sha, &work, &|_| {}, &cancelled).map_err(
        |e| match e {
            renders::OpenError::Engine(error) => engine_error(error),
            renders::OpenError::Refused(RenderFailureCode::Superseded) => {
                ApiError::bad_request("正在为其他项目出图，请稍后再试")
            }
            renders::OpenError::Refused(RenderFailureCode::TurnStopped) => {
                ApiError::bad_request("本次 CAD 查询已停止")
            }
            renders::OpenError::Refused(_) => {
                ApiError::bad_request("归档 STEP 不可读或摘要不符，请恢复原件")
            }
        },
    )?;
    if let (Request::BomViews(_, prepared), Some(report)) = (&mut request, bom_report) {
        *prepared = Some(
            cad_preview::bom_views::prepare(&mut open.renderer, report).map_err(engine_error)?,
        );
    }
    let warming = !fit && ready.is_some_and(|sender| sender.send(()).is_err());
    let mut evidence = None;
    let result = if warming {
        None
    } else {
        let mut proposals = Vec::new();
        let record = match &request {
            Request::Tree(args) if args.unmatched_only() => {
                let store = app
                    .store
                    .lock()
                    .map_err(|_| ApiError::internal("项目存储不可用"))?;
                Some(require_ingest(&store, pid)?)
            }
            Request::Inspect(query) if query.fasteners() => fastener_record(&app, pid, &sha)?,
            Request::Cluster(_) => {
                let store = app
                    .store
                    .lock()
                    .map_err(|_| ApiError::internal("项目存储不可用"))?;
                let rec = ingest(&store, pid)?;
                proposals = store.material_proposals(pid).map_err(ApiError::from)?;
                rec
            }
            _ => None,
        };
        if let Some((path, offset)) = &target {
            evidence = Some(fit_key(pid, (path, *offset), record.as_ref())?);
        }
        let claims = if request.needs_claims() {
            let store = app
                .store
                .lock()
                .map_err(|_| ApiError::internal("项目存储不可用"))?;
            cad_preview::Claims::load(&store, pid)?
        } else {
            cad_preview::Claims::default()
        };
        let (state, ctx, caller) = (app.clone(), scope.clone(), seat.clone());
        let outcome = open.renderer.with_cancellation(
            move || {
                aborted.load(Ordering::Acquire)
                    || !state.store.lock().is_ok_and(|s| {
                        if fit && handed_off.load(Ordering::Acquire) {
                            ctx.still_open(&s).is_ok()
                                && s.conversation(&ctx.cid)
                                    .is_ok_and(|c| c.project_id == ctx.project_id)
                        } else {
                            caller.is_current(&state, &s, &ctx)
                        }
                    })
            },
            |renderer| {
                request.run(
                    renderer,
                    record.as_ref(),
                    open.step.as_path(),
                    &proposals,
                    cad_preview::Origin {
                        project: pid,
                        sha256: &sha,
                        claims: &claims,
                    },
                    (
                        open.completeness.as_ref().map(|p| &p.meta),
                        envelope.as_ref(),
                    ),
                )
            },
        );
        if open.renderer.is_broken() {
            *slot = None;
        }
        Some(outcome.map_err(engine_error)?)
    };
    let mut fit_slot = fit.then_some(slot);
    let (current, _) = source(&app, &scope)?;
    if !current.matches(&sha) {
        return Err(ApiError::bad_request(
            "查询期间 STEP 已变更，请重新核对原件",
        ));
    }
    let Some(Inspection {
        meta: mut result,
        preview: png,
        artifacts,
    }) = result
    else {
        return Ok(Output::json(Value::Null));
    };
    if let (Some((path, offset)), Some(evidence)) = (target, evidence) {
        verify_fit(&app, pid, &sha, (&path, offset), &evidence)?;
        let fingerprint = serde_json::to_vec(&(&sha, &evidence, &result))
            .map_err(|_| ApiError::internal("无法标识精查结果"))?;
        result[if completeness {
            "inspectionId"
        } else {
            "fitId"
        }] = json!(sop_store::sha256_hex(&fingerprint));
        if let Some(session) = fit_slot.as_deref_mut().and_then(Option::as_mut) {
            let cache = if graph_offset.is_some() {
                &mut session.assembly_graph
            } else if completeness {
                &mut session.completeness
            } else {
                &mut session.fit
            };
            *cache = Some(renders::FitPage {
                project: pid.to_owned(),
                evidence,
                meta: result.clone(),
            });
        }
    }
    drop(fit_slot);
    if let Some(offset) = graph_offset {
        result["stepSha256"] = json!(sha);
        return graph::page(&app, &scope, result, offset);
    }
    if completeness {
        attach_allocation(&app, &scope, &mut result)?;
    }
    if let Some((key, offset, expected)) = review {
        verify_fit(&app, pid, &sha, (&key, offset), &expected)?;
    }
    if let Some(tool) = &envelope {
        tool_envelope::verify(&app, &scope, tool)?;
    }
    result["stepSha256"] = json!(sha);
    let mut images = Vec::new();
    if png.is_some() || !artifacts.is_empty() {
        let allowed = app
            .store
            .lock()
            .is_ok_and(|s| seat.is_allowed(&app, &s, &scope));
        if !allowed {
            result["manualImageReviewRequired"] = json!(true);
            result["note"] = json!(IMAGE_REQUIRES_VISION);
        } else {
            let mut remaining = MAX_IMAGE_BYTES;
            for bytes in png.iter().chain(artifacts.iter().map(|(_, bytes)| bytes)) {
                if bytes.len() as u64 > remaining {
                    if artifacts.is_empty() {
                        return Err(ApiError::bad_request("预览图超过 5 MB，请减小 size"));
                    }
                    result["manualImageReviewRequired"] = json!(true);
                    result["imagesReturned"] = json!(images.len());
                    result["note"] = json!(
                        "模型只收到前 imagesReturned 张图。其余用 view_image 传 artifactSha256 逐张回看，或请工程师在画布核对"
                    );
                    break;
                }
                remaining -= bytes.len() as u64;
                images.push(("image/png", STANDARD.encode(bytes)));
            }
        }
    }
    Ok(Output {
        images,
        artifacts,
        ..Output::json(result)
    })
}

pub(super) async fn execute(
    state: &AppState,
    ctx: &Ctx,
    name: &'static str,
    args: Value,
    caller: &ToolCaller,
) -> ApiResult<Output> {
    if name == "cad_route_draft" {
        let (app, scope) = (state.clone(), ctx.clone());
        return tokio::task::spawn_blocking(move || route_draft::execute(&app, &scope, args))
            .await
            .map_err(|_| ApiError::internal("工序草稿生成中断"))?;
    }
    if name == "cad_deformable" {
        let (app, scope) = (state.clone(), ctx.clone());
        return tokio::task::spawn_blocking(move || deformable::execute(&app, &scope, args))
            .await
            .map_err(|_| ApiError::internal("可变形件确认中断"))?;
    }
    if matches!(
        name,
        "cad_gallery"
            | "cad_assembly_views"
            | "cad_review_site"
            | "cad_group_views"
            | "cad_tightening_route"
    ) {
        ctx.may_write()?;
    }
    enum Job {
        Explore(Request),
        Motion(motion::Query),
        Sequence(sequence::Query),
    }
    let request = if name == "cad_insertion_path" {
        Job::Motion(parse(args)?)
    } else if name == "cad_assembly_sequence" {
        Job::Sequence(parse(args)?)
    } else {
        Job::Explore(Request::parse(name, args).map_err(engine_error)?)
    };
    let fit = matches!(&request,Job::Explore(r) if r.inspection_key().is_some());
    let exe = state
        .solidcraft
        .clone()
        .ok_or_else(|| ApiError::bad_request("本机未配置 SolidCraft"))?;
    let (ready, mut opened) = oneshot::channel();
    let handed_off = Arc::new(AtomicBool::new(false));
    let aborted = Arc::new(AtomicBool::new(false));
    let mut guard = AbortOnDrop(Some(Arc::clone(&aborted)));
    let signals = CallSignals {
        handed_off: Arc::clone(&handed_off),
        aborted: Arc::clone(&aborted),
    };
    let (app, scope, seat) = (state.clone(), ctx.clone(), caller.clone());
    let task = tokio::task::spawn_blocking(move || match request {
        Job::Explore(r) => explore(app, scope, seat, r, exe, ready, signals),
        Job::Motion(q) => motion::execute(app, scope, seat, q, ready, signals),
        Job::Sequence(q) => sequence::execute(app, scope, seat, q, ready, signals),
    });
    if let Some(chat) = &state.chat
        && tokio::time::timeout(Duration::from_secs(15), &mut opened)
            .await
            .is_err()
    {
        let watch = chat.job_watch(state, &ctx.cid, &ctx.turn_id)?;
        handed_off.store(true, Ordering::Release);
        guard.disarm();
        drop(opened);
        tokio::spawn(async move {
            let notice = match task.await {
                Ok(Ok(_)) if name == "cad_assembly_sequence" => {
                    "整机装配顺序已求解，用相同参数重新调用 cad_assembly_sequence 取回。".into()
                }
                Ok(Err(err))
                    if name == "cad_assembly_sequence" && err.status == StatusCode::BAD_REQUEST =>
                {
                    format!("整机装配顺序未求解：{}", err.message)
                }
                _ if name == "cad_assembly_sequence" => {
                    "整机装配顺序未求解，请核对受控原件和装配图后重试。".into()
                }
                Ok(Ok(_)) if name == "cad_insertion_path" => {
                    "轴向试移已完成，用相同参数重新调用 cad_insertion_path 取回。".into()
                }
                Ok(Err(err))
                    if name == "cad_insertion_path"
                        && matches!(
                            err.status,
                            StatusCode::BAD_REQUEST
                                | StatusCode::BAD_GATEWAY
                                | StatusCode::GATEWAY_TIMEOUT
                        ) =>
                {
                    format!("试移未完成：{}", err.message)
                }
                _ if name == "cad_insertion_path" => {
                    "试移未完成，请重新核对关系号、孔位和原件。".into()
                }
                Ok(Ok(_)) if name == "cad_assembly_graph" => {
                    "全机装配依赖已核对，用相同参数重新调用 cad_assembly_graph 取回。".into()
                }
                _ if name == "cad_assembly_graph" => {
                    "全机装配依赖检查未完成，请核对受控原件和模型。".into()
                }
                Ok(Ok(_)) if name == "cad_assembly_groups" => {
                    "装配分组完成，用相同参数重新调用 cad_assembly_groups 获取结果。".into()
                }
                _ if name == "cad_assembly_groups" => "装配分组未完成，请检查受控原件。".into(),
                Ok(Ok(_)) if name == "cad_completeness" => {
                    "装配完整性核对已完成，用相同参数重新调用 cad_completeness 获取结果。".into()
                }
                _ if name == "cad_completeness" => {
                    "装配完整性核对未完成，请检查原件，不能据此判断漏装。".into()
                }
                Ok(Ok(_)) if fit => {
                    "孔型与实体对精查已完成，用相同参数重新调用 cad_relations 获取结果。".into()
                }
                _ if fit => {
                    "孔型与实体对精查未完成，请核对原件和检查范围，不要据此判断无干涉。".into()
                }
                Ok(Ok(_)) => format!("SolidCraft 模型已就绪，按需重新调用 {name} 获取结果。"),
                _ => "SolidCraft 模型打开失败，请检查受控 STEP 和引擎。".into(),
            };
            watch.finish(notice);
        });
        let note = if name == "cad_assembly_sequence" {
            "正在逐件检查退出整机的阻挡并求解装配顺序，大装配可能超过二十分钟。收到通知后用相同参数取回，不要轮询。"
        } else if name == "cad_insertion_path" {
            "正在核对双向平移中的实体重叠，收到通知后用相同参数取回，不要轮询。"
        } else if name == "cad_assembly_graph" {
            "正在逐组检查紧固位置与装配依赖，收到通知后用相同参数取回，不要轮询。"
        } else if name == "cad_assembly_groups" {
            "正在核对装配组，收到就绪通知后用相同参数取回，不要轮询。"
        } else if name == "cad_completeness" {
            "正在核对全机紧固件和安装位置，尚无结果。收到就绪通知后用相同参数取回，不要轮询。"
        } else if fit {
            "正在复核孔型与实体对，尚无结果。主 Agent 结束本段回复即可，收到就绪通知后用相同参数取回；不要轮询。"
        } else {
            "正在打开模型，尚无几何结果。主 Agent 结束本段回复即可，本轮不会因此结束，模型就绪时会收到通知；不要轮询。"
        };
        return Ok(Output::json(json!({"status":"preparing", "note":note})));
    }
    let result = task.await.map_err(|_| ApiError::internal("CAD 查询中断"))?;
    guard.disarm();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_takes_a_full_ray_or_an_instance_alone() {
        assert!(matches!(
            Pick::parse(json!({"origin":[0,0,9],"direction":[0,0,-1]})),
            Ok(Pick::Nearest { .. })
        ));
        assert!(matches!(
            Pick::parse(json!({"origin":[0,0,9],"direction":[0,0,-1],"occurrence":"2/5"})),
            Ok(Pick::Through { ref occurrence, .. }) if occurrence == "2/5"
        ));
        assert!(matches!(
            Pick::parse(json!({"occurrence":" 2/5 "})),
            Ok(Pick::Aimed(ref occurrence)) if occurrence == "2/5"
        ));
        for args in [
            json!({}),
            json!({"origin":[0,0,9],"occurrence":"2/5"}),
            json!({"origin":[0,0,9],"direction":[0,0,0]}),
        ] {
            assert!(
                matches!(Pick::parse(args.clone()), Err(RenderError::Invalid(_))),
                "{args}"
            );
        }
    }
}
