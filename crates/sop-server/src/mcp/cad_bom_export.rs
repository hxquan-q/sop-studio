//! 按图单在后台出一批装配图。核对和画法与 `sop bom export` 相同；图归档到对话，不挂工序。

use sop_model::{BomExportPlan, JobState};
use sop_render::RenderError;

use super::*;
use crate::bom_export::{Batch, bom_plan_error};
use crate::renders::{Figures, JobHandle, RenderFailureCode, RenderJob};
use cad_preview::bom_views::MAX_ROWS;

const TITLE: &str = "按图单出装配图";
/// 一张图最多列这么多件没看清的零件。
const MAX_UNCLEAR: usize = 20;

pub(super) fn schema() -> Value {
    let xyz = |description: &str| json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": description});
    let digest = json!({"type":"string", "pattern":"^[a-f0-9]{64}$"});
    let view = object(
        json!({
            "selectionSha256": digest,
            "kind": {
                "type": "string",
                "enum": ["location", "part", "assembly", "pair", "prefab", "exploded", "foolproof", "viewer"],
                "description": "location 整机定位，自动取景，只接受 title、focus 和 context；part 单件，只选一件且不带 context；assembly 把要装的件放 focus、底座放 context；pair 装配关系，至少两件，或一件加 context；prefab 预制组件；exploded 爆炸分解，focus 整体移开、context 不动，context 和 explode 必填；foolproof 防错细节，viewer 仅用于原样转交带 source 的查看器图单",
            },
            "title": text("图名，写这张图让操作员看清什么，120 字以内单行；只有 location 带颜色图例，其他图在这里写明各零件的颜色"),
            "focus": {
                "type": "array", "minItems": 1, "maxItems": MAX_ROWS,
                "items": object(json!({
                    "row": {"type": "integer", "minimum": 1, "description": "生产 BOM 行号，每行只写一项"},
                    "occurrences": {
                        "type": "array", "minItems": 1, "items": {"type": "string"},
                        "description": "本图要画的实例完整路径，取自该行认定的实例；省略时画整行全部实例",
                    },
                }), &["row"]),
            },
            "context": ids("作白模参照的实例完整路径，不能与 focus 重复或互相包含；本次要装但 BOM 没对上的件不能改放这里。location 最多 8 个，省略时用整机最大的零件；其他图与 focus 合计最多 128 个"),
            "style": {"type": "string", "enum": ["whiteModel", "accentModel"], "description": "局部图外观。whiteModel 为工程白模，省略时用 accentModel 强调色。location 不接受 style"},
            "direction": {"type": "string", "enum": ["isometric", "front", "top", "right"], "description": "固定机位，不能和 section 或 viewDirection 同用"},
            "side": {"type": "string", "enum": ["front", "back"], "description": "back 取 direction 的反方向"},
            "viewDirection": xyz("世界坐标中从相机指向目标的方向。与 section 同用时保留视线，不能与 direction 或 side=back 同用"),
            "framing": object(json!({
                "target": xyz("画面中心，世界坐标，毫米。须给 direction 或 viewDirection，手动取景的剖视图须给 viewDirection"),
                "distance": {"type": "number", "exclusiveMinimum": 0, "description": "相机到中心的距离，毫米；视口高度为它的 0.8 倍"},
            }), &["target", "distance"]),
            "section": object(json!({
                "origin": xyz("剖切面上的一点，世界坐标，毫米"),
                "normal": xyz("剖切面法向，指向要剖掉的一侧"),
            }), &["origin", "normal"]),
            "explode": object(json!({
                "direction": xyz("焦点件移开的方向，世界坐标，取装入方向的反方向；省略时从 context 中心指向 focus 中心"),
                "distance": {"type": "number", "exclusiveMinimum": 0, "description": "移开的距离，毫米；省略时取焦点件最大的包围盒对角线长"},
            }), &[]),
            "size": object(json!({
                "width": {"type": "integer", "minimum": 320, "maximum": 1600},
                "height": {"type": "integer", "minimum": 320, "maximum": 1600},
            }), &["width", "height"]),
        }),
        &["kind", "title", "focus"],
    );
    let mut source = object(
        json!({
            "stepSha256": digest, "bomSha256": digest, "selectionSha256": digest,
            "transformSha256": digest,
        }),
        &["stepSha256", "bomSha256", "selectionSha256"],
    );
    source["description"] = json!(
        "查看器图单按原顺序整体转交 source 和全部 viewer 视图。多张时每张保留 selectionSha256。手写图单不填这两项。"
    );
    object(
        json!({"source": source, "views": {
            "type": "array", "minItems": 1, "maxItems": 16, "items": view,
            "description": "按出图顺序列出；定位图放在对应局部图前面，后面的图沿用它给各行的颜色",
        }}),
        &["views"],
    )
}

