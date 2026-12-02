//! 让 Rebon 针对一张工序页提出一条可拒绝的修改建议。
//!
//! 流程：[`context`] 从存储整理页面事实、可改字段和配图；[`ask`] 在应用专属
//! 档案里隔离启动 `rebon --acp`，只挂本应用的只读查询工具 `lookup`，按白名单
//! 回答工具许可请求，再从回复末尾的 JSON 解析出 [`ProposalDraft`]。建议是否
//! 采纳由工程师决定；Agent 不写配方、不签署。

mod acp;
mod context;
mod error;
mod lookup;
mod profile;
mod prompt;

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub use context::{AskContext, EditableField, ImageInput, context};
pub use error::AgentError;
pub use lookup::{Fact, Facts, serve_lookup};
pub use profile::Profile;
pub use prompt::parse_reply;

use sop_store::ProposalDraft;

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

/// 界面发给 Agent 的问题。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AgentAskRequest {
    pub page_id: String,
    pub question: String,
}

/// 用整理好的页面事实问一次 Agent，返回待登记的建议。
pub async fn ask(
    config: &AgentConfig,
    ctx: &AskContext,
    question: &str,
) -> Result<ProposalDraft, AgentError> {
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
    )
    .await?;
    prompt::parse_reply(ctx, &turn.text)
}
