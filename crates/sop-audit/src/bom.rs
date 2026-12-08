//! 跨工序 BOM 用量对账：各工序页物料表读到的本工序用量按料号加总，对照受控 BOM 的整机用量。
//!
//! 只对整机用量是件数的料号对账。前道预制件在料号栏写的是工序号，与 BOM 料号不同，不会重复计数。

use std::cmp::Ordering;
use std::collections::HashMap;

use sop_model::{
    FieldRef, Finding, MaterialAttr, Quantity, Severity, Source, SourceKind, TableColumn,
};

use crate::read::Row;

/// 导入时保存的受控 BOM 的一行，对账只用这几项。
#[derive(Debug, Clone, Copy)]
pub struct BomRow<'a> {
    /// BOM 原件的行号。
    pub row: u32,
    /// 层级序号。
    pub sequence: &'a str,
    /// 上级行的层级序号；顶层为空。
    pub parent_sequence: Option<&'a str>,
    pub part_no: &'a str,
    /// 整机用量；未定额时为空。
    pub qty_product: Option<&'a Quantity>,
    pub source: &'a Source,
}

/// 一个料号在 BOM 里的整机用量合计，以及文件里读到的用量。
struct Part {
    whole: u64,
    /// 同料号有非件数的整机用量时，文件里的用量分不到行上，不对账。
    countable: bool,
    used: u64,
    /// BOM 行在前，随后是文件里的数量格。
    sources: Vec<Source>,
}

impl Part {
    fn satisfied(&self) -> bool {
        self.countable && self.used >= self.whole
    }
}

pub(crate) struct Allocation<'a> {
    rows: Vec<BomRow<'a>>,
    /// 每行所属料号在 `parts` 中的位置。
    part_of: Vec<usize>,
    parts: Vec<Part>,
    index: HashMap<&'a str, usize>,
}

impl<'a> Allocation<'a> {
    pub(crate) fn new(bom: &[BomRow<'a>]) -> Self {
        let mut parts: Vec<Part> = Vec::new();
        let mut index = HashMap::new();
        let mut part_of = Vec::with_capacity(bom.len());
        for line in bom {
            let i = *index.entry(line.part_no).or_insert_with(|| {
                parts.push(Part {
                    whole: 0,
                    countable: true,
                    used: 0,
                    sources: Vec::new(),
                });
                parts.len() - 1
            });
            let part = &mut parts[i];
            match line.qty_product {
                Some(Quantity::Count { value }) => part.whole += u64::from(*value),
                _ => part.countable = false,
            }
            part.sources.push(line.source.clone());
            part_of.push(i);
        }
        Self {
            rows: bom.to_vec(),
            part_of,
            parts,
            index,
        }
    }

    /// 记下一张工序页物料表里各行的用量；数量栏不是整数的行只记位置，不计入。
    pub(crate) fn add(&mut self, sheet: &str, rows: &[Row]) {
        for row in rows {
            let Some(&i) = self.index.get(row.text(TableColumn::PartNo).trim()) else {
                continue;
            };
            let part = &mut self.parts[i];
            if let Ok(n) = row.text(TableColumn::Qty).trim().parse::<u32>() {
                part.used += u64::from(n);
            }
            if let Some(at) = row.cell(TableColumn::Qty) {
                part.sources.push(Source {
                    kind: SourceKind::ControlledSop,
                    reference: format!("{sheet}!{at}"),
                    note: None,
                });
            }
        }
    }

    /// 料号加总超过整机用量的拦下；不足时，该料号还有未被覆盖的行才须人工核对，
    /// 发现记在第一条未被覆盖的行上。
    pub(crate) fn findings(self) -> Vec<Finding> {
        let covered = self.covered();
        let Self {
            rows,
            part_of,
            parts,
            ..
        } = self;
        let mut out = Vec::new();
        for (p, part) in parts.into_iter().enumerate() {
            if !part.countable {
                continue;
            }
            let mut own = rows
                .iter()
                .zip(&part_of)
                .zip(&covered)
                .filter(|((_, q), _)| **q == p)
                .map(|((line, _), c)| (line, *c));
            let (severity, message, first) = match part.used.cmp(&part.whole) {
                Ordering::Equal => continue,
                Ordering::Greater => (
                    Severity::Blocking,
                    "各工序累计用量超过 BOM 整机用量",
                    own.next(),
                ),
                Ordering::Less => (
                    Severity::Review,
                    "各工序累计用量少于 BOM 整机用量",
                    own.find(|(_, c)| !c),
                ),
            };
            let Some((line, _)) = first else { continue };
            out.push(Finding {
                id: format!("bom:{}:allocation", line.row),
                severity,
                page_id: None,
                target: FieldRef::Material {
                    part_no: line.part_no.to_owned(),
                    attr: MaterialAttr::QtyProduct,
                },
                message: message.to_owned(),
                expected: Some(part.whole.to_string()),
                actual: Some(part.used.to_string()),
                sources: part.sources,
            });
        }
        out
    }

    /// 每行是否被覆盖：本料号分足；任一上级分足（外购组件整件装入）；
    /// 或有件数子行且全部被覆盖（自制组件由子件预制）。从顶层行往下走。
    fn covered(&self) -> Vec<bool> {
        let by_sequence: HashMap<&str, usize> = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| (r.sequence, i))
            .collect();
        let mut children = vec![Vec::new(); self.rows.len()];
        let mut roots = Vec::new();
        for (i, r) in self.rows.iter().enumerate() {
            match r.parent_sequence.and_then(|s| by_sequence.get(s)) {
                Some(&parent) => children[parent].push(i),
                None => roots.push(i),
            }
        }
        let mut covered = vec![false; self.rows.len()];
        for i in roots {
            self.cover(i, false, &children, &mut covered);
        }
        covered
    }

    fn cover(
        &self,
        i: usize,
        ancestor_satisfied: bool,
        children: &[Vec<usize>],
        covered: &mut [bool],
    ) -> bool {
        let satisfied = self.parts[self.part_of[i]].satisfied();
        let mut counted = false;
        let mut all = true;
        for &c in &children[i] {
            let ok = self.cover(c, ancestor_satisfied || satisfied, children, covered);
            if self.parts[self.part_of[c]].countable {
                counted = true;
                all &= ok;
            }
        }
        covered[i] = satisfied || ancestor_satisfied || (counted && all);
        covered[i]
    }
}
