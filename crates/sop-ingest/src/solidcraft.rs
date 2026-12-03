//! 调用 SolidCraft 命令行读出 STEP 装配的实例树。
//!
//! 整机冷加载要十几分钟，结果按 CLI 版本和 STEP 内容摘要缓存，同一份图纸再导入时直接复用。

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};
use tempfile::TempDir;

use crate::IngestError;

/// 只取实例树；`read_occurrences` 读第一项结果。
const SCRIPT: &[u8] = br#"{"commands":[{"command":"component.list","params":{}}]}"#;

/// Windows 下不弹控制台窗口。
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
}

impl SolidCraft {
    pub fn new(exe: impl Into<PathBuf>) -> Self {
        Self { exe: exe.into() }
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

    /// `--version` 输出的版本号，例如 `0.53.0`。
    pub fn version(&self) -> Result<String, IngestError> {
        let out = self
            .command()
            .arg("--version")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| self.failed(format!("无法启动：{e}")))?;
        let text = String::from_utf8_lossy(&out.stdout);
        let version = text
            .split_whitespace()
            .last()
            .filter(|v| {
                out.status.success()
                    && v.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
            })
            .ok_or_else(|| self.failed(format!("--version 输出无法识别：{}", text.trim())))?;
        Ok(version.to_owned())
    }

    /// 读出 `step` 的实例树（`run --results` 的原始 JSON），按版本和摘要缓存在 `cache_dir` 下。
    pub fn assembly(&self, step: &Path, cache_dir: &Path) -> Result<Vec<u8>, IngestError> {
        let dir = cache_dir.join(self.version()?);
        let cached = dir.join(format!("{}.json", file_sha256(step)?));
        match fs::read(&cached) {
            Ok(bytes) => return Ok(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_err(&cached, e)),
        }
        fs::create_dir_all(&dir).map_err(|e| io_err(&dir, e))?;
        let tmp = dir.join(format!(
            ".{}.{}.tmp",
            file_name(&cached),
            std::process::id()
        ));
        let bytes = self.run(step, &tmp);
        let bytes = match bytes {
            Ok(b) => b,
            Err(e) => {
                // 半成品不留作缓存；删除失败时下次会被覆盖。
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        };
        fs::rename(&tmp, &cached).map_err(|e| io_err(&cached, e))?;
        Ok(bytes)
    }

    fn run(&self, step: &Path, json_out: &Path) -> Result<Vec<u8>, IngestError> {
        let input = SolidCraftStep::prepare(step)?;
        let mut child = self
            .command()
            .arg("run")
            .arg("-")
            .arg("--in")
            .arg(input.as_path())
            .arg("--results")
            .arg("--quiet")
            .arg("--json-out")
            .arg(json_out)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| self.failed(format!("无法启动：{e}")))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(SCRIPT)
                .map_err(|e| self.failed(format!("写入脚本失败：{e}")))?;
        }
        let out = child
            .wait_with_output()
            .map_err(|e| self.failed(format!("等待结束失败：{e}")))?;
        let bytes = fs::read(json_out).unwrap_or_default();
        // 失败的一步会以 {results, error} 写进结果文件，退出码不一定非零。
        let script_error = serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|v| v.get("error").map(ToString::to_string));
        if out.status.success() && !bytes.is_empty() && script_error.is_none() {
            // 存进缓存前先确认能读出实例树。
            crate::read_occurrences(&bytes)?;
            return Ok(bytes);
        }
        let detail = script_error.unwrap_or_else(|| {
            let stderr: Vec<char> = String::from_utf8_lossy(&out.stderr)
                .trim()
                .chars()
                .collect();
            stderr[stderr.len().saturating_sub(600)..].iter().collect()
        });
        Err(self.failed(format!(
            "读取 {} 失败（{}）：{}",
            step.display(),
            out.status,
            if detail.is_empty() {
                "没有输出".into()
            } else {
                detail
            }
        )))
    }

    fn failed(&self, message: String) -> IngestError {
        IngestError::SolidCraft {
            exe: self.exe.display().to_string(),
            message,
        }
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
