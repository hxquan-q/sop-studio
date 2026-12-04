//! ACP 客户端：启动 `rebon --acp`，完成一轮提问。
//!
//! 每行一条 JSON-RPC。我方依次发 `initialize`、`session/new`、`session/prompt`，
//! 期间 Rebon 会发来 `session/update` 通知和 `session/request_permission` 请求；
//! 许可只放行 [`LOOKUP_TOOL`]，其余一律拒绝。

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::oneshot;

use crate::profile::Profile;
use crate::{AgentError, LOOKUP_TOOL};

/// 交给 Rebon 挂载的 MCP 服务（stdio）。
#[derive(Debug, Clone)]
pub struct McpServer {
    pub name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
}

/// 一轮问答的结果。
#[derive(Debug, Default)]
pub struct Turn {
    /// 模型回复全文。
    pub text: String,
    pub stop_reason: String,
    /// 获准调用的工具。
    pub allowed: Vec<String>,
    /// 被拒绝的工具许可请求。
    pub denied: Vec<String>,
    /// 收到的每一行原文，写进本次记录目录。
    pub transcript: Vec<String>,
}

/// 在档案里启动 Rebon，问一轮，收尾并把记录写进 `run_dir`。`cancel` 收到信号时
/// 立即结束；发送端被丢弃不算取消。
pub async fn run(
    exe: &Path,
    profile: &Profile,
    run_dir: &Path,
    mcp: &McpServer,
    prompt: Vec<Value>,
    timeout: Duration,
    cancel: oneshot::Receiver<()>,
) -> Result<Turn, AgentError> {
    let stderr = std::fs::File::create(run_dir.join("stderr.log"))?;
    let mut command = Command::new(exe);
    command
        .arg("--acp")
        .current_dir(&profile.work)
        .env_clear()
        .envs(child_env(profile, LOOKUP_TOOL))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(stderr))
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    let mut child = command
        .spawn()
        .map_err(|e| AgentError::Protocol(format!("无法启动 {}：{e}", exe.display())))?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        kill_tree(&mut child).await;
        return Err(AgentError::Protocol("拿不到 Rebon 的输入输出".to_owned()));
    };

    let mut turn = Turn::default();
    let outcome = bounded(
        converse(
            BufReader::new(stdout),
            &mut stdin,
            &profile.work,
            mcp,
            prompt,
            &mut turn,
        ),
        timeout,
        cancel,
    )
    .await;
    // Rebon 正常退出时不收它起的 MCP 宿主，所以一轮结束就趁父进程还在整棵结束。
    kill_tree(&mut child).await;
    std::fs::write(run_dir.join("acp.jsonl"), turn.transcript.join("\n"))?;
    outcome.map(|()| turn)
}

/// 对话结束、超时、被取消，以先到者为准。
async fn bounded(
    conversation: impl Future<Output = Result<(), AgentError>>,
    timeout: Duration,
    cancel: oneshot::Receiver<()>,
) -> Result<(), AgentError> {
    let cancelled = async {
        if cancel.await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        done = conversation => done,
        () = tokio::time::sleep(timeout) => Err(AgentError::Timeout(timeout.as_secs())),
        () = cancelled => Err(AgentError::Cancelled),
    }
}

