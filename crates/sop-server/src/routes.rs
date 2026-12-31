//! `/api` 路由与界面文件托管。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use sop_model::{
    CompanyLibrary, Confirmation, Page, Project, Proposal, ReviewState, Revision, Signature,
};
use sop_store::{FolderCache, ImportReport, ProposalDraft, RecipeUpdate, Store};

use crate::api::{ConfirmRequest, DecisionRequest, ImportRequest, SignRequest};
use crate::assets::{WebAssets, XLSX, mime_for};
use crate::error::ApiError;
use crate::runtime::{self, ChatConfig};
use crate::{bom_reviews, chat_api, comments, folders, imports, layouts, mcp, renders};

/// 上传工作簿的大小上限。受控 SOP 带配图，整书在十余 MB。
const UPLOAD_LIMIT: usize = 64 * 1024 * 1024;
/// 放进项目文件夹或对话附件的原件上传上限：整机 STEP 可达数百 MB。
pub(crate) const SOURCE_LIMIT: usize = 1024 * 1024 * 1024;

/// 路由共享的状态。存储是单机 SQLite，同一时刻只让一个请求使用。
#[derive(Clone)]
pub struct AppState {
    pub(crate) store: Arc<Mutex<Store>>,
    assets: Option<Arc<dyn WebAssets>>,
    pub(crate) solidcraft: Option<PathBuf>,
    pub(crate) imports: imports::Jobs,
    /// 项目文件夹里各文件的识别结果。
    pub(crate) folders: Arc<FolderCache>,
    pub(crate) renders: renders::Jobs,
    pub(crate) render_session: renders::SessionSlot,
    pub(crate) seats: mcp::Seats,
    pub(crate) chat: Option<Arc<runtime::Chat>>,
}

pub(crate) type ApiResult<T> = Result<T, ApiError>;

/// 在阻塞线程里使用存储，避免 SQLite 和文件读写卡住异步线程。
pub(crate) async fn with_store<T, F>(state: &AppState, f: F) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut Store) -> sop_store::Result<T> + Send + 'static,
{
    let store = Arc::clone(&state.store);
    tokio::task::spawn_blocking(move || {
        let mut guard = store
            .lock()
            .map_err(|_| ApiError::internal("存储在上一次请求中出错，请重启应用"))?;
        f(&mut guard).map_err(ApiError::from)
    })
    .await
    .map_err(|e| ApiError::internal(format!("请求处理中断：{e}")))?
}

/// 组装全部路由。`assets` 为空时只提供 `/api`；`solidcraft`（SolidCraft 命令行程序）
/// 为空时文件夹项目只能从实例清单导入，不读 STEP。其余功能不受影响。
pub fn router(
    store: Store,
    assets: Option<Arc<dyn WebAssets>>,
    solidcraft: Option<PathBuf>,
) -> sop_store::Result<Router> {
    Ok(AppState::new(store, assets, solidcraft)?.router())
}

impl AppState {
    /// 参数同 [`router`]。启动时收尾上次未确认的出图状态和未结束的轮次。
    pub fn new(
        mut store: Store,
        assets: Option<Arc<dyn WebAssets>>,
        solidcraft: Option<PathBuf>,
    ) -> sop_store::Result<Self> {
        store.reconcile_render_events_after_restart()?;
        store.fail_running_chat_turns()?;
        Ok(Self {
            store: Arc::new(Mutex::new(store)),
            assets,
            solidcraft,
            imports: imports::Jobs::default(),
            folders: Arc::default(),
            renders: renders::Jobs::default(),
            render_session: renders::SessionSlot::default(),
            seats: mcp::Seats::default(),
            chat: None,
        })
    }

    /// 启用内置对话 Agent。模型服务设置读不了时报错。
    pub fn with_chat(mut self, config: ChatConfig) -> Result<Self, sop_agent::AgentError> {
        self.chat = Some(Arc::new(runtime::Chat::new(config)?));
        Ok(self)
    }

