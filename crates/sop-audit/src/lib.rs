//! 对最终 XLSX 的独立复审与修订差异。只读文件、配方和受控 BOM，不调用生成器。

mod bom;
pub mod cellref;
mod diff;
pub mod dom;
mod draft;
mod error;
pub mod expect;
mod print_area;
pub mod read;
mod rules;
pub mod workbook;

pub use bom::BomRow;
pub use diff::diff;
pub use draft::recipe_draft_findings;
pub use error::{AuditError, Result};
pub use rules::{
    ReturnWorkbook, audit, audit_ingested, audit_page, history_text, tool_text, verdict,
};
pub use workbook::{Sheet, Workbook};
