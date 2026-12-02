//! 界面提交的请求体。字段与 `sop-model` 一样用 camelCase，并导出 TypeScript 类型。

use serde::{Deserialize, Serialize};
use sop_model::SignRole;
use ts_rs::TS;

/// 确认一份需人工确认的修订：绑定文件摘要和确认人。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ConfirmRequest {
    pub sha256: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// 以某个角色署名一份修订。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SignRequest {
    pub sha256: String,
    pub name: String,
    pub role: SignRole,
}

/// 采纳或拒绝一条修改建议。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct DecisionRequest {
    pub by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// 从本机目录导入一个项目（project.json、pages/、media/、templates/、review.json）。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportRequest {
    pub dir: String,
    #[serde(default)]
    pub replace: bool,
}

/// 出错时的响应体。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ErrorBody {
    pub error: String,
}

/// Agent 是否可用。未配置时界面隐藏提问入口，人工编审照常。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AgentStatus {
    pub available: bool,
}
