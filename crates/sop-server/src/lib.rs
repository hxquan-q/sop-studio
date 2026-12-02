//! 本机 HTTP 接口。界面通过 `/api` 读写存储、生成和回收工作簿、确认、署名和处理
//! 修改建议；其余路径交给界面文件。只接受本机地址发来的请求，跨站提交一律拒绝。

mod api;
mod assets;
mod error;
mod routes;

pub use api::{
    AgentStatus, ConfirmRequest, DecisionRequest, ErrorBody, ImportRequest, SignRequest,
};
pub use assets::{Asset, DirAssets, WebAssets};
pub use error::ApiError;
pub use routes::{AppState, router};
pub use sop_agent::AgentConfig;

/// 在已绑定的地址上提供服务，直到进程退出。
pub async fn serve(listener: tokio::net::TcpListener, app: axum::Router) -> std::io::Result<()> {
    axum::serve(listener, app).await
}
