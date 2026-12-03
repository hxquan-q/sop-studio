//! 打印 XLSX 工作表前 50 行、A–AE 列的非空文字和形状，供核对写入位置。
//!
//! 运行：cargo run -p sop-writer --example scan -- <文件> [工作表名...]

use sop_writer::BookView;
use std::error::Error;

fn col(n: u32) -> String {
    let mut n = n + 1;
    let mut s = String::new();
    while n > 0 {
        let r = (n - 1) % 26;
        s.insert(0, (b'A' + r as u8) as char);
        n = (n - 1) / 26;
    }
    s
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("缺少文件路径")?;
    let only: Vec<String> = args.collect();
    let bytes = std::fs::read(&path)?;
    let book = BookView::open(&bytes)?;
    for name in book.sheet_names() {
        let key = name.trim().trim_end_matches('★').to_string();
        if !only.is_empty() && !only.contains(&key) {
            println!("-- {name:?} hidden={:?}", book.hidden(&name));
            continue;
        }
        println!("== {name:?} hidden={:?}", book.hidden(&name));
        let sheet = book.sheet(&name)?;
        for r in 1..=50u32 {
            for c in 0..31u32 {
                let at = format!("{}{}", col(c), r);
                if let Some(t) = sheet.text(&at)?
                    && !t.trim().is_empty()
                {
                    println!("  {at}: {:?}", t);
                }
            }
        }
        for s in sheet.shapes() {
            println!(
                "  shape {:?} id={} from={:?} fill={:?} text={:?}",
                s.name,
                s.id,
                s.from.as_ref().map(|m| (m.col, m.row)),
                s.fill,
                s.text
            );
        }
    }
    Ok(())
}
