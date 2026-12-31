//! 调用 SolidCraft 读出 STEP 装配的实例树：headless MCP 打开后取 `component.list`。
//!
//! 整机冷开要几分钟，结果按 CLI 版本和 STEP 内容摘要缓存，同一份图纸再导入时直接复用。

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sop_model::StepImportCode;
use tempfile::TempDir;

use crate::IngestError;

/// Windows 下不弹控制台窗口。
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 临时缓存文件递增序号，避免同进程内重跑或并发时覆盖。
static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// 供上层取消正在执行的 SolidCraft 子进程（及整棵子进程树）。
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    inner: Arc<CancelInner>,
}

#[derive(Debug, Default)]
struct CancelInner {
    cancelled: AtomicBool,
    active_pid: Mutex<Option<u32>>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    /// 标记取消，并先请求优雅终止再强制终止当前活跃子进程树。
    pub fn cancel(&self) {
        let pid = {
            let mut active = self
                .inner
                .active_pid
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            self.inner.cancelled.store(true, Ordering::SeqCst);
            active.take()
        };
        if let Some(pid) = pid {
            terminate_process_tree(pid);
        }
    }

    /// 登记刚启动的子进程 PID；若在启动期间已被取消，则立即终止该子进程树并返回 `false`。
    fn register_pid(&self, pid: u32) -> bool {
        let mut active = self
            .inner
            .active_pid
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.inner.cancelled.load(Ordering::SeqCst) {
            drop(active);
            terminate_process_tree(pid);
            return false;
        }
        *active = Some(pid);
        true
    }

    fn clear_pid(&self, pid: u32) {
        let mut active = self
            .inner
            .active_pid
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if *active == Some(pid) {
            *active = None;
        }
    }
}

struct PidGuard<'a> {
    token: &'a CancelToken,
    pid: u32,
}

impl Drop for PidGuard<'_> {
    fn drop(&mut self) {
        self.token.clear_pid(self.pid);
    }
}

