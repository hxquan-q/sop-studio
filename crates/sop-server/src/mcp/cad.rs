//! Agent 在正式出图使用的同一份 STEP 快照上探索。等待引擎时不持有项目存储锁。

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sop_render::{RenderError, Renderer};
use tokio::sync::oneshot;

use super::*;
use crate::renders::RenderFailureCode;

pub(super) fn schema(name: &str) -> Value {
    if name == "cad_properties" {
        return object(
            json!({"occurrence":text("从 cad_tree 或 render_targets 取得的完整实例路径")}),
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

enum Request {
    Tree(cad_tree::TreeArgs),
    Placements(cad_placements::PlacementArgs),
    Properties(String),
    Pick(Pick),
    Geometry(cad_query::Query),
    Inspect(cad_inspect::Query),
    Group(cad_group::GroupArgs),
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
    // 无效参数不能触发耗时的整机冷开，也不能挤掉已打开的其他项目。
    fn parse(name: &str, args: Value) -> Result<Self, RenderError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Instance {
            occurrence: String,
        }
        let invalid = |e: serde_json::Error| RenderError::Invalid(e.to_string());
        match name {
            "cad_tree" => cad_tree::parse(args).map(Self::Tree),
            "cad_placements" => cad_placements::parse(args).map(Self::Placements),
            "cad_properties" => {
                let instance: Instance = serde_json::from_value(args).map_err(invalid)?;
                sop_render::canonical_occurrence_path(&instance.occurrence).map(Self::Properties)
            }
            "cad_pick" => Pick::parse(args).map(Self::Pick),
            "cad_preview" => cad_preview::request(args).map(Box::new).map(Self::Preview),
            "cad_gallery" => cad_preview::subjects(args).map(Self::Gallery),
            "cad_assembly_views" => cad_preview::assembly_subjects(args).map(Self::Gallery),
            "cad_topology" | "cad_measure" => cad_query::parse(name, args).map(Self::Geometry),
            "cad_holes" | "cad_clearance" => cad_inspect::parse(name, args).map(Self::Inspect),
            "cad_group" => cad_group::parse(args).map(Self::Group),
            _ => Err(RenderError::Invalid("未知的几何查询".into())),
        }
    }

    fn run(
        self,
        renderer: &mut Renderer,
        unmatched: Option<&std::collections::HashSet<String>>,
        record: Option<&IngestRecord>,
        proposals: &[sop_model::MaterialProposal],
        pid: &str,
        sha: &str,
    ) -> Result<Inspection, RenderError> {
        let result = match self {
            Self::Tree(tree) => cad_tree::run(renderer, tree, unmatched)?,
            Self::Placements(args) => cad_placements::run(renderer, args)?,
            Self::Pick(pick) => pick.run(renderer)?,
            Self::Properties(path) => {
                let (bounds, props) = renderer.placed_occurrence(&path)?;
                json!({"occurrence":path,"name":props["name"],"coordinateFrame":"world","units":"mm",
                    "bounds":bounds,"placement":props["placement"],"bodyCount":props["body_count"],
                    "centerOfMass":props["total"]["center_of_mass"],"unmeasuredBodies":props["unmeasured_bodies"]})
            }
            Self::Geometry(query) => query.run(renderer)?,
            Self::Inspect(query) => query.run(renderer)?,
            Self::Group(args) => cad_group::run(renderer, args, record, proposals)?,
            Self::Preview(prepared) => {
                let (meta, png) = cad_preview::run(renderer, &prepared)?;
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
                    let (meta, artifact, png) = subject.render(renderer, pid, sha)?;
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

fn source(state: &AppState, ctx: &Ctx) -> ApiResult<(PathBuf, String, PathBuf)> {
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
    let (path, sha) = crate::viewer::inspection_step(state, ctx.project()?)?;
    Ok((path, sha, work))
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
    let mut slot = app.render_session.session.try_lock().map_err(|_| {
        ApiError::new(
            StatusCode::CONFLICT,
            "SolidCraft 正忙，先处理其他资料，等当前查询或出图结束后再试",
        )
    })?;
    let (step, sha, work) = source(&app, &scope)?;
    let pid = scope.project()?;
    // 已打开时直接进入校验和查询。大文件的摘要计算不能导致每次重试都只得到预热通知。
    let cold = !slot
        .as_ref()
        .is_some_and(|s| s.sha256 == sha && !s.renderer.is_broken());
    let ready = if cold {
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
    let warming = ready.is_some_and(|sender| sender.send(()).is_err());
    let result = if warming {
        None
    } else {
        let (unmatched, record, proposals) = if matches!(&request, Request::Tree(args) if args.unmatched_only())
        {
            let store = app
                .store
                .lock()
                .map_err(|_| ApiError::internal("项目存储不可用"))?;
            (
                Some(
                    require_ingest(&store, pid)?
                        .matches
                        .unmatched_occurrences
                        .into_iter()
                        .map(|o| o.occurrence_id)
                        .collect(),
                ),
                None,
                Vec::new(),
            )
        } else if matches!(&request, Request::Group(_)) {
            let store = app
                .store
                .lock()
                .map_err(|_| ApiError::internal("项目存储不可用"))?;
            let rec = ingest(&store, pid)?;
            let props = store.material_proposals(pid).unwrap_or_default();
            (None, rec, props)
        } else {
            (None, None, Vec::new())
        };
        let (state, ctx, caller, stop) = (
            app.clone(),
            scope.clone(),
            seat.clone(),
            Arc::clone(&aborted),
        );
        let outcome = open.renderer.with_cancellation(
            move || {
                stop.load(Ordering::Acquire)
                    || !state
                        .store
                        .lock()
                        .is_ok_and(|s| caller.is_current(&state, &s, &ctx))
            },
            |renderer| {
                request.run(
                    renderer,
                    unmatched.as_ref(),
                    record.as_ref(),
                    &proposals,
                    pid,
                    &sha,
                )
            },
        );
        let broken = open.renderer.is_broken();
        if broken {
            *slot = None;
        }
        Some(outcome.map_err(engine_error)?)
    };
    drop(slot);
    if source(&app, &scope)?.1 != sha
        || sop_ingest::file_sha256(&step).ok().as_deref() != Some(&sha)
    {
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
    if matches!(name, "cad_gallery" | "cad_assembly_views") {
        ctx.may_write()?;
    }
    let request = Request::parse(name, args).map_err(engine_error)?;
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
    let task = tokio::task::spawn_blocking(move || {
        explore(app, scope, seat, request, exe, ready, signals)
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
                Ok(Ok(_)) => format!("SolidCraft 模型已就绪，按需重新调用 {name} 获取结果。"),
                _ => "SolidCraft 模型打开失败，请检查受控 STEP 和引擎。".into(),
            };
            watch.finish(notice);
        });
        return Ok(Output::json(
            json!({"status":"preparing", "note":"正在打开模型，尚无几何结果。主 Agent 结束本段回复即可，本轮不会因此结束，模型就绪时会收到通知；不要轮询。"}),
        ));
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
