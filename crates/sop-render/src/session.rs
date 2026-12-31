//! SolidCraft MCP 子进程：按行收发 JSON-RPC，超时或断流后整个会话作废。

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::RenderError;

/// Windows 下不弹控制台窗口。
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// stderr 只留末尾这么多字节，用于报错。
const STDERR_TAIL: usize = 4096;

pub(crate) type BodyPaths = Arc<std::collections::HashMap<String, String>>;

/// 出图用到的会话操作；单元测试用脚本化的假会话代替 SolidCraft 子进程。
pub(crate) trait Link: Send {
    /// 调用一个 MCP 工具，返回解包后的结构化结果。
    fn tool(
        &mut self,
        name: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<Value, RenderError>;

    fn is_broken(&self) -> bool;

    fn mark_broken(&mut self);

    fn body_paths(&self) -> Option<BodyPaths> {
        None
    }

    fn remember_paths(&mut self, _paths: BodyPaths) {}

    fn set_cancel(&mut self, _check: Option<Box<dyn Fn() -> bool + Send>>) {}

    /// 经 `call_command` 调用 SolidCraft 命令。
    fn command(
        &mut self,
        id: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, RenderError> {
        self.tool(
            "call_command",
            json!({ "id": id, "params": params }),
            timeout,
        )
        .map_err(|e| match e {
            RenderError::Command { message, .. } => RenderError::Command {
                name: id.to_owned(),
                message,
            },
            other => other,
        })
    }
}

pub(crate) struct Session {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<Vec<u8>>,
    stderr: Arc<Mutex<Vec<u8>>>,
    next_id: u64,
    body_paths: Option<BodyPaths>,
    broken: bool,
    cancel: Option<Box<dyn Fn() -> bool + Send>>,
}

impl Session {
    pub(crate) fn spawn(exe: &Path, allow: &[&Path]) -> Result<Self, RenderError> {
        let mut cmd = Command::new(exe);
        cmd.args(["mcp", "--headless", "--structured", "--all-tools"]);
        for path in allow {
            cmd.arg("--allow-path").arg(path);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().map_err(|e| spawn_failure(exe, e.kind()))?;
        let (Some(stdin), Some(stdout), Some(mut stderr_pipe)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(RenderError::Spawn("无法接管子进程的标准输入输出".into()));
        };

        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = buf.trim_ascii();
                        if !line.is_empty() && tx.send(line.to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });

        let stderr = Arc::new(Mutex::new(Vec::new()));
        let tail = Arc::clone(&stderr);
        thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            loop {
                match stderr_pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let mut kept = tail.lock().unwrap_or_else(|e| e.into_inner());
                        kept.extend_from_slice(&chunk[..n]);
                        let excess = kept.len().saturating_sub(STDERR_TAIL);
                        kept.drain(..excess);
                    }
                }
            }
        });

        Ok(Self {
            child,
            stdin,
            lines,
            stderr,
            next_id: 0,
            body_paths: None,
            broken: false,
            cancel: None,
        })
    }

    /// MCP 握手。
    pub(crate) fn initialize(&mut self, timeout: Duration) -> Result<(), RenderError> {
        self.request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "sop-render", "version": env!("CARGO_PKG_VERSION") },
            }),
            timeout,
            None,
        )?;
        self.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} }))
    }
}

impl Link for Session {
    fn body_paths(&self) -> Option<BodyPaths> {
        self.body_paths.clone()
    }

    fn remember_paths(&mut self, paths: BodyPaths) {
        self.body_paths = Some(paths);
    }

    fn set_cancel(&mut self, check: Option<Box<dyn Fn() -> bool + Send>>) {
        self.cancel = check;
    }

    fn is_broken(&self) -> bool {
        self.broken
    }

    fn mark_broken(&mut self) {
        self.broken = true;
    }

