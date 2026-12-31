//! 导入文件夹项目的资料：工艺路线、BOM 和 STEP（或已读出的实例清单），在后台读装配、整理后
//! 写进项目。读整机装配可能要十几分钟，请求立即回作业号，界面按作业号查进度。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use axum::Json;
use axum::extract::multipart::{Field, MultipartError};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use sop_ingest::{
    CancelToken, IngestError, ProjectMeta, SolidCraft, file_sha256, import_project,
    read_workbook_declarations,
};
use sop_model::{
    DeclaredVariantComparison, FileRole, ImportPhase, ImportProgress, ImportWorkbookEvidence,
    ReferenceAssessment, ReferenceImportDecision, ReferenceReview, StepImportCode,
    StepImportDiagnostic, StepImportStage,
};
use sop_store::{
    FolderSnapshot, IngestRecord, SourceFile, Stamp, Store, WorkbookImportEvidence,
    finished_sop_layout,
};
use tokio::io::AsyncWriteExt;
use ts_rs::TS;

use crate::error::ApiError;
use crate::routes::{ApiResult, AppState, with_store};
use crate::runtime::JobWatch;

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
#[ts(export, optional_fields)]
pub enum ImportState {
    /// `stage` 是正在做的一步，可直接显示。
    Running {
        stage: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progress: Option<ImportProgress>,
    },
    Cancelled,
    Failed {
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diagnostic: Option<StepImportDiagnostic>,
    },
    Done,
}

const STALE_SELECTION: &str = "项目目录或原件用途已变更，请重新扫描再导入";
pub(crate) const STALE_REFERENCE_REVIEW: &str = "来源原件或核对事项已变更，请重新核对";
const REFERENCE_REVIEW: &str = "BOM 与参考作业指导书声明的工艺变体不同，请先核对并明确排除参考文件";

struct ImportFailure {
    reason: String,
    diagnostic: Option<StepImportDiagnostic>,
}

impl From<String> for ImportFailure {
    fn from(reason: String) -> Self {
        Self {
            reason,
            diagnostic: None,
        }
    }
}

impl From<&str> for ImportFailure {
    fn from(reason: &str) -> Self {
        reason.to_owned().into()
    }
}

impl ImportFailure {
    fn step(error: IngestError) -> Self {
        use StepImportCode::*;
        let (code, exit_code) = match error {
            IngestError::Cancelled => return "已手动取消".into(),
            IngestError::StepAssembly { code, exit_code } => (code, exit_code),
            _ => (LocalIo, None),
        };
        let (reason, next_action) = match code {
            EngineUnavailable => (
                "无法启动用于读取 STEP 装配的 SolidCraft。",
                "检查本机配置的 SolidCraft 是否可用，再重试当前原件。",
            ),
            EngineExited => (
                "SolidCraft 在读取 STEP 装配时异常退出，没有发布实例树。",
                "可直接重试当前原件，不必重新上传；反复退出请核对本机引擎或用受控 CAD 重新导出 STEP。",
            ),
            RequestRejected => (
                "SolidCraft 报告未能完成 STEP 实例树提取。",
                "先在受控 CAD 软件核对 STEP 能否打开；需要时重新导出再导入。",
            ),
            MissingResult => (
                "SolidCraft 结束了 STEP 读取，但没有交回实例树。",
                "可直接重试当前原件；仍没有结果时请检查本机引擎版本。",
            ),
            InvalidResult => (
                "SolidCraft 返回的数据不是可用的 STEP 实例树。",
                "检查本机引擎与应用版本后重试；也可以从受控 CAD 重新导出 STEP。",
            ),
            InvalidCache => (
                "读取 STEP 装配时发现本机实例树缓存无法使用。",
                "显式重试可为当前原件重建缓存，无需重新上传。这不表示 STEP 原件已损坏。",
            ),
            LocalIo => (
                "读取 STEP 装配时无法读取原件、缓存或本机实例树结果。",
                "检查原件可读性和本机存储，再重试当前原件。",
            ),
        };
        Self {
            reason: reason.into(),
            diagnostic: Some(StepImportDiagnostic {
                stage: StepImportStage::ReadStepAssembly,
                code,
                exit_code,
                next_action: next_action.into(),
            }),
        }
    }
}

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
    waiting: Vec<JobWatch>,
    pub(crate) job: ImportJob,
    investigation_turn: Option<String>,
    pub(crate) cancel: CancelToken,
    /// 这件导入用的那组原件。
    pub(crate) stamp: Stamp,
    pub(crate) selection: SourceSelection,
    reference_review: Option<ReferenceReview>,
    timing: ImportTiming,
}

