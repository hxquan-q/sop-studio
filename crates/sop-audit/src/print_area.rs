//! 只读工作表的字面打印区域，不计算公式，也不猜不认识的区域。

use crate::cellref::{CellRef, parse_range};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrintArea(Vec<(CellRef, CellRef)>);

impl PrintArea {
    pub(crate) fn parse(sheet: &str, formula: &str) -> Option<Self> {
        let quoted = format!("'{}'!", sheet.replace('\'', "''"));
        let unquoted = format!("{sheet}!");
        let mut rest = formula.trim();
        let mut areas = Vec::new();
        loop {
            let term = rest
                .strip_prefix(&quoted)
                .or_else(|| rest.strip_prefix(&unquoted))?;
            let (range, next) = term
                .split_once(',')
                .map_or((term, None), |(range, next)| (range, Some(next)));
            let range = range.trim();
            let (start, end) = if range.contains(':') {
                parse_range(range).ok()?
            } else {
                let cell = CellRef::parse(range).ok()?;
                (cell, cell)
            };
            if start.col > end.col
                || start.row > end.row
                || end.col >= 16_384
                || end.row > 1_048_576
            {
                return None;
            }
            areas.push((start, end));
            match next {
                Some(next) => rest = next.trim(),
                None => return Some(Self(areas)),
            }
        }
    }

    pub(crate) fn includes(&self, start: CellRef, end: CellRef) -> bool {
        self.0.iter().any(|(a, b)| {
            a.col <= start.col && a.row <= start.row && b.col >= end.col && b.row >= end.row
        })
    }

    pub(crate) fn excludes(&self, start: CellRef, end: CellRef) -> bool {
        self.0.iter().all(|(a, b)| {
            b.col < start.col || b.row < start.row || a.col > end.col || a.row > end.row
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_bounds_allow_any_known_print_region_to_touch_the_block() -> crate::Result<()> {
        let (start, end) = parse_range("A5:N14")?;
        let sheet = "装配, O'Brien";
        let visible = PrintArea::parse(sheet, "'装配, O''Brien'!$A$1:$AD$4,'装配, O''Brien'!$A$5");
        assert_eq!(visible.map(|area| area.excludes(start, end)), Some(false));
        let excluded = PrintArea::parse("OP3", "OP3!$A$1:$AD$4,OP3!$O$5:$AD$47");
        assert_eq!(excluded.map(|area| area.excludes(start, end)), Some(true));
        Ok(())
    }

    #[test]
    fn does_not_classify_partial_or_ambiguous_formulas() {
        assert!(PrintArea::parse("OP3", "OP3!$A$1:$AD$4,OFFSET(OP3!$A$5,0,0)").is_none());
        assert!(PrintArea::parse("OP3", "OP3!$A$1:$AD$4,OP2!$A$5").is_none());
        assert!(PrintArea::parse("OP3", "OP3!$XFE$1:$XFE$4").is_none());
    }
}
