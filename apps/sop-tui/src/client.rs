use crate::types::{
    AgentChannelDto, ChannelModelEntry, IngestStatus, JobDetail, MaterialAssignment, ModelSelection,
    ModelTestResult, ModelsResponse,
};
use futures_util::StreamExt;
use reqwest::Client;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tokio::sync::mpsc::UnboundedSender;

#[derive(Debug, Clone)]
pub enum StreamUpdate {
    ChatDelta(String),
    ChatDone(String),
    GenDelta { op_code: String, text: String },
    GenOpDone { op_code: String, state: String },
    IngestProgress(IngestStatus),
    IngestReady(IngestStatus),
    IngestFailed(String),
    AssignmentsReady(Vec<MaterialAssignment>),
    JobLoaded(JobDetail),
    GenAllDone,
    ActionFinished,
    Status(String),
    Error(String),
}

#[derive(Debug, Clone)]
pub struct OrchestratorClient {
    base_url: String,
    token: Option<String>,
    http: Client,
}

impl OrchestratorClient {
    pub fn new(base_url: String, token: Option<String>) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            token,
            http: Client::new(),
        }
    }

    fn is_safe_for_bearer_auth(&self) -> bool {
        let lower = self.base_url.to_ascii_lowercase();
        if lower.starts_with("https://") {
            return true;
        }
        if let Some(rest) = lower.strip_prefix("http://") {
            let host_port = rest.split('/').next().unwrap_or("");
            let host = if host_port.starts_with('[') {
                host_port.split(']').next().unwrap_or("").trim_start_matches('[')
            } else {
                host_port.split(':').next().unwrap_or("")
            };
            return matches!(host, "localhost" | "127.0.0.1" | "::1");
        }
        false
    }

    fn apply_auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if self.is_safe_for_bearer_auth()
            && let Some(tok) = &self.token
            && !tok.trim().is_empty()
        {
            return req.bearer_auth(tok.trim());
        }
        req
    }

    pub async fn fetch_models(&self) -> Result<ModelsResponse, String> {
        let url = format!("{}/api/v1/models", self.base_url);
        let res = self
            .apply_auth(self.http.get(&url))
            .send()
            .await
            .map_err(|e| format!("连接 Orchestrator 失败: {e}"))?;
        if !res.status().is_success() {
            return Err(format!("GET /api/v1/models 返回 HTTP {}", res.status()));
        }
        res.json::<ModelsResponse>()
            .await
            .map_err(|e| format!("解析模型目录失败: {e}"))
    }

    pub async fn test_model(
        &self,
        provider: &str,
        model: &str,
    ) -> Result<ModelTestResult, String> {
        let url = format!("{}/api/v1/models/test", self.base_url);
        let res = self
            .apply_auth(
                self.http
                    .post(&url)
                    .json(&json!({ "provider": provider, "model": model })),
            )
            .send()
            .await
            .map_err(|e| format!("测试模型失败: {e}"))?;
        res.json::<ModelTestResult>()
            .await
            .map_err(|e| format!("解析测试结果失败: {e}"))
    }

    pub async fn start_ingest(
        &self,
        stp: &Path,
        routing: &Path,
        bom: &Path,
        product_code: &str,
        bom_version: &str,
    ) -> Result<String, String> {
        let url = format!("{}/api/v1/ingest", self.base_url);
        let form = reqwest::multipart::Form::new()
            .file("stp", stp)
            .await
            .map_err(|e| format!("读取 STEP 文件失败: {e}"))?
            .file("routing", routing)
            .await
            .map_err(|e| format!("读取工艺路线文件失败: {e}"))?
            .file("bom", bom)
            .await
            .map_err(|e| format!("读取 BOM 文件失败: {e}"))?
            .text("product_code", product_code.to_string())
            .text("bom_version", bom_version.to_string());
        let res = self
            .apply_auth(self.http.post(&url).multipart(form))
            .send()
            .await
            .map_err(|e| format!("启动导入失败: {e}"))?;
        if !res.status().is_success() {
            let status = res.status();
            let body = res.text().await.unwrap_or_default();
            return Err(format!("导入失败 (HTTP {status}): {body}"));
        }
        let body = res
            .json::<Value>()
            .await
            .map_err(|e| format!("解析导入响应失败: {e}"))?;
        body.get("ingest_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| "导入响应缺少 ingest_id".to_string())
    }

    pub async fn get_ingest(&self, ingest_id: &str) -> Result<IngestStatus, String> {
        let url = format!(
            "{}/api/v1/ingest/{}",
            self.base_url,
            encode_path_segment(ingest_id)
        );
        let res = self
            .apply_auth(self.http.get(&url))
            .send()
            .await
            .map_err(|e| format!("读取导入状态失败: {e}"))?;
        if !res.status().is_success() {
            let status = res.status();
            let body = res.text().await.unwrap_or_default();
            return Err(format!("读取导入状态失败 (HTTP {status}): {body}"));
        }
        res.json::<IngestStatus>()
            .await
            .map_err(|e| format!("解析导入状态失败: {e}"))
    }

    pub async fn suggest_materials(
        &self,
        ingest_id: &str,
        routing_steps: &[Value],
    ) -> Result<Vec<MaterialAssignment>, String> {
        let url = format!(
            "{}/api/v1/ingest/{}/assign-materials",
            self.base_url,
            encode_path_segment(ingest_id)
        );
        let res = self
            .apply_auth(
                self.http
                    .post(&url)
                    .json(&json!({ "routing_steps": routing_steps })),
            )
            .send()
            .await
            .map_err(|e| format!("物料建议请求失败: {e}"))?;
        if !res.status().is_success() {
            let status = res.status();
            let body = res.text().await.unwrap_or_default();
            return Err(format!("物料建议失败 (HTTP {status}): {body}"));
        }
        let body = res
            .json::<Value>()
            .await
            .map_err(|e| format!("解析物料建议失败: {e}"))?;
        serde_json::from_value(body.get("assignments").cloned().unwrap_or_else(|| json!([])))
            .map_err(|e| format!("解析物料建议失败: {e}"))
    }

    pub async fn confirm_ingest(
        &self,
        ingest_id: &str,
        job_id: &str,
        routing_steps: &[Value],
    ) -> Result<(String, usize), String> {
        let url = format!(
            "{}/api/v1/ingest/{}/confirm",
            self.base_url,
            encode_path_segment(ingest_id)
        );
        let res = self
            .apply_auth(
                self.http.post(&url).json(&json!({
                    "job_id": job_id,
                    "routing_steps": routing_steps
                })),
            )
            .send()
            .await
            .map_err(|e| format!("确认导入失败: {e}"))?;
        if !res.status().is_success() {
            let status = res.status();
            let body = res.text().await.unwrap_or_default();
            return Err(format!("确认导入失败 (HTTP {status}): {body}"));
        }
        let body = res
            .json::<Value>()
            .await
            .map_err(|e| format!("解析确认响应失败: {e}"))?;
        let confirmed_id = body
            .get("job_id")
            .and_then(Value::as_str)
            .unwrap_or(job_id)
            .to_string();
        let operation_count = body
            .get("operation_count")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        Ok((confirmed_id, operation_count))
    }

    pub async fn patch_instructions(
        &self,
        job_id: &str,
        op_code: &str,
        instructions_text: &str,
    ) -> Result<(), String> {
        let url = format!(
            "{}/api/v1/jobs/{}/operations/{}",
            self.base_url,
            encode_path_segment(job_id),
            encode_path_segment(op_code)
        );
        let res = self
            .apply_auth(
                self.http
                    .patch(&url)
                    .json(&json!({ "instructions_text": instructions_text })),
            )
            .send()
            .await
            .map_err(|e| format!("更新工序草稿失败: {e}"))?;
        if !res.status().is_success() {
            let status = res.status();
            let body = res.text().await.unwrap_or_default();
            return Err(format!("更新工序草稿失败 (HTTP {status}): {body}"));
        }
        Ok(())
    }

    pub async fn download_export(
        &self,
        job_id: &str,
        out_path: &Path,
    ) -> Result<PathBuf, String> {
        let url = format!(
            "{}/api/v1/jobs/{}/download",
            self.base_url,
            encode_path_segment(job_id)
        );
        let res = self
            .apply_auth(self.http.get(&url))
            .send()
            .await
            .map_err(|e| format!("下载 XLSX 失败: {e}"))?;
        if !res.status().is_success() {
            let status = res.status();
            let body = res.text().await.unwrap_or_default();
            return Err(format!("下载 XLSX 失败 (HTTP {status}): {body}"));
        }
        let bytes = res
            .bytes()
            .await
            .map_err(|e| format!("读取 XLSX 响应失败: {e}"))?;
        std::fs::write(out_path, bytes)
            .map_err(|e| format!("写入 XLSX 失败 ({}): {e}", out_path.display()))?;
        Ok(out_path.to_path_buf())
    }

    pub async fn get_job(&self, job_id: &str) -> Result<JobDetail, String> {
        let url = format!(
            "{}/api/v1/jobs/{}",
            self.base_url,
            encode_path_segment(job_id)
        );
        let res = self
            .apply_auth(self.http.get(&url))
            .send()
            .await
            .map_err(|e| format!("读取作业失败: {e}"))?;
        if !res.status().is_success() {
            return Err(format!("GET /api/v1/jobs/{job_id} 返回 HTTP {}", res.status()));
        }
        res.json::<JobDetail>()
            .await
            .map_err(|e| format!("解析作业详情失败: {e}"))
    }

    pub async fn signoff(
        &self,
        job_id: &str,
        op_code: &str,
        pe: &str,
        qe: &str,
        clear_flags_reason: Option<&str>,
    ) -> Result<String, String> {
        let url = format!(
            "{}/api/v1/jobs/{}/operations/{}/signoff",
            self.base_url,
            encode_path_segment(job_id),
            encode_path_segment(op_code)
        );
        let reason = clear_flags_reason.map(str::trim).filter(|s| !s.is_empty());
        let body = if let Some(r) = reason {
            json!({
                "process_engineer": pe,
                "quality_engineer": qe,
                "clear_flags": true,
                "clear_flags_reason": r
            })
        } else {
            json!({
                "process_engineer": pe,
                "quality_engineer": qe,
                "clear_flags": false
            })
        };
        let res = self
            .apply_auth(self.http.post(&url).json(&body))
            .send()
            .await
            .map_err(|e| format!("签署请求失败: {e}"))?;
        if !res.status().is_success() {
            let status = res.status();
            let detail = res.text().await.unwrap_or_default();
            return Err(format!("签署失败 (HTTP {status}): {detail}"));
        }
        Ok(format!("工序 {op_code} 已签署（PE: {pe} / QE: {qe}）"))
    }

    pub async fn release_job(&self, job_id: &str) -> Result<String, String> {
        let url = format!(
            "{}/api/v1/jobs/{}/export",
            self.base_url,
            encode_path_segment(job_id)
        );
        let res = self
            .apply_auth(self.http.post(&url).json(&json!({})))
            .send()
            .await
            .map_err(|e| format!("发布请求失败: {e}"))?;
        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        if !status.is_success() {
            if status == reqwest::StatusCode::CONFLICT
                && let Ok(value) = serde_json::from_str::<Value>(&body)
                && value.get("code").and_then(Value::as_str) == Some("RELEASE_GATE_LOCKED")
            {
                let blockers = value
                    .get("blockers")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join("；")
                    })
                    .unwrap_or_default();
                return Err(format!("发布被拦截，未解决阻塞项: {blockers}"));
            }
            return Err(format!("发布拦截 (HTTP {status}): {body}"));
        }
        Ok(format!("发布完成: {body}"))
    }

    pub async fn stream_chat(
        &self,
        job_id: &str,
        op_code: &str,
        message: &str,
        tx: UnboundedSender<StreamUpdate>,
    ) {
        let url = format!(
            "{}/api/v1/jobs/{}/operations/{}/chat/stream",
            self.base_url,
            encode_path_segment(job_id),
            encode_path_segment(op_code)
        );
        let res = match self
            .apply_auth(self.http.post(&url).json(&json!({ "message": message })))
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(StreamUpdate::Error(format!("对话流请求失败: {e}")));
                return;
            }
        };

        if !res.status().is_success() {
            let _ = tx.send(StreamUpdate::Error(format!(
                "对话流返回 HTTP {}",
                res.status()
            )));
            return;
        }

        let mut stream = res.bytes_stream();
        let mut buf = String::new();
        let mut current_event = String::new();
        while let Some(chunk) = stream.next().await {
            let Ok(bytes) = chunk else {
                let _ = tx.send(StreamUpdate::Error("SSE 读取中断".to_string()));
                return;
            };
            buf.push_str(&String::from_utf8_lossy(&bytes));
            while let Some(pos) = buf.find('\n') {
                let line = buf[..pos].trim_end_matches('\r').to_string();
                buf.drain(..=pos);
                if let Some(ev) = line.strip_prefix("event:") {
                    current_event = ev.trim().to_string();
                } else if let Some(data) = line.strip_prefix("data:")
                    && let Ok(val) = serde_json::from_str::<Value>(data.trim())
                {
                    if current_event == "delta" {
                        if let Some(t) = val.get("text").and_then(Value::as_str) {
                            let _ = tx.send(StreamUpdate::ChatDelta(t.to_string()));
                        }
                    } else if current_event == "done" {
                        let message = val.get("message");
                        let reply = message
                            .and_then(|m| m.get("text"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let _ = tx.send(StreamUpdate::ChatDone(reply));
                        if message
                            .and_then(|m| m.get("proposal"))
                            .and_then(Value::as_str)
                            .is_some()
                        {
                            let _ = tx.send(StreamUpdate::Status(
                                "有可采纳修改稿，可使用 /adopt".to_string(),
                            ));
                        }
                    } else if current_event == "error" {
                        let msg = val
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("AGENT_UNAVAILABLE")
                            .to_string();
                        let _ = tx.send(StreamUpdate::Error(msg));
                    }
                }
            }
        }
    }

    pub async fn stream_generate(&self, job_id: &str, tx: UnboundedSender<StreamUpdate>) {
        let url = format!(
            "{}/api/v1/jobs/{}/generate/stream",
            self.base_url,
            encode_path_segment(job_id)
        );
        let res = match self
            .apply_auth(self.http.post(&url).json(&json!({})))
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(StreamUpdate::Error(format!("生成流请求失败: {e}")));
                return;
            }
        };

        if !res.status().is_success() {
            let _ = tx.send(StreamUpdate::Error(format!(
                "生成流返回 HTTP {}",
                res.status()
            )));
            return;
        }

        let mut stream = res.bytes_stream();
        let mut buf = String::new();
        let mut current_event = String::new();
        while let Some(chunk) = stream.next().await {
            let Ok(bytes) = chunk else {
                let _ = tx.send(StreamUpdate::Error("生成流中断".to_string()));
                return;
            };
            buf.push_str(&String::from_utf8_lossy(&bytes));
            while let Some(pos) = buf.find('\n') {
                let line = buf[..pos].trim_end_matches('\r').to_string();
                buf.drain(..=pos);
                if let Some(ev) = line.strip_prefix("event:") {
                    current_event = ev.trim().to_string();
                } else if let Some(data) = line.strip_prefix("data:")
                    && let Ok(val) = serde_json::from_str::<Value>(data.trim())
                {
                    if current_event == "delta" {
                        let op_code = val
                            .get("op_code")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let text = val
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let _ = tx.send(StreamUpdate::GenDelta { op_code, text });
                    } else if current_event == "op" {
                        let op_code = val
                            .get("op_code")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let state = val
                            .get("state")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let _ = tx.send(StreamUpdate::GenOpDone { op_code, state });
                    } else if current_event == "done" {
                        let _ = tx.send(StreamUpdate::GenAllDone);
                    }
                }
            }
        }
    }
}

