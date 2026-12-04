use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};
use sop_model::ModelSpec;

use crate::AgentError;
use crate::settings::StoredProvider;

/// 对话 Agent 的配置里唯一的提供方名。Rebon 用它作 `providers/` 下的文件名，
/// 所以不用设置里使用者起的名称。
const AGENT_PROVIDER: &str = "studio";

/// 工作目录里的这些文件和目录会被 Rebon 读入：指令进提示词，`.rebon` 里的设置能覆盖钩子和插件。
/// Rebon 每次运行都会建 `.rebon` 并在其中留下调度锁，除此以外的内容都算危险。
const WORK_MARKERS: [&str; 3] = ["REBON.md", "REBON.local.md", ".rebon"];

/// Rebon 自己在 `.rebon` 里写的运行态文件，不影响它的行为。
const RUNTIME_STATE: [&str; 1] = [".scheduler.lock"];

/// 应用专属档案目录。
///
/// - `rebon-config/`：作为 `REBON_CONFIG_DIR`，使用者在其中的 `config.json`
///   配置模型提供方；启动前会关闭自动更新、回退渠道和自动记忆，删去钩子与额外 MCP。
/// - `rebon-config/workspaces/studio/`：Rebon 的工作目录，保持为空。放在配置目录下，
///   Rebon 就不再从更上级的目录（例如使用者主目录）读指令文件。
/// - `home/`、`tmp/`：子进程的主目录和临时目录，不继承使用者的。
/// - `runs/<毫秒时间>/`：每次提问的事实文件和日志。
#[derive(Debug, Clone)]
pub struct Profile {
    pub root: PathBuf,
    pub config: PathBuf,
    pub home: PathBuf,
    pub tmp: PathBuf,
    pub work: PathBuf,
    pub runs: PathBuf,
}

impl Profile {
    /// 建好目录、检查工作目录的上级，并整理 Rebon 配置。
    pub fn prepare(root: &Path) -> Result<Self, AgentError> {
        let root = std::path::absolute(root)?;
        let config = root.join("rebon-config");
        let profile = Self {
            work: config.join("workspaces").join("studio"),
            config,
            home: root.join("home"),
            tmp: root.join("tmp"),
            runs: root.join("runs"),
            root,
        };
        for dir in [
            &profile.config,
            &profile.appdata(),
            &profile.local_appdata(),
            &profile.tmp,
            &profile.work,
            &profile.runs,
        ] {
            fs::create_dir_all(dir)?;
        }
        profile.check_work()?;
        profile.sanitize_config()?;
        for name in ["settings.json", "settings.local.json"] {
            profile.sanitize_settings(name)?;
        }
        Ok(profile)
    }

    /// 对话里一个 Agent 的档案，配置由 [`Profile::write_agent_config`] 按设置整份生成：
    ///
    /// - `config/`：`REBON_CONFIG_DIR`，放 `config.json`、`settings.json` 和工作说明 `REBON.md`；
    /// - `config/workspaces/studio/`：工作目录，保持为空；
    /// - `home/`、`tmp/`：子进程的主目录和临时目录。
    pub fn for_agent(root: &Path) -> Result<Self, AgentError> {
        let root = std::path::absolute(root)?;
        let config = root.join("config");
        let profile = Self {
            work: config.join("workspaces").join("studio"),
            config,
            home: root.join("home"),
            tmp: root.join("tmp"),
            runs: root.join("runs"),
            root,
        };
        for dir in [
            &profile.config,
            &profile.appdata(),
            &profile.local_appdata(),
            &profile.tmp,
            &profile.work,
        ] {
            fs::create_dir_all(dir)?;
        }
        profile.check_work()?;
        Ok(profile)
    }

    /// 按设置重写这个 Agent 的 Rebon 配置：只有一个提供方和一个模型，写明上下文窗口和
    /// 最大输出；关掉子 Agent、回退渠道、自动更新和自动记忆；工作说明放在配置目录，
    /// 不放进工作目录。
    pub fn write_agent_config(
        &self,
        provider: &StoredProvider,
        model: &ModelSpec,
        guide: &str,
    ) -> Result<(), AgentError> {
        // Rebon 首次启动后把提供方迁到 `providers/` 并以那份为准，换模型或密钥前删掉。
        let migrated = self.config.join("providers");
        if migrated.exists() {
            fs::remove_dir_all(&migrated)?;
        }
        for stale in ["config.json.bak-provider-store", "settings.local.json"] {
            let path = self.config.join(stale);
            if path.exists() {
                fs::remove_file(&path)?;
            }
        }
        let mut projects = Map::new();
        projects.insert(self.trust_key(), json!({ "hasTrustDialogAccepted": true }));
        let config = json!({
            "activeCustomProvider": AGENT_PROVIDER,
            "customProviders": [{
                "name": AGENT_PROVIDER,
                "format": "openai",
                "baseUrl": provider.base_url,
                "apiKey": provider.api_key,
                "model": model.id,
                "models": [{
                    "id": model.id,
                    "contextWindow": model.context_window,
                    "maxOutputTokens": model.max_output_tokens,
                }],
            }],
            "subAgentsEnabled": false,
            "claudeCodexFallbackEnabled": false,
            "configSchemaVersion": 1,
            "updates": {"disabled": true},
            "projects": projects,
        });
        fs::write(
            self.config.join("config.json"),
            serde_json::to_vec_pretty(&config)?,
        )?;
        let settings =
            json!({"plugins": {"updater": {"enabled": false}}, "autoMemoryEnabled": false});
        fs::write(
            self.config.join("settings.json"),
            serde_json::to_vec_pretty(&settings)?,
        )?;
        fs::write(self.config.join("REBON.md"), guide)?;
        self.check_work()
    }