    fn tool(
        &mut self,
        name: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<Value, RenderError> {
        self.tool_with_cancel(name, arguments, timeout, None)
    }
}

impl Session {
    pub(crate) fn tool_with_cancel(
        &mut self,
        name: &str,
        arguments: Value,
        timeout: Duration,
        cancelled: Option<&dyn Fn() -> bool>,
    ) -> Result<Value, RenderError> {
        // 只在连续读取同一文档时复用索引。换图和未知命令在调用前就失效。
        let reading = matches!(name, "version" | "measure" | "faces")
            || (name == "call_command"
                && matches!(
                    arguments["id"].as_str(),
                    Some("view.pick" | "inspect.measure" | "model.faces" | "component.list")
                ));
        if !reading {
            self.body_paths = None;
        }
        let mut result = self.request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
            timeout,
            cancelled,
        )?;
        let content = match result.get_mut("structuredContent") {
            Some(v) if !v.is_null() => sop_ingest::SolidCraft::structured_result(v.take()),
            _ => {
                let text: String = result
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|c| c.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|c| c.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n");
                serde_json::from_str(&text).unwrap_or(Value::String(text))
            }
        };
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            return Err(RenderError::Command {
                name: name.to_owned(),
                message: brief(&content),
            });
        }
        Ok(content)
    }

    fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
        cancelled: Option<&dyn Fn() -> bool>,
    ) -> Result<Value, RenderError> {
        let should_stop = || {
            cancelled.is_some_and(|check| check())
                || self.cancel.as_ref().is_some_and(|check| check())
        };
        if self.broken || should_stop() {
            return Err(RenderError::Broken);
        }
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        let deadline = Instant::now() + timeout;
        let mut check_at = if cancelled.is_some() || self.cancel.is_some() {
            Instant::now() + Duration::from_secs(1)
        } else {
            deadline
        };
        loop {
            let now = Instant::now();
            if now >= check_at {
                if cancelled.is_some_and(|check| check())
                    || self.cancel.as_ref().is_some_and(|check| check())
                {
                    self.broken = true;
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    return Err(RenderError::Broken);
                }
                check_at = now + Duration::from_secs(1);
            }
            let left = deadline.min(check_at).saturating_duration_since(now);
            match self.lines.recv_timeout(left) {
                Err(RecvTimeoutError::Timeout) if Instant::now() < deadline => continue,
                Ok(line) => {
                    let Ok(message) = serde_json::from_slice::<Value>(&line) else {
                        continue;
                    };
                    if message.get("id").and_then(Value::as_u64) != Some(id) {
                        continue;
                    }
                    if let Some(error) = message.get("error") {
                        return Err(RenderError::Command {
                            name: method.to_owned(),
                            message: brief(error),
                        });
                    }
                    return message.get("result").cloned().ok_or_else(|| {
                        RenderError::Protocol(format!("{method} 的响应缺少 result"))
                    });
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.broken = true;
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    return Err(RenderError::Timeout {
                        method: method.to_owned(),
                        seconds: timeout.as_secs(),
                    });
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.broken = true;
                    let _ = self.child.wait();
                    return Err(RenderError::Exited {
                        stderr: self.stderr_tail(),
                    });
                }
            }
        }
    }

    fn send(&mut self, message: &Value) -> Result<(), RenderError> {
        let mut line = message.to_string();
        line.push('\n');
        let written = self
            .stdin
            .write_all(line.as_bytes())
            .and_then(|()| self.stdin.flush());
        written.map_err(|e| {
            self.broken = true;
            RenderError::Exited {
                stderr: format!("写入请求失败：{e}；{}", self.stderr_tail()),
            }
        })
    }

    fn stderr_tail(&self) -> String {
        let kept = self.stderr.lock().unwrap_or_else(|e| e.into_inner());
        // 截断处可能落在多字节字符中间，跳过开头的续字节。
        let start = kept
            .iter()
            .position(|b| b & 0xC0 != 0x80)
            .unwrap_or(kept.len());
        String::from_utf8_lossy(&kept[start..]).trim().to_owned()
    }
}

