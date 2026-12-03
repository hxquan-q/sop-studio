use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Serialize;
use sop_model::{
    DocumentField, FieldRef, HeaderField, MaterialAttr, Page, ProposalState, TextFormats,
    TextSection,
};
use sop_store::{Store, StoreError, TurnStatus, field_value};

use crate::AgentError;
use crate::lookup::Facts;

/// 问 Agent 前整理好的一张工序页。整理在存储锁内完成，提问在锁外进行。
#[derive(Debug, Clone)]
pub struct AskContext {
    pub project_id: String,
    pub page_id: String,
    /// 页面配方原文，原样交给模型。
    pub page: Page,
    /// 模型可以提出修改的位置及其现值。
    pub fields: Vec<EditableField>,
    /// 随问题附上的配图。
    pub images: Vec<ImageInput>,
    /// 登记了但读不到的配图，提示模型不要声称看过。
    pub missing_images: Vec<String>,
    /// 供 `lookup` 查询的项目与公司库事实。
    pub facts: Facts,
    /// 本页此前已结束的问答，按先后。
    pub history: Vec<HistoryEntry>,
}

/// 本页的一轮旧问答，`outcome` 是结果的简述。
#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub question: String,
    pub reply: String,
    pub outcome: String,
}

/// 旧回复交回模型时保留的最多字数。
const HISTORY_REPLY_CHARS: usize = 4000;

/// 一个可修改的位置。`value` 与复审从工作簿读回的写法一致。
#[derive(Debug, Clone, Serialize)]
pub struct EditableField {
    pub target: FieldRef,
    pub value: String,
}

/// 一张配图，`data` 为 base64。
#[derive(Debug, Clone)]
pub struct ImageInput {
    pub panel_id: String,
    pub mime_type: &'static str,
    pub data: String,
}

