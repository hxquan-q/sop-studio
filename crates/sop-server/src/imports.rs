//! 导入文件夹项目的资料：工艺路线、BOM 和 STEP（或已读出的实例清单），在后台读装配、整理后
//! 写进项目。读整机装配可能要十几分钟，请求立即回作业号，界面按作业号查进度。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use axum::Json;
use axum::extract::multipart::{Field, MultipartError};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use sop_ingest::{CancelToken, ProjectMeta, SolidCraft, import_project};
use sop_model::FileRole;
use sop_store::{FolderSnapshot, IngestRecord, SourceFile, Stamp, Store, finished_sop_layout};
use tokio::io::AsyncWriteExt;
use ts_rs::TS;

use crate::error::ApiError;
use crate::routes::{ApiResult, AppState, with_store};

/// 一次导入作业。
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
    Cancelled,
    Failed {
        reason: String,
    },
    Done,
}

const STALE_SELECTION: &str = "项目目录或原件用途已变更，请重新扫描再导入";

/// 扫描时工程师绑定的目录与文件用途。存储锁内核对，不重新扫描或读 STEP。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SourceSelection {
    folder: PathBuf,
    assigned: Vec<(String, FileRole)>,
    role_fingerprints: BTreeMap<String, String>,
}

impl SourceSelection {
    pub(crate) fn from_snapshot(snapshot: &FolderSnapshot) -> Self {
        Self {
            folder: snapshot.folder.clone(),
            assigned: snapshot.assigned.clone(),
            role_fingerprints: snapshot.role_fingerprints.clone(),
        }
    }

    fn is_current(&self, store: &Store, project_id: &str) -> sop_store::Result<bool> {
        let current = store.folder_snapshot(project_id)?;
        Ok(self.folder == current.folder
            && self.assigned == current.assigned
            && self.role_fingerprints == current.role_fingerprints)
    }
}

pub(crate) struct ImportEntry {
    pub(crate) job: ImportJob,
    pub(crate) cancel: CancelToken,
    /// 这件导入用的那组原件。
    pub(crate) stamp: Stamp,
    pub(crate) selection: SourceSelection,
}

/// 本次运行中提交过的作业，按作业号查。
pub(crate) type Jobs = Arc<Mutex<HashMap<String, ImportEntry>>>;

/// 在扫描后的快速查询和锁内登记共用同一规则。显式重试只绕过失败或取消的记录。
pub(crate) fn current_job(
    state: &AppState,
    id: &str,
    stamp: &Stamp,
    selection: &SourceSelection,
    explicit_retry: bool,
) -> Option<ImportJob> {
    let jobs = state.imports.lock().unwrap_or_else(PoisonError::into_inner);
    reusable_job(&jobs, id, stamp, selection, explicit_retry)
}

fn reusable_job(
    jobs: &HashMap<String, ImportEntry>,
    id: &str,
    stamp: &Stamp,
    selection: &SourceSelection,
    explicit_retry: bool,
) -> Option<ImportJob> {
    let entry = jobs
        .values()
        .filter(|entry| entry.job.project_id == id)
        .max_by_key(|entry| job_number(&entry.job.id))?;
    match &entry.job.state {
        ImportState::Running { .. } | ImportState::Done => Some(entry.job.clone()),
        ImportState::Failed { .. } | ImportState::Cancelled
            if !explicit_retry && &entry.stamp == stamp && &entry.selection == selection =>
        {
            Some(entry.job.clone())
        }
        ImportState::Failed { .. } | ImportState::Cancelled => None,
    }
}

/// 一份原件：在项目文件夹里的相对路径（也是存档用的名字）和本机位置。
pub(crate) struct Upload {
    pub(crate) name: String,
    pub(crate) path: PathBuf,
}

enum Geometry {
    Step(Upload, SolidCraft),
    Assembly(Upload),
}

/// 一次导入要的全部输入：STEP 和实例清单二选一。写进已有、还没导入过的文件夹项目；`sop` 是
/// 文件夹里唯一的成品 SOP，用来认版式；`stamp` 记下这组原件。
pub(crate) struct ImportInputs {
    pub(crate) meta: ProjectMeta,
    pub(crate) route: Upload,
    pub(crate) bom: Upload,
    pub(crate) step: Option<Upload>,
    pub(crate) assembly: Option<Upload>,
    pub(crate) sop: Option<Upload>,
    pub(crate) stamp: Stamp,
    pub(crate) selection: SourceSelection,
}