/// 先请求优雅终止整棵子进程树，超时后强制终止，避免孤儿进程残留。
fn terminate_process_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let pid_str = pid.to_string();
        let _ = Command::new("taskkill")
            .args(["/T", "/PID", &pid_str])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if !process_alive_windows(pid) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid_str])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    #[cfg(not(windows))]
    {
        let pid_str = pid.to_string();
        let _ = Command::new("kill")
            .args(["-TERM", &pid_str])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            let alive = Command::new("kill")
                .args(["-0", &pid_str])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !alive {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = Command::new("kill")
            .args(["-KILL", &pid_str])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(windows)]
fn process_alive_windows(pid: u32) -> bool {
    use std::os::windows::process::CommandExt;
    let filter = format!("PID eq {pid}");
    Command::new("tasklist")
        .args(["/FI", &filter, "/NH", "/FO", "CSV"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| {
            let text = String::from_utf8_lossy(&o.stdout);
            text.contains(&format!("\"{pid}\""))
        })
        .unwrap_or(false)
}

/// SolidCraft 按扩展名选解析器。临时 .step 副本与使用它的会话共存，原件名不变。
pub struct SolidCraftStep {
    path: PathBuf,
    _temporary: Option<TempDir>,
}

impl SolidCraftStep {
    pub fn prepare(source: &Path) -> Result<Self, IngestError> {
        let is_step_path = source
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("step") || e.eq_ignore_ascii_case("stp"));
        if is_step_path {
            return Ok(Self {
                path: source.to_owned(),
                _temporary: None,
            });
        }
        Self::snapshot(source)
    }

    /// 私有 STEP 副本。调用者可核对这个副本后交给常驻会话，而不重读可能被替换的原件。
    pub fn snapshot(source: &Path) -> Result<Self, IngestError> {
        let name = source.with_extension("step");
        let name = name.file_name().ok_or_else(|| {
            IngestError::Invalid(format!("STEP 原件没有文件名：{}", source.display()))
        })?;
        let temporary = tempfile::Builder::new()
            .prefix("sop-step-")
            .tempdir()
            .map_err(|e| io_err(source, e))?;
        let path = temporary.path().join(name);
        fs::copy(source, &path).map_err(|e| io_err(source, e))?;
        Ok(Self {
            path,
            _temporary: Some(temporary),
        })
    }

    pub fn as_path(&self) -> &Path {
        &self.path
    }
}

/// 一个固定路径的 SolidCraft 命令行。
#[derive(Debug, Clone)]
pub struct SolidCraft {
    exe: PathBuf,
    expected_version: Option<String>,
}

impl SolidCraft {
    pub fn new(exe: impl Into<PathBuf>) -> Self {
        Self {
            exe: exe.into(),
            expected_version: None,
        }
    }

    /// 发行版本由宿主提供。独立复用的导入库不依赖宿主打包清单。
    #[must_use]
    pub fn requiring_version(mut self, expected: impl Into<String>) -> Self {
        self.expected_version = Some(expected.into());
        self
    }

    /// 命令行和常驻会话必须对同一个发行版本给出相同的版本号。
    pub fn check_version(actual: &str, expected: &str) -> Result<(), String> {
        if actual == expected && !expected.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "需要 solidcraft-cli {expected}，当前版本为 {actual}"
            ))
        }
    }

    /// --structured 的 result 旁还可以带 notes。只拆最外层协议包装。
    pub fn structured_result(mut content: Value) -> Value {
        if let Value::Object(fields) = &mut content
            && let Some(result) = fields.remove("result")
        {
            result
        } else {
            content
        }
    }

    fn command(&self) -> Command {
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut cmd = Command::new(&self.exe);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd
    }

    /// 校验 `solidcraft-cli --version` 并返回可安全用作缓存目录的版本号。
    pub fn version(&self) -> Result<String, IngestError> {
        self.version_cancellable(&CancelToken::new())
    }

    fn version_cancellable(&self, cancel: &CancelToken) -> Result<String, IngestError> {
        if cancel.is_cancelled() {
            return Err(IngestError::Cancelled);
        }
        let child = self
            .command()
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| self.failed(format!("无法启动：{e}")))?;
        let pid = child.id();
        if !cancel.register_pid(pid) {
            let _ = child.wait_with_output();
            return Err(IngestError::Cancelled);
        }
        let _guard = PidGuard { token: cancel, pid };
        let out = child
            .wait_with_output()
            .map_err(|e| self.failed(format!("等待结束失败：{e}")))?;
        if cancel.is_cancelled() {
            return Err(IngestError::Cancelled);
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let version = text
            .trim()
            .strip_prefix("solidcraft-cli ")
            .filter(|v| {
                out.status.success()
                    && v.as_bytes().first().is_some_and(u8::is_ascii_digit)
                    && v.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
            })
            .ok_or_else(|| self.failed("无法识别 solidcraft-cli --version 的输出".into()))?;
        if let Some(expected) = &self.expected_version {
            Self::check_version(version, expected).map_err(|message| self.failed(message))?;
        }
        Ok(version.to_owned())
    }

    /// 读出 `step` 的实例树（`component.list` 的原始 JSON），按版本和摘要缓存在 `cache_dir` 下。
    pub fn assembly(&self, step: &Path, cache_dir: &Path) -> Result<Vec<u8>, IngestError> {
        self.assembly_cancellable(step, cache_dir, &CancelToken::new())
    }

    /// 可取消地读出 `step` 的实例树；收到 `cancel` 时终止 SolidCraft 子进程树并清理临时文件，不写入半成品缓存。
    pub fn assembly_cancellable(
        &self,
        step: &Path,
        cache_dir: &Path,
        cancel: &CancelToken,
    ) -> Result<Vec<u8>, IngestError> {
        self.read_assembly(step, cache_dir, cancel, false)
    }

    /// 工程师明确重试：重新计算同一引擎版本和原件摘要下不可用的缓存。失败不删旧缓存。
    pub fn retry_assembly_cancellable(
        &self,
        step: &Path,
        cache_dir: &Path,
        cancel: &CancelToken,
    ) -> Result<Vec<u8>, IngestError> {
        self.read_assembly(step, cache_dir, cancel, true)
    }

    fn read_assembly(
        &self,
        step: &Path,
        cache_dir: &Path,
        cancel: &CancelToken,
        repair_invalid: bool,
    ) -> Result<Vec<u8>, IngestError> {
        if cancel.is_cancelled() {
            return Err(IngestError::Cancelled);
        }
        let version = self
            .version_cancellable(cancel)
            .map_err(|error| match error {
                IngestError::Cancelled => error,
                _ => assembly_error(StepImportCode::EngineUnavailable),
            })?;
        let dir = cache_dir.join(version);
        let cached = dir.join(format!("{}.json", file_sha256(step)?));
        if cancel.is_cancelled() {
            return Err(IngestError::Cancelled);
        }
        let replacing_invalid = match fs::read(&cached) {
            Ok(bytes) if crate::read_occurrences(&bytes).is_ok() => return Ok(bytes),
            Ok(_) if repair_invalid => true,
            Ok(_) => return Err(assembly_error(StepImportCode::InvalidCache)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(io_err(&cached, e)),
        };
        fs::create_dir_all(&dir).map_err(|e| io_err(&dir, e))?;
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!(
            ".{}.{}.{}.tmp",
            file_name(&cached),
            std::process::id(),
            seq
        ));
        let bytes = match self.read_tree(step, cancel) {
            Ok(b) if !cancel.is_cancelled() => b,
            Ok(_) => return Err(IngestError::Cancelled),
            Err(e) => return Err(e),
        };
        if let Err(error) = fs::write(&tmp, &bytes) {
            // 半成品不留作缓存；删除失败时下次会被覆盖。
            let _ = fs::remove_file(&tmp);
            return Err(io_err(&tmp, error));
        }
        if cancel.is_cancelled() {
            let _ = fs::remove_file(&tmp);
            return Err(IngestError::Cancelled);
        }
        if replacing_invalid
            && let Ok(already_recovered) = fs::read(&cached)
            && crate::read_occurrences(&already_recovered).is_ok()
        {
            let _ = fs::remove_file(&tmp);
            return Ok(already_recovered);
        }
        if let Err(error) = fs::rename(&tmp, &cached) {
            let _ = fs::remove_file(&tmp);
            return Err(io_err(&cached, error));
        }
        Ok(bytes)
    }

    /// 用 headless MCP 打开 STEP 后取 `component.list`。取消时终止子进程树，读到管道结束即返回。
    fn read_tree(&self, step: &Path, cancel: &CancelToken) -> Result<Vec<u8>, IngestError> {
        if cancel.is_cancelled() {
            return Err(IngestError::Cancelled);
        }
        let input = SolidCraftStep::prepare(step)?;
        let step = std::path::absolute(input.as_path()).map_err(|e| io_err(input.as_path(), e))?;
        let folder = step.parent().ok_or_else(|| {
            IngestError::Invalid(format!("STEP 原件没有所在目录：{}", step.display()))
        })?;
        let mut child = self
            .command()
            .args([
                "mcp",
                "--headless",
                "--structured",
                "--all-tools",
                "--allow-path",
            ])
            .arg(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| assembly_error(StepImportCode::EngineUnavailable))?;
        let pid = child.id();
        if !cancel.register_pid(pid) {
            let _ = child.wait_with_output();
            return Err(IngestError::Cancelled);
        }
        let _guard = PidGuard { token: cancel, pid };
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            terminate_process_tree(pid);
            let _ = child.wait();
            return Err(assembly_error(StepImportCode::LocalIo));
        };
        let mut link = Mcp {
            stdin,
            reader: BufReader::new(stdout),
            next: 0,
        };
        let path = step.to_string_lossy();
        let answer = link
            .request(
                "initialize",
                json!({"protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": "sop-ingest", "version": env!("CARGO_PKG_VERSION")}}),
            )
            .and_then(|_| link.notify("notifications/initialized"))
            .and_then(|()| {
                if let Some(expected) = &self.expected_version {
                    let version = link.tool("version", json!({}))?;
                    let actual = version
                        .as_ref()
                        .and_then(|v| v["version"].as_str())
                        .ok_or(Reply::WrongVersion)?;
                    Self::check_version(actual, expected).map_err(|_| Reply::WrongVersion)?;
                }
                link.tool("open", json!({ "path": path }))
            })
            .and_then(|_| {
                link.tool(
                    "call_command",
                    json!({"id": "component.list", "params": {}}),
                )
            })
            .and_then(|tree| tree.ok_or(Reply::Empty));
        drop(link);
        // 自己退出的引擎直接取退出状态；还在运行的（已应答或被拒）才终止。
        let status = match child.try_wait() {
            Ok(Some(status)) => status,
            _ => {
                terminate_process_tree(pid);
                child
                    .wait()
                    .map_err(|_| assembly_error(StepImportCode::LocalIo))?
            }
        };
        if cancel.is_cancelled() {
            return Err(IngestError::Cancelled);
        }
        let tree = match answer {
            Ok(tree) => tree,
            // 没回完就结束了：干净退出视为没有结果，异常退出带上退出码。
            Err(Reply::Closed) if status.success() => {
                return Err(assembly_error(StepImportCode::MissingResult));
            }
            Err(Reply::Closed) => {
                return Err(IngestError::StepAssembly {
                    code: StepImportCode::EngineExited,
                    exit_code: status.code(),
                });
            }
            Err(Reply::WrongVersion) => {
                return Err(assembly_error(StepImportCode::EngineUnavailable));
            }
            Err(Reply::Rejected) => return Err(assembly_error(StepImportCode::RequestRejected)),
            Err(Reply::Empty) => return Err(assembly_error(StepImportCode::MissingResult)),
        };
        let bytes =
            serde_json::to_vec(&tree).map_err(|_| assembly_error(StepImportCode::InvalidResult))?;
        // 存进缓存前先确认能读出实例树。
        crate::read_occurrences(&bytes)
            .map_err(|_| assembly_error(StepImportCode::InvalidResult))?;
        Ok(bytes)
    }

    fn failed(&self, message: String) -> IngestError {
        IngestError::SolidCraft {
            exe: self.exe.display().to_string(),
            message,
        }
    }
}

