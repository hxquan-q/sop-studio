mod assistant;
mod basis;
mod catalog;
mod workspace;

use assistant::{Request, intent, section};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State, rejection::JsonRejection},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use basis::Basis;
use catalog::{Page, PageInfo, Panel, Product, Source};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::BTreeMap,
    env, io,
    path::{Path as FilePath, PathBuf},
    sync::Arc,
};
use tokio::{fs, net::TcpListener, sync::Mutex};
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;
use workspace::{Location, Workspace};

type Server = Arc<App>;
const API: &str = "/api/studio/v2";

struct App {
    products: Vec<Product>,
    writes: BTreeMap<(String, String), Mutex<()>>,
    pending: Mutex<BTreeMap<(String, String), Proposal>>,
    workspace: Workspace,
    web: PathBuf,
}

impl App {
    fn find(&self, product: &str, id: &str) -> Result<&Page, Failure> {
        self.products
            .iter()
            .find(|book| book.id == product)
            .and_then(|book| book.pages.iter().find(|page| page.info.id == id))
            .ok_or_else(|| Failure(StatusCode::NOT_FOUND, "没有找到该工序页。".into()))
    }

    async fn open(&self, product: &str, page: &str) -> Result<Location, Failure> {
        if let Some(current) = self.workspace.latest(product, page).await? {
            return Ok(current);
        }
        let _writer = self.writes[&(product.into(), page.into())].lock().await;
        if let Some(current) = self.workspace.latest(product, page).await? {
            return Ok(current);
        }
        Ok(self.workspace.compile(product, page, 0, vec![]).await?)
    }
}

struct Failure(StatusCode, String);

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        eprintln!("SOP Studio: {error}");
        if error.kind() == io::ErrorKind::TimedOut {
            return Self(StatusCode::GATEWAY_TIMEOUT, error.to_string());
        }
        if error.kind() == io::ErrorKind::AlreadyExists {
            return Self(StatusCode::CONFLICT, error.to_string());
        }
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "工序页未能生成或读取，原草稿未被替换。请查看本地服务日志。".into(),
        )
    }
}

impl From<JsonRejection> for Failure {
    fn from(error: JsonRejection) -> Self {
        Self(error.status(), "请求内容无效。".into())
    }
}

#[derive(Serialize)]
struct PageDetails {
    #[serde(flatten)]
    page: PageInfo,
    steps: Vec<String>,
    params: Vec<String>,
    self_checks: Vec<String>,
    mutual_checks: Vec<String>,
    source: Source,
    panels: Vec<Panel>,
    revision: u32,
    preview_url: String,
    baseline_url: String,
    draft_url: String,
}

fn details(product: &str, page: &Page, revision: u32) -> Json<PageDetails> {
    let base = format!("{API}/products/{product}/pages/{}/artifacts", page.info.id);
    Json(PageDetails {
        page: page.info.clone(),
        steps: page.steps.clone(),
        params: page.params.clone(),
        self_checks: page.self_checks.clone(),
        mutual_checks: page.mutual_checks.clone(),
        source: page.source.clone(),
        panels: page.panels.clone(),
        revision,
        preview_url: format!("{base}/{revision}/preview.html"),
        baseline_url: format!("{base}/0/preview.html"),
        draft_url: format!("{base}/{revision}/draft.xlsx"),
    })
}

async fn products(State(state): State<Server>) -> Json<serde_json::Value> {
    Json(json!({ "products": state.products.iter().map(Product::info).collect::<Vec<_>>() }))
}

async fn page(
    State(state): State<Server>,
    Path((product, id)): Path<(String, String)>,
) -> Result<Json<PageDetails>, Failure> {
    let page = state.find(&product, &id)?;
    let current = state.open(&product, &id).await?;
    Ok(details(&product, page, current.number))
}

#[derive(Clone, Serialize)]
struct Proposal {
    id: String,
    revision: u32,
    panel: usize,
    description: String,
    from: String,
    to: String,
}

#[derive(Deserialize)]
struct Message {
    message: String,
    revision: u32,
}

#[derive(Serialize)]
struct Reply {
    reply: String,
    source: Source,
    #[serde(skip_serializing_if = "Option::is_none")]
    proposal: Option<Proposal>,
}

