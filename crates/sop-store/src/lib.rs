//! SOP Studio 的本机存储。
//!
//! SQLite 记录公司库、产品项目、工序页、修订、复审、确认、署名、建议、评论、
//! 对话与 Agent 写入记录；工作簿按内容摘要存成 `revisions/{sha256}.xlsx`，只写一次；
//! 模板放在 `library/`，配图放在 `projects/{项目}/`。不需要服务端数据库和登录。
//! 文件夹项目的原件在工程师的项目文件夹里，导入时复制归档；生成的修订另复制一份到那里。

mod artifacts;
mod author;
mod bom_review;
mod chat;
mod comments;
mod create;
mod edit;
mod error;
mod folder;
mod import;
mod layout_draft;
mod material_proposal;
mod notes;
mod reference_roles;
mod review;
mod scan;
mod schema;
mod store;
mod viewer_import;
mod views;

pub use author::{RecipeMaterial, RecipeUpdate};
pub use bom_review::NO_CANDIDATES;
pub use chat::{
    ConversationActivity, ConversationMatch, ConversationUpdate, DraftCell, NewTask,
    OperationDraft, StoreModelUsage, StoreUsage, TaskChange,
};
pub use create::{IngestRecord, SourceFile, WorkbookImportEvidence};
pub use edit::{EditableField, ProposalDraft, apply_value, editable_fields, field_value};
pub use error::{Result, StoreError};
pub use folder::{FolderSnapshot, Incoming, OUTPUT_DIR, place_files};
pub use import::{ImportReport, ProjectImport};
pub use notes::ProjectNote;
pub use review::{CheckReport, finding_operation, gates};
pub use scan::{
    FolderCache, FolderScan, ImportPlan, InvestigationPlan, PlanFile, ScanOutcome, Stamp,
    finished_sop_layout, investigation_plan, listed_file_sha256, process_files, process_header,
    require_listed, scan_folder, standalone_step,
};
pub use store::{Store, sha256_hex};
pub use viewer_import::ViewerBlockReader;
pub use views::{RenderDraft, RenderedPanel};
