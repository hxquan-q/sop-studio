use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// 一条工艺事实的出处。界面上的每个数值、文字和图都应能回到这里。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Source {
    /// 来源类别。
    pub kind: SourceKind,
    /// 来源内的定位，如受控文件的工作表与单元格、BOM 行、装配实例路径。
    pub reference: String,
    /// 补充说明，如工程师裁定的理由。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SourceKind {
    /// 已受控发布的作业指导书。
    ControlledSop,
    /// 生产 BOM。
    Bom,
    /// 工艺路线表。
    Routing,
    /// 三维模型中的实体或装配实例。
    Cad,
    /// 二维图纸，含 DXF。
    Drawing,
    /// 工程师的书面裁定。
    Engineer,
    /// 公司通用标准或工艺规范。
    CompanyStandard,
}

/// 显式声明的工作簿字段，可回到原件核对，不是已确认的工程参数。单元格用绝对坐标（如 `B4`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct WorkbookDeclaration {
    pub value: String,
    pub sheet: String,
    pub cell: String,
}

/// 原件明确声明的版本与工艺变体；空值表示没有读到唯一、可定位的声明。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct WorkbookDeclarations {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<WorkbookDeclaration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_variant: Option<WorkbookDeclaration>,
}

/// 只比较明确的工艺变体声明，不判断两个工程原件是否兼容。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DeclaredVariantComparison {
    /// 双方各有唯一的明确声明，原文不同。
    Different,
    /// 双方明确写了同一个值；不是兼容或放行结论。
    SameDeclaration,
    /// 至少一方没有可比较的声明。
    Unknown,
}

impl WorkbookDeclarations {
    pub fn compare_variant(&self, other: &Self) -> DeclaredVariantComparison {
        match (&self.process_variant, &other.process_variant) {
            (Some(left), Some(right)) if left.value == right.value => {
                DeclaredVariantComparison::SameDeclaration
            }
            (Some(_), Some(_)) => DeclaredVariantComparison::Different,
            _ => DeclaredVariantComparison::Unknown,
        }
    }
}

/// 工作簿的项目内相对路径、精确原件身份和可核对声明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportWorkbookEvidence {
    pub path: String,
    pub sha256: String,
    pub declarations: WorkbookDeclarations,
}

/// 导入时如何对待参考文件。没有任何值允许复制参考文件的参数、步骤或署名，也不会自动签署。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ReferenceImportDecision {
    NotUsed,
    LayoutOnly,
    OmittedByEngineer,
    /// 工艺路线是经工程师在对话里确认、从参考文件「目录」起草的：只取工序号、名称和顺序。
    RouteDirectory,
}

/// 导入所核对的两份原件及参考文件用途。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReferenceAssessment {
    pub bom: ImportWorkbookEvidence,
    pub reference: ImportWorkbookEvidence,
    pub comparison: DeclaredVariantComparison,
    pub decision: ReferenceImportDecision,
}

/// 本机工程师可核对的导入暂缓事项，不提供给 MCP。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReferenceReview {
    pub job_id: String,
    pub review_id: String,
    #[serde(flatten)]
    pub assessment: ReferenceAssessment,
}

/// 明确选择排除这一组参考文件，重新导入，不代表认可参考工艺或版式。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct OmitReference {
    pub job_id: String,
    pub review_id: String,
    pub bom_sha256: String,
    pub reference_sha256: String,
}
