//! 版式网格：绝对 EMU 与单元格锚点（列、列内偏移、行、行内偏移）互换。

use sop_model::{Rect, SheetGrid};

use crate::error::{Result, WriteError};

/// DrawingML 的单元格锚点，列和行从 0 起。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marker {
    pub col: u32,
    pub col_off: i64,
    pub row: u32,
    pub row_off: i64,
}

/// 按版式登记的列宽、行高算出的累计边界。
#[derive(Debug, Clone)]
pub struct Grid {
    col_starts: Vec<i64>,
    row_starts: Vec<i64>,
}

impl Grid {
    pub fn new(grid: &SheetGrid) -> Result<Self> {
        if grid.columns_emu.is_empty() || grid.rows_emu.is_empty() {
            return Err(WriteError::Template("版式网格没有登记列宽或行高".into()));
        }
        Ok(Self {
            col_starts: starts(&grid.columns_emu),
            row_starts: starts(&grid.rows_emu),
        })
    }

    /// 绝对坐标落在哪个单元格、偏移多少。超出网格时夹到边界。
    pub fn marker(&self, x: i64, y: i64) -> Marker {
        let (col, col_off) = locate(&self.col_starts, x);
        let (row, row_off) = locate(&self.row_starts, y);
        Marker {
            col,
            col_off,
            row,
            row_off,
        }
    }

    /// 矩形的起止锚点。
    pub fn span(&self, rect: &Rect) -> (Marker, Marker) {
        let x = i64::from(rect.x);
        let y = i64::from(rect.y);
        (
            self.marker(x, y),
            self.marker(x + i64::from(rect.cx), y + i64::from(rect.cy)),
        )
    }
}

fn starts(sizes: &[i32]) -> Vec<i64> {
    let mut out = Vec::with_capacity(sizes.len() + 1);
    let mut acc = 0i64;
    out.push(0);
    for s in sizes {
        acc += i64::from((*s).max(0));
        out.push(acc);
    }
    out
}

fn locate(starts: &[i64], v: i64) -> (u32, i64) {
    let last = starts.len().saturating_sub(2);
    let total = starts.last().copied().unwrap_or(0);
    if v <= 0 {
        return (0, 0);
    }
    if v >= total {
        let begin = starts.get(last).copied().unwrap_or(0);
        return (last as u32, total - begin);
    }
    let i = starts
        .partition_point(|s| *s <= v)
        .saturating_sub(1)
        .min(last);
    (i as u32, v - starts.get(i).copied().unwrap_or(0))
}