/// 核对整份图单，通过后交给后台出图。
pub(super) async fn execute(state: &AppState, ctx: &Ctx, args: Value) -> ApiResult<Output> {
    let plan: BomExportPlan = serde::Deserialize::deserialize(&args)
        .map_err(|e| ApiError::bad_request(format!("图单不对：{}", bom_plan_error(&args, &e))))?;
    let exe = state
        .solidcraft
        .clone()
        .ok_or_else(|| ApiError::bad_request("本机没有配置 SolidCraft，无法出图"))?;
    let project = ctx.project()?.to_owned();
    let (id, scope) = (project.clone(), ctx.clone());
    let (batch, work_dir) = with_store(state, move |store| {
        scope.still_open(store)?;
        let batch =
            Batch::load(store, &id, plan).map_err(|e| match e.downcast::<StoreError>() {
                Ok(error) => *error,
                Err(error) => StoreError::Invalid(error.to_string()),
            })?;
        Ok((batch, renders::work_dir(store)))
    })
    .await?;
    let total = batch.views.len() as u32;
    let watch = (state.chat.as_ref())
        .map(|chat| chat.job_watch(state, &ctx.cid, &ctx.turn_id))
        .transpose()?;
    let turn = Some(ctx.turn_id.clone());
    let (handle, job) = JobHandle::register(&state.renders, &project, None, Vec::new(), turn)?;
    if let Some(watch) = &watch {
        watch.progress(&job.id, TITLE, 0, total, JobState::Running);
    }
    let work = Work {
        app: state.clone(),
        ctx: ctx.clone(),
        project,
        exe,
        work_dir,
        job: handle.clone(),
    };
    tokio::task::spawn_blocking(move || {
        let id = &handle.id;
        let outcome = work.run(batch, &|done| {
            if let Some(watch) = &watch {
                watch.progress(id, TITLE, done, total, JobState::Running);
            }
        });
        if let Err(stopped) = &outcome
            && !stopped.listed
        {
            handle.finish_figures(Figures::default(), Some(stopped.code));
        }
        let Some(watch) = watch else { return };
        let (_, progress) = renders::final_progress(outcome.as_ref().err().map(|e| e.code), total);
        let (done, note) = match outcome {
            Ok(Drawn { views, risky }) => (
                views,
                format!(
                    "- 图单 {id} 出了 {views}/{total} 张，其中 {risky} 张有风险或警告。用 render_status 取回并逐张核图。"
                ),
            ),
            Err(Stopped { code, listed }) => (
                0,
                format!(
                    "- 图单 {id} {}：{}。{}",
                    code.caption(),
                    code.reason(),
                    if listed {
                        "用 render_status 查看每张的原因。"
                    } else {
                        ""
                    }
                ),
            ),
        };
        watch.progress(id, TITLE, done, total, progress);
        watch.finish(note);
    });
    Ok(Output {
        render_job_id: Some(job.id.clone()),
        ..Output::json(json!({
            "jobId": job.id,
            "state": job.state,
            "total": total,
            "note": "图单已核对，正在后台逐张出图，首次打开整机模型可能很慢。收到完成通知后用 render_status 取回，不要轮询",
        }))
    })
}

struct Drawn {
    views: u32,
    risky: usize,
}

/// 一张都没归档。`listed` 为真时每张都有各自的原因可查。
struct Stopped {
    code: RenderFailureCode,
    listed: bool,
}

impl From<RenderFailureCode> for Stopped {
    fn from(code: RenderFailureCode) -> Self {
        Self {
            code,
            listed: false,
        }
    }
}

struct Work {
    app: AppState,
    ctx: Ctx,
    project: String,
    exe: PathBuf,
    work_dir: PathBuf,
    job: JobHandle,
}

