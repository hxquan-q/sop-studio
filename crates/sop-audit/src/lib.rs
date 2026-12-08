//! 对最终 XLSX 的独立复审与修订差异。只读文件和配方，不调用生成器。

pub mod cellref;
mod diff;
pub mod dom;
mod draft;
mod error;
pub mod expect;
pub mod read;
mod rules;
pub mod workbook;

pub use diff::diff;
pub use draft::recipe_draft_findings;
pub use error::{AuditError, Result};
pub use rules::{
    ReturnWorkbook, audit, audit_ingested, audit_page, history_text, tool_text, verdict,
};
pub use workbook::{Sheet, Workbook};
