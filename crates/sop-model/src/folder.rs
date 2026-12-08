use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// 项目文件夹里一份文件的用处。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FileRole {
    /// 工艺路线：有「工序号、工序名称」表头的表格。
    Route,
    /// 生产 BOM：有「生产物料清单」工作表的工作簿。
    Bom,
    /// 整机 STEP（ISO 10303-21）。
    Step,
    /// SolidCraft 读出的实例清单 JSON，可代替 STEP。
    Assembly,
    /// 成品作业指导书：有带合并区和图片的工作表。
    FinishedSop,
    /// 内容与本项目某个修订文件相同的工作簿。
    Revision,
}

/// 当前导入所用的原件与导入时归档的是否一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SourceState {
    Current,
    /// 导入后内容变了。
    Changed,
}

/// 项目文件夹里的一份文件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct FolderFile {
    /// 相对项目文件夹的路径，以 `/` 分隔。
    pub path: String,
    /// 字节数；超过 4 GB 的记为 4 GB。
    pub size: u32,
    /// 最后修改时间，RFC 3339。
    pub modified: String,
    /// 按内容识别出的用处，可能有几个，认不出时为空。
    pub recognized: Vec<FileRole>,
    /// 工程师或 Agent 指认的用处，优先于识别。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned: Option<FileRole>,
    /// 是当前导入所用的原件时，它与归档的是否一致。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceState>,
}

/// 项目文件夹的现状。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FolderState {
    pub project_id: String,
    /// 项目文件夹的绝对路径。
    pub folder: String,
    /// 文件夹不在原位置。
    pub missing: bool,
    /// 文件夹里的文件，按路径排序。以 `.` 开头的文件和目录、Office 锁文件 `~$*` 和符号链接不列。
    pub files: Vec<FolderFile>,
    /// 超过 4 层或 2000 个条目，或有子文件夹读不了，`files` 没有列全。没列全时不导入。
    pub truncated: bool,
    /// 生成修订时工作簿另存进的子文件夹名；`files` 里在它下面的是输出，不是原件。
    pub output_dir: String,
    pub import: FolderImport,
}

/// 文件夹里的资料导入到了哪一步。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export, optional_fields)]
pub enum FolderImport {
    /// 已导入。`changed` 是导入后内容变了或不见了的原件路径；只标出，不重新导入。
    Imported { changed: Vec<String> },
    /// 资料还不齐。路线、BOM 各要恰好一份，STEP 和实例清单合起来要恰好一份：`missing` 是缺的，
    /// `duplicated` 是有好几份的，`ambiguous` 是认出几种用处又没指认的文件路径。三项都空时
    /// 资料已齐但没有开始导入：文件夹没有列全（`truncated`），或这次读取不排导入。
    Waiting {
        missing: Vec<FileRole>,
        duplicated: Vec<FileRole>,
        ambiguous: Vec<String>,
    },
    /// 正在后台导入；`stage` 是正在做的一步，可直接显示。
    Running {
        job_id: String,
        stage: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progress: Option<ImportProgress>,
    },
    /// 这组原件导入失败或被取消；原件变了或显式请求导入时再试。
    Failed {
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diagnostic: Option<StepImportDiagnostic>,
    },
}

/// 导入正在做的应用阶段。阶段不代表 CAD 子进程的心跳或完成百分比。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ImportPhase {
    Preparing,
    CopySources,
    CheckWorkbookSources,
    ReadStepAssembly,
    PrepareRouteAndBom,
    SaveProject,
}

/// 此次应用运行内采样的单调耗时，只有进行中的作业提供；不是超时或完成预测。
/// `elapsed_seconds` 从作业登记起，`phase_elapsed_seconds` 从进入当前阶段起，单位均为整秒。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportProgress {
    pub phase: ImportPhase,
    pub elapsed_seconds: u32,
    pub phase_elapsed_seconds: u32,
}

/// STEP 装配读入失败时可公开的观测事实；不包含原生输出或本机路径。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct StepImportDiagnostic {
    pub stage: StepImportStage,
    pub code: StepImportCode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub next_action: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum StepImportStage {
    ReadStepAssembly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum StepImportCode {
    EngineUnavailable,
    EngineExited,
    RequestRejected,
    MissingResult,
    InvalidResult,
    InvalidCache,
    LocalIo,
}

/// `POST /api/folders/open` 的请求体。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpenFolder {
    /// 文件夹的绝对路径；不存在时新建。
    pub path: String,
}

/// 改项目信息，不填的不改。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ProjectPatch {
    /// 名称改了时，各工序页页眉的产品栏随之更新。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 型号改了时，各工序页页眉的产品栏随之更新。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// 文件夹挪走后的新位置，绝对路径；不能是别的项目的文件夹。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// 指认项目文件夹里一份文件的用处。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RoleAssignment {
    /// 相对项目文件夹的路径，以 `/` 分隔。
    pub path: String,
    /// 为空时撤销指认，回到按内容识别。
    pub role: Option<FileRole>,
}