    /// 共用这份状态的全部路由：`/api`、内置 Agent 的 `/mcp/{对话}/{agent}` 和界面文件。
    pub fn router(&self) -> Router {
        let state = self.clone();
        let api = Router::new()
            .route("/library", get(library))
            .route(
                "/library/recognize",
                post(layouts::recognize).layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
            )
            .route(
                "/library/drafts",
                post(layouts::create).layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
            )
            .route(
                "/library/drafts/{id}",
                get(layouts::draft).put(layouts::save),
            )
            .route("/library/drafts/{id}/preview", get(layouts::preview))
            .route(
                "/library/drafts/{id}/reference",
                get(layouts::reference_workbook),
            )
            .route(
                "/library/drafts/{id}/reference-sheet",
                get(layouts::reference_sheet),
            )
            .route(
                "/library/drafts/{id}/reference-roles",
                get(layouts::reference_roles)
                    .post(layouts::register_reference_role)
                    .patch(layouts::edit_reference_role),
            )
            .route(
                "/library/drafts/{id}/reference-roles/history",
                get(layouts::reference_role_history),
            )
            .route("/library/drafts/{id}/check", post(layouts::check))
            .route("/library/drafts/{id}/commit", post(layouts::commit))
            .route(
                "/library/drafts/{id}/template-shapes",
                get(layouts::template_shapes),
            )
            .route(
                "/library/drafts/{id}/replace-template",
                post(layouts::replace_template),
            )
            .route("/import", post(import))
            .route("/projects", get(projects))
            .route("/imports", get(imports::jobs))
            .route("/imports/{id}", get(imports::job).delete(imports::cancel))
            .route("/folders/open", post(folders::open))
            .route("/projects/{id}", get(project).patch(folders::update))
            .route("/projects/{id}/folder", get(folders::folder))
            .route(
                "/projects/{id}/folder/files",
                post(folders::upload).layer(DefaultBodyLimit::max(SOURCE_LIMIT)),
            )
            .route(
                "/projects/{id}/folder/originals/{*path}",
                get(folders::download_original),
            )
            .route("/projects/{id}/folder/roles", put(folders::roles))
            .route("/projects/{id}/folder/import", post(folders::import))
            .route(
                "/projects/{id}/folder/reference-review",
                get(folders::reference_review).post(folders::omit_reference),
            )
            .route("/projects/{id}/ingest", get(imports::ingest_record))
            .route("/projects/{id}/bom-reviews", get(bom_reviews::list))
            .route(
                "/projects/{id}/bom-reviews/import-viewer",
                post(bom_reviews::import_viewer).layer(DefaultBodyLimit::max(
                    sop_model::VIEWER_IMPORT_MAX_BYTES + 1024,
                )),
            )
            .route(
                "/projects/{id}/viewer-blocks",
                get(bom_reviews::blocks)
                    .post(bom_reviews::import_blocks)
                    .layer(DefaultBodyLimit::max(
                        sop_model::VIEWER_IMPORT_MAX_BYTES + 1024,
                    )),
            )
            .route(
                "/projects/{id}/bom-reviews/{row}",
                post(bom_reviews::decide),
            )
            .route("/projects/{id}/pages", get(pages))
            .route("/projects/{id}/pages/{page}", get(page))
            .route("/projects/{id}/pages/{page}/worksheet", get(page_worksheet))
            .route("/projects/{id}/pages/{page}/recipe", post(save_recipe))
            .route("/projects/{id}/review", get(review))
            .route("/projects/{id}/files/{*path}", get(project_file))
            .route("/projects/{id}/artifacts", get(project_artifacts))
            .route("/projects/{id}/artifacts/{sha}", get(artifact_file))
            .route("/projects/{id}/generate", post(generate))
            .route(
                "/projects/{id}/revisions",
                post(upload).layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
            )
            .route("/projects/{id}/revisions/{n}/file", get(revision_file))
            .route(
                "/projects/{id}/revisions/{n}/receipt",
                get(revision_receipt),
            )
            .route("/projects/{id}/revisions/{n}/confirm", post(confirm))
            .route("/projects/{id}/revisions/{n}/sign", post(sign))
            .route(
                "/projects/{id}/proposals",
                get(proposals).post(add_proposal),
            )
            .route("/projects/{id}/proposals/{pid}/accept", post(accept))
            .route("/projects/{id}/proposals/{pid}/reject", post(reject))
            .route(
                "/projects/{id}/comments",
                get(comments::list).post(comments::add),
            )
            .route(
                "/projects/{id}/comments/{cid}/replies",
                post(comments::reply),
            )
            .route(
                "/projects/{id}/comments/{cid}/resolve",
                post(comments::resolve),
            )
            .route(
                "/projects/{id}/comments/{cid}/reopen",
                post(comments::reopen),
            )
            .route("/render", get(renders::status))
            .route("/renders", get(renders::jobs))
            .route("/renders/{id}", get(renders::job).delete(renders::cancel))
            .route("/projects/{id}/pages/{page}/views", post(renders::order))
            .route(
                "/projects/{id}/viewer",
                get(crate::viewer::status).post(crate::viewer::prepare),
            )
            .route("/projects/{id}/viewer/pick", post(crate::viewer::pick))
            .route("/projects/{id}/viewer/bounds", post(crate::viewer::bounds))
            .route("/viewer-jobs/{id}", get(crate::viewer::job))
            .merge(chat_api::routes())
            .fallback(|| async { ApiError::not_found("没有这个接口") });
        Router::new()
            .nest("/api", api)
            .route("/mcp/{cid}/{agent}", post(mcp::serve))
            .fallback(web_asset)
            .layer(middleware::from_fn(local_only))
            .with_state(state)
    }
}

