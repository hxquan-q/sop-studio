//! 模型服务设置：设置页填写的模型服务、新对话的默认模型和子 Agent 同时运行上限。
//!
//! 存在档案目录的 `chat-settings.json`。密钥只存在这份文件和由它生成的各 Agent 的
//! Rebon 配置里，都在本机档案目录；对外的 [`ChatSettings`] 只说明密钥是否已保存。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sop_model::{CHAT_LIMITS, ChatSettings, ConnectionTest, ModelProvider, ModelRef, ModelSpec};
use ts_rs::TS;

use crate::AgentError;

const FILE: &str = "chat-settings.json";

/// 一个模型服务，含密钥，只在本机进程里使用。
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredProvider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    pub models: Vec<ModelSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_test: Option<ConnectionTest>,
}

impl std::fmt::Debug for StoredProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredProvider")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("base_url", &self.base_url)
            .field("key_set", &!self.api_key.is_empty())
            .field("models", &self.models)
            .finish()
    }
}

impl StoredProvider {
    pub fn view(&self) -> ModelProvider {
        ModelProvider {
            id: self.id.clone(),
            name: self.name.clone(),
            base_url: self.base_url.clone(),
            key_set: !self.api_key.is_empty(),
            models: self.models.clone(),
            last_test: self.last_test.clone(),
        }
    }

    pub fn model(&self, id: &str) -> Option<&ModelSpec> {
        self.models.iter().find(|m| m.id == id)
    }
}

/// 设置页提交的模型服务。`id` 为空时新建；`api_key` 为空时沿用已保存的密钥。
#[derive(Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ProviderDraft {
    pub id: Option<String>,
    pub name: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub models: Vec<ModelSpec>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsFile {
    #[serde(default)]
    providers: Vec<StoredProvider>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default_model: Option<ModelRef>,
    #[serde(default = "default_sub_agents")]
    sub_agents: u32,
}

fn default_sub_agents() -> u32 {
    CHAT_LIMITS.sub_agents_default
}

/// 读进内存的设置，改动后立即写回文件。
pub struct Settings {
    path: PathBuf,
    file: SettingsFile,
}

impl Settings {
    /// 读取档案目录里的设置，没有文件时是空设置。
    pub fn load(root: &Path) -> Result<Self, AgentError> {
        let path = root.join(FILE);
        let file = if path.exists() {
            serde_json::from_slice(&fs::read(&path)?)
                .map_err(|e| AgentError::Config(format!("{} 读不出来：{e}", path.display())))?
        } else {
            SettingsFile {
                providers: Vec::new(),
                default_model: None,
                sub_agents: default_sub_agents(),
            }
        };
        Ok(Self { path, file })
    }

    pub fn view(&self) -> ChatSettings {
        ChatSettings {
            providers: self
                .file
                .providers
                .iter()
                .map(StoredProvider::view)
                .collect(),
            default_model: self.file.default_model.clone(),
            sub_agents: self.file.sub_agents,
            limits: CHAT_LIMITS,
        }
    }

    pub fn sub_agents(&self) -> u32 {
        self.file.sub_agents
    }

    pub fn provider(&self, id: &str) -> Option<&StoredProvider> {
        self.file.providers.iter().find(|p| p.id == id)
    }

    /// 新对话用的模型：设置里的默认模型；没设时取第一个填了密钥的服务的第一个模型。
    pub fn default_model(&self) -> Option<ModelRef> {
        self.file.default_model.clone().or_else(|| {
            let p = self.file.providers.iter().find(|p| !p.api_key.is_empty())?;
            Some(ModelRef {
                provider_id: p.id.clone(),
                model: p.models.first()?.id.clone(),
            })
        })
    }

    /// 找到对话选的模型；服务、密钥或模型缺了时说明去设置里补什么。
    pub fn resolve(&self, model: &ModelRef) -> Result<(&StoredProvider, &ModelSpec), AgentError> {
        let provider = self
            .file
            .providers
            .iter()
            .find(|p| p.id == model.provider_id)
            .ok_or_else(|| {
                AgentError::Config(format!(
                    "没有模型服务 {}，去设置里添加或给对话换一个模型",
                    model.provider_id
                ))
            })?;
        if provider.api_key.is_empty() {
            return Err(AgentError::Config(format!(
                "模型服务「{}」还没填密钥，去设置里补上",
                provider.name
            )));
        }
        let spec = provider.model(&model.model).ok_or_else(|| {
            AgentError::Config(format!(
                "模型服务「{}」里没有模型 {}，去设置里添加",
                provider.name, model.model
            ))
        })?;
        Ok((provider, spec))
    }

