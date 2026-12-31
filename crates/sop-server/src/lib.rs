//! 本机 HTTP 接口。界面通过 `/api` 打开项目文件夹、读写存储、生成和回收工作簿、确认、署名、
//! 处理修改建议和工序页评论，在对话里给内置 Agent 派活；其余路径交给界面文件。
//! 只接受本机地址发来的请求，跨站提交一律拒绝。

mod api;
mod assets;
mod bom_export;
mod bom_figures;
mod bom_near;
mod bom_reviews;
mod chat_api;
mod comments;
mod error;
mod folders;
mod imports;
mod layouts;
mod mcp;
mod renders;
mod routes;
mod runtime;
mod viewer;

pub use api::{
    AnswerRequest, ByRequest, ChatSettingsPatch, ConfirmRequest, ConversationOverview,
    ConversationPatch, ConversationView, DecisionRequest, DiscoveredModels, ErrorBody,
    ImportRequest, NewConversation, SendRequest, SignRequest,
};
pub use assets::{Asset, DirAssets, WebAssets};
pub use bom_export::{bom_plan_error, export_bom_views, plan_bom_view, plan_bom_viewbook};
pub use bom_figures::{BomFigures, draw_bom_rows};
pub use bom_near::{NearTarget, list_bom_neighbours};
pub use error::ApiError;
pub use imports::{ImportJob, ImportState};
pub use mcp::cad_preview::bom_views::{
    MAX_ROWS as MAX_FIGURE_ROWS, difference_text as bom_difference_text,
};
pub use mcp::{SeatRole, TOKEN_HEADER};
pub use renders::{RenderFailureCode, RenderJob, RenderJobState, RenderStatus, ViewOrder};
pub use routes::{AppState, router};
pub use runtime::ChatConfig;
pub use sop_agent::{ProviderDraft, RebonLauncher};
pub use sop_render::pinned_solidcraft;

/// 在已绑定的地址上提供服务，直到进程退出。
pub async fn serve(listener: tokio::net::TcpListener, app: axum::Router) -> std::io::Result<()> {
    axum::serve(listener, app).await
}
