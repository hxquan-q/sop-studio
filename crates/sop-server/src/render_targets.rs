//! 只用已归档的 BOM、分料和 STEP 实例证据定焦，不让模型猜选重复件中的一个。

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::Serialize;
use sop_ingest::{BomLine, MatchBasis, MatchCandidate};
use sop_model::{FieldRef, MaterialRole, Page, Panel, Quantity, Rect, Source, SourceKind};
use sop_render::FocusTarget;
use sop_store::{IngestRecord, Result, Store, StoreError};
use sop_writer::grid::Grid;
use sop_writer::template::PANEL_PREFIX;

const MAX_FOCUS: usize = 40;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Slot<'a> {
    pub slot: usize,
    pub range: String,
    pub rect: Rect,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel: Option<&'a Panel>,
}

pub(crate) fn slots<'a>(store: &Store, page: &'a Page) -> Result<Vec<Slot<'a>>> {
    let layout = store
        .library()?
        .layouts
        .into_iter()
        .find(|layout| layout.id == page.layout_id)
        .ok_or_else(|| StoreError::Integrity(format!("公司库里没有版式 {}", page.layout_id)))?;
    let grid = Grid::new(&layout.map.grid)?;
    layout
        .map
        .panel_slots
        .into_iter()
        .enumerate()
        .map(|(slot, range)| {
            let rect = grid.area(&range)?;
            let id = format!("{PANEL_PREFIX}{}_{slot}", page.id);
            // 先报告会被新图覆盖的旧图，再报告同 ID 的可重出图。
            let panel = page
                .panels
                .iter()
                .find(|p| p.id != id && overlaps(p.rect, rect))
                .or_else(|| page.panels.iter().find(|p| p.id == id));
            Ok(Slot {
                slot,
                range,
                rect,
                panel,
            })
        })
        .collect()
}

pub(crate) fn overlaps(a: Rect, b: Rect) -> bool {
    let overlaps = |a: i32, da: i32, b: i32, db: i32| {
        let (a, b) = (i64::from(a), i64::from(b));
        da > 0 && db > 0 && a < b + i64::from(db) && b < a + i64::from(da)
    };
    overlaps(a.x, a.cx, b.x, b.cx) && overlaps(a.y, a.cy, b.y, b.cy)
}

pub(crate) struct Targets<'a> {
    page: &'a Page,
    record: &'a IngestRecord,
    claims: HashMap<&'a str, Vec<(u32, u32)>>,
    unmatched: HashSet<&'a str>,
    rows: HashMap<u32, &'a [MatchCandidate]>,
    geometric: HashSet<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MaterialTarget<'a> {
    bom_row: u32,
    part_no: &'a str,
    name: &'a str,
    status: &'static str,
    occurrences: Vec<FocusTarget>,
    evidence: MaterialEvidence,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MaterialEvidence {
    whole_count: Option<u32>,
    operation_count: Option<u32>,
    exact_drawing_count: usize,
    controlled_alias_count: usize,
    weak_candidate_count: usize,
    contested_count: usize,
    detail_needs_explicit_occurrence: bool,
}

fn piece_count(quantity: Option<&Quantity>) -> Option<u32> {
    match quantity? {
        Quantity::Count { value } => Some(*value),
        _ => None,
    }
}

fn row_error(line: &BomLine, reason: &str) -> StoreError {
    StoreError::Invalid(format!(
        "BOM 第 {} 行（{}）：{reason}",
        line.row, line.part_no
    ))
}

impl<'a> Targets<'a> {
    pub fn new(page: &'a Page, record: &'a IngestRecord) -> Self {
        let mut claims = HashMap::<_, Vec<_>>::new();
        for m in &record.matches.lines {
            for c in &m.candidates {
                claims
                    .entry(c.occurrence_id.as_str())
                    .or_default()
                    .push((m.row, c.rank));
            }
        }
        let unmatched = record
            .matches
            .unmatched_occurrences
            .iter()
            .map(|o| o.occurrence_id.as_str())
            .collect();
        let rows = record
            .matches
            .lines
            .iter()
            .map(|m| (m.row, m.candidates.as_slice()))
            .collect();
        let geometric = record
            .matches
            .lines
            .iter()
            .flat_map(|m| &m.candidates)
            .filter(|c| c.body_count > 0)
            .map(|c| c.occurrence_id.as_str())
            .chain(
                record
                    .matches
                    .unmatched_occurrences
                    .iter()
                    .filter(|o| !o.bodies.is_empty())
                    .map(|o| o.occurrence_id.as_str()),
            )
            .flat_map(|path| {
                path.match_indices('/')
                    .map(move |(i, _)| &path[..i])
                    .chain([path])
            })
            .collect();
        Self {
            page,
            record,
            claims,
            unmatched,
            rows,
            geometric,
        }
    }