/// 子进程只拿到系统必需的变量；主目录、临时目录和 Rebon 配置都指向档案。`allow` 是放行的
/// 工具全名，逗号分隔，不能为空。
pub(crate) fn child_env(profile: &Profile, allow: &str) -> Vec<(String, String)> {
    let mut env = Vec::new();
    for key in ["SystemRoot", "WINDIR", "ComSpec", "PATHEXT"] {
        if let Ok(value) = std::env::var(key) {
            env.push((key.to_owned(), value));
        }
    }
    if let Ok(root) = std::env::var("SystemRoot") {
        let path = [
            format!(r"{root}\System32"),
            root.clone(),
            format!(r"{root}\System32\WindowsPowerShell\v1.0"),
        ]
        .join(";");
        env.push(("PATH".to_owned(), path));
    }
    // 模型提供方可能要走代理；本机的提供方和 MCP 宿主不走。
    for key in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        if let Ok(value) = std::env::var(key) {
            env.push((key.to_owned(), value));
        }
    }
    let mut no_proxy = std::env::var("NO_PROXY")
        .or_else(|_| std::env::var("no_proxy"))
        .unwrap_or_default();
    for host in ["127.0.0.1", "localhost"] {
        if !no_proxy.split(',').any(|h| h.trim() == host) {
            if !no_proxy.is_empty() {
                no_proxy.push(',');
            }
            no_proxy.push_str(host);
        }
    }
    env.push(("NO_PROXY".to_owned(), no_proxy.clone()));
    env.push(("no_proxy".to_owned(), no_proxy));
    let dir = |p: &Path| p.to_string_lossy().into_owned();
    env.extend([
        ("HOME".to_owned(), dir(&profile.home)),
        ("USERPROFILE".to_owned(), dir(&profile.home)),
        ("APPDATA".to_owned(), dir(&profile.appdata())),
        ("LOCALAPPDATA".to_owned(), dir(&profile.local_appdata())),
        ("TEMP".to_owned(), dir(&profile.tmp)),
        ("TMP".to_owned(), dir(&profile.tmp)),
        ("REBON_CONFIG_DIR".to_owned(), dir(&profile.config)),
        ("REBON_ALLOW_TOOLS".to_owned(), allow.to_owned()),
        ("REBON_DISABLE_AUTO_MEMORY".to_owned(), "1".to_owned()),
        // 万一仍去查模型参数表，指向本机不监听的端口，而不是 reboncode.ai。
        (
            "REBON_MODEL_TABLE_URL".to_owned(),
            "http://127.0.0.1:9/models".to_owned(),
        ),
    ]);
    env
}

/// 桌面应用里启动子进程时不弹控制台窗口。
#[cfg(windows)]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Rebon 会再起 MCP 宿主和 MCP 服务，只杀父进程会留下它们。
pub(crate) async fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .await;
    }
    let _ = child.start_kill();
    let _ = child.wait().await;
}

/// 工具许可的答复：放行只选 `allow_once`，否则选 `reject_once`，从不选“总是允许”。
/// 先按 `kind` 找，再按 `optionId` 找，都没有就取消。
pub(crate) fn choose_option(options: &Value, allow: bool) -> Value {
    let wanted = if allow { "allow_once" } else { "reject_once" };
    let option = options.as_array().and_then(|options| {
        options
            .iter()
            .find(|o| o["kind"] == wanted)
            .or_else(|| options.iter().find(|o| o["optionId"] == wanted))
            .and_then(|o| o["optionId"].as_str())
    });
    match option {
        Some(id) => json!({"outcome": {"outcome": "selected", "optionId": id}}),
        None => json!({"outcome": {"outcome": "cancelled"}}),
    }
}

/// 在给定的读写端上完成一轮 ACP 问答。
pub(crate) async fn converse<R, W>(
    reader: R,
    writer: &mut W,
    cwd: &Path,
    mcp: &McpServer,
    prompt: Vec<Value>,
    turn: &mut Turn,
) -> Result<(), AgentError>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut conn = Connection {
        reader,
        writer,
        turn,
    };
    conn.request(
        1,
        "initialize",
        json!({"protocolVersion": 1, "clientCapabilities": {}}),
    )
    .await?;
    let session = conn
        .request(
            2,
            "session/new",
            json!({
                "cwd": cwd.to_string_lossy(),
                "mcpServers": [{
                    "name": mcp.name,
                    "command": mcp.command.to_string_lossy(),
                    "args": mcp.args,
                    "env": [],
                }],
            }),
        )
        .await?;
    let session_id = session["sessionId"]
        .as_str()
        .ok_or_else(|| AgentError::Protocol("session/new 没有返回 sessionId".to_owned()))?
        .to_owned();
    let done = conn
        .request(
            3,
            "session/prompt",
            json!({"sessionId": session_id, "prompt": prompt}),
        )
        .await?;
    conn.turn.stop_reason = done["stopReason"].as_str().unwrap_or_default().to_owned();
    conn.send(&json!({
        "jsonrpc": "2.0",
        "method": "session/cancel",
        "params": {"sessionId": session_id},
    }))
    .await?;
    Ok(())
}

struct Connection<'a, R, W> {
    reader: R,
    writer: &'a mut W,
    turn: &'a mut Turn,
}

