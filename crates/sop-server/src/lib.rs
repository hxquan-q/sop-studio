//! 本机 HTTP 接口。界面通过 `/api` 新建项目、读写存储、生成和回收工作簿、确认、署名、
//! 与 Agent 逐页问答和处理修改建议，在对话里给内置 Agent 派活；其余路径交给界面文件。
//! 只接受本机地址发来的请求，跨站提交一律拒绝。

mod agent_turns;
mod api;
mod assets;
mod chat_api;
mod error;
mod imports;
mod mcp;
mod renders;
mod routes;
mod runtime;

pub use api::{
    AgentStatus, AnswerRequest, ByRequest, ChatSettingsPatch, ConfirmRequest, ConversationPatch,
    ConversationView, DecisionRequest, ErrorBody, ImportRequest, NewConversation, SendRequest,
    SignRequest,
};
pub use assets::{Asset, DirAssets, WebAssets};
pub use error::ApiError;
pub use imports::{ImportJob, ImportState};
pub use mcp::{SeatRole, TOKEN_HEADER};
pub use renders::{RenderJob, RenderJobState, RenderStatus, ViewOrder};
pub use routes::{AppState, router};
pub use runtime::ChatConfig;
pub use sop_agent::{AgentConfig, AgentTurnRequest, ProviderDraft, RebonLauncher};
pub use sop_store::{AgentTurn, TurnStatus};

/// 在已绑定的地址上提供服务，直到进程退出。
pub async fn serve(listener: tokio::net::TcpListener, app: axum::Router) -> std::io::Result<()> {
    axum::serve(listener, app).await
}