    fn quantity(&self, line: &BomLine) -> Option<&Quantity> {
        self.page
            .materials
            .iter()
            .find(|m| {
                m.role == MaterialRole::Direct
                    && m.part_no == line.part_no
                    && m.sources.contains(&line.source)
            })
            .map(|m| &m.qty_page)
    }

    fn row_matches(&self, row: u32) -> &'a [MatchCandidate] {
        self.rows.get(&row).copied().unwrap_or_default()
    }

    fn strong_geometry(&self, row: u32) -> Vec<&'a MatchCandidate> {
        let mut strong: Vec<_> = self
            .row_matches(row)
            .iter()
            .filter(|c| {
                matches!(
                    c.basis,
                    MatchBasis::Drawing {
                        needs_confirmation: false,
                        ..
                    } | MatchBasis::ControlledAlias { .. }
                ) && self.geometric.contains(c.occurrence_id.as_str())
            })
            .collect();
        // 同一物料同时命中无直属几何的分组和下级实体时，不重复统计分组。
        let parents: HashSet<_> = strong
            .iter()
            .flat_map(|c| {
                let path = c.occurrence_id.as_str();
                path.match_indices('/').map(move |(i, _)| &path[..i])
            })
            .collect();
        strong.retain(|c| c.body_count > 0 || !parents.contains(c.occurrence_id.as_str()));
        strong
    }

    fn contested(&self, row: u32, candidate: &MatchCandidate) -> bool {
        self.claims
            .get(candidate.occurrence_id.as_str())
            .is_some_and(|rows| {
                rows.iter()
                    .any(|&(other, rank)| other != row && rank <= candidate.rank)
            })
    }

    fn check_candidates(
        line: &BomLine,
        quantity: &Quantity,
        strength: usize,
        contested: bool,
    ) -> Result<()> {
        let fail = |reason| row_error(line, reason);
        let Quantity::Count { value } = quantity else {
            return Err(fail("未按件分配，无法与 STEP 实例一一对应"));
        };
        if strength == 0 {
            return Err(fail("没有图号一致或受控别名的 STEP 实例，请工程师核对"));
        }
        if contested {
            return Err(fail("STEP 实例同时匹配其他 BOM 行，请工程师裁定"));
        }
        if *value == 0
            || strength != *value as usize
            || !matches!(line.qty_product, Some(Quantity::Count { value: whole }) if whole == *value)
        {
            return Err(fail(
                "整机用量、本工序分料与可靠实例数不一致，无法确定是哪些实例",
            ));
        }
        Ok(())
    }

    fn candidates(&self, line: &BomLine) -> Result<Vec<&'a MatchCandidate>> {
        let quantity = self
            .quantity(line)
            .ok_or_else(|| row_error(line, "未分配到本工序，须先核对分料"))?;
        let strong = self.strong_geometry(line.row);
        let contested = strong.iter().any(|c| self.contested(line.row, c));
        Self::check_candidates(line, quantity, strong.len(), contested)?;
        Ok(strong)
    }

    pub fn list(&self) -> Vec<MaterialTarget<'a>> {
        self.record
            .bom
            .iter()
            .filter_map(|line| {
                let quantity = self.quantity(line)?;
                let strong = self.strong_geometry(line.row);
                let contested_count = strong
                    .iter()
                    .filter(|c| self.contested(line.row, c))
                    .count();
                let exact_drawing_count = strong
                    .iter()
                    .filter(|c| matches!(c.basis, MatchBasis::Drawing { .. }))
                    .count();
                let weak_candidate_count = self
                    .row_matches(line.row)
                    .iter()
                    .filter(|c| {
                        matches!(
                            c.basis,
                            MatchBasis::Drawing {
                                needs_confirmation: true,
                                ..
                            } | MatchBasis::Name { .. }
                        )
                    })
                    .count();
                let (occurrences, reason) =
                    match Self::check_candidates(line, quantity, strong.len(), contested_count > 0)
                    {
                        Ok(()) if strong.len() <= MAX_FOCUS => (
                            strong.iter().map(|c| target(c, line)).collect::<Vec<_>>(),
                            None,
                        ),
                        Ok(()) => (Vec::new(), Some("焦点过多，请按工艺意图缩小范围".into())),
                        Err(error) => (Vec::new(), Some(error.to_string())),
                    };
                let evidence = MaterialEvidence {
                    whole_count: piece_count(line.qty_product.as_ref()),
                    operation_count: piece_count(Some(quantity)),
                    exact_drawing_count,
                    controlled_alias_count: strong.len() - exact_drawing_count,
                    weak_candidate_count,
                    contested_count,
                    detail_needs_explicit_occurrence: occurrences.len() > 1,
                };
                Some(MaterialTarget {
                    bom_row: line.row,
                    part_no: &line.part_no,
                    name: &line.name,
                    status: if reason.is_none() { "ready" } else { "blocked" },
                    occurrences,
                    evidence,
                    reason,
                })
            })
            .collect()
    }

    pub fn for_rows(&self, rows: &[u32]) -> Result<(Vec<FocusTarget>, Vec<Source>)> {
        let mut focus = Vec::new();
        let mut sources = Vec::new();
        let mut seen = BTreeSet::new();
        for row in rows {
            if !seen.insert(*row) {
                return Err(StoreError::Invalid(format!("BOM 第 {row} 行重复")));
            }
            let line = self
                .record
                .bom
                .iter()
                .find(|line| line.row == *row)
                .ok_or_else(|| StoreError::NotFound(format!("生产 BOM 第 {row} 行")))?;
            for candidate in self.candidates(line)? {
                if focus.len() == MAX_FOCUS {
                    return Err(StoreError::Invalid(format!(
                        "一张图最多标注 {MAX_FOCUS} 个焦点件"
                    )));
                }
                focus.push(target(candidate, line));
            }
            sources.push(line.source.clone());
        }
        Ok((focus, sources))
    }

    /// 兼容按实例路径出图：如果实例有 BOM 候选，也不能绕过工序分料校验。
    pub fn for_paths(&self, focus: &[FocusTarget]) -> Result<Vec<Source>> {
        let mut sources = Vec::new();
        for target in focus {
            let Some(rows) = self.claims.get(target.occurrence.as_str()) else {
                self.check_paths([target.occurrence.as_str()])?;
                if !self.geometric.contains(target.occurrence.as_str()) {
                    return Err(StoreError::Invalid(format!(
                        "STEP 实例 {} 没有可出图的实体",
                        target.occurrence
                    )));
                }
                continue;
            };
            let matching = self
                .record
                .bom
                .iter()
                .filter(|line| rows.iter().any(|(row, _)| *row == line.row))
                .find(|line| {
                    self.candidates(line).is_ok_and(|candidates| {
                        candidates
                            .iter()
                            .any(|c| c.occurrence_id == target.occurrence)
                    })
                });
            let Some(line) = matching else {
                return Err(StoreError::Invalid(format!(
                    "实例 {} 没有本工序可确定的 BOM 分料依据，用 render_targets 核对",
                    target.occurrence,
                )));
            };
            if !sources.contains(&line.source) {
                sources.push(line.source.clone());
            }
        }
        Ok(sources)
    }

    pub fn check_paths<'b>(&self, paths: impl IntoIterator<Item = &'b str>) -> Result<()> {
        for path in paths {
            if !self.claims.contains_key(path) && !self.unmatched.contains(path) {
                return Err(StoreError::Invalid(format!(
                    "当前 STEP 没有实例路径 {path}"
                )));
            }
        }
        Ok(())
    }

    pub fn route_source(&self) -> Source {
        self.record.findings.iter().filter(|f| {
            matches!(&f.target, FieldRef::Operation { operation_id } if operation_id == &self.page.operation_id)
        }).flat_map(|f| &f.sources).find(|s| s.kind == SourceKind::Routing).cloned()
            .unwrap_or_else(|| Source { kind: SourceKind::Routing, reference: format!("工序 {}", self.page.operation_id), note: None })
    }
}

fn target(candidate: &MatchCandidate, line: &BomLine) -> FocusTarget {
    FocusTarget {
        occurrence: candidate.occurrence_id.clone(),
        label: Some(line.name.chars().take(48).collect()),
    }
}
