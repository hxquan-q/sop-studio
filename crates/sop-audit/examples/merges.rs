//! 打印 XLSX 每个工作表的隐藏状态和合并区域，供核对版面合并格。
//!
//! 运行：cargo run -p sop-audit --example merges -- <文件> [工作表名...]

use sop_audit::Workbook;
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("缺少文件路径")?;
    let only: Vec<String> = args.collect();
    let bytes = std::fs::read(&path)?;
    let book = Workbook::open(&bytes)?;
    for name in book.sheet_names() {
        let key = name.trim().trim_end_matches('★').to_string();
        if !only.is_empty() && !only.contains(&key) {
            continue;
        }
        let sheet = book.sheet(name)?;
        println!("== {name:?} hidden={}", sheet.hidden);
        println!("  merges {:?}", sheet.merges);
    }
    Ok(())
}