/// 检查输入后排队导入，立即返回作业。作业结束时在后台线程里调 `then`，给出存储和结果
/// （失败时是原因）；没排上或返回已有作业时，`then` 随之丢弃。
pub(crate) async fn start(
    state: &AppState,
    mut new: ImportInputs,
    explicit_retry: bool,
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

    let names: Vec<_> = [&new.route, &new.bom, geometry.upload()]
        .into_iter()
        .chain(new.sop.as_ref())
        .map(|u| u.name.clone())
        .collect();
    let (id, stamp, jobs) = (
        new.meta.id.clone(),
        new.stamp.clone(),
        Arc::clone(&state.imports),
    );
    let cancel = CancelToken::new();
    let (store, runtime) = (Arc::clone(&state.store), tokio::runtime::Handle::current());
    let selection = new.selection.clone();
    // 检查、登记和启动作业都在同一把存储锁内：同一项目不会同时起两件导入；请求中途断开时
    // 这一段照样做完，不会留下登记了却没人做的作业。
    with_store(state, move |s| {
        let source_names: Vec<_> = names.iter().map(String::as_str).collect();
        s.check_import(&id, &source_names)?;
        if !selection.is_current(s, &id)? {
            return Err(sop_store::StoreError::Conflict(STALE_SELECTION.into()));
        }
        let mut entries = jobs.lock().unwrap_or_else(PoisonError::into_inner);
        // 从扫描到拿锁期间，另一个请求可能已经把同版本的作业跑到失败。
        if let Some(existing) = reusable_job(&entries, &id, &stamp, &selection, explicit_retry) {
            return Ok(existing);
        }
        let job = ImportJob {
            id: format!("import-{}", entries.len() + 1),
            project_id: id,
            state: ImportState::Running {
                stage: "准备".into(),
            },
        };
        entries.insert(
            job.id.clone(),
            ImportEntry {
                job: job.clone(),
                cancel: cancel.clone(),
                stamp,
                selection,
            },
        );
        drop(entries);
        let (cache, job_id) = (s.solidcraft_cache(), job.id.clone());
        runtime.spawn_blocking(move || {
            work(new, geometry, &cache, &store, &jobs, &job_id, &cancel, then)
        });
        Ok(job)
    })
    .await
}

/// 后台跑一件导入，结束时记下结果再调 `then`。
#[allow(clippy::too_many_arguments)]
fn work(
    new: ImportInputs,
    geometry: Geometry,
    cache: &FsPath,
    store: &Mutex<Store>,
    jobs: &Jobs,
    job_id: &str,
    cancel: &CancelToken,
    then: impl FnOnce(&Mutex<Store>, &Result<(), String>),
) {
    let is_cancelled = || {
        cancel.is_cancelled()
            || matches!(
                jobs.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(job_id)
                    .map(|e| &e.job.state),
                Some(ImportState::Cancelled)
            )
    };
    let set_stage = |stage: &str| {
        let mut jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = jobs.get_mut(job_id)
            && matches!(entry.job.state, ImportState::Running { .. })
        {
            entry.job.state = ImportState::Running {
                stage: stage.into(),
            };
        }
    };
    let outcome = run(
        new,
        geometry,
        cache,
        store,
        jobs,
        job_id,
        cancel,
        &is_cancelled,
        &set_stage,
    );
    {
        let mut jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = jobs.get_mut(job_id)
            && matches!(entry.job.state, ImportState::Running { .. })
        {
            entry.job.state = match &outcome {
                Ok(()) => ImportState::Done,
                Err(_) if cancel.is_cancelled() => ImportState::Cancelled,
                Err(reason) => ImportState::Failed {
                    reason: reason.clone(),
                },
            };
        }
    }
    then(store, &outcome);
}

