//! 跨工序 BOM 用量对账：各工序页物料表读到的本工序用量按料号加总，对照受控 BOM 的应分用量。
//!
//! 只对整机用量是件数的料号对账。前道预制件在料号栏写的是工序号，与 BOM 料号不同，不会重复计数。
//! 已分足的组件整件装入时，它下面的各行不再单独分料，不计入应分用量。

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

/// 一个料号在文件里读到的用量。
struct Part {
    /// 同料号有非件数的整机用量时，文件里的用量分不到行上，不对账。
    countable: bool,
    used: u64,
    /// 文件里该料号所在的数量格。
    cells: Vec<Source>,
}

pub(crate) struct Allocation<'a> {
    rows: Vec<BomRow<'a>>,
    /// 每行所属料号在 `parts` 中的位置。
    part_of: Vec<usize>,
    parts: Vec<Part>,
    index: HashMap<&'a str, usize>,
}

/// BOM 的层级：顶层行，以及每行的直接子行。
struct Tree {
    roots: Vec<usize>,
    children: Vec<Vec<usize>>,
}

fn count(line: &BomRow<'_>) -> u64 {
    match line.qty_product {
        Some(Quantity::Count { value }) => u64::from(*value),
        _ => 0,
    }
}

impl<'a> Allocation<'a> {
    pub(crate) fn new(bom: &[BomRow<'a>]) -> Self {
        let mut parts: Vec<Part> = Vec::new();
        let mut index = HashMap::new();
        let mut part_of = Vec::with_capacity(bom.len());
        for line in bom {
            let i = *index.entry(line.part_no).or_insert_with(|| {
                parts.push(Part {
                    countable: true,
                    used: 0,
                    cells: Vec::new(),
                });
                parts.len() - 1
            });
            parts[i].countable &= matches!(line.qty_product, Some(Quantity::Count { .. }));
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
                part.cells.push(Source {
                    kind: SourceKind::ControlledSop,
                    reference: format!("{sheet}!{at}"),
                    note: None,
                });
            }
        }
    }

    /// 料号加总超过应分用量的拦下，可查出组件整件装入后又单独分了子件；
    /// 不足时，该料号还有未被覆盖的行才须人工核对，发现记在第一条未被覆盖的行上。
    pub(crate) fn findings(self) -> Vec<Finding> {
        let tree = self.tree();
        let (filled, absorbed) = self.settle(&tree);
        let mut covered = vec![false; self.rows.len()];
        for &i in &tree.roots {
            self.cover(i, &tree, &filled, &absorbed, &mut covered);
        }
        let mut own = vec![Vec::new(); self.parts.len()];
        for (i, &p) in self.part_of.iter().enumerate() {
            own[p].push(i);
        }
        let mut out = Vec::new();
        for (part, own) in self.parts.iter().zip(&own) {
            if !part.countable {
                continue;
            }
            let demand: u64 = own
                .iter()
                .filter(|&&i| absorbed[i].is_none())
                .map(|&i| count(&self.rows[i]))
                .sum();
            let (severity, message, at) = match part.used.cmp(&demand) {
                Ordering::Equal => continue,
                Ordering::Greater => (
                    Severity::Blocking,
                    "各工序累计用量超过 BOM 应分用量",
                    own.iter().find(|&&i| absorbed[i].is_none()).or(own.first()),
                ),
                Ordering::Less => (
                    Severity::Review,
                    "各工序累计用量少于 BOM 应分用量",
                    own.iter().find(|&&i| !covered[i]),
                ),
            };
            let Some(&at) = at else { continue };
            let mut sources: Vec<Source> = own
                .iter()
                .map(|&i| {
                    let mut source = self.rows[i].source.clone();
                    if let Some(a) = absorbed[i] {
                        source.note = Some(format!(
                            "随第{}行整件装入，不计入应分用量",
                            self.rows[a].row
                        ));
                    }
                    source
                })
                .collect();
            sources.extend(part.cells.iter().cloned());
            let line = &self.rows[at];
            out.push(Finding {
                id: format!("bom:{}:allocation", line.row),
                severity,
                page_id: None,
                target: FieldRef::Material {
                    part_no: line.part_no.to_owned(),
                    attr: MaterialAttr::QtyProduct,
                },
                message: message.to_owned(),
                expected: Some(demand.to_string()),
                actual: Some(part.used.to_string()),
                sources,
            });
        }
        out
    }

    fn tree(&self) -> Tree {
        let by_sequence: HashMap<&str, usize> = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| (r.sequence, i))
            .collect();
        let mut tree = Tree {
            roots: Vec::new(),
            children: vec![Vec::new(); self.rows.len()],
        };
        for (i, r) in self.rows.iter().enumerate() {
            match r.parent_sequence.and_then(|s| by_sequence.get(s)) {
                Some(&parent) => tree.children[parent].push(i),
                None => tree.roots.push(i),
            }
        }
        tree
    }

    /// 求不动点：哪些行分足，哪些行随已分足的上级整件装入（记最近的那一级）。
    /// 装入的行越多应分用量越少，分足的行只增不减，每轮至少多覆盖一行，否则即已稳定。
    fn settle(&self, tree: &Tree) -> (Vec<bool>, Vec<Option<usize>>) {
        let mut absorbed = vec![None; self.rows.len()];
        for _ in 0..=self.rows.len() {
            let filled = self.filled(&absorbed);
            let mut next = vec![None; self.rows.len()];
            for &i in &tree.roots {
                absorb(i, None, tree, &filled, &mut next);
            }
            let settled = next
                .iter()
                .zip(&absorbed)
                .all(|(a, b)| a.is_some() == b.is_some());
            absorbed = next;
            if settled {
                break;
            }
        }
        (self.filled(&absorbed), absorbed)
    }

    /// 同料号未被装入的行按 BOM 行序累计应分用量，加总够到本行为止的累计即本行分足。
    fn filled(&self, absorbed: &[Option<usize>]) -> Vec<bool> {
        let mut total = vec![0u64; self.parts.len()];
        self.rows
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let p = self.part_of[i];
                if !self.parts[p].countable || absorbed[i].is_some() {
                    return false;
                }
                total[p] += count(line);
                self.parts[p].used >= total[p]
            })
            .collect()
    }

    /// 本行分足，或随上级装入，或有件数子行且全部被覆盖（自制组件由子件预制）。
    fn cover(
        &self,
        i: usize,
        tree: &Tree,
        filled: &[bool],
        absorbed: &[Option<usize>],
        covered: &mut [bool],
    ) -> bool {
        let mut counted = false;
        let mut all = true;
        for &c in &tree.children[i] {
            let ok = self.cover(c, tree, filled, absorbed, covered);
            if self.parts[self.part_of[c]].countable {
                counted = true;
                all &= ok;
            }
        }
        covered[i] = filled[i] || absorbed[i].is_some() || (counted && all);
        covered[i]
    }
}

/// 从顶层往下记每行最近的已分足上级。
fn absorb(i: usize, by: Option<usize>, tree: &Tree, filled: &[bool], out: &mut [Option<usize>]) {
    out[i] = by;
    let below = if filled[i] { Some(i) } else { by };
    for &c in &tree.children[i] {
        absorb(c, below, tree, filled, out);
    }
}
