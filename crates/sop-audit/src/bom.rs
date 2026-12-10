//! 跨工序 BOM 用量对账：各工序页物料表读到的本工序用量按料号加总，对照受控 BOM 的应分用量。
//!
//! 同料号各行的整机用量都是件数，或都是同一计量单位（如 0.5 PC、0.04 卷）时对账；未定额或单位
//! 不一的不对账。前道预制件在料号栏写的是工序号，与 BOM 料号不同，不会重复计数。
//! 已分足的组件整件装入时，它下面的各行不再单独分料，不计入应分用量。

use std::collections::HashMap;

use sop_model::{
    FieldRef, Finding, MaterialAttr, Quantity, Severity, Source, SourceKind, TableColumn,
};

use crate::read::Row;

/// 导入时保存的受控 BOM 的一行，对账只用这几项。
#[derive(Debug, Clone, Copy)]
pub struct BomRow<'a> {
    /// 生产物料清单之外的物料表的表名；生产物料清单为空。
    pub sheet: Option<&'a str>,
    /// BOM 原件的行号，在各自的表里计。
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
    /// 同料号各行整机用量的单位，件数为 `Some(None)`；有行未定额或单位不一时为 `None`，
    /// 文件里的用量分不到行上，不对账。
    unit: Option<Option<String>>,
    used: f64,
    /// 文件里该料号所在的数量格。
    cells: Vec<Source>,
}

impl Part {
    fn reconciled(&self) -> bool {
        self.unit.is_some()
    }

    /// 用量写成文件里数量格的样子：件数只写数，计量单位跟在数后。
    fn show(&self, value: f64) -> String {
        match &self.unit {
            Some(Some(unit)) => format!("{value}{unit}"),
            _ => value.to_string(),
        }
    }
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

/// 整机用量的单位，件数为 `Some(None)`；未定额或适量为 `None`。
fn unit_of(line: &BomRow<'_>) -> Option<Option<String>> {
    match line.qty_product {
        Some(Quantity::Count { .. }) => Some(None),
        Some(Quantity::Measured { unit, .. }) => Some(Some(unit.trim().to_owned())),
        _ => None,
    }
}

fn amount(line: &BomRow<'_>) -> f64 {
    match line.qty_product {
        Some(Quantity::Count { value }) => f64::from(*value),
        Some(Quantity::Measured { value, .. }) => *value,
        _ => 0.0,
    }
}

/// 数量格的文字拆成数值和单位，如「0.5PC」得 (0.5, Some("PC"))，「4」得 (4, None)。
fn cell_amount(text: &str) -> Option<(f64, Option<String>)> {
    let text = text.trim();
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let value = text[..end].parse::<f64>().ok()?;
    let unit = text[end..].trim();
    Some((value, (!unit.is_empty()).then(|| unit.to_owned())))
}

/// 计量单位不分大小写，「KG」与「kg」相同。
fn same_unit(a: Option<&String>, b: Option<&String>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        _ => false,
    }
}

/// 浮点累计的用量按相对误差比较，分摊量如 1/52 加回去不必逐位相等。
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

impl<'a> Allocation<'a> {
    pub(crate) fn new(bom: &[BomRow<'a>]) -> Self {
        let mut parts: Vec<Part> = Vec::new();
        let mut index = HashMap::new();
        let mut part_of = Vec::with_capacity(bom.len());
        for line in bom {
            let unit = unit_of(line);
            let i = *index.entry(line.part_no).or_insert_with(|| {
                parts.push(Part {
                    unit: unit.clone(),
                    used: 0.0,
                    cells: Vec::new(),
                });
                parts.len() - 1
            });
            let agrees = parts[i]
                .unit
                .as_ref()
                .zip(unit.as_ref())
                .is_some_and(|(a, b)| same_unit(a.as_ref(), b.as_ref()));
            if !agrees {
                parts[i].unit = None;
            }
            part_of.push(i);
        }
        Self {
            rows: bom.to_vec(),
            part_of,
            parts,
            index,
        }
    }

    /// 记下一张工序页物料表里各行的用量；数量栏的单位与 BOM 整机用量不同的行只记位置，不计入。
    pub(crate) fn add(&mut self, sheet: &str, rows: &[Row]) {
        for row in rows {
            let Some(&i) = self.index.get(row.text(TableColumn::PartNo).trim()) else {
                continue;
            };
            let part = &mut self.parts[i];
            if let Some((value, unit)) = cell_amount(row.text(TableColumn::Qty))
                && part
                    .unit
                    .as_ref()
                    .is_some_and(|u| same_unit(u.as_ref(), unit.as_ref()))
            {
                part.used += value;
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
            if !part.reconciled() {
                continue;
            }
            let demand: f64 = own
                .iter()
                .filter(|&&i| absorbed[i].is_none())
                .map(|&i| amount(&self.rows[i]))
                .sum();
            if same(part.used, demand) {
                continue;
            }
            let (severity, message, at) = if part.used > demand {
                (
                    Severity::Blocking,
                    "各工序累计用量超过 BOM 应分用量",
                    own.iter().find(|&&i| absorbed[i].is_none()).or(own.first()),
                )
            } else {
                (
                    Severity::Review,
                    "各工序累计用量少于 BOM 应分用量",
                    own.iter().find(|&&i| !covered[i]),
                )
            };
            let Some(&at) = at else { continue };
            let mut sources: Vec<Source> = own
                .iter()
                .map(|&i| {
                    let mut source = self.rows[i].source.clone();
                    if let Some(a) = absorbed[i] {
                        source.note = Some(format!(
                            "随{}整件装入，不计入应分用量",
                            self.rows[a].source.reference
                        ));
                    }
                    source
                })
                .collect();
            sources.extend(part.cells.iter().cloned());
            let line = &self.rows[at];
            out.push(Finding {
                id: match line.sheet {
                    Some(sheet) => format!("bom:{sheet}:{}:allocation", line.row),
                    None => format!("bom:{}:allocation", line.row),
                },
                severity,
                page_id: None,
                target: FieldRef::Material {
                    part_no: line.part_no.to_owned(),
                    attr: MaterialAttr::QtyProduct,
                },
                message: message.to_owned(),
                expected: Some(part.show(demand)),
                actual: Some(part.show(part.used)),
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
        let mut total = vec![0.0; self.parts.len()];
        self.rows
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let p = self.part_of[i];
                if !self.parts[p].reconciled() || absorbed[i].is_some() {
                    return false;
                }
                total[p] += amount(line);
                self.parts[p].used >= total[p] || same(self.parts[p].used, total[p])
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
            if self.parts[self.part_of[c]].reconciled() {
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
