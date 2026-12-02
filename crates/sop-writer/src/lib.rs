//! 从受控模板写出 SOP 工作簿：复制模板表，只改受管单元格和图形。

pub mod book;
pub mod cellref;
pub mod drawing;
pub mod error;
pub mod grid;
pub mod inspect;
pub mod package;
pub mod sheet;
pub mod template;
pub mod xml;

pub use book::{BookSheetInput, DirMedia, MediaSource, write_book};
pub use cellref::CellRef;
pub use error::{Result, WriteError};
pub use inspect::{BookView, ShapeView, SheetView};
pub use package::Package;
pub use template::{SourceBook, Template, extract_template};
