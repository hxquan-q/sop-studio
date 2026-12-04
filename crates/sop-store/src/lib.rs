//! SOP Studio 的本机存储。
//!
//! SQLite 记录公司库、产品项目、工序页、修订、复审、确认、署名、建议、
//! 对话和 Agent 问答记录；工作簿按内容摘要存成 `revisions/{sha256}.xlsx`，只写一次；
//! 模板放在 `library/`，配图放在 `projects/{项目}/`。不需要服务端数据库和登录。

mod agent;
mod author;
mod chat;
mod create;
mod edit;
mod error;
mod import;
mod review;
mod schema;
mod store;
mod views;

pub use agent::{AgentTurn, TurnStatus};
pub use author::{RecipeMaterial, RecipeUpdate};
pub use chat::{ConversationUpdate, DraftCell, NewTask, TaskChange, Verification};
pub use create::{IngestRecord, SourceFile};
pub use edit::{EditableField, ProposalDraft, apply_value, editable_fields, field_value};
pub use error::{Result, StoreError};
pub use import::{ImportReport, ProjectImport};
pub use review::{finding_operation, gates};
pub use store::{Store, sha256_hex};
pub use views::RenderedPanel;