/// 读装配、整理路线和 BOM、写进项目。读装配和认版式期间不占用存储。
#[allow(clippy::too_many_arguments)]
fn run(
    mut form: ImportInputs,
    mut geometry: Geometry,
    cache: &FsPath,
    store: &Mutex<Store>,
    jobs: &Jobs,
    job_id: &str,
    cancel: &CancelToken,
    is_cancelled: &dyn Fn() -> bool,
    stage: &dyn Fn(&str),
) -> Result<(), String> {
    if is_cancelled() {
        return Err("已手动取消".into());
    }
    let locked = || {
        store
            .lock()
            .map_err(|_| "存储在上一次请求中出错，请重启应用".to_owned())
    };
    // 读装配要十几分钟，期间文件夹里的原件可能被换掉：先复制一份，解析和归档都用副本，
    // 可选成品 SOP 也在此时复制，后面只用这份副本识别版式。
    stage("复制原件");
    let staged = tempfile::Builder::new()
        .prefix("sop-import-")
        .tempdir()
        .map_err(|e| format!("建暂存目录失败：{e}"))?;
    for upload in [&mut form.route, &mut form.bom, geometry.upload_mut()]
        .into_iter()
        .chain(form.sop.as_mut())
    {
        stage_copy(upload, staged.path(), &form.stamp)?;
    }
    // 出错说明里的副本位置换回原件在项目文件夹里的相对路径。
    let prefix = format!("{}{}", staged.path().display(), std::path::MAIN_SEPARATOR);
    let reason = |e: &dyn std::fmt::Display| e.to_string().replace(&prefix, "");
    if is_cancelled() {
        return Err("已手动取消".into());
    }
    let assembly = match &geometry {
        Geometry::Step(step, solidcraft) => {
            stage("读取 STEP 装配");
            solidcraft
                .assembly_cancellable(&step.path, cache, cancel)
                .map_err(|e| reason(&e))?
        }
        Geometry::Assembly(file) => {
            std::fs::read(&file.path).map_err(|e| format!("读取实例清单失败：{e}"))?
        }
    };
    if is_cancelled() {
        return Err("已手动取消".into());
    }
    stage("整理工艺路线与 BOM");
    let id = form.meta.id.clone();
    let draft = import_project(form.meta, &form.route.path, &form.bom.path, &assembly, &[])
        .map_err(|e| reason(&e))?;
    let layout_id = match &form.sop {
        Some(sop) => {
            let layouts = locked()?
                .library_or_empty()
                .map_err(|e| e.to_string())?
                .layouts;
            finished_sop_layout(&sop.path, &layouts)
        }
        None => None,
    };
    if is_cancelled() {
        return Err("已手动取消".into());
    }
    stage("建立项目");
    let sources = [&form.route, &form.bom, geometry.upload()].map(|u| SourceFile {
        name: &u.name,
        path: &u.path,
    });
    let step_index = matches!(geometry, Geometry::Step(..)).then_some(sources.len() - 1);
    let mut store = locked()?;
    if !form
        .selection
        .is_current(&store, &id)
        .map_err(|e| e.to_string())?
    {
        return Err(STALE_SELECTION.into());
    }
    // 落库与状态切为 Done 放在同一把作业锁内，杜绝取消与落库竞态产生半成品项目或误写 Done。
    let mut map = jobs.lock().unwrap_or_else(PoisonError::into_inner);
    if cancel.is_cancelled()
        || !matches!(
            map.get(job_id).map(|e| &e.job.state),
            Some(ImportState::Running { .. })
        )
    {
        return Err("已手动取消".into());
    }
    store
        .import_into(&id, draft, &sources, step_index, layout_id.as_deref())
        .map_err(|e| e.to_string())?;
    if let Some(entry) = map.get_mut(job_id) {
        entry.job.state = ImportState::Done;
    }
    Ok(())
}

impl Geometry {
    fn upload(&self) -> &Upload {
        match self {
            Self::Step(upload, _) | Self::Assembly(upload) => upload,
        }
    }

    fn upload_mut(&mut self) -> &mut Upload {
        match self {
            Self::Step(upload, _) | Self::Assembly(upload) => upload,
        }
    }
}