/// 只接受发往本机地址、且来自本机页面的请求：Host 挡住借 DNS 重绑定访问本服务，
/// Origin 挡住其他网站直接向本机端口提交表单（表单上传不触发跨域预检）。
async fn local_only(request: Request, next: Next) -> Response {
    let headers = request.headers();
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let local_origin = headers.get(header::ORIGIN).is_none_or(|origin| {
        origin
            .to_str()
            .ok()
            .and_then(|o| o.split_once("://"))
            .is_some_and(|(_, authority)| is_local_host(authority))
    });
    if is_local_host(host) && local_origin {
        next.run(request).await
    } else {
        ApiError::new(StatusCode::FORBIDDEN, "只接受本机访问").into_response()
    }
}

fn is_local_host(host: &str) -> bool {
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split_once(']').map(|(name, _)| name).unwrap_or("")
    } else {
        host.split_once(':').map(|(name, _)| name).unwrap_or(host)
    };
    matches!(
        name.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    )
}

async fn library(State(state): State<AppState>) -> ApiResult<Json<CompanyLibrary>> {
    with_store(&state, |s| s.library()).await.map(Json)
}

async fn import(
    State(state): State<AppState>,
    Json(body): Json<ImportRequest>,
) -> ApiResult<Json<ImportReport>> {
    with_store(&state, move |s| {
        s.import(std::path::Path::new(&body.dir), body.replace)
    })
    .await
    .map(Json)
}

async fn projects(State(state): State<AppState>) -> ApiResult<Json<Vec<Project>>> {
    with_store(&state, |s| s.projects()).await.map(Json)
}

async fn project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Project>> {
    with_store(&state, move |s| s.project(&id)).await.map(Json)
}

