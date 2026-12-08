use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{FieldRef, Finding, Source};

/// 一份作业指导书文件的修订、差异、审计与署名记录。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReviewHistory {
    /// 文件号；页面还没有文件号时为空。
    pub subject: String,
    pub revisions: Vec<Revision>,
    pub diffs: Vec<FileDiff>,
    pub audits: Vec<AuditResult>,
    /// 对审计未覆盖改动的人工确认。
    #[serde(default)]
    pub confirmations: Vec<Confirmation>,
    pub signatures: Vec<Signature>,
}

/// 签审页看到的内容：修订历史，以及每个修订现在能否签署。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReviewState {
    pub history: ReviewHistory,
    /// 与 `history.revisions` 一一对应。
    pub gates: Vec<RevisionGate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub workbook_freshness: Option<Vec<RevisionFreshness>>,
}

/// XLSX 的输入快照与当前编制数据的对照。独立于签审与发布。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RevisionFreshness {
    pub revision: u32,
    pub state: WorkbookFreshness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum WorkbookFreshness {
    /// 本机生成快照与当前输入相同。
    Current,
    /// 本机生成快照与当前输入不同，不判断两份 XLSX 的单元格差异。
    Stale,
    /// 没有可信生成快照，或当前输入无法读取。
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RevisionGate {
    pub revision: u32,
    pub gate: SignGate,
    /// 审计不能替人判断、需要看过才能签的改动，来自与上一修订的差异。
    pub unchecked: Vec<FileChange>,
}

/// 一个修订能否签署。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SignGate {
    /// 可以签署。
    Ready,
    /// 审计需人工复核，或有审计未覆盖的改动，确认后才能签。
    NeedsConfirmation,
    /// 仍是草稿，须补齐工序配方并交回完整文件，不能用差异确认放行。
    Draft,
    /// 有阻断项，确认也不能放行。
    Blocked,
    /// 还没有审计结果。
    Unaudited,
    /// 本可签署，但还有未解决的工序页评论，工程师解决后才能签。
    OpenComments,
}

/// 一个不可变的文件修订。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Revision {
    pub number: u32,
    pub origin: RevisionOrigin,
    pub file: StoredFile,
    /// RFC 3339 时间。
    pub created_at: String,
    /// 上一个修订号。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<u32>,
    /// 文件夹项目的修订没有复制进项目文件夹 `输出/` 的原因：文件夹不在原位置、同名文件已在
    /// 或写入失败。修订本身照常生成；只出现在生成修订的结果里，不随修订保存。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_skipped: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum RevisionOrigin {
    /// 由配方生成。
    Generated,
    /// 用户在 Excel 中编辑后交回，原样保存。
    ExcelReturn { file_name: String },
    /// 交回后按配方重新生成。
    Regenerated,
}

/// 归档文件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StoredFile {
    /// 相对归档目录的路径。
    pub path: String,
    /// 文件字节的 SHA-256，十六进制小写。
    pub sha256: String,
    /// 字节数。
    pub size: u32,
}

/// 只读归档凭证，不是签署，不从当前项目补写历史来源。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RevisionReceipt {
    pub schema_version: u8,
    pub project_id: String,
    pub revision: u32,
    pub xlsx_sha256: String,
    pub size: u32,
    pub created_at: String,
    pub workbook: ReceiptWorkbook,
    pub source_binding: ReceiptSourceBinding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ReceiptSourceBinding {
    /// 此修订没有冻结 BOM 来源版本、CAD 实例或工序图位绑定。
    NotRecorded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum ReceiptWorkbook {
    /// 归档本身可证实的工作表和 DrawingML 内嵌图片；不是工序或物料绑定。
    Observed {
        sheet_names: Vec<String>,
        embedded_pictures: Vec<ReceiptPicture>,
    },
    /// 不支持读取结构或超出凭证读取范围；文件摘要仍已校验。
    NotInspected,
}

/// 归档图片的工作表与形状名；有单元格锚点时按 A1 展示，不是项目的当前图位。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ReceiptPicture {
    pub sheet_name: String,
    pub drawing_name: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_cell: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_cell: Option<String>,
}

/// 两个修订之间的差异。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileDiff {
    pub from: u32,
    pub to: u32,
    pub changes: Vec<FileChange>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum FileChange {
    /// 能对应到页面字段的改动。
    Field {
        page_id: String,
        field: FieldRef,
        before: String,
        after: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        source: Option<Source>,
        /// 审计规则是否检查这个字段；未覆盖的改动只能人工确认。
        covered: bool,
    },
    /// 无法对应到字段的改动，如增删形状、调整行高、换图。
    FileOnly {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        page_id: Option<String>,
        description: String,
    },
}

/// 对一个修订的审计结论。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuditResult {
    pub revision: u32,
    pub verdict: Verdict,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Verdict {
    Pass,
    /// 工作簿仍有草稿标识或结构性缺项。
    Draft,
    /// 有与依据不符的内容，不能签核。
    Blocked,
    /// 有审计未覆盖的改动，须人工确认后才能签核。
    NeedsReview,
}

/// 有人看过审计未覆盖的改动并确认可以签署。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Confirmation {
    pub revision: u32,
    /// 被确认文件的 SHA-256。
    pub sha256: String,
    pub name: String,
    /// RFC 3339 时间。
    pub confirmed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// 署名，绑定到一个修订的文件字节。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Signature {
    pub revision: u32,
    /// 被签文件的 SHA-256，须与修订记录一致。
    pub sha256: String,
    pub name: String,
    pub role: SignRole,
    /// RFC 3339 时间。
    pub signed_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SignRole {
    Drafter,
    Reviewer,
    Rechecker,
    Approver,
}