impl Work {
    /// 查看器图单必须成批归档。普通图单仍允许个别视图失败。
    fn run(self, mut batch: Batch, drawn: &dyn Fn(u32)) -> Result<Drawn, Stopped> {
        let mut figures = Figures::default();
        let mut images = Vec::new();
        let mut engine = None;
        {
            let mut slot = (self.app.render_session.session)
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            self.check()?;
            let open = renders::acquire(
                &mut slot,
                &self.exe,
                &batch.step,
                &batch.sha256,
                &self.work_dir,
                &|stage| self.job.stage(stage),
                &|| self.job.cancelled(),
            )
            .map_err(RenderFailureCode::from)?;
            if let Err(error) = batch.verify_renderer(&mut open.renderer) {
                let (code, reason) = failure(Box::new(error));
                for (index, view) in (1..).zip(&batch.views) {
                    figures
                        .failed
                        .push(json!({"index":index,"title":view.title,"reason":reason}));
                }
                return self.refuse(figures, code);
            }
            for (index, view) in (1..).zip(std::mem::take(&mut batch.views)) {
                self.check()?;
                let title = view.title.clone();
                let result = if open.renderer.is_broken() {
                    Err(RenderFailureCode::EngineUnavailable.reason().to_owned())
                } else {
                    self.job.stage(&format!("第 {index} 张图：{title}"));
                    view.draw(&mut open.renderer, batch.origin(&self.project))
                        .map_err(|error| {
                            let (code, reason) = failure(error);
                            engine = engine.or(code);
                            reason
                        })
                };
                match result {
                    Ok((meta, artifact, png)) => {
                        figures.views.push(brief(index, &meta));
                        images.push((artifact, png));
                    }
                    Err(reason) => figures
                        .failed
                        .push(json!({"index": index, "title": title, "reason": reason})),
                }
                drawn(index);
            }
        }
        if images.is_empty() || (batch.is_viewer_plan() && !figures.failed.is_empty()) {
            return self.refuse(figures, engine);
        }
        let mut store = (self.app.store)
            .lock()
            .map_err(|_| RenderFailureCode::StorageUnavailable)?;
        // 取消和归档共用存储锁，不会取消成功后又冒出图来。
        self.check()?;
        (self.ctx.still_open(&store)).map_err(|_| RenderFailureCode::TurnStopped)?;
        batch.verify(&store, &self.project)?;
        store
            .atomic(|store| {
                for (artifact, png) in images {
                    store.stage_artifact(&artifact, &png)?;
                    store.append_event(
                        &self.ctx.cid,
                        Some(&self.ctx.turn_id),
                        &self.ctx.actor,
                        EventBody::Artifact { artifact },
                    )?;
                }
                Ok(())
            })
            .map_err(|_| RenderFailureCode::StorageUnavailable)?;
        let outcome = Drawn {
            views: figures.views.len() as u32,
            risky: (figures.views.iter())
                .filter(|view| {
                    ["risks", "warnings"]
                        .iter()
                        .any(|key| view[key].as_array().is_some_and(|all| !all.is_empty()))
                })
                .count(),
        };
        self.job.finish_figures(figures, None);
        Ok(outcome)
    }

    fn refuse(
        &self,
        mut figures: Figures,
        code: Option<RenderFailureCode>,
    ) -> Result<Drawn, Stopped> {
        self.check()?;
        figures.views.clear();
        let code = code.unwrap_or(RenderFailureCode::EngineRejected);
        self.job.finish_figures(figures, Some(code));
        Err(Stopped { code, listed: true })
    }

    fn check(&self) -> Result<(), RenderFailureCode> {
        self.job.cancelled().map_or(Ok(()), Err)
    }
}

/// 引擎的 stderr 和临时路径不进入对话，只有出图要求本身的问题照实说明。引擎出错时另给类别。
fn failure(error: Box<dyn std::error::Error>) -> (Option<RenderFailureCode>, String) {
    match error.downcast::<RenderError>() {
        Ok(error) => match *error {
            RenderError::Invalid(reason) => (None, reason),
            error => {
                let code = RenderFailureCode::from(error);
                (Some(code), code.reason().to_owned())
            }
        },
        Err(error) => (None, error.to_string()),
    }
}

