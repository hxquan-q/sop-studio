//! 模型服务设置：设置页填写的模型服务、新对话的默认模型和子 Agent 同时运行上限。
//!
//! 存在档案目录的 `chat-settings.json`。密钥只存在这份文件和由它生成的各 Agent 的
//! Rebon 配置里，都在本机档案目录；对外的 [`ChatSettings`] 只说明密钥是否已保存。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sop_model::{
    ApiFormat, CHAT_LIMITS, ChatMode, ChatSettings, ConnectionTest, HttpHeader, ModelProvider,
    ModelRef, ModelSpec,
};
use ts_rs::TS;

use crate::AgentError;

const FILE: &str = "chat-settings.json";
/// 自定义指令最长字数。
const INSTRUCTIONS_MAX: usize = 4000;

fn default_true() -> bool {
    true
}

/// 一个模型服务，含密钥，只在本机进程里使用。
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredProvider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub api_format: ApiFormat,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub headers: Vec<HttpHeader>,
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
            .field("api_format", &self.api_format)
            .field("enabled", &self.enabled)
            .field(
                "headers",
                &self
                    .headers
                    .iter()
                    .map(|h| h.name.as_str())
                    .collect::<Vec<_>>(),
            )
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
            api_format: self.api_format,
            enabled: self.enabled,
            headers: self.headers.clone(),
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
    #[serde(default)]
    pub api_format: Option<ApiFormat>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub headers: Option<Vec<HttpHeader>>,
    pub models: Vec<ModelSpec>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsFile {
    #[serde(default)]
    providers: Vec<StoredProvider>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default_model: Option<ModelRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sub_agent_model: Option<ModelRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default_mode: Option<ChatMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom_instructions: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stall_timeout_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    idle_timeout_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repeat_limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proxy_url: Option<String>,
    #[serde(default = "default_sub_agents")]
    sub_agents: u32,
}

fn default_sub_agents() -> u32 {
    CHAT_LIMITS.sub_agents_default
}