/// 读实例树时的一条 MCP 会话：逐行写请求，逐行读到同号响应为止，跳过通知和日志。
struct Mcp {
    stdin: ChildStdin,
    reader: BufReader<ChildStdout>,
    next: u64,
}

enum Reply {
    WrongVersion,
    /// 引擎结束或关闭了输出。
    Closed,
    /// 响应带 `error` 或 `isError`。
    Rejected,
    /// 响应没有可用的结果。
    Empty,
}

impl Mcp {
    fn send(&mut self, message: &Value) -> Result<(), Reply> {
        let mut line = message.to_string();
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .and_then(|()| self.stdin.flush())
            .map_err(|_| Reply::Closed)
    }

    fn notify(&mut self, method: &str) -> Result<(), Reply> {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": {}}))
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, Reply> {
        self.next += 1;
        let id = self.next;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let mut line = Vec::new();
        loop {
            line.clear();
            // 按字节读，非 UTF-8 的日志行和其他非 JSON 行一样跳过。
            match self.reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => return Err(Reply::Closed),
                Ok(_) => {}
            }
            let Ok(message) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            if message.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if message.get("error").is_some() {
                return Err(Reply::Rejected);
            }
            return message.get("result").cloned().ok_or(Reply::Empty);
        }
    }

    /// 工具结果取 `structuredContent`，外包一层 `{result}` 时取里面一层；没有时为 `None`。
    fn tool(&mut self, name: &str, arguments: Value) -> Result<Option<Value>, Reply> {
        let mut result =
            self.request("tools/call", json!({"name": name, "arguments": arguments}))?;
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            return Err(Reply::Rejected);
        }
        Ok(result
            .get_mut("structuredContent")
            .map(Value::take)
            .map(SolidCraft::structured_result)
            .filter(|value| !value.is_null()))
    }
}