/// 把原件按它在项目文件夹里的相对路径复制到 `dir` 下，之后改用副本。保留文件名：读表格时
/// 按扩展名选格式。相对路径在登记作业前已检查过。
fn stage_copy(upload: &mut Upload, dir: &FsPath, stamp: &Stamp) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("复制原件 {} 失败：{e}", upload.name);
    let source = std::fs::File::open(&upload.path).map_err(failed)?;
    let check = || {
        if stamp.matches_file(&upload.name, &source).map_err(failed)? {
            Ok(())
        } else {
            Err(format!(
                "原件「{}」在准备导入时已变更，请重新扫描再导入",
                upload.name
            ))
        }
    };
    check()?;
    let copy = dir.join(&upload.name);
    if let Some(parent) = copy.parent() {
        std::fs::create_dir_all(parent).map_err(failed)?;
    }
    let mut output = std::fs::File::create(&copy).map_err(failed)?;
    // 对同一打开句柄前后核对，既不读另一个版本，也不保留复制时被改写的副本。
    std::io::copy(&mut &source, &mut output).map_err(failed)?;
    check()?;
    upload.path = copy;
    Ok(())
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

/// `GET /api/imports`：本次运行中提交过的作业，新的在前。
pub(crate) async fn jobs(State(state): State<AppState>) -> Json<Vec<ImportJob>> {
    let jobs = state.imports.lock().unwrap_or_else(PoisonError::into_inner);
    let mut list: Vec<ImportJob> = jobs.values().map(|e| e.job.clone()).collect();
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
        .map(|e| e.job.clone())
        .map(Json)
        .ok_or_else(|| ApiError::not_found(format!("没有作业 {id}")))
}

/// `DELETE /api/imports/{id}`：取消进行中的导入作业，并终止其活跃的 SolidCraft 子进程树。
pub(crate) async fn cancel(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<ImportJob>> {
    let (job, token) = cancel_in_map(&state.imports, &id)?;
    let _ = tokio::task::spawn_blocking(move || token.cancel()).await;
    Ok(Json(job))
}

fn cancel_in_map(jobs: &Jobs, id: &str) -> ApiResult<(ImportJob, CancelToken)> {
    let mut jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
    let entry = jobs
        .get_mut(id)
        .ok_or_else(|| ApiError::not_found(format!("导入作业 {id}")))?;
    if !matches!(entry.job.state, ImportState::Running { .. }) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "该导入作业已结束，不能取消",
        ));
    }
    entry.job.state = ImportState::Cancelled;
    Ok((entry.job.clone(), entry.cancel.clone()))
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

#[cfg(test)]
#[path = "../tests/sample/mod.rs"]
#[allow(dead_code, reason = "合成资料共用，上传表单只在集成测试使用")]
mod import_sample;

#[cfg(test)]
mod tests {
    use super::*;

    /// 取消应失败时取出错误；意外成功转成内部错误，让断言以状态码不符失败。
    fn expect_error(result: ApiResult<(ImportJob, CancelToken)>) -> ApiError {
        match result {
            Ok(_) => ApiError::internal("取消本应失败"),
            Err(error) => error,
        }
    }

    fn prepared_inputs(
        state: &AppState,
        id: &str,
    ) -> Result<ImportInputs, Box<dyn std::error::Error>> {
        let snapshot = state
            .store
            .lock()
            .map_err(|_| "store lock poisoned")?
            .folder_snapshot(id)?;
        let sop_store::ScanOutcome::Ready(plan) =
            sop_store::scan_folder(&snapshot, &state.folders)?.outcome
        else {
            return Err("fixture must qualify for an automatic import".into());
        };
        let project = &snapshot.project;
        let upload = |file: sop_store::PlanFile| Upload {
            name: file.rel,
            path: file.path,
        };
        let geometry = upload(plan.geometry);
        let (step, assembly) = if plan.step {
            (Some(geometry), None)
        } else {
            (None, Some(geometry))
        };
        Ok(ImportInputs {
            meta: ProjectMeta {
                id: project.id.clone(),
                name: project.name.clone(),
                model: project.model.clone(),
                revision: project.revision.clone(),
            },
            route: upload(plan.route),
            bom: upload(plan.bom),
            step,
            assembly,
            sop: plan.sop.map(upload),
            stamp: plan.stamp,
            selection: SourceSelection::from_snapshot(&snapshot),
        })
    }

    #[tokio::test]
    async fn import_does_not_stage_unclassified_replacement_under_a_previous_role()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::folders::{Trigger, folder_state};
        use import_sample::{ROUTE, assembly, bom_xlsx};
        use sop_model::{Actor, FolderImport};
        use std::{fs, time::Duration};
        use tokio::{sync::oneshot, time::timeout};