fn spawn_failure(exe: &Path, kind: ErrorKind) -> RenderError {
    // 裸命令名交给系统搜索，不能把工作目录里恰好同名的目录当成它。
    let explicit_path = exe.has_root() || exe.parent().is_some_and(|p| !p.as_os_str().is_empty());
    let message = if kind == ErrorKind::IsADirectory || (explicit_path && exe.is_dir()) {
        "出图引擎配置指向目录，请选择 CLI 可执行文件后重试"
    } else {
        match kind {
            ErrorKind::NotFound => "找不到可运行的出图引擎，请修复安装或更新 CLI 配置后重试",
            ErrorKind::PermissionDenied => "没有权限运行出图引擎，请检查执行权限后重试",
            _ => "出图引擎未能运行，请检查安装是否完整并与当前系统匹配后重试",
        }
    };
    // 作业状态会返回给界面与 Agent，不返回系统错误中的本机安装位置。
    RenderError::Spawn(message.into())
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// 报错里只带前 600 个字符。
fn brief(value: &Value) -> String {
    let text = match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    text.chars().take(600).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn placements_only_survive_queries_on_the_same_document()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        let exe = dir.path().join("engine");
        std::fs::write(
            &exe,
            r#"#!/bin/sh
id=0
while IFS= read -r line; do
    id=$((id + 1))
    printf '{"jsonrpc":"2.0","id":%s,"result":{"structuredContent":{"result":{}}}}\n' "$id"
done
"#,
        )?;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700))?;
        let mut session = Session::spawn(&exe, &[])?;
        let timeout = Duration::from_secs(3);
        let paths = BodyPaths::default();
        session.remember_paths(paths.clone());
        session.command("view.pick", json!({}), timeout)?;
        assert!(
            session
                .body_paths()
                .is_some_and(|cached| Arc::ptr_eq(&paths, &cached))
        );
        session.tool("open", json!({}), timeout)?;
        assert!(session.body_paths().is_none());
        session.remember_paths(paths);
        session.command("edit.restore_checkpoint", json!({}), timeout)?;
        assert!(session.body_paths().is_none());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn an_unpinned_mcp_engine_cannot_open_the_drawing() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        let exe = dir.path().join("wrong-engine");
        std::fs::write(
            &exe,
            r#"#!/bin/sh
set -eu
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*) echo '{"jsonrpc":"2.0","id":1,"result":{}}' ;;
    *'"name":"version"'*) echo '{"jsonrpc":"2.0","id":2,"result":{"structuredContent":{"result":{"version":"0.0.1"},"notes":["test"]}}}' ;;
    *'"name":"open"'*) touch "${0%/*}/opened"; exit 1 ;;
  esac
done
"#,
        )?;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700))?;
        let outcome = crate::Renderer::open(&exe, &dir.path().join("part.step"), dir.path());
        assert!(matches!(outcome,Err(RenderError::Protocol(reason)) if reason.contains("0.0.1")));
        assert!(!dir.path().join("opened").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_interrupts_a_silent_open_before_the_engine_timeout()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        let exe = dir.path().join("silent-engine");
        std::fs::write(&exe, "#!/bin/sh\nread -r request\nread -r next\n")?;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755))?;
        let mut session = Session::spawn(&exe, &[])?;
        session.set_cancel(Some(Box::new(|| true)));
        assert!(
            session
                .tool("measure", json!({}), Duration::from_secs(5))
                .is_err()
        );
        assert_eq!(session.next_id, 0, "取消后不应向现有进程发送命令");
        assert!(!session.is_broken());
        session.set_cancel(None);
        let checked = std::cell::Cell::new(false);
        let result = session.tool_with_cancel(
            "open",
            json!({}),
            Duration::from_secs(5),
            Some(&|| checked.replace(true)),
        );
        assert!(matches!(result, Err(RenderError::Broken)));
        assert!(session.is_broken());
        Ok(())
    }

    #[test]
    fn directory_configuration_points_to_the_cli_executable()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let configured = dir.path().join("directory-instead-of-engine");
        std::fs::create_dir(&configured)?;
        let error = Session::spawn(&configured, &[])
            .err()
            .ok_or("a directory is not a CAD executable")?;
        let reason = error.to_string();
        assert!(
            reason.contains("请选择 CLI 可执行文件") && reason.contains("重试"),
            "{reason}"
        );
        assert!(!reason.contains("directory-instead-of-engine"));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn non_executable_file_still_points_to_permissions() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let configured = dir.path().join("non-executable-engine");
        std::fs::File::create(&configured)?;
        let error = Session::spawn(&configured, &[])
            .err()
            .ok_or("the ordinary fixture file is not executable")?;
        let reason = error.to_string();
        assert!(reason.contains("检查执行权限"), "{reason}");
        assert!(!reason.contains("non-executable-engine"));
        Ok(())
    }

    #[test]
    fn spawn_diagnostics_choose_recovery_from_os_error_kind() {
        for (kind, action) in [
            (ErrorKind::NotFound, "修复安装或更新 CLI 配置"),
            (ErrorKind::PermissionDenied, "检查执行权限"),
            (ErrorKind::Other, "与当前系统匹配"),
        ] {
            let reason = spawn_failure(Path::new("solidcraft-cli"), kind).to_string();
            assert!(
                reason.contains(action) && reason.contains("重试"),
                "{reason}"
            );
        }
    }
}