/// 对话设置一次提交的改动，没给的项不变。
#[derive(Debug, Clone, Default)]
pub struct SettingsUpdate {
    pub default_model: Option<ModelRef>,
    /// `Some(None)` 清空为跟随主模型；`None` 不变。
    pub sub_agent_model: Option<Option<ModelRef>>,
    pub sub_agents: Option<u32>,
    pub default_mode: Option<ChatMode>,
    /// 去掉首尾空白后为空时清空。
    pub custom_instructions: Option<String>,
    pub stall_timeout_secs: Option<u32>,
    pub idle_timeout_secs: Option<u32>,
    pub repeat_limit: Option<u32>,
    /// 去掉首尾空白后为空时清空。
    pub proxy_url: Option<String>,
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
                sub_agent_model: None,
                default_mode: None,
                custom_instructions: None,
                stall_timeout_secs: None,
                idle_timeout_secs: None,
                repeat_limit: None,
                proxy_url: None,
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
            sub_agent_model: self.file.sub_agent_model.clone(),
            default_mode: self.file.default_mode,
            custom_instructions: self.file.custom_instructions.clone(),
            stall_timeout_secs: self.file.stall_timeout_secs,
            idle_timeout_secs: self.file.idle_timeout_secs,
            repeat_limit: self.file.repeat_limit,
            proxy_url: self.file.proxy_url.clone(),
            sub_agents: self.file.sub_agents,
            limits: CHAT_LIMITS,
        }
    }

    pub fn sub_agents(&self) -> u32 {
        self.file.sub_agents
    }

    pub fn sub_agent_model(&self) -> Option<ModelRef> {
        self.file.sub_agent_model.clone()
    }

    pub fn default_mode(&self) -> ChatMode {
        self.file.default_mode.unwrap_or(ChatMode::Dispatch)
    }

    pub fn custom_instructions(&self) -> Option<&str> {
        self.file.custom_instructions.as_deref()
    }

    pub fn stall_timeout_secs(&self) -> Option<u32> {
        self.file.stall_timeout_secs
    }

    pub fn idle_timeout_secs(&self) -> Option<u32> {
        self.file.idle_timeout_secs
    }

    pub fn repeat_limit(&self) -> Option<u32> {
        self.file.repeat_limit
    }

    pub fn proxy_url(&self) -> Option<&str> {
        self.file.proxy_url.as_deref()
    }

    pub fn provider(&self, id: &str) -> Option<&StoredProvider> {
        self.file.providers.iter().find(|p| p.id == id)
    }

    /// 新对话用的模型：设置里的默认模型；没设时取第一个启用了且填了密钥的服务的第一个模型。
    pub fn default_model(&self) -> Option<ModelRef> {
        self.file.default_model.clone().or_else(|| {
            let p = self
                .file
                .providers
                .iter()
                .find(|p| p.enabled && !p.api_key.is_empty())?;
            Some(ModelRef {
                provider_id: p.id.clone(),
                model: p.models.first()?.id.clone(),
            })
        })
    }

    /// 找到对话选的模型；服务停用、缺密钥或模型缺了时说明去设置里补什么。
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
        if !provider.enabled {
            return Err(AgentError::Config(format!(
                "模型服务「{}」已停用，去设置里启用或换一个模型",
                provider.name
            )));
        }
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
        let draft_headers = draft.headers.as_deref().unwrap_or_default();
        check_headers(draft_headers)?;
        let key = draft
            .api_key
            .map(|k| k.trim().to_owned())
            .filter(|k| !k.is_empty());
        let api_format = draft.api_format.unwrap_or_default();
        let enabled = draft.enabled.unwrap_or(true);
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
                if let Some(format) = draft.api_format {
                    found.api_format = format;
                }
                if let Some(enabled) = draft.enabled {
                    found.enabled = enabled;
                }
                if let Some(headers) = draft.headers {
                    found.headers = headers;
                }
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
                    api_format,
                    enabled,
                    headers: draft.headers.unwrap_or_default(),
                    models: draft.models,
                    last_test: None,
                };
                let view = provider.view();
                self.file.providers.push(provider);
                view
            }
        };
        // 默认模型或子 Agent 模型被删掉时不再指向它。
        if let Some(default) = &self.file.default_model
            && self.resolve_model(default).is_none()
        {
            self.file.default_model = None;
        }
        if let Some(sub) = &self.file.sub_agent_model
            && self.resolve_model(sub).is_none()
        {
            self.file.sub_agent_model = None;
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
        if self
            .file
            .sub_agent_model
            .as_ref()
            .is_some_and(|m| m.provider_id == id)
        {
            self.file.sub_agent_model = None;
        }
        self.write()
    }

    /// 改对话设置，没给的不动。都核对过才一起写入，有一项不对就都不改。
    pub fn update(&mut self, update: SettingsUpdate) -> Result<(), AgentError> {
        if let Some(m) = &update.default_model
            && self.resolve_model(m).is_none()
        {
            return Err(AgentError::Config(format!(
                "没有模型 {}/{}",
                m.provider_id, m.model
            )));
        }
        if let Some(Some(m)) = &update.sub_agent_model
            && self.resolve_model(m).is_none()
        {
            return Err(AgentError::Config(format!(
                "没有模型 {}/{}",
                m.provider_id, m.model
            )));
        }
        if let Some(n) = update.sub_agents
            && !(CHAT_LIMITS.sub_agents_min..=CHAT_LIMITS.sub_agents_max).contains(&n)
        {
            return Err(AgentError::Config(format!(
                "子 Agent 同时运行上限在 {} 到 {} 之间",
                CHAT_LIMITS.sub_agents_min, CHAT_LIMITS.sub_agents_max
            )));
        }
        if let Some(secs) = update.stall_timeout_secs
            && !(CHAT_LIMITS.stall_timeout_min..=CHAT_LIMITS.stall_timeout_max).contains(&secs)
        {
            return Err(AgentError::Config(format!(
                "空转时限在 {} 到 {} 秒之间",
                CHAT_LIMITS.stall_timeout_min, CHAT_LIMITS.stall_timeout_max
            )));
        }
        if let Some(secs) = update.idle_timeout_secs
            && !(CHAT_LIMITS.idle_timeout_min..=CHAT_LIMITS.idle_timeout_max).contains(&secs)
        {
            return Err(AgentError::Config(format!(
                "主 Agent 空闲回收时限在 {} 到 {} 秒之间",
                CHAT_LIMITS.idle_timeout_min, CHAT_LIMITS.idle_timeout_max
            )));
        }
        if let Some(limit) = update.repeat_limit
            && !(CHAT_LIMITS.repeat_limit_min..=CHAT_LIMITS.repeat_limit_max).contains(&limit)
        {
            return Err(AgentError::Config(format!(
                "连续重复调用上限在 {} 到 {} 次之间",
                CHAT_LIMITS.repeat_limit_min, CHAT_LIMITS.repeat_limit_max
            )));
        }
        let instructions = match update.custom_instructions {
            Some(text) => {
                let text = text.trim();
                if text.chars().count() > INSTRUCTIONS_MAX {
                    return Err(AgentError::Config(format!(
                        "自定义指令不能超过 {INSTRUCTIONS_MAX} 字"
                    )));
                }
                Some(Some(text.to_owned()).filter(|t| !t.is_empty()))
            }
            None => None,
        };
        let proxy = match update.proxy_url {
            Some(text) => {
                let text = text.trim();
                if text.is_empty() {
                    Some(None)
                } else {
                    let lower = text.to_ascii_lowercase();
                    if !["http://", "https://", "socks5://", "socks5h://"]
                        .iter()
                        .any(|prefix| lower.starts_with(prefix))
                    {
                        return Err(AgentError::Config(
                            "代理地址要以 http://、https://、socks5:// 或 socks5h:// 开头".into(),
                        ));
                    }
                    Some(Some(text.to_owned()))
                }
            }
            None => None,
        };
        if update.default_model.is_some() {
            self.file.default_model = update.default_model;
        }
        if let Some(sub) = update.sub_agent_model {
            self.file.sub_agent_model = sub;
        }
        if let Some(n) = update.sub_agents {
            self.file.sub_agents = n;
        }
        if let Some(mode) = update.default_mode {
            self.file.default_mode = Some(mode);
        }
        if let Some(instructions) = instructions {
            self.file.custom_instructions = instructions;
        }
        if let Some(secs) = update.stall_timeout_secs {
            self.file.stall_timeout_secs = Some(secs);
        }
        if let Some(secs) = update.idle_timeout_secs {
            self.file.idle_timeout_secs = Some(secs);
        }
        if let Some(limit) = update.repeat_limit {
            self.file.repeat_limit = Some(limit);
        }
        if let Some(proxy) = proxy {
            self.file.proxy_url = proxy;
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
        if let Some(temperature) = m.temperature
            && (!temperature.is_finite() || !(0.0..=2.0).contains(&temperature))
        {
            return Err(AgentError::Config(format!(
                "模型 {} 的温度要在 0 到 2 之间",
                m.id
            )));
        }
        if let Some(top_p) = m.top_p
            && (!top_p.is_finite() || !(0.0..=1.0).contains(&top_p))
        {
            return Err(AgentError::Config(format!(
                "模型 {} 的 topP 要在 0 到 1 之间",
                m.id
            )));
        }
    }
    Ok(())
}

