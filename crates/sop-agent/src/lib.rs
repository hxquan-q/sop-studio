//! 让 Rebon 就一张工序页回答工程师的问题，并给出可拒绝的修改建议或配方草案。
//!
//! 流程：[`context`] 从存储整理页面事实、可改字段、配图和本页此前的问答；
//! [`ask`] 在应用专属档案里隔离启动 `rebon --acp`，只挂本应用的只读查询工具
//! `lookup`，按白名单回答工具许可请求，再从回复末尾的 JSON 解析出 [`Reply`]：
//! 单个位置的建议、整道工序的配方草案或拒答。是否采用由工程师决定；Agent 不写
//! 配方、不签署、不导出。

mod acp;
mod connection;
mod context;
mod error;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
mod lookup;
mod profile;
mod prompt;
mod session;
mod settings;

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub use connection::test_connection;
pub use context::{AskContext, HistoryEntry, ImageInput, context};
pub use error::AgentError;
pub use lookup::{Fact, Facts, serve_lookup};
pub use profile::Profile;
pub use prompt::{Reply, parse_reply};
pub use session::{
    AgentProcess, AgentSpec, AgentUpdate, LaunchSpec, Launched, Launcher, RebonLauncher,
    STUDIO_TOOL_PREFIX, Steered, StopReason, TOKEN_HEADER, UpdateSink,
};
pub use settings::{ProviderDraft, Settings, StoredProvider};

use tokio::sync::oneshot;

/// 唯一放行的工具：本应用的只读查询。
pub const LOOKUP_TOOL: &str = "mcp__studio__lookup";

/// 建议的作者名，与工程师署名区分。
pub const AGENT_AUTHOR: &str = "Agent";

/// 运行 Agent 所需的固定路径。
#[derive(Debug, Clone)]
pub struct AgentConfig {
    /// 已验证的 `rebon.exe`。
    pub rebon_exe: PathBuf,
    /// 应用专属档案目录，见 [`Profile`]。
    pub profile_dir: PathBuf,
    /// 提供 `lookup` 的程序，通常是当前可执行文件。
    pub lookup_command: PathBuf,
    /// 放在事实文件路径之前的参数，如 `["mcp-lookup"]`。
    pub lookup_args: Vec<String>,
    /// 一次提问的总时限。
    pub timeout: Duration,
}

/// 界面就一张工序页向 Agent 提的问题。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AgentTurnRequest {
    pub page_id: String,
    pub question: String,
}

/// 一轮问答的结果。
#[derive(Debug)]
pub struct Answer {
    /// 模型回复全文。
    pub text: String,
    /// 获准调用的工具。
    pub allowed: Vec<String>,
    /// 被拒绝的工具许可请求。
    pub denied: Vec<String>,
    /// 回复末尾的结论；格式不对时是原因，正文仍可展示。
    pub reply: Result<Reply, String>,
}

/// 用整理好的页面事实问一次 Agent。`cancel` 收到信号时结束本轮并返回
/// [`AgentError::Cancelled`]。
pub async fn ask(
    config: &AgentConfig,
    ctx: &AskContext,
    question: &str,
    cancel: oneshot::Receiver<()>,
) -> Result<Answer, AgentError> {
    let profile = Profile::prepare(&config.profile_dir)?;
    let run_dir = profile.new_run()?;
    let facts_path = run_dir.join("facts.json");
    std::fs::write(&facts_path, serde_json::to_vec(&ctx.facts)?)?;

    let mut args = config.lookup_args.clone();
    args.push(facts_path.to_string_lossy().into_owned());
    let lookup = acp::McpServer {
        name: "studio".to_owned(),
        command: config.lookup_command.clone(),
        args,
    };
    let prompt = prompt::build(ctx, question);
    let turn = acp::run(
        &config.rebon_exe,
        &profile,
        &run_dir,
        &lookup,
        prompt,
        config.timeout,
        cancel,
    )
    .await?;
    let reply = prompt::parse_reply(ctx, &turn.text).map_err(|e| e.to_string());
    Ok(Answer {
        text: turn.text,
        allowed: turn.allowed,
        denied: turn.denied,
        reply,
    })
}