        let dir = tempfile::TempDir::new()?;
        let root = dir.path().join("sources");
        let mut store = Store::open(dir.path().join("data"))?;
        let project = store.open_folder(root.to_str().ok_or("non-UTF-8 fixture path")?)?;
        let route = root.join("route.csv");
        fs::write(&route, ROUTE)?;
        fs::write(root.join("bom.xlsx"), bom_xlsx()?)?;
        fs::write(root.join("geometry.json"), serde_json::to_vec(&assembly())?)?;
        let actor = Actor::Engineer { name: None };
        let assign = |store: &mut Store| -> sop_store::Result<()> {
            let sha = sop_store::listed_file_sha256(&root, "route.csv")?;
            store.assign_checked_file_role(
                &project.id,
                &actor,
                &root,
                "route.csv",
                Some((FileRole::Route, sha)),
            )
        };
        assign(&mut store)?;
        let state = AppState::new(store, None, None)?;
        let pending = prepared_inputs(&state, &project.id)?;

        // A newly exported route contains a long preface. It is readable by the full parser,
        // but a fresh folder scan will not infer a role for it from the bounded preview.
        let replacement = root.join(".new-route.csv");
        let route_name = "待重新指认的工序";
        let new_route = ROUTE.replace("装配支架", route_name);
        fs::write(
            &replacement,
            format!("{}{new_route}", "工艺说明\n".repeat(28_000)),
        )?;
        fs::rename(&replacement, &route)?;
        assert_eq!(
            sop_ingest::read_route(&route)?.operations[0].name,
            route_name
        );
        let rescanned = folder_state(&state, &project.id, Trigger::Auto)
            .await
            .map_err(|e| e.message)?;
        assert!(
            matches!(rescanned.import, FolderImport::Waiting { ref missing, .. } if missing.contains(&FileRole::Route))
        );
        assert!(
            rescanned
                .files
                .iter()
                .any(|file| file.path == "route.csv" && file.assigned.is_none())
        );

        async fn run_import(
            state: &AppState,
            inputs: ImportInputs,
        ) -> Result<Result<(), String>, Box<dyn std::error::Error>> {
            let (done, finished) = oneshot::channel();
            start(state, inputs, false, move |_, outcome| {
                let _ = done.send(outcome.clone());
            })
            .await
            .map_err(|e| e.message)?;
            Ok(timeout(Duration::from_secs(5), finished).await??)
        }

