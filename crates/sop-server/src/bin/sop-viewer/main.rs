//! 独立只读查看器，不打开 Studio 存储，也不注册项目写入路由。
mod preview;

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, Multipart, Path, Request, State};
use axum::http::{Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use sop_model::ViewerAssembly;
use sop_server::{DirAssets, WebAssets};
use tokio::sync::{Mutex, RwLock};

struct App {
    engine: preview::Engine,
    assets: DirAssets,
    importing: Arc<Mutex<()>>,
    active: RwLock<Option<String>>,
}

type Error = (StatusCode, String);
fn failed(e: impl std::fmt::Display) -> Error {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

async fn import(
    State(app): State<Arc<App>>,
    mut form: Multipart,
) -> Result<Json<ViewerAssembly>, Error> {
    let guard = app
        .importing
        .clone()
        .try_lock_owned()
        .map_err(|_| (StatusCode::CONFLICT, "正在导入另一份装配".to_owned()))?;
    let temp = tempfile::tempdir().map_err(failed)?;
    let mut step = None;
    let mut bom = None;
    let invalid = || {
        (
            StatusCode::BAD_REQUEST,
            "请选择一份 STEP 和一份生产物料清单（XLS 或 XLSX）".to_owned(),
        )
    };
    while let Some(mut field) = form.next_field().await.map_err(|_| invalid())? {
        let extension = field
            .file_name()
            .and_then(|name| name.rsplit_once('.'))
            .map(|(_, ext)| ext.to_ascii_lowercase());
        let slot = match (field.name(), extension.as_deref()) {
            (Some("step"), Some("stp" | "step")) if step.is_none() => {
                step.insert(temp.path().join("assembly.step"))
            }
            (Some("bom"), Some(ext @ ("xls" | "xlsx"))) if bom.is_none() => {
                bom.insert(temp.path().join(format!("bom.{ext}")))
            }
            _ => return Err(invalid()),
        };
        let mut file = tokio::fs::File::create(slot).await.map_err(failed)?;
        use tokio::io::AsyncWriteExt;
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|e| (e.status(), e.to_string()))?
        {
            file.write_all(&chunk).await.map_err(failed)?;
        }
        file.flush().await.map_err(failed)?;
    }
    let (Some(step), Some(bom)) = (step, bom) else {
        return Err(invalid());
    };
    let worker = app.clone();
    let result = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let _temp = temp;
        worker.engine.import(&step, &bom)
    })
    .await
    .map_err(failed)?
    .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))?;
    *app.active.write().await = Some(result.model.clone());
    Ok(Json(result))
}

async fn model(State(app): State<Arc<App>>, Path(key): Path<String>) -> Result<Response, Error> {
    if app.active.read().await.as_ref() != Some(&format!("/model/{key}")) {
        return Err((StatusCode::NOT_FOUND, "模型已切换，请重新导入".into()));
    }
    let bytes = tokio::fs::read(app.engine.cache.join(key).join("preview/model.glb"))
        .await
        .map_err(failed)?;
    Ok((
        [
            (header::CONTENT_TYPE, "model/gltf-binary"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response())
}

async fn asset(State(app): State<Arc<App>>, uri: axum::http::Uri) -> Response {
    let path = match uri.path() {
        "/" => "viewer.html",
        path => path.trim_start_matches('/'),
    };
    match app.assets.get(path) {
        Some(a) => ([(header::CONTENT_TYPE, a.mime)], a.bytes).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn allowed(request: &Request, host: &str) -> bool {
    let headers = request.headers();
    let origin = headers.get(header::ORIGIN);
    headers.get(header::HOST).is_some_and(|h| h == host)
        && (origin.is_some_and(|o| o == &format!("http://{host}"))
            || (origin.is_none() && request.method() != Method::POST))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let root = std::env::current_exe()?
        .parent()
        .ok_or("无法确定程序目录")?
        .to_owned();
    let cache = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("未找到本机应用目录")?)
        .join("SopViewer");
    let engine = preview::Engine::open(root.join("solidcraft-cli.exe"), cache)?;
    let assets = DirAssets(root.join("web"));
    if assets.get("viewer.html").is_none() {
        return Err("查看器缺少 web/viewer.html".into());
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:5197").await?;
    let host = listener.local_addr()?.to_string();
    let url = format!("http://{host}/");
    let router = Router::new()
        .route("/", get(asset))
        .route("/assets/{name}", get(asset))
        .route("/api/open", post(import))
        .route("/model/{key}", get(model))
        .layer(DefaultBodyLimit::max(512 * 1024 * 1024))
        .layer(middleware::from_fn(move |req: Request, next: Next| {
            let ok = allowed(&req, &host);
            async move {
                if !ok {
                    return StatusCode::FORBIDDEN.into_response();
                }
                let mut response = next.run(req).await;
                response.headers_mut().insert(
                    "cross-origin-resource-policy",
                    header::HeaderValue::from_static("same-origin"),
                );
                response
            }
        }))
        .with_state(Arc::new(App {
            engine,
            assets,
            importing: Arc::new(Mutex::new(())),
            active: RwLock::new(None),
        }));
    println!("BOM 装配查看器  {url}");
    if cfg!(windows) && !std::env::args().any(|arg| arg == "--no-open") {
        std::process::Command::new("explorer.exe")
            .arg(url)
            .spawn()?;
    }
    axum::serve(listener, router).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uploads_require_viewer_origin_and_host() -> Result<(), axum::http::Error> {
        let host = "127.0.0.1:5197";
        for (dest, origin, expected) in [
            (host, "http://127.0.0.1:5197", true),
            (host, "http://127.0.0.1:5179", false),
            ("example.org", "http://127.0.0.1:5197", false),
            (host, "null", false),
        ] {
            let request = Request::post("/api/open")
                .header(header::HOST, dest)
                .header(header::ORIGIN, origin)
                .body(axum::body::Body::empty())?;
            assert_eq!(allowed(&request, host), expected);
        }
        Ok(())
    }
}
