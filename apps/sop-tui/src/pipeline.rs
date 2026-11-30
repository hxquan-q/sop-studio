use crate::types::{BomRow, MaterialAssignment};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageId {
    Import,
    AgentParse,
    AgentAssign,
    HumanConfirmRouting,
    AgentGenerate,
    HumanReview,
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Agent,
    Human,
}

impl StageId {
    pub fn owner(self) -> Owner {
        match self {
            Self::AgentParse | Self::AgentAssign | Self::AgentGenerate => Owner::Agent,
            Self::Import | Self::HumanConfirmRouting | Self::HumanReview | Self::Release => {
                Owner::Human
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageStatus {
    Pending,
    Running,
    AwaitingHuman,
    Done,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignmentDecision {
    Pending,
    Accepted,
    Rejected,
}

#[derive(Debug, Clone)]
pub struct Pipeline {
    pub stages: Vec<(StageId, StageStatus)>,
    pub ingest_id: Option<String>,
    pub product_code: String,
    pub bom_version: String,
    pub bom_rows: Vec<BomRow>,
    pub routing_steps: Vec<Value>,
    pub assignments: Vec<(MaterialAssignment, AssignmentDecision)>,
    pub job_id: Option<String>,
}

impl Default for Pipeline {
    fn default() -> Self {
        Self {
            stages: vec![
                (StageId::Import, StageStatus::AwaitingHuman),
                (StageId::AgentParse, StageStatus::Pending),
                (StageId::AgentAssign, StageStatus::Pending),
                (StageId::HumanConfirmRouting, StageStatus::Pending),
                (StageId::AgentGenerate, StageStatus::Pending),
                (StageId::HumanReview, StageStatus::Pending),
                (StageId::Release, StageStatus::Pending),
            ],
            ingest_id: None,
            product_code: String::new(),
            bom_version: String::new(),
            bom_rows: Vec::new(),
            routing_steps: Vec::new(),
            assignments: Vec::new(),
            job_id: None,
        }
    }
}

impl Pipeline {
    pub fn current(&self) -> StageId {
        self.stages
            .iter()
            .find(|(_, status)| *status != StageStatus::Done)
            .map(|(stage, _)| *stage)
            .unwrap_or(StageId::Release)
    }

    pub fn status(&self, stage: StageId) -> &StageStatus {
        self.stages
            .iter()
            .find(|(candidate, _)| *candidate == stage)
            .map(|(_, status)| status)
            .unwrap_or(&StageStatus::Pending)
    }

    pub fn set(&mut self, stage: StageId, status: StageStatus) {
        if let Some((_, current)) = self
            .stages
            .iter_mut()
            .find(|(candidate, _)| *candidate == stage)
        {
            *current = status;
        }
    }

    pub fn decide(
        &mut self,
        index: Option<usize>,
        decision: AssignmentDecision,
    ) -> Result<(), String> {
        if self.current() != StageId::HumanConfirmRouting {
            return Err("当前阶段不接受物料分配决定".to_string());
        }
        if let Some(index) = index {
            let Some((_, current)) = self.assignments.get_mut(index) else {
                return Err(format!("不存在第 {} 条物料建议", index + 1));
            };
            *current = decision;
        } else {
            for (_, current) in &mut self.assignments {
                *current = decision;
            }
        }
        Ok(())
    }

    pub fn merge_accepted_assignments(&mut self) -> Result<(), String> {
        for (assignment, decision) in &self.assignments {
            if *decision != AssignmentDecision::Accepted {
                continue;
            }
            let Some(step) = self.routing_steps.iter_mut().find(|step| {
                step.get("op_code").and_then(Value::as_str) == Some(assignment.op_code.as_str())
            }) else {
                return Err(format!(
                    "物料建议 {} 指向未知工序 {}",
                    assignment.code, assignment.op_code
                ));
            };
            let materials = step
                .get_mut("materials")
                .and_then(Value::as_array_mut)
                .ok_or_else(|| format!("工序 {} 的 materials 不是数组", assignment.op_code))?;
            if materials
                .iter()
                .any(|item| item.get("code").and_then(Value::as_str) == Some(&assignment.code))
            {
                continue;
            }
            let matching_rows: Vec<&BomRow> = self
                .bom_rows
                .iter()
                .filter(|row| row.part_code == assignment.code)
                .collect();
            if matching_rows.is_empty() {
                return Err(format!("BOM 中不存在物料 {}", assignment.code));
            }
            let qty: f64 = matching_rows.iter().map(|row| row.qty).sum();
            materials.push(json!({
                "code": assignment.code,
                "name": matching_rows[0].bom_name,
                "qty": qty
            }));
        }
        Ok(())
    }

    pub fn next_action_hint(&self) -> String {
        if let StageStatus::Failed(error) = self.status(self.current()) {
            return format!("Agent 阶段失败：{error}");
        }
        match self.current() {
            StageId::Import => "人工开始：/import <stp> <bom> <routing> <产品编码> <BOM版本>".to_string(),
            StageId::AgentParse | StageId::AgentAssign | StageId::AgentGenerate => {
                "Agent 正在处理，请等待自动推进".to_string()
            }
            StageId::HumanConfirmRouting => {
                let job = self.job_id.as_deref().unwrap_or("<job_id>");
                if self.assignments.is_empty() {
                    format!("人工确认：/confirm {job}")
                } else {
                    "人工验收：/assign accept all 或 /assign reject <n>，然后 /confirm "
                        .to_string()
                        + job
                }
            }
            StageId::HumanReview => {
                "人工复核：逐工序 /approve 或 /revise <反馈>，有修改稿时 /adopt".to_string()
            }
            StageId::Release => {
                "人工发布：/release [out.xlsx]，导出并下载 XLSX".to_string()
            }
        }
    }

    pub fn on_job(&mut self, job: &crate::types::JobDetail) {
        self.job_id = Some(job.job_id.clone());
        self.set(StageId::Import, StageStatus::Done);
        self.set(StageId::AgentParse, StageStatus::Done);
        self.set(StageId::AgentAssign, StageStatus::Done);
        self.set(StageId::HumanConfirmRouting, StageStatus::Done);
        let generating = job.operations.iter().any(|op| {
            op.generation
                .as_ref()
                .is_some_and(|generation| matches!(generation.state.as_str(), "queued" | "running"))
        });
        if generating {
            self.set(StageId::AgentGenerate, StageStatus::Running);
            self.set(StageId::HumanReview, StageStatus::Pending);
            self.set(StageId::Release, StageStatus::Pending);
        } else {
            self.set(StageId::AgentGenerate, StageStatus::Done);
            self.set(StageId::HumanReview, StageStatus::AwaitingHuman);
        }
        if job.blockers.is_empty() {
            self.set(StageId::HumanReview, StageStatus::Done);
            self.set(StageId::Release, StageStatus::AwaitingHuman);
        } else {
            self.set(StageId::Release, StageStatus::Pending);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{AgentAction, AppState};
    use crate::client::StreamUpdate;
    use crate::types::{BomRow, IngestStage, IngestStatus, IngestStages, JobDetail, MaterialAssignment};
    use serde_json::json;

    fn ingest(state: &str) -> IngestStatus {
        IngestStatus {
            ingest_id: "ing-1".to_string(),
            product_code: "P1".to_string(),
            bom_version: "B1".to_string(),
            stages: IngestStages {
                bom: IngestStage { state: state.to_string(), error: None },
                routing: IngestStage { state: state.to_string(), error: None },
                model: IngestStage { state: state.to_string(), error: None },
            },
            bom_rows: vec![BomRow {
                part_code: "A".to_string(),
                bom_name: "螺钉".to_string(),
                qty: 2.0,
                unit: "个".to_string(),
                bom_sheet: "BOM".to_string(),
            }],
            routing_steps: vec![json!({"op_code":"OP10","materials":[]})],
            has_backdrop: false,
        }
    }

    fn job(generation_state: &str, blockers: Vec<String>) -> JobDetail {
        let mut value = json!({
            "job_id":"job-1",
            "product_code":"P1",
            "bom_version":"B1",
            "blockers":blockers,
            "operations":[{
                "slice":{"op_code":"OP10","sheet_name":"装配","is_critical_star":false},
                "candidate":{"instructions_text":"安装"},
                "scorecard":{"allPassed":true,"gates":{}},
                "author":"agent",
                "generation":{"state":generation_state}
            }]
        });
        if generation_state == "done" {
            value["operations"][0]["generation"] = json!({"state":"done"});
        }
        serde_json::from_value(value).unwrap_or_else(|_| JobDetail {
            job_id: "job-1".to_string(),
            product_code: "P1".to_string(),
            bom_version: "B1".to_string(),
            ecn_code: None,
            updated_at: None,
            has_backdrop: false,
            blockers: Vec::new(),
            operations: Vec::new(),
            audit: Vec::new(),
        })
    }

    #[test]
    fn applies_full_agent_human_transition_sequence() {
        let mut app = AppState::new("http://127.0.0.1:8787".to_string(), None);
        assert_eq!(
            app.apply_stream_update(StreamUpdate::IngestProgress(ingest("running"))),
            Some(AgentAction::PollIngest("ing-1".to_string()))
        );
        assert_eq!(
            app.apply_stream_update(StreamUpdate::IngestReady(ingest("done"))),
            Some(AgentAction::SuggestMaterials)
        );
        assert_eq!(
            app.apply_stream_update(StreamUpdate::AssignmentsReady(Vec::new())),
            None
        );
        assert_eq!(app.pipeline.current(), StageId::HumanConfirmRouting);
        app.pipeline.job_id = Some("job-1".to_string());
        assert_eq!(
            app.apply_stream_update(StreamUpdate::GenAllDone),
            Some(AgentAction::RefreshJob("job-1".to_string()))
        );
        assert_eq!(
            app.apply_stream_update(StreamUpdate::JobLoaded(job("running", vec!["pending".to_string()]))),
            Some(AgentAction::StartGenerate("job-1".to_string()))
        );
        assert_eq!(app.pipeline.status(StageId::AgentGenerate), &StageStatus::Running);
        app.apply_stream_update(StreamUpdate::JobLoaded(job("done", vec!["review".to_string()])));
        assert_eq!(app.pipeline.status(StageId::HumanReview), &StageStatus::AwaitingHuman);
        app.apply_stream_update(StreamUpdate::JobLoaded(job("done", vec![])));
        assert_eq!(app.pipeline.status(StageId::HumanReview), &StageStatus::Done);
        assert_eq!(app.pipeline.status(StageId::Release), &StageStatus::AwaitingHuman);
    }

    #[test]
    fn ingest_routing_failure_marks_parse_failed() {
        let mut app = AppState::new("http://127.0.0.1:8787".to_string(), None);
        let mut status = ingest("done");
        status.stages.routing = IngestStage {
            state: "error".to_string(),
            error: Some("ROUTING_PARSE_FAILED".to_string()),
        };
        assert_eq!(
            app.apply_stream_update(StreamUpdate::IngestReady(status)),
            None
        );
        assert_eq!(
            app.pipeline.status(StageId::AgentParse),
            &StageStatus::Failed("ROUTING_PARSE_FAILED".to_string())
        );
    }

    #[test]
    fn merges_only_accepted_nonduplicate_assignments_and_sums_bom_qty() {
        let mut pipeline = Pipeline {
            bom_rows: vec![
                BomRow {
                    part_code: "A".to_string(),
                    bom_name: "螺钉".to_string(),
                    qty: 2.0,
                    unit: "个".to_string(),
                    bom_sheet: "BOM".to_string(),
                },
                BomRow {
                    part_code: "A".to_string(),
                    bom_name: "螺钉".to_string(),
                    qty: 3.0,
                    unit: "个".to_string(),
                    bom_sheet: "BOM2".to_string(),
                },
                BomRow {
                    part_code: "B".to_string(),
                    bom_name: "垫片".to_string(),
                    qty: 1.0,
                    unit: "个".to_string(),
                    bom_sheet: "BOM".to_string(),
                },
            ],
            routing_steps: vec![
                json!({"op_code":"OP10","materials":[{"code":"A","name":"旧名","qty":1}]}),
            ],
            assignments: vec![
                (
                    MaterialAssignment {
                        code: "A".to_string(),
                        op_code: "OP10".to_string(),
                        reason: "匹配".to_string(),
                    },
                    AssignmentDecision::Accepted,
                ),
                (
                    MaterialAssignment {
                        code: "B".to_string(),
                        op_code: "OP10".to_string(),
                        reason: "候选".to_string(),
                    },
                    AssignmentDecision::Rejected,
                ),
            ],
            ..Pipeline::default()
        };
        assert!(pipeline.merge_accepted_assignments().is_ok());
        assert_eq!(pipeline.routing_steps[0]["materials"].as_array().map(Vec::len), Some(1));
        pipeline.routing_steps[0]["materials"] = json!([]);
        pipeline.assignments[0].1 = AssignmentDecision::Accepted;
        assert!(pipeline.merge_accepted_assignments().is_ok());
        assert_eq!(pipeline.routing_steps[0]["materials"][0]["qty"], 5.0);
    }

    #[test]
    fn rejects_assignment_for_unknown_operation_and_hints_follow_current_stage() {
        let mut pipeline = Pipeline::default();
        let import_hint = pipeline.next_action_hint();
        pipeline.ingest_id = Some("ing-1".to_string());
        pipeline.set(StageId::Import, StageStatus::Done);
        pipeline.set(StageId::AgentParse, StageStatus::Running);
        assert_ne!(import_hint, pipeline.next_action_hint());
        pipeline.assignments.push((
            MaterialAssignment { code:"A".to_string(), op_code:"BAD".to_string(), reason:"".to_string() },
            AssignmentDecision::Accepted,
        ));
        assert!(pipeline.merge_accepted_assignments().is_err());
    }
}
