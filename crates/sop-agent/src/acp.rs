//! 启动 `rebon --acp` 子进程的共用部分：隔离的环境变量、结束整棵进程树、工具许可的答复。

use serde_json::{Value, json};
use std::path::Path;
use tokio::process::Child;

use crate::profile::Profile;

/// 子进程只拿到系统必需的变量；主目录、临时目录和 Rebon 配置都指向档案。`allow` 是放行的
/// 工具全名，逗号分隔，不能为空。设置里填了代理时用它覆盖系统代理变量。
pub(crate) fn child_env(
    profile: &Profile,
    allow: &str,
    proxy_url: Option<&str>,
) -> Vec<(String, String)> {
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
    if let Some(proxy) = proxy_url.map(str::trim).filter(|proxy| !proxy.is_empty()) {
        for key in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
            env.push((key.to_owned(), proxy.to_owned()));
        }
    } else {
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
        let _ = tokio::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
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