fn assembly_error(code: StepImportCode) -> IngestError {
    IngestError::StepAssembly {
        code,
        exit_code: None,
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn io_err(path: &Path, source: std::io::Error) -> IngestError {
    IngestError::Io {
        path: path.display().to_string(),
        source,
    }
}

/// 文件内容的 SHA-256，小写十六进制。
pub fn file_sha256(path: &Path) -> Result<String, IngestError> {
    let mut file = File::open(path).map_err(|e| io_err(path, e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf).map_err(|e| io_err(path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_snapshot_is_independent_even_for_a_standard_extension()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("public.step");
        fs::write(&source, b"original")?;
        let snapshot = SolidCraftStep::snapshot(&source)?;
        let copy = snapshot.as_path().to_owned();
        assert_ne!(source, copy);
        let expected = file_sha256(&source)?;
        fs::write(&source, b"restore")?;
        assert_ne!(file_sha256(&source)?, expected);
        assert_eq!(file_sha256(&copy)?, expected);
        drop(snapshot);
        assert!(!copy.exists());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn cancel_terminates_running_solidcraft_tree_and_cleans_tmp()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TempDir::new()?;
        let step = dir.path().join("slow.step");
        fs::write(&step, b"ISO-10303-21;SLOW")?;
        let marker = dir.path().join("pids.txt");
        let cache = dir.path().join("cache");

        // 模拟 SolidCraft：--version 立即返回；打开会话后不应答，派生孙进程并休眠 60 秒，将子/孙 PID 写入标记文件。
        let ps = dir.path().join("fake_sc.ps1");
        let ps_body = format!(
            concat!(
                "$child = Start-Process -FilePath powershell -ArgumentList '-NoProfile','-Command','Start-Sleep -Seconds 60' -WindowStyle Hidden -PassThru\n",
                "Set-Content -Path '{}' -Value (\"$PID,$($child.Id)\")\n",
                "Start-Sleep -Seconds 60\n"
            ),
            marker.display()
        );
        fs::write(&ps, ps_body)?;
        let cmd = dir.path().join("fake_sc.cmd");
        fs::write(
            &cmd,
            format!(
                "@echo off\r\nif \"%~1\"==\"--version\" (\r\n  echo solidcraft-cli 1.2.3-test\r\n  exit /b 0\r\n)\r\npowershell -NoProfile -ExecutionPolicy Bypass -File \"{}\"\r\n",
                ps.display()
            ),
        )?;

        let sc = SolidCraft::new(&cmd);
        let cancel = CancelToken::new();
        let cancel_bg = cancel.clone();
        let step_bg = step.clone();
        let cache_bg = cache.clone();
        let started = Instant::now();
        let handle =
            std::thread::spawn(move || sc.assembly_cancellable(&step_bg, &cache_bg, &cancel_bg));

        let wait_deadline = Instant::now() + Duration::from_secs(15);
        let mut pids = None;
        while Instant::now() < wait_deadline {
            if let Ok(text) = fs::read_to_string(&marker) {
                let parts: Vec<u32> = text
                    .trim()
                    .split(',')
                    .filter_map(|s| s.trim().parse().ok())
                    .collect();
                if parts.len() == 2 {
                    pids = Some((parts[0], parts[1]));
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let (child_pid, grandchild_pid) = pids.ok_or("fake SolidCraft did not start in time")?;
        assert!(process_alive_windows(child_pid));
        assert!(process_alive_windows(grandchild_pid));

        cancel.cancel();
        let outcome = handle.join().map_err(|_| "worker thread panicked")?;
        assert!(
            matches!(outcome, Err(IngestError::Cancelled)),
            "expected Cancelled, got {outcome:?}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "cancellation took too long: {:?}",
            started.elapsed()
        );

        // 等待 OS 回收进程句柄，确认子进程和孙进程均已退出，无孤儿残留。
        let exit_deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < exit_deadline
            && (process_alive_windows(child_pid) || process_alive_windows(grandchild_pid))
        {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(
            !process_alive_windows(child_pid),
            "child pid {child_pid} still alive"
        );
        assert!(
            !process_alive_windows(grandchild_pid),
            "grandchild pid {grandchild_pid} still alive (orphan!)"
        );

        // 缓存目录下不应残留 .tmp 或半成品 .json。
        if let Ok(entries) = fs::read_dir(cache.join("1.2.3-test")) {
            let leftovers: Vec<_> = entries.flatten().map(|e| e.file_name()).collect();
            assert!(leftovers.is_empty(), "leftover cache files: {leftovers:?}");
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod mcp_reader {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const TREE: &str = r#"{"components":[{"id":0,"name":"root","parent":null,"bodies":[],"children":[{"id":2,"component":1,"name":"P:1"}]},{"id":1,"name":"P","parent":0,"bodies":["B"],"children":[]}]}"#;

    /// 假引擎只认 `mcp`：逐行应答，打开模型和取实例树的应答由 `open`、`list` 给出。
    fn engine(dir: &Path, open: &str, list: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
        let path = dir.join("engine");
        fs::write(
            &path,
            format!(
                r#"#!/bin/sh
if [ "$1" = --version ]; then echo 'solidcraft-cli 1.2.3-test'; exit 0; fi
[ "$1" = mcp ] || exit 9
reply() {{ printf '{{"jsonrpc":"2.0","id":%s,"result":%s}}\n' "$id" "$1"; }}
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  [ -n "$id" ] || continue
  case "$line" in
    *'"name":"version"'*) reply '{{"structuredContent":{{"version":"1.2.4"}}}}' ;;
    *'"name":"open"'*) {open} ;;
    *'"component.list"'*) {list} ;;
    *) reply '{{}}' ;;
  esac
done
"#
            ),
        )?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        Ok(path)
    }

    fn step(dir: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
        let step = dir.join("part.step");
        fs::write(&step, b"ISO-10303-21;")?;
        Ok(step)
    }

    #[test]
    fn mismatched_session_is_rejected_before_open() -> TestResult {
        let dir = TempDir::new()?;
        let cache = dir.path().join("cache");
        let exe = engine(dir.path(), r#"touch "${0%/*}/opened"; exit 9"#, "exit 9")?;
        let result = SolidCraft::new(exe)
            .requiring_version("1.2.3-test")
            .assembly(&step(dir.path())?, &cache);
        assert!(matches!(
            result,
            Err(IngestError::StepAssembly {
                code: StepImportCode::EngineUnavailable,
                ..
            })
        ));
        assert!(!dir.path().join("opened").exists());
        assert_eq!(fs::read_dir(cache.join("1.2.3-test"))?.count(), 0);
        Ok(())
    }

    #[test]
    fn opens_a_session_and_caches_the_tree() -> TestResult {
        let dir = TempDir::new()?;
        let step = step(dir.path())?;
        let cache = dir.path().join("cache");
        let list =
            format!(r#"reply '{{"structuredContent":{{"result":{TREE},"notes":["notice"]}}}}'"#);
        // 打开时先吐一行非 UTF-8 的日志，读取方应跳过它。
        let exe = engine(dir.path(), r"printf '\377 log\n'; reply '{}'", &list)?;
        let bytes = SolidCraft::new(&exe).assembly(&step, &cache)?;
        let occurrences = crate::read_occurrences(&bytes)?;
        assert_eq!(occurrences.len(), 1);
        assert_eq!(occurrences[0].occurrence_id, "2");
        let cached = cache
            .join("1.2.3-test")
            .join(format!("{}.json", file_sha256(&step)?));
        assert_eq!(fs::read(cached)?, bytes);
        // 缓存中的树也不能使版本不符的引擎通过检查。
        let wrong = SolidCraft::new(&exe).requiring_version("1.2.3");
        assert!(wrong.version().is_err());
        assert!(wrong.assembly(&step, &cache).is_err());
        // 缓存命中时不再打开会话。
        let exe = engine(dir.path(), "exit 7", "exit 7")?;
        assert_eq!(SolidCraft::new(&exe).assembly(&step, &cache)?, bytes);
        Ok(())
    }

    #[test]
    fn failures_keep_their_diagnostic_codes_and_leave_no_cache() -> TestResult {
        for (open, list, code, exit) in [
            ("exit 7", "exit 7", StepImportCode::EngineExited, Some(7)),
            ("exit 0", "exit 0", StepImportCode::MissingResult, None),
            (
                r#"reply '{"isError":true,"content":[{"type":"text","text":"x"}]}'"#,
                "exit 0",
                StepImportCode::RequestRejected,
                None,
            ),
            (
                "reply '{}'",
                "reply '{}'",
                StepImportCode::MissingResult,
                None,
            ),
            (
                "reply '{}'",
                r#"reply '{"structuredContent":{"result":{"components":[]}}}'"#,
                StepImportCode::InvalidResult,
                None,
            ),
        ] {
            let dir = TempDir::new()?;
            let step = step(dir.path())?;
            let cache = dir.path().join("cache");
            let exe = engine(dir.path(), open, list)?;
            match SolidCraft::new(&exe).assembly(&step, &cache) {
                Err(IngestError::StepAssembly { code: c, exit_code }) => {
                    assert_eq!((c, exit_code), (code, exit), "{open} / {list}");
                }
                other => return Err(format!("{open} / {list}: {other:?}").into()),
            }
            let left: Vec<_> = fs::read_dir(cache.join("1.2.3-test"))?.flatten().collect();
            assert!(left.is_empty(), "失败不留缓存或临时文件");
        }
        Ok(())
    }
}