    /// 新建或修改模型服务并写回。
    pub fn save_provider(&mut self, draft: ProviderDraft) -> Result<ModelProvider, AgentError> {
        let name = draft.name.trim().to_owned();
        if name.is_empty() {
            return Err(AgentError::Config("模型服务要有名称".into()));
        }
        let base_url = draft.base_url.trim().trim_end_matches('/').to_owned();
        if !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
            return Err(AgentError::Config(
                "接口地址要以 http:// 或 https:// 开头".into(),
            ));
        }
        check_models(&draft.models)?;
        let key = draft
            .api_key
            .map(|k| k.trim().to_owned())
            .filter(|k| !k.is_empty());
        let provider = match draft.id {
            Some(id) => {
                let found = self
                    .file
                    .providers
                    .iter_mut()
                    .find(|p| p.id == id)
                    .ok_or_else(|| AgentError::Config(format!("没有模型服务 {id}")))?;
                found.name = name;
                found.base_url = base_url;
                found.models = draft.models;
                if let Some(key) = key {
                    found.api_key = key;
                }
                found.last_test = None;
                found.view()
            }
            None => {
                let next = self
                    .file
                    .providers
                    .iter()
                    .filter_map(|p| p.id.strip_prefix('p')?.parse::<u32>().ok())
                    .max()
                    .unwrap_or(0)
                    + 1;
                let provider = StoredProvider {
                    id: format!("p{next}"),
                    name,
                    base_url,
                    api_key: key.unwrap_or_default(),
                    models: draft.models,
                    last_test: None,
                };
                let view = provider.view();
                self.file.providers.push(provider);
                view
            }
        };
        // 默认模型被删掉时不再指向它。
        if let Some(default) = &self.file.default_model
            && self.resolve_model(default).is_none()
        {
            self.file.default_model = None;
        }
        self.write()?;
        Ok(provider)
    }

    pub fn remove_provider(&mut self, id: &str) -> Result<(), AgentError> {
        let before = self.file.providers.len();
        self.file.providers.retain(|p| p.id != id);
        if self.file.providers.len() == before {
            return Err(AgentError::Config(format!("没有模型服务 {id}")));
        }
        if self
            .file
            .default_model
            .as_ref()
            .is_some_and(|m| m.provider_id == id)
        {
            self.file.default_model = None;
        }
        self.write()
    }

    /// 改默认模型和子 Agent 上限，没给的不动。都核对过才一起写入，有一项不对就都不改。
    pub fn update(
        &mut self,
        default_model: Option<ModelRef>,
        sub_agents: Option<u32>,
    ) -> Result<(), AgentError> {
        if let Some(m) = &default_model
            && self.resolve_model(m).is_none()
        {
            return Err(AgentError::Config(format!(
                "没有模型 {}/{}",
                m.provider_id, m.model
            )));
        }
        if let Some(n) = sub_agents
            && !(CHAT_LIMITS.sub_agents_min..=CHAT_LIMITS.sub_agents_max).contains(&n)
        {
            return Err(AgentError::Config(format!(
                "子 Agent 同时运行上限在 {} 到 {} 之间",
                CHAT_LIMITS.sub_agents_min, CHAT_LIMITS.sub_agents_max
            )));
        }
        if default_model.is_some() {
            self.file.default_model = default_model;
        }
        if let Some(n) = sub_agents {
            self.file.sub_agents = n;
        }
        self.write()
    }

    pub fn record_test(&mut self, id: &str, test: ConnectionTest) -> Result<(), AgentError> {
        let found = self
            .file
            .providers
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| AgentError::Config(format!("没有模型服务 {id}")))?;
        found.last_test = Some(test);
        self.write()
    }

    fn resolve_model(&self, model: &ModelRef) -> Option<&ModelSpec> {
        self.file
            .providers
            .iter()
            .find(|p| p.id == model.provider_id)?
            .model(&model.model)
    }

    fn write(&self) -> Result<(), AgentError> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        write_private(&self.path, &serde_json::to_vec_pretty(&self.file)?)?;
        Ok(())
    }
}

/// 写含密钥的文件。Unix 上先收紧到只许本人读写再写入；Rebon 备份配置时会复制这份权限。
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.write_all(bytes)
    }
    #[cfg(not(unix))]
    fs::write(path, bytes)
}

