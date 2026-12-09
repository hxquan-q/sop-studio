//! 本机参考原件的用途登记；与工序分料、版式内容和签审分开。

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{ReferenceSheetClassification, SheetKind};

/// 同一工作簿字节中的准确工作表身份；下标从零开始，不按页签模糊匹配。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct WorkbookSheetIdentity {
    pub workbook_sha256: String,
    pub sheet_index: u32,
    pub sheet_name: String,
}

/// 人工的首次用途登记。不能据此绑定工序、抄入工艺或签署。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct RegisterReferenceRole {
    pub identity: WorkbookSheetIdentity,
    pub sheet_kind: SheetKind,
    pub by: String,
}

/// 对原件工作表的一次本地决定，时间由服务登记。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ReferenceRoleDecision {
    pub decision_id: u32,
    pub identity: WorkbookSheetIdentity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet_kind: Option<SheetKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_sheet: Option<WorkbookSheetIdentity>,
    pub by: String,
    pub at: String,
}

/// 以调用方看到的最近决定号为准，追加更正或撤销。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct EditReferenceRole {
    pub identity: WorkbookSheetIdentity,
    pub expected_decision_id: u32,
    pub change: ReferenceRoleChange,
    pub by: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export, optional_fields)]
pub enum ReferenceRoleChange {
    Set {
        sheet_kind: SheetKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_sheet: Option<WorkbookSheetIdentity>,
    },
    Revoke,
}

/// 并列显示原件声明与人的独立登记，不用后者覆盖原件事实。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ReferenceRoleSheet {
    pub identity: WorkbookSheetIdentity,
    pub hidden: bool,
    pub source_classification: ReferenceSheetClassification,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<ReferenceRoleDecision>,
}

/// 当前打开的参考原件及其工作表按原书顺序列出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReferenceRoleCatalog {
    pub workbook_sha256: String,
    pub sheets: Vec<ReferenceRoleSheet>,
}