async fn chat(
    State(state): State<Server>,
    Path((product, id)): Path<(String, String)>,
    body: Result<Json<Message>, JsonRejection>,
) -> Result<Json<Reply>, Failure> {
    let page = state.find(&product, &id)?;
    let Json(body) = body?;
    let prompt = body.message.trim();
    if prompt.is_empty() || prompt.chars().count() > 1000 {
        return Err(Failure(
            StatusCode::BAD_REQUEST,
            "请输入 1 到 1000 字。".into(),
        ));
    }
    let mut proposal = None;
    let reply = match intent(prompt) {
        Request::Parameters => section("工艺参数", &page.params),
        Request::SelfCheck => section("自检要求", &page.self_checks),
        Request::MutualCheck => section("互检要求", &page.mutual_checks),
        Request::Steps => section("作业步骤", &page.steps),
        Request::Review => [
            section("工艺参数", &page.params),
            section("互检要求", &page.mutual_checks),
            section("自检要求", &page.self_checks),
        ].join("\n\n"),
        Request::Unsupported => "我可以查询当前工序的步骤、工艺参数、互检和自检，也可以提议重排标注。工艺值和签核不会通过对话修改。".into(),
        Request::Reflow => {
            let current = state.open(&product, &id).await?;
            if body.revision != current.number {
                return Err(stale_revision());
            }
            match page.panels.iter().filter(|panel| panel.callouts > 0).find(|panel| {
                !current.data.reflowed_panels.contains(&panel.index)
            }) {
                None if page.panels.iter().any(|panel| panel.callouts > 0) => {
                    "当前工序的可编辑标注已经重排。".into()
                }
                None => "当前工序没有可重排的引线标注。".into(),
                Some(panel) => {
                    let mut pending = state.pending.lock().await;
                    let key = (product.clone(), id.clone());
                    let next = match pending.get(&key).filter(|p| p.revision == current.number) {
                        Some(existing) => existing.clone(),
                        None => {
                            let new = Proposal {
                                id: Uuid::new_v4().to_string(), revision: current.number, panel: panel.index,
                                description: format!("重排第 {} 张图的 {} 条标注", panel.index + 1, panel.callouts),
                                from: "沿用受控基线的标注框位置。".into(),
                                to: "重新排列标注框；保留零件锚点和文字，重新检查引线交叉与图框边界。".into(),
                            };
                            pending.insert(key, new.clone());
                            new
                        }
                    };
                    proposal = Some(next);
                    "已准备布局提案。采纳后只重新编译本工序的预览和工作簿草稿。".into()
                }
            }
        }
    };
    Ok(Json(Reply {
        reply,
        source: page.source.clone(),
        proposal,
    }))
}

#[derive(Deserialize)]
struct Adoption {
    proposal_id: String,
    revision: u32,
}

fn stale_revision() -> Failure {
    Failure(
        StatusCode::CONFLICT,
        "草稿已更新，请重新载入工序后核对提案。".into(),
    )
}

async fn adopt(
    State(state): State<Server>,
    Path((product, id)): Path<(String, String)>,
    body: Result<Json<Adoption>, JsonRejection>,
) -> Result<Json<PageDetails>, Failure> {
    let page = state.find(&product, &id)?;
    let Json(body) = body?;
    let key = (product.clone(), id.clone());
    let _writer = state.writes[&key].lock().await;
    let pending = state.pending.lock().await.get(&key).cloned();
    let current = state.workspace.latest(&product, &id).await?;
    let (Some(proposal), Some(current)) = (pending, current) else {
        return Err(Failure(
            StatusCode::CONFLICT,
            "提案已失效，请重新生成。".into(),
        ));
    };
    if proposal.id != body.proposal_id
        || proposal.revision != current.number
        || body.revision != current.number
    {
        return Err(stale_revision());
    }
    let number = current
        .number
        .checked_add(1)
        .ok_or_else(|| Failure(StatusCode::CONFLICT, "草稿版本已用尽。".into()))?;
    let mut panels = current.data.reflowed_panels;
    panels.push(proposal.panel);
    panels.sort_unstable();
    let result = state
        .workspace
        .compile(&product, &id, number, panels)
        .await?;
    let mut pending = state.pending.lock().await;
    if pending.get(&key).is_some_and(|p| p.id == proposal.id) {
        pending.remove(&key);
    }
    Ok(details(&product, page, result.number))
}

fn file_name(value: &str) -> bool {
    value != "."
        && value != ".."
        && !value.contains(['\\', ':'])
        && FilePath::new(value)
            .file_name()
            .is_some_and(|name| name == value)
}

