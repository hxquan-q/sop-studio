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