impl<R, W> Connection<'_, R, W>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    async fn send(&mut self, message: &Value) -> Result<(), AgentError> {
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        self.writer.write_all(&line).await?;
        self.writer.flush().await?;
        Ok(())
    }

    /// 发出请求并处理期间收到的消息，直到对应 id 的结果返回。
    async fn request(&mut self, id: u64, method: &str, params: Value) -> Result<Value, AgentError> {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await?;
        let mut line = String::new();
        loop {
            line.clear();
            if self.reader.read_line(&mut line).await? == 0 {
                return Err(AgentError::Protocol(format!(
                    "Rebon 在 {method} 完成前退出，详见本次记录的 stderr.log"
                )));
            }
            let text = line.trim();
            if text.is_empty() {
                continue;
            }
            self.turn.transcript.push(text.to_owned());
            let Ok(message) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            match (message.get("method"), message.get("id")) {
                (Some(m), Some(their_id)) => {
                    let reply = self.answer(m.as_str().unwrap_or_default(), &message["params"]);
                    let reply = match reply {
                        Ok(result) => json!({"jsonrpc": "2.0", "id": their_id, "result": result}),
                        Err(text) => json!({"jsonrpc": "2.0", "id": their_id,
                                            "error": {"code": -32601, "message": text}}),
                    };
                    self.send(&reply).await?;
                }
                (Some(m), None) => self.notice(m.as_str().unwrap_or_default(), &message["params"]),
                (None, Some(their_id)) if their_id.as_u64() == Some(id) => {
                    if let Some(error) = message.get("error") {
                        return Err(AgentError::Protocol(format!(
                            "{method} 失败：{}",
                            error["message"].as_str().unwrap_or("未说明原因")
                        )));
                    }
                    return Ok(message["result"].clone());
                }
                _ => {}
            }
        }
    }

    /// Rebon 发来的请求。只处理工具许可；文件读写、终端等能力我方没有声明。
    fn answer(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        if method != "session/request_permission" {
            return Err(format!("不支持 {method}"));
        }
        let tool = params["toolName"].as_str().unwrap_or_default().to_owned();
        let allow = tool == LOOKUP_TOOL;
        if allow {
            self.turn.allowed.push(tool);
        } else {
            self.turn.denied.push(tool);
        }
        Ok(choose_option(&params["options"], allow))
    }

    fn notice(&mut self, method: &str, params: &Value) {
        let update = &params["update"];
        if method == "session/update"
            && update["sessionUpdate"] == "agent_message_chunk"
            && update["content"]["type"] == "text"
        {
            self.turn
                .text
                .push_str(update["content"]["text"].as_str().unwrap_or_default());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{BufReader, duplex};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// 假 Rebon：按实测的消息顺序回应，先请求两次工具许可，再回一段文字。
    async fn fake_agent(
        stream: tokio::io::DuplexStream,
    ) -> Result<Vec<Value>, Box<dyn std::error::Error + Send + Sync>> {
        let (read, mut write) = tokio::io::split(stream);
        let mut lines = BufReader::new(read).lines();
        let mut seen = Vec::new();
        let out = |v: Value| format!("{v}\n");
        while let Some(line) = lines.next_line().await? {
            let msg: Value = serde_json::from_str(&line)?;
            seen.push(msg.clone());
            match msg["method"].as_str() {
                Some("initialize") => {
                    write
                        .write_all(
                            out(json!({"jsonrpc":"2.0","id":1,
                        "result":{"protocolVersion":1,"agentInfo":{"name":"fake"}}}))
                            .as_bytes(),
                        )
                        .await?;
                }
                Some("session/new") => {
                    write
                        .write_all(
                            out(json!({"jsonrpc":"2.0","id":2,
                        "result":{"sessionId":"s1"}}))
                            .as_bytes(),
                        )
                        .await?;
                }
                Some("session/prompt") => {
                    for (n, tool) in [(1, LOOKUP_TOOL), (2, "mcp__studio__ping")] {
                        write
                            .write_all(
                                out(json!({"jsonrpc":"2.0","id":n,
                            "method":"session/request_permission","params":{
                            "sessionId":"s1","toolName":tool,"options":[
                            {"kind":"allow_once","name":"允许","optionId":"allow_once"},
                            {"kind":"reject_once","name":"拒绝","optionId":"reject_once"}]}}))
                                .as_bytes(),
                            )
                            .await?;
                        let reply = lines.next_line().await?.unwrap_or_default();
                        seen.push(serde_json::from_str(&reply)?);
                    }
                    write
                        .write_all(
                            out(json!({"jsonrpc":"2.0","id":9,"method":"fs/read_text_file",
                        "params":{"path":"C:/x"}}))
                            .as_bytes(),
                        )
                        .await?;
                    let reply = lines.next_line().await?.unwrap_or_default();
                    seen.push(serde_json::from_str(&reply)?);
                    for chunk in ["依据如下", "。"] {
                        write.write_all(out(json!({"jsonrpc":"2.0","method":"session/update",
                            "params":{"sessionId":"s1","update":{"sessionUpdate":"agent_message_chunk",
                            "content":{"type":"text","text":chunk}}}})).as_bytes()).await?;
                    }
                    write
                        .write_all(
                            out(json!({"jsonrpc":"2.0","id":3,
                        "result":{"stopReason":"end_turn"}}))
                            .as_bytes(),
                        )
                        .await?;
                }
                Some("session/cancel") => break,
                _ => {}
            }
        }
        Ok(seen)
    }

    #[tokio::test]
    async fn allows_only_lookup_and_collects_text() -> TestResult {
        let (ours, theirs) = duplex(64 * 1024);
        let agent = tokio::spawn(fake_agent(theirs));
        let (read, mut write) = tokio::io::split(ours);
        let mcp = McpServer {
            name: "studio".into(),
            command: PathBuf::from("sop"),
            args: vec!["mcp-lookup".into()],
        };
        let mut turn = Turn::default();
        converse(
            BufReader::new(read),
            &mut write,
            Path::new("work"),
            &mcp,
            vec![json!({"type":"text","text":"问"})],
            &mut turn,
        )
        .await?;
        drop(write);
        let seen = agent.await?.map_err(|e| e.to_string())?;

        assert_eq!(turn.text, "依据如下。");
        assert_eq!(turn.stop_reason, "end_turn");
        assert_eq!(turn.allowed, [LOOKUP_TOOL]);
        assert_eq!(turn.denied, ["mcp__studio__ping"]);
        let replies: Vec<&Value> = seen.iter().filter(|m| m.get("method").is_none()).collect();
        assert_eq!(replies[0]["result"]["outcome"]["optionId"], "allow_once");
        assert_eq!(replies[1]["result"]["outcome"]["optionId"], "reject_once");
        assert_eq!(replies[2]["error"]["code"], -32601, "未声明的能力一律拒绝");
        assert_eq!(seen[1]["params"]["mcpServers"][0]["args"][0], "mcp-lookup");
        Ok(())
    }

    /// 假 Rebon 收下提问后不再回复：取消立即生效，没有取消就等到超时。
    #[tokio::test]
    async fn cancel_and_timeout_stop_a_silent_agent() -> TestResult {
        let mcp = McpServer {
            name: "studio".into(),
            command: PathBuf::from("sop"),
            args: Vec::new(),
        };
        for cancel_it in [true, false] {
            let (ours, theirs) = duplex(64 * 1024);
            let (read, mut write) = tokio::io::split(ours);
            let mut turn = Turn::default();
            let (tx, rx) = oneshot::channel();
            let conversation = converse(
                BufReader::new(read),
                &mut write,
                Path::new("work"),
                &mcp,
                vec![json!({"type":"text","text":"问"})],
                &mut turn,
            );
            let limit = if cancel_it {
                Duration::from_secs(60)
            } else {
                Duration::from_millis(50)
            };
            let stop = async {
                if cancel_it {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    let _ = tx.send(());
                } else {
                    drop(tx);
                }
            };
            let (outcome, ()) = tokio::join!(bounded(conversation, limit, rx), stop);
            if cancel_it {
                assert!(matches!(outcome, Err(AgentError::Cancelled)));
            } else {
                assert!(matches!(outcome, Err(AgentError::Timeout(_))));
            }
            drop(theirs);
        }
        Ok(())
    }
}