impl ImportEntry {
    fn finish(&mut self, state: ImportState) {
        self.job.state = state;
        let pid = &self.job.project_id;
        let note = match &self.job.state {
            ImportState::Done => format!("项目 {pid} 资料已导入，可用 project 查看。"),
            ImportState::Failed { reason, .. } => format!("项目 {pid} 导入失败：{reason}"),
            ImportState::Cancelled => format!("项目 {pid} 导入已取消。"),
            ImportState::Running { .. } => return,
        };
        for watch in self.waiting.drain(..) {
            watch.finish(note.clone());
        }
    }

    pub(crate) fn view(&self) -> ImportJob {
        let mut job = self.job.clone();
        if let ImportState::Running { progress, .. } = &mut job.state {
            *progress = Some(self.timing.read(Instant::now()));
        }
        job
    }
}

struct ImportTiming {
    phase: ImportPhase,
    started: Instant,
    entered_phase: Instant,
}

impl ImportTiming {
    fn new(now: Instant) -> Self {
        Self {
            phase: ImportPhase::Preparing,
            started: now,
            entered_phase: now,
        }
    }

    fn enter(&mut self, phase: ImportPhase, now: Instant) {
        if self.phase != phase {
            self.phase = phase;
            self.entered_phase = now;
        }
    }

    fn read(&self, now: Instant) -> ImportProgress {
        let seconds_since =
            |at| u32::try_from(now.saturating_duration_since(at).as_secs()).unwrap_or(u32::MAX);
        ImportProgress {
            phase: self.phase,
            elapsed_seconds: seconds_since(self.started),
            phase_elapsed_seconds: seconds_since(self.entered_phase),
        }
    }
}

fn phase_name(phase: ImportPhase) -> &'static str {
    match phase {
        ImportPhase::Preparing => "准备",
        ImportPhase::CopySources => "复制原件",
        ImportPhase::CheckWorkbookSources => "核对工作簿来源",
        ImportPhase::ReadStepAssembly => "读取 STEP 装配",
        ImportPhase::PrepareRouteAndBom => "整理工艺路线与 BOM",
        ImportPhase::SaveProject => "建立项目",
    }
}

/// 本次运行中提交过的作业，按作业号查。
pub(crate) type Jobs = Arc<Mutex<HashMap<String, ImportEntry>>>;

/// 整本编制轮次可能晚于导入开始。检查状态和登记通知共用作业锁。
pub(crate) fn watch_running(jobs: &Jobs, pid: &str, watch: impl FnOnce() -> JobWatch) -> bool {
    let mut entries = jobs.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(entry) = entries.values_mut().find(|entry| {
        entry.job.project_id == pid && matches!(entry.job.state, ImportState::Running { .. })
    }) else {
        return false;
    };
    entry.waiting.push(watch());
    true
}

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
        ImportState::Running { .. } => Some(entry.view()),
        // 调查作业完成后，补路线产生新的一组原件，不能复用无路线的 Done。
        ImportState::Done => {
            (&entry.stamp == stamp && &entry.selection == selection).then(|| entry.view())
        }
        ImportState::Failed { .. } | ImportState::Cancelled
            if !explicit_retry && &entry.stamp == stamp && &entry.selection == selection =>
        {
            Some(entry.view())
        }
        ImportState::Failed { .. } | ImportState::Cancelled => None,
    }
}

fn latest_reference_review(
    jobs: &HashMap<String, ImportEntry>,
    project_id: &str,
) -> Option<ReferenceReview> {
    let entry = jobs
        .values()
        .filter(|entry| entry.job.project_id == project_id)
        .max_by_key(|entry| job_number(&entry.job.id))?;
    if !matches!(entry.job.state, ImportState::Failed { .. }) {
        return None;
    }
    entry.reference_review.clone()
}

