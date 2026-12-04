//! 新建项目：收下工艺路线、BOM 和 STEP（或已读出的实例清单），在后台读装配、建项目。
//! 读整机装配可能要十几分钟，请求立即回作业号，界面按作业号查进度。界面上传和 Agent 的
//! `create_project` 共用 [`start`]。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use axum::Json;
use axum::extract::multipart::{Field, MultipartError};
use axum::extract::{Multipart, Path, State};
use axum::http::StatusCode;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sop_ingest::{Alias, ProjectMeta, SolidCraft, import_project};
use sop_model::CompanyLibrary;
use sop_store::{IngestRecord, SourceFile, Store};
use tokio::io::AsyncWriteExt;
use ts_rs::TS;

use crate::error::ApiError;
use crate::routes::{ApiResult, AppState, with_store};

/// 一次新建项目的作业。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportJob {
    pub id: String,
    pub project_id: String,
    pub state: ImportState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum ImportState {
    /// `stage` 是正在做的一步，可直接显示。
    Running {
        stage: String,
    },
    Failed {
        reason: String,
    },
    Done,
}

/// 本次运行中提交过的作业，按作业号查。
pub(crate) type Jobs = Arc<Mutex<HashMap<String, ImportJob>>>;

/// 一份原件：原文件名，以及本机位置（保留原扩展名，读路线时按它分辨格式）。
pub(crate) struct Upload {
    pub(crate) name: String,
    pub(crate) path: PathBuf,
}

enum Geometry {
    Step(Upload, SolidCraft),
    Assembly(Upload),
}

/// 新建一个项目要的全部输入：STEP 和实例清单二选一。
pub(crate) struct NewProject {
    pub(crate) meta: ProjectMeta,
    pub(crate) aliases: Vec<Alias>,
    pub(crate) route: Upload,
    pub(crate) bom: Upload,
    pub(crate) step: Option<Upload>,
    pub(crate) assembly: Option<Upload>,
}

/// `POST /api/projects/new`。表单字段：`meta`（项目信息 JSON）、可选 `aliases`（别名 JSON），
/// 文件 `route`、`bom`，以及 `step` 与 `assembly`（SolidCraft 实例清单 JSON）二选一。
pub(crate) async fn new_project(
    State(state): State<AppState>,
    multipart: Multipart,
) -> ApiResult<(StatusCode, Json<ImportJob>)> {
    let temp =
        tempfile::tempdir().map_err(|e| ApiError::internal(format!("建暂存目录失败：{e}")))?;
    let new = read_form(multipart, temp.path()).await?;
    // 暂存目录留到作业结束。
    let job = start(&state, new, move |_, _| drop(temp)).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}

/// 检查输入后排队新建项目，立即返回作业。作业结束时在后台线程里调 `then`，
/// 给出存储和结果（失败时是原因）；没排上时 `then` 随之丢弃。
pub(crate) async fn start(
    state: &AppState,
    mut new: NewProject,
    then: impl FnOnce(&Mutex<Store>, &Result<(), String>) + Send + 'static,
) -> ApiResult<ImportJob> {
    let geometry = match (new.step.take(), new.assembly.take()) {
        (Some(step), None) => {
            let exe = state.solidcraft.clone().ok_or_else(|| {
                ApiError::bad_request("本机没有配置 SolidCraft，无法读取 STEP；可改传实例清单")
            })?;
            Geometry::Step(step, SolidCraft::new(exe))
        }
        (None, Some(file)) => Geometry::Assembly(file),
        _ => return Err(ApiError::bad_request("STEP 和实例清单须提供其中一个")),
    };

    let project_id = new.meta.id.clone();
    let names = [&new.route, &new.bom, geometry.upload()].map(|u| u.name.clone());
    let id = project_id.clone();
    let cache = with_store(state, move |s| {
        s.check_new_project(&id, &names.each_ref().map(String::as_str))?;
        Ok(s.solidcraft_cache())
    })
    .await?;

    let job = {
        let mut jobs = state.imports.lock().unwrap_or_else(PoisonError::into_inner);
        let job = ImportJob {
            id: format!("import-{}", jobs.len() + 1),
            project_id,
            state: ImportState::Running {
                stage: "准备".into(),
            },
        };
        jobs.insert(job.id.clone(), job.clone());
        job
    };
    let (store, jobs, job_id) = (
        Arc::clone(&state.store),
        Arc::clone(&state.imports),
        job.id.clone(),
    );
    tokio::task::spawn_blocking(move || {
        let set = |next: ImportState| {
            let mut jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(job) = jobs.get_mut(&job_id) {
                job.state = next;
            }
        };
        let outcome = run(new, geometry, &cache, &store, &|stage| {
            set(ImportState::Running {
                stage: stage.into(),
            });
        });
        set(match &outcome {
            Ok(()) => ImportState::Done,
            Err(reason) => ImportState::Failed {
                reason: reason.clone(),
            },
        });
        then(&store, &outcome);
    });
    Ok(job)
}