async fn pages(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Vec<Page>>> {
    with_store(&state, move |s| s.pages(&id)).await.map(Json)
}

async fn page(
    State(state): State<AppState>,
    Path((id, page)): Path<(String, String)>,
) -> ApiResult<Json<Page>> {
    with_store(&state, move |s| s.page(&id, &page))
        .await
        .map(Json)
}

#[derive(Deserialize)]
struct WorksheetQuery {
    part: Option<usize>,
}

async fn page_worksheet(
    State(state): State<AppState>,
    Path((id, page)): Path<(String, String)>,
    Query(query): Query<WorksheetQuery>,
) -> ApiResult<Response> {
    let part = query.part.unwrap_or(1);
    let (preview, count) =
        with_store(&state, move |s| s.page_worksheet_part(&id, &page, part)).await?;
    let count = HeaderValue::from_str(&count.to_string())
        .map_err(|_| ApiError::internal("无法返回工作表页数"))?;
    Ok(([("x-sop-worksheet-parts", count)], Json(preview)).into_response())
}

async fn review(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<ReviewState>> {
    with_store(&state, move |s| s.review_state(&id))
        .await
        .map(Json)
}

async fn save_recipe(
    State(state): State<AppState>,
    Path((id, page)): Path<(String, String)>,
    Json(update): Json<RecipeUpdate>,
) -> ApiResult<Json<Page>> {
    with_store(&state, move |s| s.save_recipe(&id, &page, update))
        .await
        .map(Json)
}

async fn project_file(
    State(state): State<AppState>,
    Path((id, path)): Path<(String, String)>,
) -> ApiResult<Response> {
    let mime = mime_for(&path);
    let bytes = with_store(&state, move |s| s.project_download_bytes(&id, &path)).await?;
    Ok(([(header::CONTENT_TYPE, mime)], bytes).into_response())
}

async fn project_artifacts(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Vec<sop_model::StudioArtifact>>> {
    with_store(&state, move |s| s.artifacts(&id))
        .await
        .map(Json)
}

async fn artifact_file(
    State(state): State<AppState>,
    Path((id, sha)): Path<(String, String)>,
) -> ApiResult<Response> {
    let (artifact, bytes) = with_store(&state, move |s| s.artifact_bytes(&id, &sha)).await?;
    let ext = artifact.kind.extension();
    let disposition = if ext == "png" { "inline" } else { "attachment" };
    let name = format!(
        "{}.{}",
        artifact
            .title
            .replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_"),
        ext
    );
    let content = HeaderValue::from_str(&format!(
        "{disposition}; filename=\"draft.{ext}\"; filename*=UTF-8''{}",
        percent_encode(&name)
    ))
    .map_err(|_| ApiError::internal("无法设置下载名称"))?;
    Ok((
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static(mime_for(&name)),
            ),
            (header::CONTENT_DISPOSITION, content),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        bytes,
    )
        .into_response())
}

async fn generate(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Revision>> {
    let jobs = Arc::clone(&state.renders);
    with_store(&state, move |s| {
        renders::check_idle(&jobs, &id)?;
        s.generate(&id)
    })
    .await
    .map(Json)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadQuery {
    file_name: String,
}

/// 收回工程师改过的工作簿：请求体是文件原始字节，按原样存为新修订。
async fn upload(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<UploadQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<Revision>> {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if content_type != XLSX {
        return Err(ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "只收普通 .xlsx 工作簿。请选择本项目的 .xlsx，或在 Excel 中另存为 .xlsx，保留工序工作表名称，再上传。",
        ).with_code("excelReturnXlsxRequired"));
    }
    with_store(&state, move |s| s.upload(&id, &query.file_name, &body))
        .await
        .map(Json)
}

async fn revision_file(
    State(state): State<AppState>,
    Path((id, n)): Path<(String, u32)>,
) -> ApiResult<Response> {
    let (name, bytes) = with_store(&state, move |s| {
        let project = s.project(&id)?;
        let (revision, bytes) = s.revision_bytes(&id, n)?;
        Ok((download_name(&project, &revision), bytes))
    })
    .await?;
    let disposition = HeaderValue::from_str(&format!(
        "attachment; filename=\"revision-{n}.xlsx\"; filename*=UTF-8''{}",
        percent_encode(&name)
    ))
    .map_err(|e| ApiError::internal(format!("文件名无法放进响应头：{e}")))?;
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(XLSX)),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        bytes,
    )
        .into_response())
}

async fn revision_receipt(
    State(state): State<AppState>,
    Path((id, n)): Path<(String, u32)>,
) -> Response {
    let result = async {
        let receipt = with_store(&state, move |s| s.revision_receipt(&id, n)).await?;
        let disposition = HeaderValue::from_str(&format!(
            "attachment; filename=\"revision-{n}-receipt.json\""
        ))
        .map_err(|_| ApiError::internal("无法设置修订凭证的下载名称"))?;
        Ok::<_, ApiError>(([(header::CONTENT_DISPOSITION, disposition)], Json(receipt)))
    }
    .await;
    let mut response = result.into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// 下载文件名：项目编号、版本和修订号，Excel 回收的修订沿用工程师上传时的文件名。
fn download_name(project: &Project, revision: &Revision) -> String {
    match &revision.origin {
        sop_model::RevisionOrigin::ExcelReturn { file_name } => file_name.clone(),
        _ => format!(
            "{}_{}_修订{}.xlsx",
            project.id, project.revision, revision.number
        ),
    }
}

/// RFC 5987 的 `attr-char` 之外全部百分号编码。
pub(crate) fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

async fn confirm(
    State(state): State<AppState>,
    Path((id, n)): Path<(String, u32)>,
    Json(body): Json<ConfirmRequest>,
) -> ApiResult<Json<Confirmation>> {
    with_store(&state, move |s| {
        s.confirm(&id, n, &body.sha256, &body.name, body.note.as_deref())
    })
    .await
    .map(Json)
}

async fn sign(
    State(state): State<AppState>,
    Path((id, n)): Path<(String, u32)>,
    Json(body): Json<SignRequest>,
) -> ApiResult<Json<Signature>> {
    with_store(&state, move |s| {
        s.sign(&id, n, &body.sha256, &body.name, body.role)
    })
    .await
    .map(Json)
}

async fn proposals(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Vec<Proposal>>> {
    with_store(&state, move |s| s.proposals(&id))
        .await
        .map(Json)
}

async fn add_proposal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(draft): Json<ProposalDraft>,
) -> ApiResult<Json<Proposal>> {
    with_store(&state, move |s| s.add_proposal(&id, draft))
        .await
        .map(Json)
}

async fn accept(
    State(state): State<AppState>,
    Path((id, pid)): Path<(String, String)>,
    Json(body): Json<DecisionRequest>,
) -> ApiResult<Json<Proposal>> {
    with_store(&state, move |s| s.accept_proposal(&id, &pid, &body.by))
        .await
        .map(Json)
}

async fn reject(
    State(state): State<AppState>,
    Path((id, pid)): Path<(String, String)>,
    Json(body): Json<DecisionRequest>,
) -> ApiResult<Json<Proposal>> {
    with_store(&state, move |s| {
        s.reject_proposal(&id, &pid, &body.by, body.reason.as_deref())
    })
    .await
    .map(Json)
}

/// 界面文件。找不到的路径交给前端路由，回 `index.html`。
async fn web_asset(
    State(state): State<AppState>,
    method: Method,
    uri: axum::http::Uri,
) -> Response {
    let Some(assets) = state.assets.as_ref() else {
        return ApiError::not_found("没有这个页面").into_response();
    };
    if method != Method::GET && method != Method::HEAD {
        return ApiError::new(StatusCode::METHOD_NOT_ALLOWED, "界面文件只能读取").into_response();
    }
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let found = assets.get(path).or_else(|| {
        if path
            .rsplit('/')
            .next()
            .is_some_and(|name| name.contains('.'))
        {
            None
        } else {
            assets.get("index.html")
        }
    });
    match found {
        Some(asset) => Response::builder()
            .header(header::CONTENT_TYPE, asset.mime)
            .body(Body::from(asset.bytes))
            .unwrap_or_else(|e| ApiError::internal(e.to_string()).into_response()),
        None => ApiError::not_found("没有这个页面").into_response(),
    }
}