/// 从存储整理一张工序页的提问材料。
pub fn context(store: &Store, project_id: &str, page_id: &str) -> Result<AskContext, AgentError> {
    let project = store.project(project_id)?;
    let page = store.page(project_id, page_id)?;
    let formats = store.formats(&page)?;

    let mut images = Vec::new();
    let mut missing_images = Vec::new();
    for panel in &page.panels {
        let Some(mime_type) = image_mime(&panel.image) else {
            missing_images.push(format!("{}（{} 不是 PNG 或 JPEG）", panel.id, panel.image));
            continue;
        };
        let path = store.project_file(project_id, &panel.image)?;
        match std::fs::read(&path) {
            Ok(bytes) => images.push(ImageInput {
                panel_id: panel.id.clone(),
                mime_type,
                data: STANDARD.encode(bytes),
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                missing_images.push(format!("{}（{} 缺失）", panel.id, panel.image));
            }
            Err(e) => return Err(e.into()),
        }
    }

    let mut facts = Facts::default();
    facts.push(
        "project",
        &project.id,
        &serde_json::json!({
            "name": project.name, "model": project.model, "revision": project.revision,
            "substitutions": project.substitutions, "datums": project.datums,
        }),
    )?;
    for op in &project.route {
        facts.push("operation", &format!("{} {}", op.code, op.name), op)?;
    }
    for other in store.pages(project_id)? {
        facts.push(
            "page",
            &format!("{} {}", other.id, other.header.operation_name),
            &serde_json::json!({
                "operationId": other.operation_id, "header": other.header,
                "materials": other.materials, "parameters": other.parameters,
                "tools": other.tools, "steps": other.steps,
            }),
        )?;
        for m in &other.materials {
            facts.push(
                "material",
                &format!("{} {} {}", other.id, m.part_no, m.name),
                m,
            )?;
        }
    }
    match store.ingest_record(project_id) {
        Ok(ingest) => {
            for line in &ingest.bom {
                facts.push(
                    "bomLine",
                    &format!("{} {} {}", line.row, line.part_no, line.name),
                    line,
                )?;
            }
            for m in &ingest.matches.lines {
                for c in &m.candidates {
                    facts.push("cadCandidate", &format!("bomRow {}", m.row), c)?;
                }
            }
            for f in &ingest.findings {
                facts.push("ingestFinding", &f.id, f)?;
            }
        }
        // 从已编制资料导入的项目没有原件导入记录。
        Err(StoreError::NotFound(_)) => {}
        Err(e) => return Err(e.into()),
    }
    let library = store.library()?;
    for s in &library.standards {
        facts.push("standard", "", s)?;
    }
    for t in &library.tools {
        facts.push("tool", "", t)?;
    }
    for p in &library.step_phrases {
        facts.push("stepPhrase", "", p)?;
    }
    for p in &library.standard_parts {
        facts.push("standardPart", "", p)?;
    }
    for c in &library.consumables {
        facts.push("consumable", "", c)?;
    }
    let history = history(store, project_id, page_id)?;
    Ok(AskContext {
        project_id: project_id.to_owned(),
        page_id: page_id.to_owned(),
        fields: editable_fields(&page, &formats),
        page,
        images,
        missing_images,
        facts,
        history,
    })
}

/// 本页已结束的问答。建议写明是否已被采纳，配方草案以当前页面为准。
fn history(
    store: &Store,
    project_id: &str,
    page_id: &str,
) -> Result<Vec<HistoryEntry>, AgentError> {
    let mut entries = Vec::new();
    for turn in store.agent_turns(project_id, Some(page_id))? {
        let outcome = match &turn.status {
            TurnStatus::Running => continue,
            TurnStatus::Proposal { proposal_id } => {
                let p = store.proposal(project_id, proposal_id)?;
                let state = match &p.state {
                    ProposalState::Open => "工程师尚未处理".to_owned(),
                    ProposalState::Accepted { .. } => "已被采纳".to_owned(),
                    ProposalState::Rejected { reason, .. } => match reason {
                        Some(r) => format!("被拒绝：{r}"),
                        None => "被拒绝".to_owned(),
                    },
                };
                format!(
                    "提出建议 {}：{} 改为 {}，{state}",
                    p.id,
                    serde_json::to_string(&p.target)?,
                    serde_json::to_string(&p.after)?
                )
            }
            TurnStatus::RecipeDraft { problem, .. } => match problem {
                Some(p) => format!("给出配方草案，核对发现：{p}；是否采用以当前页面为准"),
                None => "给出配方草案；是否采用以当前页面为准".to_owned(),
            },
            TurnStatus::Declined { reason } => format!("没有提出修改：{reason}"),
            TurnStatus::Failed { message } => format!("本轮失败：{message}"),
            TurnStatus::Cancelled => "工程师取消了本轮".to_owned(),
        };
        let reply = match turn.reply.char_indices().nth(HISTORY_REPLY_CHARS) {
            Some((cut, _)) => format!("{}……（后文略）", &turn.reply[..cut]),
            None => turn.reply,
        };
        entries.push(HistoryEntry {
            question: turn.question,
            reply,
            outcome,
        });
    }
    Ok(entries)
}

/// 列出模型可改的位置：表头、物料、文字段、参数、工具、标注和文件编号。
/// 署名、修订记录和图片不交给 Agent。
fn editable_fields(page: &Page, formats: &TextFormats) -> Vec<EditableField> {
    let mut targets = Vec::new();
    for field in [
        HeaderField::Product,
        HeaderField::OperationCode,
        HeaderField::OperationName,
        HeaderField::Hsf,
        HeaderField::Esd,
        HeaderField::KeyStation,
    ] {
        targets.push(FieldRef::Header { field });
    }
    for m in &page.materials {
        for attr in [
            MaterialAttr::PartNo,
            MaterialAttr::Name,
            MaterialAttr::QtyPage,
            MaterialAttr::QtyProduct,
        ] {
            targets.push(FieldRef::Material {
                part_no: m.part_no.clone(),
                attr,
            });
        }
    }
    targets.push(FieldRef::Text {
        section: TextSection::Standard,
        index: Some(0),
    });
    for (section, list) in [
        (TextSection::Steps, &page.steps),
        (TextSection::MutualCheck, &page.mutual_check),
        (TextSection::SelfCheck, &page.self_check),
        (TextSection::Notes, &page.notes),
        (
            TextSection::TechnicalRequirements,
            &page.technical_requirements,
        ),
    ] {
        // 已有条目加上末尾的追加位。
        for i in 0..=list.len() {
            if let Ok(index) = u32::try_from(i) {
                targets.push(FieldRef::Text {
                    section,
                    index: Some(index),
                });
            }
        }
    }
    for p in &page.parameters {
        targets.push(FieldRef::Parameter {
            name: p.name.clone(),
        });
    }
    for seq in 1..=page.tools.len() + 1 {
        if let Ok(seq) = u32::try_from(seq) {
            targets.push(FieldRef::Tool { seq });
        }
    }
    for c in &page.callouts {
        targets.push(FieldRef::Callout { id: c.id.clone() });
    }
    targets.push(FieldRef::Document {
        field: DocumentField::Number,
    });

    targets
        .into_iter()
        .filter_map(|target| {
            let value = field_value(page, &target, formats)?;
            Some(EditableField { target, value })
        })
        .collect()
}

fn image_mime(path: &str) -> Option<&'static str> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        _ => None,
    }
}