async fn artifact(
    State(state): State<Server>,
    Path((product, id, number, file)): Path<(String, String, u32, String)>,
) -> Result<Response, Failure> {
    state.find(&product, &id)?;
    let not_found = || Failure(StatusCode::NOT_FOUND, "没有找到该草稿文件。".into());
    let base = state.workspace.revision_dir(&product, &id, number);
    let (path, mime) = match file.as_str() {
        "preview.html" => (base.join("preview.html"), "text/html; charset=utf-8"),
        "draft.xlsx" => (
            base.join("draft.xlsx"),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        rest => {
            let name = rest
                .strip_prefix("assets/")
                .filter(|name| file_name(name))
                .ok_or_else(not_found)?;
            let mime = match FilePath::new(name).extension().and_then(|ext| ext.to_str()) {
                Some("png") => "image/png",
                Some("jpeg" | "jpg") => "image/jpeg",
                Some("webp") => "image/webp",
                _ => return Err(not_found()),
            };
            (base.join("assets").join(name), mime)
        }
    };
    let bytes = fs::read(path).await.map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            not_found()
        } else {
            error.into()
        }
    })?;
    let mut response = ([(header::CONTENT_TYPE, mime)], bytes).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if file == "preview.html" {
        headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(
            "default-src 'none'; img-src 'self' data:; style-src 'unsafe-inline'; frame-ancestors 'self'; sandbox allow-same-origin",
        ));
    } else if file == "draft.xlsx" {
        let disposition =
            format!("attachment; filename=\"SOP-{product}-{id}-draft-r{number}.xlsx\"");
        let disposition = HeaderValue::from_str(&disposition).map_err(io::Error::other)?;
        headers.insert(header::CONTENT_DISPOSITION, disposition);
    }
    Ok(response)
}

async fn index(State(state): State<Server>) -> Result<Response, Failure> {
    let bytes = fs::read(state.web.join("studio-next.html")).await?;
    Ok(([(header::CONTENT_TYPE, "text/html; charset=utf-8")], bytes).into_response())
}

async fn local_only(headers: HeaderMap, request: axum::extract::Request, next: Next) -> Response {
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());
    let host = host.and_then(|value| value.parse::<axum::http::uri::Authority>().ok());
    if !host
        .as_ref()
        .is_some_and(|h| matches!(h.host(), "127.0.0.1" | "localhost"))
    {
        return Failure(StatusCode::FORBIDDEN, "工作台仅接受本机访问。".into()).into_response();
    }
    next.run(request).await
}

fn workspace_directory(root: &FilePath, name: &str) -> io::Result<PathBuf> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "草稿工作区名只能包含 1 到 64 个英文字母、数字、横线或下划线",
        ));
    }
    let mut path = root.to_path_buf();
    for part in [".scratch", "studio-next", name] {
        path.push(part);
        match std::fs::create_dir(&path) {
            Ok(()) => (),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error),
        }
        if path.canonicalize()? != path {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "草稿工作区不能通过链接指向其他目录",
            ));
        }
    }
    Ok(path)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut args = env::args_os().skip(1);
    let Some(root) = args.next().map(PathBuf::from) else {
        return Err("用法：sop-studio-core <Harness 仓库路径> [草稿工作区名]".into());
    };
    let root = root.canonicalize()?;
    let name = args.next().unwrap_or_else(|| "default".into());
    let storage = workspace_directory(&root, name.to_str().unwrap_or_default())?;
    let workspace_lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(storage.join("workspace.lock"))?;
    workspace_lock
        .try_lock()
        .map_err(|error| format!("无法锁定草稿目录 {}：{error}", storage.display()))?;
    let python = if cfg!(windows) {
        ".venv/Scripts/python.exe"
    } else {
        ".venv/bin/python"
    };
    let python = root.join(python).canonicalize()?;
    let harness = root
        .join("sop_harness/studio_workbench.py")
        .canonicalize()?;
    let web = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/web/dist-next");
    let basis = Basis::controlled(&root)?;
    let books = catalog::load(&root)?;
    let basis = basis.bind(&root, &books, &storage)?;
    let writes = books
        .iter()
        .flat_map(|book| {
            book.pages
                .iter()
                .map(move |page| ((book.id.to_owned(), page.info.id.clone()), Mutex::new(())))
        })
        .collect();
    let state = Arc::new(App {
        products: books,
        writes,
        pending: Mutex::new(BTreeMap::new()),
        workspace: Workspace {
            root: storage,
            python,
            harness,
            basis,
        },
        web: web.clone(),
    });
    let api = Router::new()
        .route("/products", get(products))
        .route("/products/{product}/pages/{page}", get(page))
        .route("/products/{product}/pages/{page}/chat", post(chat))
        .route("/products/{product}/pages/{page}/adopt", post(adopt))
        .route(
            "/products/{product}/pages/{page}/artifacts/{revision}/{*file}",
            get(artifact),
        )
        .layer(DefaultBodyLimit::max(8192));
    let app = Router::new()
        .nest(API, api)
        .route("/", get(index))
        .route_service("/favicon.svg", ServeFile::new(web.join("favicon.svg")))
        .nest_service("/assets", ServeDir::new(web.join("assets")))
        .layer(middleware::from_fn(local_only))
        .with_state(state);
    let port = env::var("SOP_STUDIO_V2_PORT").map_or(Ok(3792), |port| port.parse::<u16>())?;
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    println!("SOP Studio · http://{}", listener.local_addr()?);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    drop(workspace_lock);
    Ok(())
}