/// 交给 Agent 核图用的一项：看清的件只计数，没看清的才列出路径。
fn brief(index: u32, meta: &Value) -> Value {
    let mut view = json!({"index": index});
    for key in [
        "kind",
        "title",
        "sha256",
        "image",
        "composition",
        "risks",
        "warnings",
        "explode",
        "section",
        "style",
        "retake",
        "reuse",
    ] {
        if !meta[key].is_null() {
            view[key] = meta[key].clone();
        }
    }
    let items = |key: &str| meta[key].as_array().into_iter().flatten();
    view["rows"] = items("focus")
        .map(|row| {
            json!({
                "row": row["row"], "name": row["name"], "state": row["state"],
                "count": row["occurrences"].as_array().map_or(0, Vec::len),
            })
        })
        .collect();
    // 定位图逐件数过像素。局部图看有没有命中表面、被谁挡住；焦点是子装配时命中的是下级零件。
    let hit_inside = |root: &str| {
        items("anchors").any(|anchor| {
            !anchor["pixel"].is_null()
                && anchor["occurrence"]
                    .as_str()
                    .is_some_and(|path| cad_preview::within(path, root))
        })
    };
    let mut unclear: Vec<Value> = items("instances")
        .filter(|part| match part["visible"].as_bool() {
            Some(visible) => !visible,
            None => {
                part.get("blockedBy").is_some()
                    || !part["occurrence"].as_str().is_some_and(hit_inside)
            }
        })
        .map(|part| json!({"occurrence": part["occurrence"], "blockedBy": part["blockedBy"]}))
        .collect();
    let seen = &meta["composition"];
    if unclear.is_empty()
        && seen["visibleFocus"] == seen["focusCount"]
        && let Some(risks) = view["risks"].as_array_mut()
    {
        risks.retain(|risk| risk != "unconfirmed");
    }
    if !unclear.is_empty() {
        view["unclearCount"] = json!(unclear.len());
        unclear.truncate(MAX_UNCLEAR);
        view["unclear"] = json!(unclear);
    }
    view
}

/// `render_status` 查图单作业：从 `offset` 起按字节上限返回，图片与 `views` 逐一对应。
pub(super) async fn status(
    state: &AppState,
    ctx: &Ctx,
    caller: &ToolCaller,
    job: RenderJob,
    figures: Arc<Figures>,
    offset: usize,
) -> ApiResult<Output> {
    let (app, ctx, caller) = (state.clone(), ctx.clone(), caller.clone());
    with_store(state, move |store| {
        let seen = caller.is_allowed(&app, store, &ctx);
        let (mut views, mut images) = (Vec::new(), Vec::new());
        let (mut text_bytes, mut image_bytes) = (0, 0);
        for view in figures.views.iter().skip(offset) {
            let png = match view["sha256"].as_str() {
                Some(sha256) if seen => store.artifact_bytes(&job.project_id, sha256)?.1,
                _ => Vec::new(),
            };
            text_bytes += view.to_string().len();
            image_bytes += png.len() as u64;
            if !views.is_empty() && (text_bytes > PAGE_BYTES || image_bytes > MAX_IMAGE_BYTES) {
                break;
            }
            views.push(view);
            if seen {
                images.push(("image/png", STANDARD.encode(png)));
            }
        }
        let next = offset.saturating_add(views.len());
        let mut value = serde_json::to_value(&job)?;
        value["total"] = json!(figures.views.len());
        value["offset"] = json!(offset);
        value["next"] = json!((next < figures.views.len()).then_some(next));
        value["views"] = json!(views);
        value["failed"] = json!(figures.failed);
        if !seen && !views.is_empty() {
            value["manualImageReviewRequired"] = json!(true);
            value["note"] = json!(IMAGE_REQUIRES_VISION);
        }
        Ok(Output {
            images,
            ..Output::json(value)
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_hit_inside_a_subassembly_is_seen() {
        let meta = |hit: &str| {
            json!({
                "risks": ["unconfirmed", "smallFocus"],
                "composition": {"visibleFocus": 1, "focusCount": 1},
                "instances": [{"occurrence": "2/6", "surfaceHit": null}],
                "anchors": [{"occurrence": hit, "point": [0, 0, 0], "pixel": [4, 4]}],
            })
        };
        let inside = brief(1, &meta("2/6/1"));
        assert_eq!(inside["risks"], json!(["smallFocus"]));
        assert!(inside.get("unclear").is_none(), "{inside}");
        let other = brief(1, &meta("2/61"));
        assert_eq!(other["risks"], json!(["unconfirmed", "smallFocus"]));
        assert_eq!(other["unclear"][0]["occurrence"], "2/6");
    }

    #[test]
    fn engine_failures_keep_their_kind_but_not_their_details() {
        let (code, reason) = failure(Box::new(RenderError::Exited {
            stderr: "C:/secret".into(),
        }));
        assert_eq!(code, Some(RenderFailureCode::EngineUnavailable));
        assert!(!reason.contains("secret"));
        assert_eq!(failure("图片空白".into()), (None, "图片空白".into()));
    }
}
