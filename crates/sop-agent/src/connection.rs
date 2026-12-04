//! 测试连接：带密钥请求模型服务的 `{接口地址}/models`，记下耗时和模型数。

use std::error::Error as _;
use std::time::{Duration, Instant};

use serde_json::Value;
use sop_model::ConnectionTest;

use crate::StoredProvider;

/// 测试连接最多等这么久。
const TIMEOUT: Duration = Duration::from_secs(15);
/// 出错时最多带这么多字的答复原文。
const BODY_CHARS: usize = 200;

/// 测一次连接。失败时写明原因，密钥换成 `***`。
pub async fn test_connection(provider: &StoredProvider) -> ConnectionTest {
    if provider.api_key.is_empty() {
        return ConnectionTest::Failed {
            message: "还没填密钥".into(),
        };
    }
    let started = Instant::now();
    match list_models(provider).await {
        Ok(models) => ConnectionTest::Ok {
            latency_ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
            models,
        },
        Err(message) => ConnectionTest::Failed {
            message: message.replace(&provider.api_key, "***"),
        },
    }
}

async fn list_models(provider: &StoredProvider) -> Result<u32, String> {
    let client = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .build()
        .map_err(|e| format!("连接失败：{}", chain(&e)))?;
    let response = client
        .get(format!("{}/models", provider.base_url))
        .bearer_auth(&provider.api_key)
        .send()
        .await
        .map_err(|e| format!("连接失败：{}", chain(&e)))?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|e| format!("读答复失败：{}", chain(&e)))?;
    if !status.is_success() {
        return Err(format!("{status} {}", head(&body, &provider.api_key)));
    }
    let models = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|v| v["data"].as_array().map(Vec::len))
        .ok_or_else(|| format!("答复里没有模型清单：{}", head(&body, &provider.api_key)))?;
    Ok(u32::try_from(models).unwrap_or(u32::MAX))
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

/// 答复原文的开头。先换掉回显的密钥再截断，免得截在密钥中间留下半截。
fn head(body: &str, key: &str) -> String {
    let body = body.trim().replace(key, "***");
    match body.char_indices().nth(BODY_CHARS) {
        Some((i, _)) => format!("{}…", &body[..i]),
        None => body.to_owned(),
    }
}