/// 自定义请求头：名称不能为空，名称和值都不能含换行等控制字符。
fn check_headers(headers: &[HttpHeader]) -> Result<(), AgentError> {
    for header in headers {
        let name = header.name.trim();
        if name.is_empty() {
            return Err(AgentError::Config("请求头名称不能为空".into()));
        }
        if name.contains(':') || name.chars().any(char::is_control) {
            return Err(AgentError::Config(format!("请求头名称「{name}」不能用")));
        }
        if header.value.contains(['\r', '\n']) {
            return Err(AgentError::Config(format!(
                "请求头「{name}」的值不能含换行"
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
            reasoning: false,
            temperature: None,
            top_p: None,
            reasoning_effort: None,
        }
    }

    fn draft(name: &str, base_url: &str) -> ProviderDraft {
        ProviderDraft {
            id: None,
            name: name.into(),
            base_url: base_url.into(),
            api_key: None,
            api_format: None,
            enabled: None,
            headers: None,
            models: vec![spec("m")],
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
            api_format: Some(ApiFormat::Anthropic),
            enabled: Some(true),
            headers: Some(vec![HttpHeader {
                name: "x-custom".into(),
                value: "secret-header".into(),
            }]),
            models: vec![spec("deepseek-chat")],
        })?;
        assert_eq!(saved.id, "p1");
        assert!(saved.key_set);
        assert_eq!(saved.base_url, "https://api.example.com/v1");
        assert_eq!(saved.api_format, ApiFormat::Anthropic);
        assert!(saved.enabled);
        assert_eq!(saved.headers.len(), 1);
        let shown = serde_json::to_string(&settings.view())?;
        assert!(!shown.contains("sk-secret"));
        assert!(!format!("{:?}", settings.file.providers).contains("sk-secret"));
        assert!(!format!("{:?}", settings.file.providers).contains("secret-header"));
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
            api_format: None,
            enabled: None,
            headers: None,
            models: vec![spec("deepseek-chat"), spec("deepseek-reasoner")],
        })?;
        let model = ModelRef {
            provider_id: "p1".into(),
            model: "deepseek-reasoner".into(),
        };
        settings.update(SettingsUpdate {
            default_model: Some(model.clone()),
            ..SettingsUpdate::default()
        })?;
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
        assert_eq!(
            reloaded.view().providers[0].api_format,
            ApiFormat::Anthropic
        );
        Ok(())
    }

    #[test]
    fn bad_drafts_and_missing_models_are_explained() -> TestResult {
        let dir = tempfile::tempdir()?;
        let mut settings = Settings::load(dir.path())?;
        let mut bad = draft("x", "ftp://x");
        assert!(settings.save_provider(bad.clone()).is_err());
        bad.base_url = "http://127.0.0.1:1/v1".into();
        bad.models = vec![ModelSpec {
            max_output_tokens: 200_000,
            ..spec("m")
        }];
        assert!(settings.save_provider(bad.clone()).is_err());
        bad.models = vec![ModelSpec {
            temperature: Some(2.5),
            ..spec("m")
        }];
        assert!(settings.save_provider(bad.clone()).is_err());
        bad.models = vec![ModelSpec {
            top_p: Some(1.5),
            ..spec("m")
        }];
        assert!(settings.save_provider(bad.clone()).is_err());
        bad.models = vec![spec("m")];
        bad.headers = Some(vec![HttpHeader {
            name: String::new(),
            value: "x".into(),
        }]);
        assert!(settings.save_provider(bad.clone()).is_err());
        bad.headers = Some(vec![HttpHeader {
            name: "x-a".into(),
            value: "a\r\nb".into(),
        }]);
        assert!(settings.save_provider(bad.clone()).is_err());
        bad.headers = None;
        settings.save_provider(bad)?;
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
        assert!(
            settings
                .update(SettingsUpdate {
                    default_model: Some(model.clone()),
                    sub_agents: Some(0),
                    ..SettingsUpdate::default()
                })
                .is_err()
        );
        assert_eq!(Settings::load(dir.path())?.view().default_model, None);
        settings.update(SettingsUpdate {
            default_model: Some(model.clone()),
            sub_agents: Some(5),
            ..SettingsUpdate::default()
        })?;
        settings.remove_provider("p1")?;
        assert!(Settings::load(dir.path())?.view().providers.is_empty());
        Ok(())
    }

    #[test]
    fn runtime_settings_validate_and_persist() -> TestResult {
        let dir = tempfile::tempdir()?;
        let mut settings = Settings::load(dir.path())?;
        settings.save_provider(ProviderDraft {
            id: None,
            name: "本地".into(),
            base_url: "http://127.0.0.1:1/v1".into(),
            api_key: Some("k".into()),
            api_format: None,
            enabled: Some(false),
            headers: None,
            models: vec![spec("m"), spec("m2")],
        })?;
        let model = |id: &str| ModelRef {
            provider_id: "p1".into(),
            model: id.into(),
        };
        assert!(matches!(
            settings.resolve(&model("m")),
            Err(AgentError::Config(m)) if m.contains("停用")
        ));
        assert_eq!(settings.default_model(), None, "停用的服务不参与默认模型");
        assert!(
            settings
                .update(SettingsUpdate {
                    stall_timeout_secs: Some(30),
                    ..SettingsUpdate::default()
                })
                .is_err()
        );
        assert!(
            settings
                .update(SettingsUpdate {
                    proxy_url: Some("ftp://proxy".into()),
                    ..SettingsUpdate::default()
                })
                .is_err()
        );
        assert!(
            settings
                .update(SettingsUpdate {
                    custom_instructions: Some("长".repeat(4001)),
                    ..SettingsUpdate::default()
                })
                .is_err()
        );
        assert!(
            settings
                .update(SettingsUpdate {
                    idle_timeout_secs: Some(30),
                    ..SettingsUpdate::default()
                })
                .is_err()
        );
        assert!(
            settings
                .update(SettingsUpdate {
                    repeat_limit: Some(30),
                    ..SettingsUpdate::default()
                })
                .is_err()
        );
        settings.update(SettingsUpdate {
            sub_agent_model: Some(Some(model("m2"))),
            default_mode: Some(ChatMode::Plan),
            custom_instructions: Some("  先核对用量  ".into()),
            stall_timeout_secs: Some(120),
            idle_timeout_secs: Some(900),
            repeat_limit: Some(6),
            proxy_url: Some("  http://127.0.0.1:7890  ".into()),
            ..SettingsUpdate::default()
        })?;
        let view = Settings::load(dir.path())?.view();
        assert_eq!(view.sub_agent_model, Some(model("m2")));
        assert_eq!(view.default_mode, Some(ChatMode::Plan));
        assert_eq!(view.custom_instructions.as_deref(), Some("先核对用量"));
        assert_eq!(view.stall_timeout_secs, Some(120));
        assert_eq!(view.idle_timeout_secs, Some(900));
        assert_eq!(view.repeat_limit, Some(6));
        assert_eq!(Settings::load(dir.path())?.idle_timeout_secs(), Some(900));
        assert_eq!(Settings::load(dir.path())?.repeat_limit(), Some(6));
        assert_eq!(view.proxy_url.as_deref(), Some("http://127.0.0.1:7890"));
        assert_eq!(Settings::load(dir.path())?.default_mode(), ChatMode::Plan);

        // 清空子 Agent 模型、自定义指令和代理。
        settings.update(SettingsUpdate {
            sub_agent_model: Some(None),
            custom_instructions: Some("   ".into()),
            proxy_url: Some(String::new()),
            ..SettingsUpdate::default()
        })?;
        let view = Settings::load(dir.path())?.view();
        assert_eq!(view.sub_agent_model, None);
        assert_eq!(view.custom_instructions, None);
        assert_eq!(view.proxy_url, None);

        // 删掉模型时也清掉指向它的子 Agent 模型。
        settings.update(SettingsUpdate {
            sub_agent_model: Some(Some(model("m2"))),
            ..SettingsUpdate::default()
        })?;
        settings.save_provider(ProviderDraft {
            id: Some("p1".into()),
            name: "本地".into(),
            base_url: "http://127.0.0.1:1/v1".into(),
            api_key: None,
            api_format: None,
            enabled: None,
            headers: None,
            models: vec![spec("m")],
        })?;
        assert_eq!(Settings::load(dir.path())?.view().sub_agent_model, None);
        Ok(())
    }
}