        let outcome = run_import(&state, pending).await?;
        let reason = outcome
            .err()
            .ok_or("unclassified replacement was imported under stale role")?;
        assert!(
            reason.contains("route.csv") && reason.contains("重新扫描"),
            "{reason}"
        );
        let refreshed = folder_state(&state, &project.id, Trigger::Auto)
            .await
            .map_err(|e| e.message)?;
        assert!(
            matches!(refreshed.import, FolderImport::Waiting { ref missing, .. } if missing.contains(&FileRole::Route))
        );
        assert_eq!(
            state
                .imports
                .lock()
                .map_err(|_| "jobs lock poisoned")?
                .len(),
            1
        );
        {
            let mut store = state.store.lock().map_err(|_| "store lock poisoned")?;
            assert!(matches!(
                store.ingest_record(&project.id),
                Err(sop_store::StoreError::NotFound(_))
            ));
            assign(&mut store)?;
        }
        run_import(&state, prepared_inputs(&state, &project.id)?).await??;
        let final_project = state
            .store
            .lock()
            .map_err(|_| "store lock poisoned")?
            .project(&project.id)?;
        assert_eq!(final_project.route[0].name, route_name);
        Ok(())
    }

    #[tokio::test]
    async fn automatic_admission_reuses_failure_settled_since_its_scan()
    -> Result<(), Box<dyn std::error::Error>> {
        use sop_model::Actor;
        use sop_store::listed_file_sha256;
        use std::{fs, time::Duration};
        use tokio::{sync::oneshot, time::timeout};

        let dir = tempfile::TempDir::new()?;
        let root = dir.path().join("sources");
        let mut store = Store::open(dir.path().join("data"))?;
        let project = store.open_folder(root.to_str().ok_or("non-UTF-8 fixture path")?)?;
        let route = root.join("route.csv");
        let route_text = "工序路线表\n工序号,工序名称,关键工序\nA01,装配支架,是\n";
        fs::write(&route, route_text)?;
        for (name, role) in [
            ("bom.xlsx", FileRole::Bom),
            ("geometry.json", FileRole::Assembly),
        ] {
            fs::write(root.join(name), b"incomplete fixture")?;
            let sha = listed_file_sha256(&root, name)?;
            store.assign_checked_file_role(
                &project.id,
                &Actor::Engineer { name: None },
                &root,
                name,
                Some((role, sha)),
            )?;
        }
        let state = AppState::new(store, None, None)?;
        let prepare = || prepared_inputs(&state, &project.id);

        // Both readers completed their scan while no previous job existed. Delay the second
        // registration until the first has actually reached Failed; no polling or sleep needed.
        let pending = prepare()?;
        assert!(
            state
                .imports
                .lock()
                .map_err(|_| "jobs lock poisoned")?
                .is_empty()
        );
        async fn fail(
            state: &AppState,
            inputs: ImportInputs,
            explicit: bool,
        ) -> Result<ImportJob, Box<dyn std::error::Error>> {
            let (done, finished) = oneshot::channel();
            let job = start(state, inputs, explicit, move |_, outcome| {
                let _ = done.send(outcome.is_err());
            })
            .await
            .map_err(|e| e.message)?;
            assert!(timeout(Duration::from_secs(5), finished).await??);
            Ok(job)
        }

        let first = fail(&state, prepare()?, false).await?;
        let delayed = start(&state, pending, false, |_, _| {})
            .await
            .map_err(|e| e.message)?;
        assert_eq!(delayed.id, first.id, "duplicate fast failure was queued");
        assert!(matches!(delayed.state, ImportState::Failed { .. }));

        let explicit = fail(&state, prepare()?, true).await?;
        assert_ne!(explicit.id, first.id, "manual retry must still run");
        fs::write(&route, format!("{route_text}A02,检验,否\n"))?;
        let changed = fail(&state, prepare()?, false).await?;
        assert_ne!(
            changed.id, explicit.id,
            "a new source version must still run"
        );
        assert_eq!(
            state
                .imports
                .lock()
                .map_err(|_| "jobs lock poisoned")?
                .len(),
            3
        );
        Ok(())
    }

    #[test]
    fn cancel_import_transitions_and_guards_completed_or_duplicate() -> Result<(), ApiError> {
        let jobs: Jobs = Arc::new(Mutex::new(HashMap::new()));
        let selection = SourceSelection {
            folder: PathBuf::new(),
            assigned: Vec::new(),
            role_fingerprints: BTreeMap::new(),
        };
        {
            let mut map = jobs.lock().unwrap_or_else(PoisonError::into_inner);
            map.insert(
                "import-1".into(),
                ImportEntry {
                    job: ImportJob {
                        id: "import-1".into(),
                        project_id: "p1".into(),
                        state: ImportState::Running {
                            stage: "读取 STEP 装配".into(),
                        },
                    },
                    cancel: CancelToken::new(),
                    stamp: Stamp::default(),
                    selection: selection.clone(),
                },
            );
            map.insert(
                "import-2".into(),
                ImportEntry {
                    job: ImportJob {
                        id: "import-2".into(),
                        project_id: "p2".into(),
                        state: ImportState::Done,
                    },
                    cancel: CancelToken::new(),
                    stamp: Stamp::default(),
                    selection,
                },
            );
        }

        // 1. Cancel running -> Cancelled
        let (cancelled, token) = cancel_in_map(&jobs, "import-1")?;
        assert_eq!(cancelled.state, ImportState::Cancelled);
        token.cancel();
        assert!(token.is_cancelled());

        // 2. Duplicate cancel -> 409 Conflict
        let dup = expect_error(cancel_in_map(&jobs, "import-1"));
        assert_eq!(dup.status, StatusCode::CONFLICT);

        // 3. Cancel completed -> 409 Conflict
        let done = expect_error(cancel_in_map(&jobs, "import-2"));
        assert_eq!(done.status, StatusCode::CONFLICT);

        // 4. Cancel unknown -> 404 Not Found
        let missing = expect_error(cancel_in_map(&jobs, "import-99"));
        assert_eq!(missing.status, StatusCode::NOT_FOUND);
        Ok(())
    }
}