/// 读装配、整理路线和 BOM、建项目。读装配期间不占用存储。
fn run(
    form: NewProject,
    geometry: Geometry,
    cache: &FsPath,
    store: &Mutex<Store>,
    stage: &dyn Fn(&str),
) -> Result<(), String> {
    let assembly = match &geometry {
        Geometry::Step(step, solidcraft) => {
            stage("读取 STEP 装配");
            solidcraft
                .assembly(&step.path, cache)
                .map_err(|e| e.to_string())?
        }
        Geometry::Assembly(file) => {
            std::fs::read(&file.path).map_err(|e| format!("读取实例清单失败：{e}"))?
        }
    };
    stage("整理工艺路线与 BOM");
    let draft = import_project(
        form.meta,
        &form.route.path,
        &form.bom.path,
        &assembly,
        &form.aliases,
    )
    .map_err(|e| e.to_string())?;
    stage("建立项目");
    let sources = [&form.route, &form.bom, geometry.upload()].map(|u| SourceFile {
        name: &u.name,
        path: &u.path,
    });
    let step_index = matches!(geometry, Geometry::Step(..)).then_some(sources.len() - 1);
    let mut store = store
        .lock()
        .map_err(|_| "存储在上一次请求中出错，请重启应用".to_owned())?;
    store
        .create_project(draft, &sources, step_index)
        .map(drop)
        .map_err(|e| e.to_string())
}

impl Geometry {
    fn upload(&self) -> &Upload {
        match self {
            Self::Step(upload, _) | Self::Assembly(upload) => upload,
        }
    }
}

async fn read_form(mut multipart: Multipart, dir: &FsPath) -> ApiResult<NewProject> {
    let mut meta = None;
    let mut aliases = Vec::new();
    let mut files: HashMap<String, Upload> = HashMap::new();
    while let Some(field) = multipart.next_field().await.map_err(bad_form)? {
        let name = field.name().unwrap_or_default().to_owned();
        match name.as_str() {
            "meta" => meta = Some(json_field::<ProjectMeta>(field, "项目信息").await?),
            "aliases" => aliases = json_field(field, "别名表").await?,
            "route" | "bom" | "step" | "assembly" => {
                if files.contains_key(&name) {
                    return Err(ApiError::bad_request(format!(
                        "{}只能上传一份",
                        label(&name)
                    )));
                }
                let upload = save(field, dir, &name).await?;
                files.insert(name, upload);
            }
            other => {
                return Err(ApiError::bad_request(format!(
                    "不认识的表单字段「{other}」"
                )));
            }
        }
    }
    let meta = meta.ok_or_else(|| ApiError::bad_request("缺少项目信息"))?;
    let mut required = |kind: &str| {
        files
            .remove(kind)
            .ok_or_else(|| ApiError::bad_request(format!("缺少{}", label(kind))))
    };
    Ok(NewProject {
        meta,
        aliases,
        route: required("route")?,
        bom: required("bom")?,
        step: files.remove("step"),
        assembly: files.remove("assembly"),
    })
}

fn label(kind: &str) -> &'static str {
    match kind {
        "route" => "工艺路线",
        "bom" => "BOM",
        "step" => "STEP 装配",
        _ => "实例清单",
    }
}

