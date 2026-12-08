use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{CoordinateDatum, Source, View, WorkState};

/// 一个产品的作业指导书项目。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Project {
    pub id: String,
    /// 产品名称。
    pub name: String,
    /// 型号或图号。
    pub model: String,
    /// 当前文件版本，如 V2.00。
    pub revision: String,
    /// 工艺路线，按作业顺序排列。
    pub route: Vec<Operation>,
    /// 整书的工作表，按装订顺序排列。
    pub book: Vec<BookSheet>,
    pub views: Vec<View>,
    /// 本产品使用的局部坐标基准。
    pub datums: Vec<CoordinateDatum>,
    /// 料号替代记录，旧料号升级时登记。
    pub substitutions: Vec<MaterialSubstitution>,
    /// 项目文件夹的绝对路径。工程师的原件和 Studio 写出的工作簿放在这里；旧数据和命令行新建的项目没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub folder: Option<String>,
}

/// 工艺路线上的一道工序。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Operation {
    pub id: String,
    /// 工序号，与受控原件一致。
    pub code: String,
    pub name: String,
    pub kind: OperationKind,
    /// 关键工位须经工程师签核才能放行。
    pub key_station: bool,
    /// 检验、调试等明确不新增投料的工序。
    pub no_new_material: bool,
    pub state: WorkState,
}

/// 工序类别，由项目资料给定，程序不按工序号前缀推断。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum OperationKind {
    /// 预制：把零件先组成组件，供后续工序整件装入。
    Prefabrication,
    Assembly,
    Inspection,
    /// 调试与测试。
    Testing,
    Packing,
    /// 维修与返工。
    Repair,
    Other,
}

/// 整书中的一张工作表。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct BookSheet {
    pub sheet_name: String,
    pub kind: SheetKind,
    /// 工序页与续页所属的工序。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    /// 隐藏的工作表不打印，审计可豁免。
    pub hidden: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SheetKind {
    Cover,
    Contents,
    FlowChart,
    RepairFlow,
    Operation,
    /// 同一工序放不下时的续页。
    Continuation,
}

/// 料号替代：旧料号自某版本起由新料号代替。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MaterialSubstitution {
    pub from_part_no: String,
    pub to_part_no: String,
    /// 生效的文件版本或日期。
    pub applies_from: String,
    /// 变更依据，如 ECN 或 BOM 版本。
    pub basis: Source,
}
