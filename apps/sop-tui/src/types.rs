use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ModelSelection {
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub thinking_level: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ChannelModelEntry {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub context_window: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentChannelDto {
    pub id: String,
    pub name: String,
    pub protocol: String,
    pub base_url: String,
    #[serde(default)]
    pub has_api_key: bool,
    #[serde(default)]
    pub api_key_masked: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub models: Vec<ChannelModelEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ModelsResponse {
    #[serde(default)]
    pub default: Option<ModelSelection>,
    #[serde(default)]
    pub fallback: Option<ModelSelection>,
    #[serde(default)]
    pub task_routes: BTreeMap<String, ModelSelection>,
    #[serde(default)]
    pub channels: Vec<AgentChannelDto>,
    #[serde(default)]
    pub providers: Vec<ProviderSummary>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSummary {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub models: Vec<ChannelModelEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelTestResult {
    pub ok: bool,
    #[serde(default)]
    pub latency_ms: u64,
    #[serde(default)]
    pub reply: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobDetail {
    pub job_id: String,
    pub product_code: String,
    pub bom_version: String,
    #[serde(default)]
    pub blockers: Vec<String>,
    #[serde(default)]
    pub operations: Vec<OperationState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationState {
    #[serde(default)]
    pub op_name: String,
    pub slice: OperationSlice,
    pub candidate: CandidateOutput,
    pub scorecard: GuardrailScorecard,
    #[serde(default)]
    pub quality_flags: Vec<String>,
    #[serde(default)]
    pub signoff: Option<SignoffInfo>,
    #[serde(default)]
    pub chat: Vec<ChatEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationSlice {
    pub op_code: String,
    #[serde(default)]
    pub is_critical_star: bool,
    #[serde(default)]
    pub active_parts: Vec<ActivePart>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivePart {
    pub part_code: String,
    pub bom_name: String,
    #[serde(default)]
    pub bom_qty: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CandidateOutput {
    #[serde(default)]
    pub instructions_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GuardrailScorecard {
    #[serde(default)]
    pub overall_pass: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignoffInfo {
    #[serde(default)]
    pub pe_engineer: Option<String>,
    #[serde(default)]
    pub qe_engineer: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatEntry {
    pub role: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SolidCraftBody {
    pub name: String,
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl SolidCraftBody {
    pub fn size_mm(&self) -> [f64; 3] {
        [
            (self.max[0] - self.min[0]).abs(),
            (self.max[1] - self.min[1]).abs(),
            (self.max[2] - self.min[2]).abs(),
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SolidCraftEvalSummary {
    pub source_path: String,
    pub bodies: Vec<SolidCraftBody>,
    pub raw_summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolInfo {
    pub name: String,
    #[serde(default)]
    pub description: String,
}
