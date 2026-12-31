//! 独立查看器与 Studio 的工程师导入契约。两种文件沿用各自的字段名。

use serde::{Deserialize, Deserializer, Serialize};
use ts_rs::TS;

use crate::BomReviewReport;

/// 工程师导入的单份 JSON 文件上限，与查看器核对记录一致。
pub const VIEWER_IMPORT_MAX_BYTES: usize = 16 << 20;

/// 工程师操作的请求体。by 是承担本次导入责任的署名，file 是查看器原始 JSON 对象。
#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ViewerImport<T> {
    pub by: String,
    pub file: T,
}

/// 查看器第 1 版核对记录。step_sha256 和 bom_sha256 取自配对的原件，Studio 要求两者齐全。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ViewerReviewFile {
    pub version: u32,
    pub step_sha256: String,
    pub bom_sha256: String,
    pub decisions: Vec<ViewerReviewDecision>,
}

/// bom_row 是生产 BOM 的 Excel 行号，part_no 是料号。updated_at_ms 为查看器裁定的 Unix 毫秒时间。
/// row_sha256 绑定料号、图号、名称、规格和整机用量。早期文件可省略该摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ViewerReviewDecision {
    pub bom_row: u32,
    pub part_no: String,
    pub updated_at_ms: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_digest"
    )]
    #[ts(optional)]
    pub row_sha256: Option<String>,
    // 其余字段一律由带标签的裁定校验，确认操作不能携带认领的路径或备注。
    #[serde(flatten)]
    pub verdict: ViewerReviewVerdict,
}

fn present_digest<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

/// confirmed 确认本行的自动候选。claimed 用 occurrences 指定完整安装路径，note 保留认领备注。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "verdict", rename_all = "lowercase", deny_unknown_fields)]
#[ts(export)]
pub enum ViewerReviewVerdict {
    Confirmed {},
    Claimed {
        occurrences: Vec<String>,
        #[ts(optional = nullable)]
        note: Option<String>,
    },
}

/// 核对导入回执。confirmed 和 claimed 分别是本次新增的确认行和认领行。
/// matched 是原先已自动匹配的行数，skipped 是已有相同人工裁定的行数。report 为提交后的完整复核表。
#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ViewerReviewImportReport {
    pub by: String,
    pub imported_at: String,
    pub confirmed: usize,
    pub claimed: usize,
    pub matched: usize,
    pub skipped: usize,
    pub report: BomReviewReport,
}

/// 查看器第 1 版模块文件。step_sha256 取自 STEP 原件，next 是下一个模块编号，blocks 的顺序即装配顺序。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct ViewerBlockBook {
    pub version: u32,
    pub step_sha256: String,
    pub next: u64,
    pub blocks: Vec<ViewerBlock>,
}

/// 工程师命名的模块。id 在模块文件内唯一，paths 是按选取顺序保存的 STEP 完整安装路径。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ViewerBlock {
    pub id: String,
    pub name: String,
    pub paths: Vec<String>,
}

/// 模块及其在当前复核表中已认定的生产 BOM 行号。撤回或重新裁定后按当前结果重新关联。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ViewerBlockView {
    #[serde(flatten)]
    pub block: ViewerBlock,
    pub bom_rows: Vec<u32>,
}

/// 项目最近导入的模块顺序、导入人和时间。未导入时 imported 为 false，blocks 为空，来源和署名为空。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ViewerBlocksView {
    pub imported: bool,
    pub step_sha256: Option<String>,
    pub by: Option<String>,
    pub imported_at: Option<String>,
    pub blocks: Vec<ViewerBlockView>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewer_decision_wire_format_is_strict_and_keeps_the_original_names() -> serde_json::Result<()>
    {
        let confirmed = r#"{"bom_row":3,"part_no":"板","updated_at_ms":1,"verdict":"confirmed"}"#;
        let claimed = r#"{"bom_row":4,"part_no":"座","updated_at_ms":2,"verdict":"claimed","occurrences":["1/2"],"note":null}"#;
        for text in [confirmed, claimed] {
            let row: ViewerReviewDecision = serde_json::from_str(text)?;
            assert_eq!(
                serde_json::to_value(row)?,
                serde_json::from_str::<serde_json::Value>(text)?
            );
        }
        let legacy = claimed.replace(r#","note":null"#, "");
        assert!(serde_json::from_str::<ViewerReviewDecision>(&legacy).is_ok());
        for extra in [
            r#""by":"冒名""#,
            r#""note":null"#,
            r#""occurrences":[]"#,
            r#""verdict":"confirmed""#,
            r#""row_sha256":null"#,
            r#""bom_row":4"#,
        ] {
            let text = format!("{{{extra},{}", &confirmed[1..]);
            assert!(
                serde_json::from_str::<ViewerReviewDecision>(&text).is_err(),
                "{text}"
            );
        }
        for extra in [
            r#""extra":true"#,
            r#""note":"重复""#,
            r#""occurrences":["3"]"#,
        ] {
            let text = format!("{{{extra},{}", &claimed[1..]);
            assert!(
                serde_json::from_str::<ViewerReviewDecision>(&text).is_err(),
                "{text}"
            );
        }
        Ok(())
    }
}
