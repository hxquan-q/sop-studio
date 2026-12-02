//! 打印表格文件每个工作表的前若干行，供核对 BOM 列位置。
//!
//! 运行：cargo run -p sop-ingest --example dump -- <文件> [行数] [工作表名]

use std::error::Error;

use calamine::{Data, Reader, open_workbook_auto};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("缺少文件路径")?;
    let limit: usize = args.next().map(|s| s.parse()).transpose()?.unwrap_or(12);
    let only = args.next();
    let mut book = open_workbook_auto(&path)?;
    for name in book.sheet_names() {
        if only.as_ref().is_some_and(|o| *o != name) {
            continue;
        }
        let range = book.worksheet_range(&name)?;
        println!("== {name} {:?} {:?}", range.start(), range.end());
        for (i, row) in range.rows().take(limit).enumerate() {
            let cells: Vec<String> = row
                .iter()
                .map(|c| match c {
                    Data::Empty => String::new(),
                    other => format!("{other:?}"),
                })
                .collect();
            println!("{i}: {}", cells.join(" | "));
        }
    }
    Ok(())
}
