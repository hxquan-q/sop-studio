//! 只解释本次验收的白名单摘要；不分析原始日志、启动进程或访问网络。

use serde::{Deserialize, Serialize};

pub(super) const SUMMARY_LIMIT: u64 = 32 * 1024;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Source {
    ApprovedRun,
    LocalStub,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Attempt {
    DnsFailure {},
    NoTcpConnection {},
    TlsFailure {},
    NoHttpResponse {},
    UnknownTransport {},
    Http { status: u16 },
}

impl Attempt {
    fn status(self) -> Option<u16> {
        match self {
            Self::Http { status } => Some(status),
            _ => None,
        }
    }

    fn failure(self) -> Option<Stage> {
        match self {
            Self::Http { status: 200..=299 } => None,
            Self::DnsFailure {} => Some(Stage::DnsBeforeTcp),
            Self::NoTcpConnection {} => Some(Stage::NoTcpConnection),
            Self::TlsFailure {} => Some(Stage::TlsBeforeHttp),
            Self::NoHttpResponse {} => Some(Stage::NoHttpResponse),
            Self::UnknownTransport {} => Some(Stage::UnknownTransport),
            Self::Http { status: 401 | 403 } => Some(Stage::HttpAuthOrAccessRejected),
            Self::Http { .. } => Some(Stage::OtherHttpStatus),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Progress {
    tool_calls: u32,
    typed_cad_questions: u32,
    accepted_cad_choices: u32,
    pre_choice_mutations: u32,
    draft_writes: u32,
    render_jobs: u32,
    completed_render_jobs: u32,
    workbook_revisions: u32,
}

impl Progress {
    fn is_consistent(self) -> bool {
        self.accepted_cad_choices <= self.typed_cad_questions
            && self.typed_cad_questions <= self.tool_calls
            && self.completed_render_jobs <= self.render_jobs
            && (self.tool_calls != 0
                || (self.pre_choice_mutations == 0
                    && self.draft_writes == 0
                    && self.render_jobs == 0
                    && self.workbook_revisions == 0))
    }

    fn no_outputs(self) -> bool {
        self.draft_writes == 0 && self.render_jobs == 0 && self.workbook_revisions == 0
    }

    fn complete(self) -> bool {
        self.typed_cad_questions == 1
            && self.accepted_cad_choices == 1
            && self.draft_writes > 0
            && self.render_jobs == 1
            && self.completed_render_jobs == 1
            && self.workbook_revisions == 1
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Summary {
    schema_version: u32,
    source: Source,
    transport_attempts: Vec<Attempt>,
    progress: Progress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Stage {
    NotRun,
    DnsBeforeTcp,
    NoTcpConnection,
    TlsBeforeHttp,
    NoHttpResponse,
    UnknownTransport,
    HttpAuthOrAccessRejected,
    OtherHttpStatus,
    ResponseWithoutTools,
    ToolsWithoutOutput,
    PreChoiceMutation,
    IncompleteWorkflow,
    ArtifactProofInvalid,
    LocalStubArtifactsVerified,
    ApprovedRunArtifactsVerified,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Report {
    source: Source,
    stage: Stage,
    transport_attempts: usize,
    http_responses: usize,
    successful_http_responses: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    http_status: Option<u16>,
    progress: Progress,
}

impl Report {
    pub(super) fn approved_artifacts_verified(&self) -> bool {
        self.stage == Stage::ApprovedRunArtifactsVerified
    }
}

pub(super) fn evaluate(input: &[u8], verify_artifacts: impl FnOnce() -> bool) -> Option<Report> {
    if input.len() > SUMMARY_LIMIT as usize {
        return None;
    }
    // 不透出 serde 错误：它可能包含未获准的字段名、内容或上游正文。
    let summary: Summary = serde_json::from_slice(input).ok()?;
    let attempts = &summary.transport_attempts;
    let progress = summary.progress;
    if summary.schema_version != 1
        || !progress.is_consistent()
        || attempts.iter().any(|attempt| {
            attempt
                .status()
                .is_some_and(|code| !(200..=599).contains(&code))
        })
    {
        return None;
    }
    let http_responses = attempts
        .iter()
        .filter(|attempt| attempt.status().is_some())
        .count();
    let successful_http_responses = attempts
        .iter()
        .filter(|attempt| attempt.failure().is_none())
        .count();
    if successful_http_responses == 0 && progress != Progress::default() {
        return None;
    }
    let failure = attempts
        .iter()
        .rev()
        .find_map(|attempt| attempt.failure().map(|stage| (stage, attempt.status())));
    let (stage, status) = if let Some(failure) = failure {
        // 失败在先，不能拿重试或部分产出的数据冒充本次完整通过。
        failure
    } else if attempts.is_empty() {
        (Stage::NotRun, None)
    } else {
        let stage = if progress.pre_choice_mutations != 0 {
            Stage::PreChoiceMutation
        } else if progress.tool_calls == 0 {
            Stage::ResponseWithoutTools
        } else if progress.no_outputs() {
            Stage::ToolsWithoutOutput
        } else if !progress.complete() {
            Stage::IncompleteWorkflow
        } else if !verify_artifacts() {
            Stage::ArtifactProofInvalid
        } else {
            match summary.source {
                Source::LocalStub => Stage::LocalStubArtifactsVerified,
                Source::ApprovedRun => Stage::ApprovedRunArtifactsVerified,
            }
        };
        (stage, attempts.last().and_then(|attempt| attempt.status()))
    };
    Some(Report {
        source: summary.source,
        stage,
        transport_attempts: attempts.len(),
        http_responses,
        successful_http_responses,
        http_status: status,
        progress,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::cell::Cell;

    type Result = std::result::Result<(), Box<dyn std::error::Error>>;

    fn summary(source: &str, attempts: Value) -> Value {
        json!({
            "schemaVersion": 1, "source": source, "transportAttempts": attempts,
            "progress": {
                "toolCalls": 0, "typedCadQuestions": 0, "acceptedCadChoices": 0,
                "preChoiceMutations": 0, "draftWrites": 0, "renderJobs": 0,
                "completedRenderJobs": 0, "workbookRevisions": 0
            }
        })
    }

    fn evaluate_value(value: &Value, verify: impl FnOnce() -> bool) -> Option<Report> {
        evaluate(&serde_json::to_vec(value).ok()?, verify)
    }

    #[test]
    fn exact_transport_events_and_http_statuses_are_not_inferred_from_error_text() -> Result {
        for (attempts, stage, http_status) in [
            (json!([]), Stage::NotRun, None),
            (json!([{"kind":"dnsFailure"}]), Stage::DnsBeforeTcp, None),
            (
                json!([{"kind":"noTcpConnection"}]),
                Stage::NoTcpConnection,
                None,
            ),
            (json!([{"kind":"tlsFailure"}]), Stage::TlsBeforeHttp, None),
            (
                json!([{"kind":"noHttpResponse"}]),
                Stage::NoHttpResponse,
                None,
            ),
            (
                json!([{"kind":"unknownTransport"}]),
                Stage::UnknownTransport,
                None,
            ),
            (
                json!([{"kind":"http","status":401}]),
                Stage::HttpAuthOrAccessRejected,
                Some(401),
            ),
            (
                json!([{"kind":"http","status":403}]),
                Stage::HttpAuthOrAccessRejected,
                Some(403),
            ),
            (
                json!([{"kind":"http","status":402}]),
                Stage::OtherHttpStatus,
                Some(402),
            ),
            (
                json!([{"kind":"http","status":429}]),
                Stage::OtherHttpStatus,
                Some(429),
            ),
            (
                json!([{"kind":"http","status":200}]),
                Stage::ResponseWithoutTools,
                Some(200),
            ),
        ] {
            let value = summary("localStub", attempts);
            let checked = Cell::new(false);
            let report = evaluate_value(&value, || {
                checked.set(true);
                true
            })
            .ok_or("无摘要")?;
            assert_eq!(report.stage, stage);
            assert_eq!(report.http_status, http_status);
            assert!(!checked.get());
        }
        Ok(())
    }

    #[test]
    fn a_returned_response_or_claimed_outputs_do_not_substitute_for_the_artifact_check() -> Result {
        let mut value = summary("localStub", json!([{"kind":"http","status":200}]));
        value["progress"]["toolCalls"] = json!(7);
        assert_eq!(
            evaluate_value(&value, || false).ok_or("无摘要")?.stage,
            Stage::ToolsWithoutOutput
        );
        value["progress"]["renderJobs"] = json!(1);
        assert_eq!(
            evaluate_value(&value, || false).ok_or("无摘要")?.stage,
            Stage::IncompleteWorkflow
        );
        value["progress"]["preChoiceMutations"] = json!(1);
        assert_eq!(
            evaluate_value(&value, || true).ok_or("无摘要")?.stage,
            Stage::PreChoiceMutation
        );
        value["progress"] = json!({
            "toolCalls": 7, "typedCadQuestions": 1, "acceptedCadChoices": 1,
            "preChoiceMutations": 0, "draftWrites": 2, "renderJobs": 1,
            "completedRenderJobs": 1, "workbookRevisions": 1
        });
        assert_eq!(
            evaluate_value(&value, || false).ok_or("无摘要")?.stage,
            Stage::ArtifactProofInvalid
        );
        let local = evaluate_value(&value, || true).ok_or("无摘要")?;
        assert_eq!(local.stage, Stage::LocalStubArtifactsVerified);
        assert!(!local.approved_artifacts_verified());
        value["source"] = json!("approvedRun");
        assert!(
            !evaluate_value(&value, || false)
                .ok_or("无摘要")?
                .approved_artifacts_verified()
        );
        assert!(
            evaluate_value(&value, || true)
                .ok_or("无摘要")?
                .approved_artifacts_verified()
        );
        value["transportAttempts"] =
            json!([{"kind":"http","status":503},{"kind":"http","status":200}]);
        assert_eq!(
            evaluate_value(&value, || true).ok_or("无摘要")?.stage,
            Stage::OtherHttpStatus
        );
        Ok(())
    }

    #[test]
    fn contradictory_evidence_or_unknown_payload_fields_produce_no_report() {
        let mut value = summary("localStub", json!([{"kind":"http","status":200}]));
        value["progress"]["workbookRevisions"] = json!(1);
        assert!(evaluate_value(&value, || true).is_none());
        value["progress"]["workbookRevisions"] = json!(0);
        value["transportAttempts"][0]["unexpected"] = json!("synthetic-only-ignored");
        assert!(evaluate_value(&value, || true).is_none());

        let unknown = summary(
            "localStub",
            json!([{
                "kind":"unknownTransport","unexpected":"synthetic-unapproved-field"
            }]),
        );
        assert!(evaluate_value(&unknown, || true).is_none());
        let mut value = summary("localStub", json!([{"kind":"unknownTransport"}]));
        value["progress"]["toolCalls"] = json!(1);
        assert!(evaluate_value(&value, || true).is_none());
        let value = summary("localStub", json!([{"kind":"http","status":0}]));
        assert!(evaluate_value(&value, || true).is_none());
        assert!(evaluate(&vec![b' '; SUMMARY_LIMIT as usize + 1], || true).is_none());
    }
}
