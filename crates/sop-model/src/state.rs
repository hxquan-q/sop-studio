use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{SignRole, Source};

/// 工序的办理状态。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum WorkState {
    Draft,
    /// 正在生成，`done`/`total` 是当前步骤的进度。
    Generating {
        step: String,
        done: u32,
        total: u32,
    },
    Failed {
        reason: String,
    },
    /// 来源之间互相矛盾，须先解决。
    Conflict {
        findings: Vec<Finding>,
    },
    /// 缺少依据，须工程师确认。
    NeedsConfirmation {
        findings: Vec<Finding>,
    },
    ReadyForReview,
    /// 已签核，记签核时的修订号。
    Signed {
        revision: u32,
    },
}

/// 一条审计发现。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Finding {
    pub id: String,
    pub severity: Severity,
    /// 所在页面。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_id: Option<String>,
    pub target: FieldRef,
    pub message: String,
    /// 依据给出的值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    /// 文件里的值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual: Option<String>,
    pub sources: Vec<Source>,
}

/// 发现的轻重。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Severity {
    /// 与依据不符，不能放行。
    Blocking,
    /// 审计无法判定，须人工确认。
    Review,
}

/// 页面上的一个字段。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum FieldRef {
    Header {
        field: HeaderField,
    },
    Material {
        part_no: String,
        attr: MaterialAttr,
    },
    /// 文字段落；`index` 为空表示整段。
    Text {
        section: TextSection,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        index: Option<u32>,
    },
    Parameter {
        name: String,
    },
    Tool {
        seq: u32,
    },
    Callout {
        id: String,
    },
    Panel {
        id: String,
    },
    Document {
        field: DocumentField,
    },
    Signoff {
        role: SignRole,
    },
    /// 版本记录的第 `index` 行，从 0 起，新版本在前。
    History {
        index: u32,
    },
    /// 整道工序，用于尚未成页的缺项，如工序缺料。
    Operation {
        operation_id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DocumentField {
    Number,
    TemplateNo,
    PageOf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum HeaderField {
    Product,
    OperationCode,
    OperationName,
    Hsf,
    Esd,
    KeyStation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum MaterialAttr {
    PartNo,
    Name,
    QtyPage,
    QtyProduct,
    /// 本工序这行物料对应的 STEP 实例完整路径，按行分隔；Agent 写入为草稿，出图时只认 BOM 行当前认定的实例；不写入工作簿单元格。
    Occurrences,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TextSection {
    Standard,
    Steps,
    MutualCheck,
    SelfCheck,
    Notes,
    TechnicalRequirements,
}
