//! 从受控模板写出 SOP 工作簿：复制模板表，只改受管单元格和图形。

pub mod book;
pub mod builtin;
pub mod cellref;
pub mod drawing;
pub mod error;
pub mod grid;
pub mod inspect;
pub mod layout_check;
pub mod office;
pub mod package;
pub mod preview;
pub mod sheet;
pub mod template;
pub mod xml;

pub use book::{BookSheetInput, DirMedia, MediaSource, write_book};
pub use builtin::builtin_layout;
pub use cellref::CellRef;
pub use error::{Result, WriteError};
pub use inspect::{BookView, RunStyle, ShapeView, SheetView};
pub use layout_check::{check_layout, checkbox_name, panel_shapes, register_checkboxes};
pub use package::Package;
pub use preview::{
    default_callout_style, default_formats, prefill_layout, recognize, sheet_preview,
};
pub use template::{
    ShapeCandidate, SourceBook, Template, TemplateShapeReport, extract_template,
    extract_template_removing, inspect_template_shapes,
};
