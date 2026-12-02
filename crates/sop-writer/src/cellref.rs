//! A1 引用与列字母换算。行号从 1 起，列序号从 0 起。

use std::fmt;

use crate::error::{Result, WriteError};

/// 一个单元格地址。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellRef {
    /// 行号，从 1 起。
    pub row: u32,
    /// 列序号，从 0 起（A = 0）。
    pub col: u32,
}

impl CellRef {
    /// 解析 `D4`、`$AD$47` 这类引用。
    pub fn parse(text: &str) -> Result<Self> {
        let bad = || WriteError::CellRef(text.to_owned());
        let s = text.replace('$', "");
        let split = s.find(|c: char| c.is_ascii_digit()).ok_or_else(bad)?;
        let (letters, digits) = s.split_at(split);
        let col = col_index(letters).map_err(|_| bad())?;
        let row: u32 = digits.parse().map_err(|_| bad())?;
        if row == 0 {
            return Err(bad());
        }
        Ok(Self { row, col })
    }

    /// 写成 `$A$1` 形式的绝对引用。
    pub fn absolute(&self) -> String {
        format!("${}${}", col_letters(self.col), self.row)
    }
}

impl fmt::Display for CellRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", col_letters(self.col), self.row)
    }
}

/// 解析 `A1:AD47` 区域，返回左上和右下。
pub fn parse_range(text: &str) -> Result<(CellRef, CellRef)> {
    let (a, b) = text
        .split_once(':')
        .ok_or_else(|| WriteError::CellRef(text.to_owned()))?;
    Ok((CellRef::parse(a)?, CellRef::parse(b)?))
}

/// 列字母转序号：A → 0，AD → 29。
pub fn col_index(letters: &str) -> Result<u32> {
    if letters.is_empty() || letters.len() > 3 {
        return Err(WriteError::CellRef(letters.to_owned()));
    }
    let mut n: u32 = 0;
    for c in letters.chars() {
        let c = c.to_ascii_uppercase();
        if !c.is_ascii_uppercase() {
            return Err(WriteError::CellRef(letters.to_owned()));
        }
        n = n * 26 + (c as u32 - 'A' as u32 + 1);
    }
    Ok(n - 1)
}

/// 序号转列字母：0 → A，29 → AD。
pub fn col_letters(index: u32) -> String {
    let mut n = index + 1;
    let mut out = Vec::new();
    while n > 0 {
        let rem = (n - 1) % 26;
        out.push(char::from(b'A' + rem as u8));
        n = (n - 1) / 26;
    }
    out.iter().rev().collect()
}
