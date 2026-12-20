//! 测试连接与拉取模型清单：带密钥、自定义请求头和可选代理请求模型列表。

use std::error::Error as _;
use std::time::{Duration, Instant};

use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;
use sop_model::{ApiFormat, ConnectionTest};

use crate::StoredProvider;

/// 测试连接最多等这么久。
const TIMEOUT: Duration = Duration::from_secs(15);
/// 出错时最多带这么多字的答复原文。
const BODY_CHARS: usize = 200;
/// Anthropic 接口要求的版本头。
const ANTHROPIC_VERSION: &str = "2023-06-01";

/// 测一次连接。失败时写明原因，密钥、敏感请求头和代理凭证换成 `***`。
pub async fn test_connection(provider: &StoredProvider, proxy_url: Option<&str>) -> ConnectionTest {
    if provider.api_key.is_empty() {
        return ConnectionTest::Failed {
            message: "还没填密钥".into(),
        };
    }
    let started = Instant::now();
    match list_models(provider, proxy_url).await {
        Ok(models) => ConnectionTest::Ok {
            latency_ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
            models: u32::try_from(models.len()).unwrap_or(u32::MAX),
        },
        Err(message) => ConnectionTest::Failed {
            message: redact(&message, provider, proxy_url),
        },
    }
}

/// 拉取模型服务列出的模型编号，排序去重；出错时密钥等已换成 `***`。
pub async fn fetch_model_ids(
    provider: &StoredProvider,
    proxy_url: Option<&str>,
) -> Result<Vec<String>, String> {
    if provider.api_key.is_empty() {
        return Err("还没填密钥".into());
    }
    let mut ids = list_models(provider, proxy_url)
        .await
        .map_err(|message| redact(&message, provider, proxy_url))?;
    ids.sort();
    ids.dedup();
    Ok(ids)
}

fn models_url(provider: &StoredProvider) -> String {
    let base = provider.base_url.trim_end_matches('/');
    match provider.api_format {
        ApiFormat::Openai => format!("{base}/models"),
        ApiFormat::Anthropic => {
            if base.ends_with("/v1") {
                format!("{base}/models")
            } else {
                format!("{base}/v1/models")
            }
        }
    }
}

fn client(proxy_url: Option<&str>) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder().timeout(TIMEOUT);
    if let Some(url) = proxy_url.map(str::trim).filter(|url| !url.is_empty()) {
        let proxy =
            reqwest::Proxy::all(url).map_err(|e| format!("代理地址不可用：{}", chain(&e)))?;
        builder = builder.proxy(proxy);
    }
    builder
        .build()
        .map_err(|e| format!("连接失败：{}", chain(&e)))
}

fn request_headers(provider: &StoredProvider) -> Result<HeaderMap, String> {
    let mut headers = HeaderMap::new();
    match provider.api_format {
        ApiFormat::Openai => {
            let value = HeaderValue::from_str(&format!("Bearer {}", provider.api_key))
                .map_err(|_| "密钥含不能用于请求头的字符".to_owned())?;
            headers.insert(AUTHORIZATION, value);
        }
        ApiFormat::Anthropic => {
            let key = HeaderValue::from_str(&provider.api_key)
                .map_err(|_| "密钥含不能用于请求头的字符".to_owned())?;
            headers.insert(HeaderName::from_static("x-api-key"), key);
            headers.insert(
                HeaderName::from_static("anthropic-version"),
                HeaderValue::from_static(ANTHROPIC_VERSION),
            );
        }
    }
    for header in &provider.headers {
        let name = HeaderName::from_bytes(header.name.trim().as_bytes())
            .map_err(|_| format!("请求头名称「{}」不能用", header.name))?;
        let value = HeaderValue::from_str(&header.value)
            .map_err(|_| format!("请求头「{}」的值不能用", header.name))?;
        headers.insert(name, value);
    }
    Ok(headers)
}

async fn list_models(
    provider: &StoredProvider,
    proxy_url: Option<&str>,
) -> Result<Vec<String>, String> {
    let client = client(proxy_url)?;
    let headers = request_headers(provider)?;
    let response = client
        .get(models_url(provider))
        .headers(headers)
        .send()
        .await
        .map_err(|e| format!("连接失败：{}", chain(&e)))?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|e| format!("读答复失败：{}", chain(&e)))?;
    if !status.is_success() {
        return Err(format!(
            "{status} {}",
            head(&redact(&body, provider, proxy_url))
        ));
    }
    let Some(data) = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|value| value["data"].as_array().cloned())
    else {
        return Err(format!(
            "答复里没有模型清单：{}",
            head(&redact(&body, provider, proxy_url))
        ));
    };
    Ok(data
        .iter()
        .filter_map(|model| model["id"].as_str())
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect())
}

/// 错误连同它的各层原因，如“error sending request: 由于目标计算机积极拒绝，无法连接”。
fn chain(e: &reqwest::Error) -> String {
    let mut text = e.to_string();
    let mut source = e.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// 答复原文的开头。先换掉密钥等敏感值再截断，免得截在密钥中间留下半截。
fn head(body: &str) -> String {
    let body = body.trim();
    match body.char_indices().nth(BODY_CHARS) {
        Some((i, _)) => format!("{}…", &body[..i]),
        None => body.to_owned(),
    }
}

fn redact(text: &str, provider: &StoredProvider, proxy_url: Option<&str>) -> String {
    let mut out = text.to_owned();
    for secret in sensitive_secrets(provider, proxy_url) {
        out = out.replace(&secret, "***");
    }
    out
}

/// 错误原文里要换掉的密钥、敏感请求头值和代理凭证，长的放前面。
pub(crate) fn sensitive_secrets(provider: &StoredProvider, proxy_url: Option<&str>) -> Vec<String> {
    let mut secrets: Vec<String> = Vec::new();
    if !provider.api_key.is_empty() {
        secrets.push(provider.api_key.clone());
    }
    for header in &provider.headers {
        if is_sensitive_header(&header.name) && !header.value.is_empty() {
            secrets.push(header.value.clone());
        }
    }
    if let Some(url) = proxy_url {
        secrets.extend(proxy_secrets(url));
    }
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    secrets
}

fn is_sensitive_header(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "authorization",
        "api-key",
        "apikey",
        "token",
        "secret",
        "cookie",
        "password",
        "auth",
    ]
    .iter()
    .any(|word| name.contains(word))
}

/// 代理地址里的用户名和密码。
fn proxy_secrets(url: &str) -> Vec<String> {
    let Some((_, rest)) = url.split_once("://") else {
        return Vec::new();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let Some((userinfo, _)) = authority.rsplit_once('@') else {
        return Vec::new();
    };
    let mut secrets = vec![userinfo.to_owned()];
    for part in userinfo.split(':') {
        if !part.is_empty() {
            secrets.push(part.to_owned());
        }
    }
    secrets
}
