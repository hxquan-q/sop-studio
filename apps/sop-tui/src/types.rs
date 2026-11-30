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
    pub ecn_code: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub has_backdrop: bool,
    #[serde(default)]
    pub blockers: Vec<String>,
    #[serde(default)]
    pub operations: Vec<OperationState>,
    #[serde(default)]
    pub audit: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationState {
    #[serde(default)]
    pub op_name: String,
    pub slice: OperationSlice,
    #[serde(default)]
    pub candidate: CandidateOutput,
    #[serde(default)]
    pub scorecard: GuardrailScorecard,
    #[serde(default)]
    pub signoff: Option<SignoffInfo>,
    #[serde(default)]
    pub generation: Option<GenerationStatus>,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub chat: Vec<ChatEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationSlice {
    pub op_code: String,
    #[serde(default)]
    pub sheet_name: String,
    #[serde(default)]
    pub is_critical_star: bool,
    #[serde(default)]
    pub ambiguity_flag: bool,
    #[serde(default)]
    pub quality_flags: Vec<String>,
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
    #[serde(default)]
    pub callouts: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GuardrailScorecard {
    #[serde(rename = "allPassed", default)]
    pub all_passed: bool,
    #[serde(default)]
    pub gates: BTreeMap<String, GateVerdict>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GateVerdict {
    #[serde(default)]
    pub passed: bool,
    #[serde(default)]
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SignoffInfo {
    #[serde(default)]
    pub process_engineer: Option<String>,
    #[serde(default)]
    pub quality_engineer: Option<String>,
    #[serde(default)]
    pub signed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GenerationStatus {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub attempts: Option<u32>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatEntry {
    pub role: String,
    pub text: String,
    #[serde(default)]
    pub proposal: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestStage {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub error: Option<String>,
}

impl Default for IngestStage {
    fn default() -> Self {
        Self {
            state: "pending".to_string(),
            error: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct IngestStages {
    #[serde(default)]
    pub bom: IngestStage,
    #[serde(default)]
    pub routing: IngestStage,
    #[serde(default)]
    pub model: IngestStage,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BomRow {
    #[serde(default)]
    pub part_code: String,
    #[serde(default)]
    pub bom_name: String,
    #[serde(default)]
    pub qty: f64,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub bom_sheet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MaterialAssignment {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub op_code: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct IngestStatus {
    #[serde(default)]
    pub ingest_id: String,
    #[serde(default)]
    pub product_code: String,
    #[serde(default)]
    pub bom_version: String,
    #[serde(default)]
    pub stages: IngestStages,
    #[serde(default)]
    pub bom_rows: Vec<BomRow>,
    #[serde(default)]
    pub routing_steps: Vec<serde_json::Value>,
    #[serde(default)]
    pub has_backdrop: bool,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserializes_server_job_shape() {
        let raw = r#"{
          "job_id":"job-42",
          "product_code":"P-42",
          "bom_version":"B3",
          "ecn_code":"E7",
          "updated_at":"2026-11-17T10:00:00.000Z",
          "has_backdrop":true,
          "blockers":["OP10: unresolved quality_flags"],
          "operations":[{
            "slice":{
              "op_code":"OP10",
              "sheet_name":"装配",
              "is_critical_star":true,
              "ambiguity_flag":false,
              "quality_flags":["CHECK_ME"],
              "active_parts":[{"part_code":"P1","bom_name":"支架","bom_qty":2,"unit":"件"}]
            },
            "candidate":{"instructions_text":"1、安装支架(P1) × 2 件","callouts":[]},
            "scorecard":{
              "allPassed":false,
              "gates":{
                "G1":{"passed":true,"reasons":[]},
                "G2":{"passed":false,"reasons":["缺少动作步骤"]},
                "G3":{"passed":true,"reasons":[]},
                "G4":{"passed":true,"reasons":[]}
              }
            },
            "signoff":{"process_engineer":"张工","quality_engineer":"李工","signed_at":"2026-11-17T10:00:00.000Z"},
            "author":"agent",
            "generation":{"state":"done","attempts":2},
            "chat":[{"role":"assistant","text":"建议调整","proposal":"1、按规定安装支架","at":"2026-11-17T09:00:00.000Z"}],
            "op_name":"支架装配"
          }],
          "audit":[{"at":"2026-11-17T10:00:00.000Z","actor":"张工","action":"review"}]
        }"#;
        let parsed = serde_json::from_str::<JobDetail>(raw).ok();
        assert!(parsed.is_some());
        let Some(job) = parsed else { return };
        assert_eq!(job.job_id, "job-42");
        assert_eq!(job.operations[0].scorecard.gates["G2"].reasons, ["缺少动作步骤"]);
        assert_eq!(job.operations[0].signoff.as_ref().and_then(|s| s.process_engineer.as_deref()), Some("张工"));
        assert_eq!(job.operations[0].generation.as_ref().map(|g| g.state.as_str()), Some("done"));
        assert_eq!(job.operations[0].slice.quality_flags, ["CHECK_ME"]);
        assert_eq!(job.operations[0].chat[0].proposal.as_deref(), Some("1、按规定安装支架"));
    }

    #[test]
    fn deserializes_server_ingest_status_shape() {
        let raw = r#"{
          "ingest_id":"ing-7",
          "product_code":"P-7",
          "bom_version":"B1",
          "stages":{
            "bom":{"state":"done"},
            "routing":{"state":"done"},
            "model":{"state":"error","error":"STEP_PARSE_FAILED"}
          },
          "bom_rows":[{"part_code":"P1","bom_name":"支架","qty":2,"unit":"件","bom_sheet":"BOM"}],
          "routing_steps":[{"op_code":"OP10","op_name":"装配","materials":[]}],
          "has_backdrop":false
        }"#;
        let parsed = serde_json::from_str::<IngestStatus>(raw).ok();
        assert!(parsed.is_some());
        let Some(ingest) = parsed else { return };
        assert_eq!(ingest.stages.model.state, "error");
        assert_eq!(ingest.bom_rows[0].qty, 2.0);
        assert_eq!(ingest.routing_steps[0]["op_code"], "OP10");
    }
}
