//! 将原始工艺路线、生产 BOM 和 SolidCraft 实例树整理为项目草稿。
//! 验证：`cargo test -p sop-ingest`；真实资料的命令见 tests/real_inputs.rs。

mod assembly;
mod bom;
pub mod fastener;
mod matching;
mod obf;
mod office_format;
mod reference_directory;
mod route;
mod sheet_view;
mod solidcraft;
mod table;
mod workbook_declarations;

use std::path::Path;

use serde::{Deserialize, Serialize};
use sop_model::{Finding, MaterialLine, Project, Source, StepImportCode};
use ts_rs::TS;

pub use assembly::{Occurrence, read_defined_occurrences, read_occurrences};
pub use bom::{BomBook, BomField, BomLine, BomSheet, read_bom, read_bom_snapshot};
pub use matching::{
    BomMatch, Judgement, MatchBasis, MatchCandidate, MatchReport, apply_reviews,
    confirmed_elsewhere, judge_bom, match_bom, only_unsettled_shown, refresh_matches, same_part,
    same_part_no, unassigned_components, unsettled_claim,
};
pub use office_format::{CompoundExcelFormat, classify_compound_excel};
pub use reference_directory::{REFERENCE_ROUTE_DRAFT, ReferenceDirectory, reference_directory};
pub use route::{RouteDraft, read_route, read_route_csv, recognize_route};
pub use sheet_view::{CSV_SHEET, SheetPage, SheetRow, SheetSize, is_table, read_sheet};
pub use solidcraft::{CancelToken, SolidCraft, SolidCraftStep, file_sha256};
pub use table::is_workbook;
pub use workbook_declarations::read_workbook_declarations;

/// 全树安装位索引。BOM 的多行候选可指向同一实例，顺序和重复次数不参与摘要。
pub fn placement_index_sha256<'a>(
    placements: impl IntoIterator<Item = (&'a str, &'a str, &'a [String])>,
) -> Result<String, IngestError> {
    use sha2::{Digest, Sha256};
    let mut items: Vec<_> = placements.into_iter().collect();
    items.sort_unstable();
    items.dedup();
    Ok(Sha256::digest(serde_json::to_vec(&items)?)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// 对每个父子放置的原始变换逐位核对。保留父组件和定义编号，整条链一致才会得到相同的世界位置。
pub fn placement_transforms_sha256(list: &serde_json::Value) -> Result<String, IngestError> {
    use sha2::{Digest, Sha256};
    #[derive(Deserialize)]
    struct Tree {
        components: Vec<Component>,
    }
    #[derive(Deserialize)]
    struct Component {
        id: u64,
        #[serde(default)]
        children: Vec<Placement>,
    }
    #[derive(Deserialize)]
    struct Placement {
        id: u64,
        component: u64,
        transform: [[f64; 4]; 4],
    }
    let tree = Tree::deserialize(list)?;
    let mut transforms = Vec::new();
    for parent in tree.components {
        for child in parent.children {
            let matrix = child
                .transform
                .map(|column| column.map(|v| if v == 0.0 { 0 } else { v.to_bits() }));
            transforms.push((child.id, parent.id, child.component, matrix));
        }
    }
    transforms.sort_unstable();
    if transforms.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(IngestError::Invalid("装配放置编号重复".into()));
    }
    Ok(Sha256::digest(serde_json::to_vec(&transforms)?)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// 用户在新建项目时填写的身份，不由文件名或表格标题推断。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ProjectMeta {
    pub id: String,
    pub name: String,
    pub model: String,
    pub revision: String,
}

/// 从 CAD 中使用的标识到受控 BOM 料号的明确映射。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Alias {
    pub from: String,
    pub to: String,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OperationAllocation {
    pub operation_id: String,
    pub lines: Vec<MaterialLine>,
}

/// 项目候选与缺项，不含自动裁定或已确认的分料。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ProductDraft {
    pub project: Project,
    /// 生产物料清单的物料行。
    pub bom: Vec<BomLine>,
    /// 生产物料清单表头上方的料号、描述、版本等标注。
    pub bom_fields: Vec<BomField>,
    /// BOM 工作簿里其余的物料表，如调试物料单、PCBA。
    pub bom_sheets: Vec<BomSheet>,
    pub matches: MatchReport,
    pub allocations: Vec<OperationAllocation>,
    pub findings: Vec<Finding>,
}

#[derive(Debug, thiserror::Error)]
pub enum IngestError {
    #[error("读取工作簿 {path} 失败：{source}")]
    Workbook {
        path: String,
        #[source]
        source: calamine::Error,
    },
    #[error("读取工艺路线 CSV {path} 失败：{source}")]
    Csv {
        path: String,
        #[source]
        source: csv::Error,
    },
    #[error("SolidCraft 实例清单不是有效 JSON：{0}")]
    Json(#[from] serde_json::Error),
    #[error("SolidCraft（{exe}）{message}")]
    SolidCraft { exe: String, message: String },
    #[error("STEP 装配读取失败：{code:?}")]
    StepAssembly {
        code: StepImportCode,
        exit_code: Option<i32>,
    },
    #[error("读写 {path} 失败：{source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{0}")]
    Invalid(String),
    #[error("已手动取消")]
    Cancelled,
}

/// 读取三份独立输入。实例文件由调用方生成（可用 [`SolidCraft::assembly`]）；本函数不启动 SolidCraft。
pub fn import_project(
    meta: ProjectMeta,
    route: &Path,
    bom: &Path,
    assembly_json: &[u8],
    aliases: &[Alias],
) -> Result<ProductDraft, IngestError> {
    let RouteDraft {
        operations,
        mut findings,
    } = read_route(route)?;
    let mut draft = investigate_project(meta, bom, assembly_json, aliases)?;
    draft.project.route = operations;
    findings.append(&mut draft.findings);
    draft.findings = findings;
    Ok(draft)
}

/// 仅调查生产 BOM 与 STEP 实例的对应关系，不推断工艺路线。
pub fn investigate_project(
    meta: ProjectMeta,
    bom: &Path,
    assembly_json: &[u8],
    aliases: &[Alias],
) -> Result<ProductDraft, IngestError> {
    let BomBook {
        lines: bom,
        fields: bom_fields,
        sheets: bom_sheets,
    } = read_bom(bom)?;
    let occurrences = read_occurrences(assembly_json)?;
    let (matches, findings) = match_bom(&bom, &occurrences, aliases);
    Ok(ProductDraft {
        project: Project {
            id: meta.id,
            name: meta.name,
            model: meta.model,
            revision: meta.revision,
            route: Vec::new(),
            book: Vec::new(),
            views: Vec::new(),
            datums: Vec::new(),
            substitutions: Vec::new(),
            folder: None,
        },
        bom,
        bom_fields,
        bom_sheets,
        matches,
        allocations: Vec::new(),
        findings,
    })
}
