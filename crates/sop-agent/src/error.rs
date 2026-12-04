use thiserror::Error;

/// Agent 一次提问可能的失败。人工编审不受这些错误影响。
#[derive(Debug, Error)]
pub enum AgentError {
    /// 档案目录或其上级放了 Rebon 会自动读取的指令文件。
    #[error("Agent 工作目录不安全：{0}")]
    Unsafe(String),
    /// 还没配置模型提供方，或配置不完整。
    #[error("Agent 尚未配置：{0}")]
    Config(String),
    #[error("读写 Agent 档案失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("Agent 数据格式错误：{0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Store(#[from] sop_store::StoreError),
    /// Rebon 返回错误或提前退出。
    #[error("Rebon 通信失败：{0}")]
    Protocol(String),
    /// Rebon 对请求回了错误，多为模型服务出错（限流、密钥无效、连不上），原文照录。
    #[error("{0}")]
    Rejected(String),
    #[error("Agent 超过 {0} 秒未答复，已停止")]
    Timeout(u64),
    /// 工程师取消了这一轮。
    #[error("已取消本次提问")]
    Cancelled,
    /// 回复里找不到可用的建议。
    #[error("Agent 的回复无法使用：{0}")]
    Reply(String),
}