async fn json_field<T: DeserializeOwned>(field: Field<'_>, what: &str) -> ApiResult<T> {
    let text = field.text().await.map_err(bad_form)?;
    serde_json::from_str(&text).map_err(|e| ApiError::bad_request(format!("{what}格式不对：{e}")))
}

/// 边收边写到暂存目录。文件名在建项目前由存储统一检查。
async fn save(mut field: Field<'_>, dir: &FsPath, kind: &str) -> ApiResult<Upload> {
    let name = field
        .file_name()
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| ApiError::bad_request(format!("{}没有文件名", label(kind))))?;
    let ext = FsPath::new(&name)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let path = dir.join(format!("{kind}{ext}"));
    write_field(&mut field, &path, label(kind)).await?;
    Ok(Upload { name, path })
}

/// 把表单里的一份文件边收边写到 `path`，返回字节数。`what` 用在出错说明里。
pub(crate) async fn write_field(
    field: &mut Field<'_>,
    path: &FsPath,
    what: &str,
) -> ApiResult<u64> {
    let io = |e: std::io::Error| ApiError::internal(format!("暂存{what}失败：{e}"));
    let mut file = tokio::fs::File::create(path).await.map_err(io)?;
    let mut bytes = 0;
    while let Some(chunk) = field.chunk().await.map_err(bad_form)? {
        file.write_all(&chunk).await.map_err(io)?;
        bytes += chunk.len() as u64;
    }
    file.flush().await.map_err(io)?;
    Ok(bytes)
}

pub(crate) fn bad_form(e: MultipartError) -> ApiError {
    ApiError::new(e.status(), format!("表单读取失败：{}", e.body_text()))
}

/// 公司库和母版从同一个本地目录选择，不需要先导入旧项目。
pub(crate) async fn import_library(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> ApiResult<Json<CompanyLibrary>> {
    let mut library = None;
    let mut templates = BTreeMap::new();
    while let Some(field) = multipart.next_field().await.map_err(bad_form)? {
        let name = field.name().unwrap_or_default().to_owned();
        if name == "library" {
            if library.is_some() {
                return Err(ApiError::bad_request("只能上传一份 library.json"));
            }
            library = Some(json_field(field, "公司库").await?);
        } else if name.starts_with("templates/") {
            let bytes = field.bytes().await.map_err(bad_form)?;
            if templates.insert(name.clone(), bytes.to_vec()).is_some() {
                return Err(ApiError::bad_request(format!("母版「{name}」重复")));
            }
        } else {
            return Err(ApiError::bad_request(
                "公司库只接收 library.json 和 templates/ 下的母版",
            ));
        }
    }
    let library = library.ok_or_else(|| ApiError::bad_request("目录内缺少 library.json"))?;
    with_store(&state, move |store| {
        store.import_library(library, templates)
    })
    .await
    .map(Json)
}

/// `GET /api/imports`：本次运行中提交过的作业，新的在前。
pub(crate) async fn jobs(State(state): State<AppState>) -> Json<Vec<ImportJob>> {
    let jobs = state.imports.lock().unwrap_or_else(PoisonError::into_inner);
    let mut list: Vec<ImportJob> = jobs.values().cloned().collect();
    list.sort_by_key(|job| std::cmp::Reverse(job_number(&job.id)));
    Json(list)
}

pub(crate) fn job_number(id: &str) -> u64 {
    id.rsplit('-')
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// `GET /api/imports/{id}`。
pub(crate) async fn job(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<ImportJob>> {
    let jobs = state.imports.lock().unwrap_or_else(PoisonError::into_inner);
    jobs.get(&id)
        .cloned()
        .map(Json)
        .ok_or_else(|| ApiError::not_found(format!("没有作业 {id}")))
}

/// `GET /api/projects/{id}/ingest`：新建时保存的 BOM、实例匹配和发现项。
pub(crate) async fn ingest_record(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<IngestRecord>> {
    with_store(&state, move |s| s.ingest_record(&id))
        .await
        .map(Json)
}