pub(crate) fn reference_review(state: &AppState, project_id: &str) -> Option<ReferenceReview> {
    let jobs = state.imports.lock().unwrap_or_else(PoisonError::into_inner);
    latest_reference_review(&jobs, project_id)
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

pub(crate) enum ImportRoute {
    File(Upload),
    Investigation { cid: String, turn_id: String },
}

impl ImportRoute {
    fn file(&self) -> Option<&Upload> {
        match self {
            Self::File(route) => Some(route),
            Self::Investigation { .. } => None,
        }
    }

    fn check(&self, store: &Store, id: &str) -> sop_store::Result<()> {
        if let Self::Investigation { cid, turn_id } = self
            && (store.conversation(cid)?.project_id.as_deref() != Some(id)
                || store.turn_stop_requested(turn_id)?
                || store.turn(turn_id)?.outcome.is_some()
                || !crate::mcp::main_may_write(store, cid))
        {
            return Err(sop_store::StoreError::Conflict(
                "调查轮次或项目已改变".into(),
            ));
        }
        Ok(())
    }
}

/// 调查只归档 BOM 与 STEP，正式导入另需路线，允许用实例清单代替 STEP。
pub(crate) struct ImportInputs {
    pub(crate) meta: ProjectMeta,
    pub(crate) route: ImportRoute,
    pub(crate) bom: Upload,
    pub(crate) step: Option<Upload>,
    pub(crate) assembly: Option<Upload>,
    pub(crate) sop: Option<Upload>,
    pub(crate) stamp: Stamp,
    pub(crate) selection: SourceSelection,
    pub(crate) omit_reference: Option<ReferenceReview>,
    pub(crate) retry_invalid_step_cache: bool,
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
            Geometry::Step(
                step,
                crate::pinned_solidcraft(exe).map_err(|e| ApiError::internal(e.to_string()))?,
            )
        }
        (None, Some(file)) => Geometry::Assembly(file),
        _ => return Err(ApiError::bad_request("STEP 和实例清单须提供其中一个")),
    };

    let names: Vec<_> = new
        .route
        .file()
        .into_iter()
        .chain([&new.bom, geometry.upload()])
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
    let omit_reference = new.omit_reference.clone();
    // 检查、登记和启动作业都在同一把存储锁内：同一项目不会同时起两件导入；请求中途断开时
    // 这一段照样做完，不会留下登记了却没人做的作业。
    with_store(state, move |s| {
        let source_names: Vec<_> = names.iter().map(String::as_str).collect();
        new.route.check(s, &id)?;
        s.check_import(&id, &source_names)?;
        if new.route.file().is_none() && s.investigation_ready(&id)? {
            return Err(sop_store::StoreError::Conflict(
                "调查原件已归档，请读取 project 和 bom".into(),
            ));
        }
        if !selection.is_current(s, &id)? {
            return Err(sop_store::StoreError::Conflict(STALE_SELECTION.into()));
        }
        let mut entries = jobs.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(review) = &omit_reference
            && (latest_reference_review(&entries, &id).as_ref() != Some(review)
                || entries
                    .get(&review.job_id)
                    .is_none_or(|job| job.selection != selection))
        {
            return Err(sop_store::StoreError::Conflict(
                STALE_REFERENCE_REVIEW.into(),
            ));
        }
        // 从扫描到拿锁期间，另一个请求可能已经把同版本的作业跑到失败。
        if let Some(existing) = reusable_job(&entries, &id, &stamp, &selection, explicit_retry) {
            if new.route.file().is_none() {
                return Err(sop_store::StoreError::Conflict(
                    "本项目已有归档作业，请用 files 核对进度".into(),
                ));
            }
            return Ok(existing);
        }
        let entry = ImportEntry {
            waiting: Vec::new(),
            investigation_turn: match &new.route {
                ImportRoute::File(_) => None,
                ImportRoute::Investigation { turn_id, .. } => Some(turn_id.clone()),
            },
            job: ImportJob {
                id: format!("import-{}", entries.len() + 1),
                project_id: id,
                state: ImportState::Running {
                    stage: phase_name(ImportPhase::Preparing).into(),
                    progress: None,
                },
            },
            cancel: cancel.clone(),
            stamp,
            selection,
            reference_review: None,
            timing: ImportTiming::new(Instant::now()),
        };
        let job = entry.view();
        entries.insert(job.id.clone(), entry);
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
    let set_stage = |phase: ImportPhase| {
        let mut jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = jobs.get_mut(job_id)
            && let ImportState::Running { stage, .. } = &mut entry.job.state
        {
            entry.timing.enter(phase, Instant::now());
            *stage = phase_name(phase).into();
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
            entry.finish(match &outcome {
                Ok(()) => ImportState::Done,
                Err(_) if cancel.is_cancelled() => ImportState::Cancelled,
                Err(failure) => ImportState::Failed {
                    reason: failure.reason.clone(),
                    diagnostic: failure.diagnostic.clone(),
                },
            });
        }
    }
    let notice = outcome.map_err(|failure| match failure.diagnostic {
        Some(diagnostic) => format!("{} {}", failure.reason, diagnostic.next_action),
        None => failure.reason,
    });
    then(store, &notice);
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
    stage: &dyn Fn(ImportPhase),
) -> Result<(), ImportFailure> {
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
    stage(ImportPhase::CopySources);
    let staged = tempfile::Builder::new()
        .prefix("sop-import-")
        .tempdir()
        .map_err(|e| format!("建暂存目录失败：{e}"))?;
    if let ImportRoute::File(route) = &mut form.route {
        stage_copy(route, staged.path(), &form.stamp)?;
    }
    for upload in [&mut form.bom, geometry.upload_mut()]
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
    stage(ImportPhase::CheckWorkbookSources);
    let bom_source = read_workbook_evidence(&form.bom)?;
    let (mut source_assessment, omit_reference) =
        assess_reference(&form, &bom_source, jobs, job_id)?;
    if is_cancelled() {
        return Err("已手动取消".into());
    }
    let directory_route = form
        .route
        .file()
        .filter(|route| route.name == sop_ingest::REFERENCE_ROUTE_DRAFT);
    if let Some(route) = directory_route {
        let reference = form
            .sop
            .as_ref()
            .filter(|_| !omit_reference)
            .ok_or_else(|| "目录路线草稿依赖参考原件；若要排除原件，请另提供独立路线".to_owned())?;
        let assessment = source_assessment
            .as_ref()
            .ok_or_else(|| "缺少参考原件摘要".to_owned())?;
        let expected = sop_ingest::reference_directory(&reference.path)
            .and_then(|directory| {
                directory.draft_csv(&reference.name, &assessment.reference.sha256)
            })
            .map_err(|e| reason(&e))?;
        if std::fs::read(&route.path).map_err(|e| reason(&e))? != expected {
            return Err("目录路线草稿与当前参考原件不一致，请工程师核对原件和草稿".into());
        }
    }
    let assembly = match &geometry {
        Geometry::Step(step, solidcraft) => {
            stage(ImportPhase::ReadStepAssembly);
            let result = if form.retry_invalid_step_cache {
                solidcraft.retry_assembly_cancellable(&step.path, cache, cancel)
            } else {
                solidcraft.assembly_cancellable(&step.path, cache, cancel)
            };
            result.map_err(ImportFailure::step)?
        }
        Geometry::Assembly(file) => {
            std::fs::read(&file.path).map_err(|e| format!("读取实例清单失败：{e}"))?
        }
    };
    if is_cancelled() {
        return Err("已手动取消".into());
    }
    stage(ImportPhase::PrepareRouteAndBom);
    let id = form.meta.id.clone();
    let draft = match form.route.file() {
        Some(route) => import_project(form.meta, &route.path, &form.bom.path, &assembly, &[]),
        None => sop_ingest::investigate_project(form.meta, &form.bom.path, &assembly, &[]),
    }
    .map_err(|e| reason(&e))?;
    let layout_id = match &form.sop {
        Some(sop) if !omit_reference => {
            let layouts = locked()?
                .library_or_empty()
                .map_err(|e| e.to_string())?
                .layouts;
            finished_sop_layout(&sop.path, &layouts)
        }
        _ => None,
    };
    if let Some(assessment) = &mut source_assessment {
        assessment.decision = if omit_reference {
            ReferenceImportDecision::OmittedByEngineer
        } else if directory_route.is_some() {
            ReferenceImportDecision::RouteDirectory
        } else if layout_id.is_some() {
            ReferenceImportDecision::LayoutOnly
        } else {
            ReferenceImportDecision::NotUsed
        };
    }
    if is_cancelled() {
        return Err("已手动取消".into());
    }
    stage(ImportPhase::SaveProject);
    let step_index = matches!(geometry, Geometry::Step(..))
        .then_some(if form.route.file().is_some() { 2 } else { 1 });
    let sources: Vec<_> = form
        .route
        .file()
        .into_iter()
        .chain([&form.bom, geometry.upload()])
        .chain(form.sop.as_ref())
        .map(|u| SourceFile {
            name: &u.name,
            path: &u.path,
        })
        .collect();
    let mut store = locked()?;
    if !form
        .selection
        .is_current(&store, &id)
        .map_err(|e| e.to_string())?
    {
        return Err(STALE_SELECTION.into());
    }
    form.route.check(&store, &id).map_err(|e| e.to_string())?;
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
    match form.route {
        ImportRoute::Investigation { .. } => {
            store.save_investigation(&id, draft, &sources, bom_source)
        }
        ImportRoute::File(_) => store.import_into_with_workbook_evidence(
            &id,
            draft,
            &sources,
            step_index,
            layout_id.as_deref(),
            WorkbookImportEvidence {
                bom_source: Some(bom_source),
                reference_assessment: source_assessment,
            },
        ),
    }
    .map_err(|e| e.to_string())?;
    if let Some(entry) = map.get_mut(job_id) {
        entry.finish(ImportState::Done);
    }
    Ok(())
}

fn read_workbook_evidence(input: &Upload) -> Result<ImportWorkbookEvidence, String> {
    Ok(ImportWorkbookEvidence {
        path: input.name.clone(),
        sha256: file_sha256(&input.path).map_err(|_| "无法核对工作簿原件摘要".to_owned())?,
        declarations: read_workbook_declarations(&input.path).unwrap_or_default(),
    })
}

fn assess_reference(
    form: &ImportInputs,
    bom: &ImportWorkbookEvidence,
    jobs: &Jobs,
    job_id: &str,
) -> Result<(Option<ReferenceAssessment>, bool), String> {
    let Some(sop) = &form.sop else {
        return if form.omit_reference.is_some() {
            Err(STALE_REFERENCE_REVIEW.into())
        } else {
            Ok((None, false))
        };
    };
    let reference = read_workbook_evidence(sop)?;
    let comparison = bom.declarations.compare_variant(&reference.declarations);
    let assessment = ReferenceAssessment {
        bom: bom.clone(),
        reference,
        comparison,
        decision: ReferenceImportDecision::NotUsed,
    };
    let requires_review = comparison == DeclaredVariantComparison::Different;
    let omission_matches = form
        .omit_reference
        .as_ref()
        .is_some_and(|review| requires_review && review.assessment == assessment);
    if omission_matches {
        return Ok((Some(assessment), true));
    }
    if requires_review
        && let Some(entry) = jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(job_id)
    {
        entry.reference_review = Some(ReferenceReview {
            job_id: job_id.to_owned(),
            review_id: crate::mcp::random_hex(16).map_err(|_| "无法登记来源核对事项".to_owned())?,
            assessment: assessment.clone(),
        });
    }
    if form.omit_reference.is_some() {
        return Err(STALE_REFERENCE_REVIEW.into());
    }
    if requires_review {
        return Err(REFERENCE_REVIEW.into());
    }
    Ok((Some(assessment), false))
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
    let mut list: Vec<ImportJob> = jobs.values().map(ImportEntry::view).collect();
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
        .map(ImportEntry::view)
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

/// 只停止本轮启动的调查；正式导入不属于对话。终止引擎进程不占用存储锁。
pub(crate) fn cancel_for_turn(jobs: &Jobs, turn_id: &str) {
    let mut entries = jobs.lock().unwrap_or_else(PoisonError::into_inner);
    for entry in entries.values_mut() {
        if entry.investigation_turn.as_deref() == Some(turn_id)
            && matches!(entry.job.state, ImportState::Running { .. })
        {
            entry.finish(ImportState::Cancelled);
            let cancel = entry.cancel.clone();
            tokio::task::spawn_blocking(move || cancel.cancel());
        }
    }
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
    entry.finish(ImportState::Cancelled);
    Ok((entry.job.clone(), entry.cancel.clone()))
}

/// `GET /api/projects/{id}/ingest`：新建时保存的 BOM、实例匹配和发现项，匹配里带上工程师的裁定。
pub(crate) async fn ingest_record(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<IngestRecord>> {
    with_store(&state, move |s| s.reviewed_ingest(&id))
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
            route: ImportRoute::File(upload(plan.route)),
            bom: upload(plan.bom),
            step,
            assembly,
            sop: plan.sop.map(upload),
            stamp: plan.stamp,
            selection: SourceSelection::from_snapshot(&snapshot),
            omit_reference: None,
            retry_invalid_step_cache: false,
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
    fn progress_measures_each_stage_from_its_own_entry() {
        use std::time::Duration;

        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut timing = ImportTiming::new(start);
        assert_eq!(
            timing.read(at(2)),
            ImportProgress {
                phase: ImportPhase::Preparing,
                elapsed_seconds: 2,
                phase_elapsed_seconds: 2,
            }
        );
        timing.enter(ImportPhase::ReadStepAssembly, at(3));
        timing.enter(ImportPhase::ReadStepAssembly, at(4));
        assert_eq!(
            timing.read(at(5)),
            ImportProgress {
                phase: ImportPhase::ReadStepAssembly,
                elapsed_seconds: 5,
                phase_elapsed_seconds: 2,
            }
        );
        timing.enter(ImportPhase::SaveProject, at(8));
        assert_eq!(
            timing.read(at(8)),
            ImportProgress {
                phase: ImportPhase::SaveProject,
                elapsed_seconds: 8,
                phase_elapsed_seconds: 0,
            }
        );
    }

    #[tokio::test]
    async fn cancel_import_transitions_and_guards_completed_or_duplicate() -> Result<(), ApiError> {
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
                    waiting: Vec::new(),
                    job: ImportJob {
                        id: "import-1".into(),
                        project_id: "p1".into(),
                        state: ImportState::Running {
                            stage: "读取 STEP 装配".into(),
                            progress: None,
                        },
                    },
                    investigation_turn: None,
                    cancel: CancelToken::new(),
                    stamp: Stamp::default(),
                    selection: selection.clone(),
                    reference_review: None,
                    timing: ImportTiming::new(Instant::now()),
                },
            );
            map.insert(
                "import-2".into(),
                ImportEntry {
                    waiting: Vec::new(),
                    job: ImportJob {
                        id: "import-2".into(),
                        project_id: "p2".into(),
                        state: ImportState::Done,
                    },
                    investigation_turn: None,
                    cancel: CancelToken::new(),
                    stamp: Stamp::default(),
                    selection,
                    reference_review: None,
                    timing: ImportTiming::new(Instant::now()),
                },
            );
        }

        // 停止 Agent 不影响正式导入；只取消属于该轮的调查。
        cancel_for_turn(&jobs, "a");
        {
            let mut map = jobs.lock().unwrap_or_else(PoisonError::into_inner);
            let entry = map
                .get_mut("import-2")
                .ok_or_else(|| ApiError::internal("fixture"))?;
            entry.investigation_turn = Some("b".into());
            entry.job.state = ImportState::Running {
                stage: "读取 STEP".into(),
                progress: None,
            };
        }
        cancel_for_turn(&jobs, "a");
        assert!(matches!(
            jobs.lock().unwrap_or_else(PoisonError::into_inner)["import-2"]
                .job
                .state,
            ImportState::Running { .. }
        ));
        cancel_for_turn(&jobs, "b");
        {
            let mut map = jobs.lock().unwrap_or_else(PoisonError::into_inner);
            let entry = map
                .get_mut("import-2")
                .ok_or_else(|| ApiError::internal("fixture"))?;
            assert_eq!(entry.job.state, ImportState::Cancelled);
            entry.job.state = ImportState::Done;
        }
        let (watch, notice) = JobWatch::for_test();
        assert!(watch_running(&jobs, "p1", || watch));
        // 1. Cancel running -> Cancelled
        let (cancelled, token) = cancel_in_map(&jobs, "import-1")?;
        assert_eq!(cancelled.state, ImportState::Cancelled);
        assert!(notice().is_some_and(|msg| msg.contains("已取消")));
        token.cancel();
        assert!(token.is_cancelled());

        // 2. Duplicate cancel -> 409 Conflict
        let dup = expect_error(cancel_in_map(&jobs, "import-1"));
        assert_eq!(dup.status, StatusCode::CONFLICT);

        // 3. Cancel completed -> 409 Conflict
        let done = expect_error(cancel_in_map(&jobs, "import-2"));
        assert_eq!(done.status, StatusCode::CONFLICT);

        // 4. Cancel unknown -> 404 Not Found
        let (watch, notice) = JobWatch::for_test();
        {
            let mut map = jobs.lock().unwrap_or_else(PoisonError::into_inner);
            let entry = map
                .get_mut("import-2")
                .ok_or_else(|| ApiError::internal("fixture"))?;
            entry.waiting.push(watch);
            entry.finish(ImportState::Done);
        }
        assert!(notice().is_some_and(|msg| msg.contains("已导入")));
        assert!(!watch_running(&jobs, "p2", || JobWatch::for_test().0));
        let missing = expect_error(cancel_in_map(&jobs, "import-99"));
        assert_eq!(missing.status, StatusCode::NOT_FOUND);
        Ok(())
    }
}