/// Rebon 不写上限就去外网查模型表，所以每个模型都要写明上下文窗口和最大输出。
fn check_models(models: &[ModelSpec]) -> Result<(), AgentError> {
    if models.is_empty() {
        return Err(AgentError::Config("至少添加一个模型".into()));
    }
    let mut seen = HashSet::new();
    for m in models {
        if m.id.trim().is_empty() {
            return Err(AgentError::Config("模型名称不能为空".into()));
        }
        if !seen.insert(m.id.as_str()) {
            return Err(AgentError::Config(format!("模型 {} 重复", m.id)));
        }
        if m.max_output_tokens == 0 || m.context_window <= m.max_output_tokens {
            return Err(AgentError::Config(format!(
                "模型 {} 的上下文窗口要大于最大输出，且最大输出大于 0",
                m.id
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn spec(id: &str) -> ModelSpec {
        ModelSpec {
            id: id.into(),
            context_window: 128_000,
            max_output_tokens: 8_192,
            vision: false,
        }
    }

    #[test]
    fn keys_stay_in_the_settings_file_and_views_only_say_whether_one_is_set() -> TestResult {
        let dir = tempfile::tempdir()?;
        let mut settings = Settings::load(dir.path())?;
        assert_eq!(settings.sub_agents(), CHAT_LIMITS.sub_agents_default);
        let saved = settings.save_provider(ProviderDraft {
            id: None,
            name: "DeepSeek".into(),
            base_url: "https://api.example.com/v1/".into(),
            api_key: Some("sk-secret".into()),
            models: vec![spec("deepseek-chat")],
        })?;
        assert_eq!(saved.id, "p1");
        assert!(saved.key_set);
        assert_eq!(saved.base_url, "https://api.example.com/v1");
        let shown = serde_json::to_string(&settings.view())?;
        assert!(!shown.contains("sk-secret"));
        assert!(!format!("{:?}", settings.file.providers).contains("sk-secret"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.path().join(FILE);
            assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        }

        // 不填密钥时沿用原来的。
        settings.save_provider(ProviderDraft {
            id: Some("p1".into()),
            name: "DeepSeek".into(),
            base_url: "https://api.example.com/v1".into(),
            api_key: None,
            models: vec![spec("deepseek-chat"), spec("deepseek-reasoner")],
        })?;
        let model = ModelRef {
            provider_id: "p1".into(),
            model: "deepseek-reasoner".into(),
        };
        settings.update(Some(model.clone()), None)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.path().join(FILE))?.permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "已有文件重写时收紧权限");
        }
        let reloaded = Settings::load(dir.path())?;
        let (provider, found) = reloaded.resolve(&model)?;
        assert_eq!(provider.api_key, "sk-secret");
        assert_eq!(found.id, "deepseek-reasoner");
        assert_eq!(reloaded.view().default_model, Some(model));
        Ok(())
    }

    #[test]
    fn bad_drafts_and_missing_models_are_explained() -> TestResult {
        let dir = tempfile::tempdir()?;
        let mut settings = Settings::load(dir.path())?;
        let mut draft = ProviderDraft {
            id: None,
            name: "x".into(),
            base_url: "ftp://x".into(),
            api_key: None,
            models: vec![spec("m")],
        };
        assert!(settings.save_provider(draft.clone()).is_err());
        draft.base_url = "http://127.0.0.1:1/v1".into();
        draft.models = vec![ModelSpec {
            max_output_tokens: 200_000,
            ..spec("m")
        }];
        assert!(settings.save_provider(draft.clone()).is_err());
        draft.models = vec![spec("m")];
        settings.save_provider(draft)?;
        let missing_key = settings.resolve(&ModelRef {
            provider_id: "p1".into(),
            model: "m".into(),
        });
        assert!(matches!(missing_key, Err(AgentError::Config(m)) if m.contains("密钥")));
        // 有一项不对就都不改。
        let model = ModelRef {
            provider_id: "p1".into(),
            model: "m".into(),
        };
        assert!(settings.update(Some(model.clone()), Some(0)).is_err());
        assert_eq!(Settings::load(dir.path())?.view().default_model, None);
        settings.update(Some(model), Some(5))?;
        settings.remove_provider("p1")?;
        assert!(Settings::load(dir.path())?.view().providers.is_empty());
        Ok(())
    }
}