fn encode_path_segment(segment: &str) -> String {
    let mut encoded = String::new();
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

pub fn load_local_settings_fallback() -> Option<ModelsResponse> {
    let path = default_settings_path()?;
    let raw = std::fs::read_to_string(path).ok()?;
    parse_local_settings_json(&raw)
}

fn default_settings_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("SOP_STUDIO_SETTINGS") {
        return Some(PathBuf::from(p));
    }
    dirs::home_dir().map(|h| h.join(".sop-studio").join("settings.json"))
}

pub fn parse_local_settings_json(raw: &str) -> Option<ModelsResponse> {
    let val: Value = serde_json::from_str(raw).ok()?;
    let default = match (
        val.get("defaultProvider").and_then(Value::as_str),
        val.get("defaultModel").and_then(Value::as_str),
    ) {
        (Some(p), Some(m)) => Some(ModelSelection {
            provider: p.to_string(),
            model: m.to_string(),
            thinking_level: val
                .get("defaultThinkingLevel")
                .and_then(Value::as_str)
                .map(str::to_string),
        }),
        _ => None,
    };
    let fallback = match (
        val.get("fallbackProvider").and_then(Value::as_str),
        val.get("fallbackModel").and_then(Value::as_str),
    ) {
        (Some(p), Some(m)) => Some(ModelSelection {
            provider: p.to_string(),
            model: m.to_string(),
            thinking_level: None,
        }),
        _ => None,
    };

    let mut channels = Vec::new();
    if let Some(arr) = val.get("channels").and_then(Value::as_array) {
        for ch in arr {
            let (Some(id), Some(name), Some(protocol), Some(base_url)) = (
                ch.get("id").and_then(Value::as_str),
                ch.get("name").and_then(Value::as_str),
                ch.get("protocol").and_then(Value::as_str),
                ch.get("baseUrl").and_then(Value::as_str),
            ) else {
                continue;
            };
            let api_key = ch.get("apiKey").and_then(Value::as_str).unwrap_or("");
            let models = ch
                .get("models")
                .and_then(Value::as_array)
                .map(|m_arr| {
                    m_arr
                        .iter()
                        .filter_map(|m| {
                            Some(ChannelModelEntry {
                                id: m.get("id").and_then(Value::as_str)?.to_string(),
                                name: m.get("name").and_then(Value::as_str).map(str::to_string),
                                context_window: m.get("contextWindow").and_then(Value::as_u64),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            channels.push(AgentChannelDto {
                id: id.to_string(),
                name: name.to_string(),
                protocol: protocol.to_string(),
                base_url: base_url.to_string(),
                has_api_key: !api_key.is_empty(),
                api_key_masked: mask_key(api_key),
                enabled: ch.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                models,
            });
        }
    }

    let mut task_routes = BTreeMap::new();
    if let Some(obj) = val.get("taskRoutes").and_then(Value::as_object) {
        for (k, v) in obj {
            if let (Some(p), Some(m)) = (
                v.get("provider").and_then(Value::as_str),
                v.get("model").and_then(Value::as_str),
            ) {
                task_routes.insert(
                    k.clone(),
                    ModelSelection {
                        provider: p.to_string(),
                        model: m.to_string(),
                        thinking_level: v
                            .get("thinkingLevel")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    },
                );
            }
        }
    }

    Some(ModelsResponse {
        default,
        fallback,
        task_routes,
        channels,
        providers: Vec::new(),
        error: None,
    })
}

fn mask_key(key: &str) -> String {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "****".to_string();
    }
    let prefix: String = chars.iter().take(4).collect();
    let suffix: String = chars.iter().skip(chars.len() - 4).collect();
    format!("{prefix}****{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_local_settings_and_masks_channel_secrets() {
        let json = r#"{
            "defaultProvider": "ch-deepseek",
            "defaultModel": "deepseek-chat",
            "defaultThinkingLevel": "medium",
            "channels": [{
                "id": "ch-deepseek",
                "name": "DeepSeek",
                "protocol": "openai-completions",
                "baseUrl": "https://api.deepseek.com/v1",
                "apiKey": "sk-1234567890abcdef",
                "enabled": true,
                "models": [{ "id": "deepseek-chat" }]
            }],
            "taskRoutes": {
                "routing": { "provider": "ch-deepseek", "model": "deepseek-chat", "thinkingLevel": "low" }
            }
        }"#;
        let parsed = parse_local_settings_json(json);
        assert!(parsed.is_some());
        if let Some(m) = parsed {
            assert_eq!(m.channels.len(), 1);
            assert_eq!(m.channels[0].api_key_masked, "sk-1****cdef");
            assert_eq!(
                m.task_routes.get("routing").map(|r| r.model.as_str()),
                Some("deepseek-chat")
            );
        }
    }
}
