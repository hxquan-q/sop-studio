//! SOP Studio 的数据契约。
//!
//! 这里是 Rust 核心、本地服务和前端共用的唯一定义。`cargo test` 会把带
//! `#[ts(export)]` 的类型写成 TypeScript，输出目录由 `.cargo/config.toml` 指定。

mod bom_export;
mod bom_review;
mod chat;
mod comment;
mod folder;
mod layout_draft;
mod library;
mod material_proposal;
mod page;
mod pagination;
mod project;
mod proposal;
mod reference_roles;
mod review;
mod source;
mod state;
mod view;
mod viewer_import;

pub use bom_export::*;
pub use bom_review::*;
pub use chat::*;
pub use comment::*;
pub use folder::*;
pub use layout_draft::*;
pub use library::*;
pub use material_proposal::*;
pub use page::*;
pub use pagination::*;
pub use project::*;
pub use proposal::*;
pub use reference_roles::*;
pub use review::*;
pub use source::*;
pub use state::*;
pub use view::*;
pub use viewer_import::*;