    pub fn appdata(&self) -> PathBuf {
        self.home.join("AppData").join("Roaming")
    }

    pub fn local_appdata(&self) -> PathBuf {
        self.home.join("AppData").join("Local")
    }

    /// 为一次提问新建记录目录。
    pub fn new_run(&self) -> Result<PathBuf, AgentError> {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or_default();
        let dir = self.runs.join(ms.to_string());
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    fn check_work(&self) -> Result<(), AgentError> {
        for marker in WORK_MARKERS {
            let path = self.work.join(marker);
            let found = if path.is_dir() {
                let mut names = Vec::new();
                for entry in fs::read_dir(&path)? {
                    let name = entry?.file_name().to_string_lossy().into_owned();
                    if !RUNTIME_STATE.contains(&name.as_str()) {
                        names.push(name);
                    }
                }
                names
            } else if path.exists() {
                vec![marker.to_owned()]
            } else {
                Vec::new()
            };
            if !found.is_empty() {
                return Err(AgentError::Unsafe(format!(
                    "{} 会被 Rebon 自动读入（其中有 {}），移走后才能使用 Agent",
                    path.display(),
                    found.join("、")
                )));
            }
        }
        Ok(())
    }

    /// Rebon 记录受信任目录时用的写法：正斜杠、小写。
    fn trust_key(&self) -> String {
        self.work
            .to_string_lossy()
            .replace('\\', "/")
            .to_lowercase()
    }

    fn sanitize_config(&self) -> Result<(), AgentError> {
        let path = self.config.join("config.json");
        let hint = || {
            format!(
                "在 {} 写入 activeCustomProvider 和对应的 customProviders",
                path.display()
            )
        };
        if !path.exists() {
            return Err(AgentError::Config(hint()));
        }
        let mut config = read_object(&path)?;
        let active = config
            .get("activeCustomProvider")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(|| AgentError::Config(hint()))?;
        // Rebon 首次启动后把提供方迁到 `providers/<名称>.json`，之后以那份为准。
        let migrated = self.config.join("providers").join(format!("{active}.json"));
        let provider = if migrated.exists() {
            Value::Object(read_object(&migrated)?)
        } else {
            config
                .get("customProviders")
                .and_then(Value::as_array)
                .and_then(|list| list.iter().find(|p| p["name"] == active.as_str()))
                .cloned()
                .ok_or_else(|| {
                    AgentError::Config(format!("找不到模型提供方「{active}」，{}", hint()))
                })?
        };
        check_model_limits(&active, &provider)?;

        config.remove("mcpServers");
        config.insert("claudeCodexFallbackEnabled".into(), json!(false));
        config.insert("configSchemaVersion".into(), json!(1));
        object_at(&mut config, "updates").insert("disabled".into(), json!(true));
        object_at(&mut config, "projects")
            .insert(self.trust_key(), json!({ "hasTrustDialogAccepted": true }));
        write_object(&path, &config)
    }

    /// 钩子会以使用者权限执行命令，额外的 MCP 服务会被启动，两者都删去。
    fn sanitize_settings(&self, name: &str) -> Result<(), AgentError> {
        let path = self.config.join(name);
        let exists = path.exists();
        if !exists && name != "settings.json" {
            return Ok(());
        }
        let mut settings = if exists {
            read_object(&path)?
        } else {
            Map::new()
        };
        settings.remove("hooks");
        settings.remove("mcpServers");
        settings.remove("enableAllProjectMcpServers");
        if name == "settings.json" {
            object_at(object_at(&mut settings, "plugins"), "updater")
                .insert("enabled".into(), json!(false));
            settings.insert("autoMemoryEnabled".into(), json!(false));
        }
        write_object(&path, &settings)
    }
}

/// 模型没有写明上下文长度和输出上限时，Rebon 每次启动都会去 reboncode.ai 查询，
/// 所以要求提供方的每个模型都写明这两项。
fn check_model_limits(active: &str, provider: &Value) -> Result<(), AgentError> {
    let models = provider["models"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let complete = |m: &Value| m["contextWindow"].is_u64() && m["maxOutputTokens"].is_u64();
    if models.is_empty() || !models.iter().all(complete) {
        return Err(AgentError::Config(format!(
            "模型提供方「{active}」的 models 要逐个写成 {{\"id\", \"contextWindow\", \"maxOutputTokens\"}}，\
             缺这两项时 Rebon 会联网查询模型参数"
        )));
    }
    Ok(())
}

fn read_object(path: &Path) -> Result<Map<String, Value>, AgentError> {
    match serde_json::from_slice(&fs::read(path)?)? {
        Value::Object(map) => Ok(map),
        _ => Err(AgentError::Config(format!(
            "{} 应是 JSON 对象",
            path.display()
        ))),
    }
}

fn write_object(path: &Path, map: &Map<String, Value>) -> Result<(), AgentError> {
    fs::write(path, serde_json::to_vec_pretty(map)?)?;
    Ok(())
}

/// 取出名为 `key` 的子对象；不存在或不是对象时换成空对象。
fn object_at<'a>(map: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let slot = map.entry(key).or_insert_with(|| json!({}));
    if !slot.is_object() {
        *slot = json!({});
    }
    match slot {
        Value::Object(inner) => inner,
        _ => unreachable!("上面已换成对象"),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn limited() -> Value {
        json!({"id": "m", "contextWindow": 128000, "maxOutputTokens": 8192})
    }

    fn write_config(root: &Path, config: Value, settings: Value) -> TestResult {
        let dir = root.join("rebon-config");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("config.json"), serde_json::to_vec(&config)?)?;
        fs::write(dir.join("settings.json"), serde_json::to_vec(&settings)?)?;
        Ok(())
    }

    #[test]
    fn strips_hooks_and_servers_and_trusts_work() -> TestResult {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("agent");
        write_config(
            &root,
            json!({"activeCustomProvider": "local",
                   "customProviders": [{"name": "local", "format": "openai", "models": [limited()]}],
                   "mcpServers": {"x": {}}, "updates": "on"}),
            json!({"hooks": {"Stop": []}, "mcpServers": {"y": {}}, "theme": "dark"}),
        )?;
        let profile = Profile::prepare(&root)?;

        let config = read_object(&profile.config.join("config.json"))?;
        assert!(!config.contains_key("mcpServers"));
        assert_eq!(config["updates"]["disabled"], true);
        assert_eq!(config["claudeCodexFallbackEnabled"], false);
        assert_eq!(
            config["projects"][profile.trust_key().as_str()]["hasTrustDialogAccepted"],
            true
        );
        let settings = read_object(&profile.config.join("settings.json"))?;
        assert!(!settings.contains_key("hooks") && !settings.contains_key("mcpServers"));
        assert_eq!(settings["plugins"]["updater"]["enabled"], false);
        assert_eq!(settings["autoMemoryEnabled"], false);
        assert_eq!(settings["theme"], "dark", "其余设置保留");
        assert!(profile.work.is_dir() && profile.appdata().is_dir());
        assert!(
            profile.work.starts_with(&profile.config),
            "工作目录在配置目录下"
        );
        Ok(())
    }

    #[test]
    fn refuses_marker_in_work_and_incomplete_provider() -> TestResult {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("agent");
        write_config(
            &root,
            json!({"activeCustomProvider": "local",
                   "customProviders": [{"name": "local", "models": [limited()]}]}),
            json!({}),
        )?;
        let work = root.join("rebon-config").join("workspaces").join("studio");
        fs::create_dir_all(work.join(".rebon"))?;
        fs::write(work.join(".rebon").join(".scheduler.lock"), "")?;
        Profile::prepare(&root)?;
        fs::write(work.join(".rebon").join("settings.json"), "{}")?;
        assert!(matches!(
            Profile::prepare(&root),
            Err(AgentError::Unsafe(_))
        ));
        fs::remove_file(work.join(".rebon").join("settings.json"))?;
        Profile::prepare(&root)?;
        fs::write(work.join("REBON.md"), "x")?;
        assert!(matches!(
            Profile::prepare(&root),
            Err(AgentError::Unsafe(_))
        ));
        fs::remove_file(work.join("REBON.md"))?;

        write_config(
            &root,
            json!({"activeCustomProvider": "local",
                   "customProviders": [{"name": "local", "models": ["m"]}]}),
            json!({}),
        )?;
        assert!(
            matches!(Profile::prepare(&root), Err(AgentError::Config(_))),
            "未写明模型上限"
        );
        write_config(&root, json!({"activeCustomProvider": "gone"}), json!({}))?;
        assert!(matches!(
            Profile::prepare(&root),
            Err(AgentError::Config(_))
        ));
        Ok(())
    }
}
