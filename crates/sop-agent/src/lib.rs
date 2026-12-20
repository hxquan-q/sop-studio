//! 对话 Agent 的进程层：在应用专属档案里隔离启动 `rebon --acp`，挂上 Studio 的 MCP
//! 工具，把 ACP 消息转成对话事件（[`session`]）；另管模型服务设置与连通测试。

mod acp;
mod connection;
mod error;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
mod profile;
mod session;
mod settings;

pub use connection::{fetch_model_ids, test_connection};
pub use error::AgentError;
pub use profile::Profile;
pub use session::{
    AgentProcess, AgentSpec, AgentUpdate, LaunchSpec, Launched, Launcher, RebonLauncher,
    STUDIO_TOOL_PREFIX, Steered, StopReason, TOKEN_HEADER, UpdateSink,
};
pub use settings::{ProviderDraft, Settings, SettingsUpdate, StoredProvider};
