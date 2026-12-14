//! 按证据给出 BOM 行与装配实例的候选，不把名称相似或候选数量当成人工裁定。

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use sop_model::{FieldRef, Finding, MaterialAttr, Quantity, Severity};
use ts_rs::TS;

use crate::{Alias, BomLine, Occurrence, bom::part_no};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum MatchBasis {
    Drawing {
        drawing_no: String,
        /// 图号的主体一致，但一边缺少另一边的版次或尾缀。
        needs_confirmation: bool,
    },
    ControlledAlias {
        alias: Alias,
    },
    Name {
        name: String,
    },
}

impl MatchBasis {
    fn rank(&self) -> u32 {
        match self {
            Self::Drawing {
                needs_confirmation: false,
                ..
            } => 1,
            Self::ControlledAlias { .. } => 2,
            Self::Drawing {
                needs_confirmation: true,
                ..
            } => 3,
            Self::Name { .. } => 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MatchCandidate {
    pub occurrence_id: String,
    pub path: Vec<String>,
    pub body_count: usize,
    pub basis: MatchBasis,
    /// 同级证据并列；顺序由实例 ID 稳定排序，不推断工序归属。
    pub rank: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BomMatch {
    pub row: u32,
    pub candidates: Vec<MatchCandidate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MatchReport {
    pub lines: Vec<BomMatch>,
    pub unmatched_occurrences: Vec<Occurrence>,
}

fn key(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '.' | '_'))
        .flat_map(char::to_uppercase)
        .collect()
}

fn placement_name(name: &str) -> &str {
    let name = name.split_once(" (").map_or(name, |(stem, _)| stem);
    name.rsplit_once(':')
        .filter(|(_, suffix)| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
        .map_or(name, |(stem, _)| stem)
}

fn is_export_version(segment: &str) -> bool {
    segment
        .strip_prefix(['v', 'V'])
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

fn drawing_variant(label: &str) -> Option<&str> {
    let label = label.trim_end_matches(['-', '_', '.']);
    let (stem, variant) = label.rsplit_once(['-', '_'])?;
    (variant.len() == 1
        && variant.bytes().all(|b| b.is_ascii_alphabetic())
        && stem.bytes().filter(u8::is_ascii_digit).count() >= 4)
        .then_some(stem)
}

struct Prepared<'a> {
    occurrence: &'a Occurrence,
    names: HashSet<String>,
    drawings: HashSet<String>,
    stems: HashSet<String>,
}

impl<'a> Prepared<'a> {
    fn new(occurrence: &'a Occurrence) -> Self {
        let labels = std::iter::once(occurrence.component_name.as_str())
            .chain(occurrence.path.last().map(String::as_str))
            .chain(occurrence.bodies.iter().map(String::as_str))
            .map(placement_name);
        let mut names = HashSet::new();
        let mut drawings = HashSet::new();
        let mut stems = HashSet::new();
        for label in labels {
            let full = key(label);
            names.insert(full.clone());
            drawings.insert(full);
            // 导出版本不是图号；保留图号本身的 -A、-B 等区分。
            let export_label = label.strip_suffix('-').unwrap_or(label);
            let no_export_version = export_label
                .match_indices('_')
                .find(|(i, _)| {
                    export_label[i + 1..]
                        .split('_')
                        .next()
                        .is_some_and(is_export_version)
                })
                .map_or(label, |(offset, _)| &label[..offset]);
            drawings.insert(key(no_export_version));
            if let Some(stem) = drawing_variant(no_export_version) {
                stems.insert(key(stem));
            } else if let Some((stem, suffix)) = no_export_version.split_once('_')
                && suffix
                    .trim_end_matches(['-', '_'])
                    .bytes()
                    .all(|b| b.is_ascii_alphabetic())
                && stem.bytes().filter(u8::is_ascii_digit).count() >= 4
            {
                stems.insert(key(stem));
            }
        }
        Self {
            occurrence,
            names,
            drawings,
            stems,
        }
    }
}

fn finding(line: &BomLine, code: &str, attr: MaterialAttr, message: String) -> Finding {
    Finding {
        id: format!("bom:{}:{code}", line.row),
        severity: Severity::Review,
        page_id: None,
        target: FieldRef::Material {
            part_no: line.part_no.clone(),
            attr,
        },
        message,
        expected: None,
        actual: None,
        sources: vec![line.source.clone()],
    }
}

/// 从 BOM 到实例的关联是多对多。重复命中的零件不被自动分配，亦不会填入工序用量。
pub fn match_bom(
    bom: &[BomLine],
    occurrences: &[Occurrence],
    aliases: &[Alias],
) -> (MatchReport, Vec<Finding>) {
    let parts: Vec<_> = occurrences.iter().map(Prepared::new).collect();
    let mut lines = Vec::new();
    let mut findings = Vec::new();
    let mut hits: BTreeMap<&str, (u32, Vec<usize>)> = BTreeMap::new();

    for (index, line) in bom.iter().enumerate() {
        let drawing = line
            .drawing_no
            .as_deref()
            .map(|number| (number, key(number), drawing_variant(number).map(key)));
        let name = key(&line.name);
        let aliases: Vec<_> = aliases
            .iter()
            .filter(|alias| part_no(&alias.to) == line.part_no)
            .map(|alias| (alias, key(&alias.from)))
            .filter(|(_, alias_key)| !alias_key.is_empty())
            .collect();
        let mut candidates = Vec::new();
        for part in &parts {
            let basis = if let Some((drawing_no, _, _)) =
                drawing.as_ref().filter(|(_, drawing_key, _)| {
                    !drawing_key.is_empty() && part.drawings.contains(drawing_key)
                }) {
                MatchBasis::Drawing {
                    drawing_no: (*drawing_no).to_owned(),
                    needs_confirmation: false,
                }
            } else if let Some((alias, _)) = aliases.iter().find(|(_, alias_key)| {
                part.names.contains(alias_key) || part.drawings.contains(alias_key)
            }) {
                MatchBasis::ControlledAlias {
                    alias: (*alias).clone(),
                }
            } else if let Some((drawing_no, drawing_key, stem)) = &drawing
                && (part.stems.contains(drawing_key)
                    || stem
                        .as_ref()
                        .is_some_and(|stem| part.drawings.contains(stem)))
            {
                MatchBasis::Drawing {
                    drawing_no: (*drawing_no).to_owned(),
                    needs_confirmation: true,
                }
            } else if !name.is_empty() && part.names.contains(&name) {
                MatchBasis::Name {
                    name: line.name.clone(),
                }
            } else {
                continue;
            };
            let rank = basis.rank();
            let occurrence = part.occurrence;
            let best = hits
                .entry(&occurrence.occurrence_id)
                .or_insert_with(|| (rank, Vec::new()));
            if rank < best.0 {
                *best = (rank, Vec::new());
            }
            if rank == best.0 {
                best.1.push(index);
            }
            candidates.push(MatchCandidate {
                occurrence_id: occurrence.occurrence_id.clone(),
                path: occurrence.path.clone(),
                body_count: occurrence.bodies.len(),
                basis,
                rank,
            });
        }
        candidates.sort_by(|a, b| (a.rank, &a.occurrence_id).cmp(&(b.rank, &b.occurrence_id)));

        let evidenced = candidates
            .iter()
            .filter(|candidate| candidate.rank < 3)
            .count();
        if let Some(Quantity::Count { value }) = line.qty_product
            && usize::try_from(value).ok() != Some(evidenced)
        {
            let mut item = finding(
                line,
                "count",
                MaterialAttr::QtyProduct,
                format!(
                    "{} 的 BOM 整机用量为 {value} 件，按图号或受控别名找到 {evidenced} 个实例候选，请核对",
                    line.part_no
                ),
            );
            item.expected = Some(value.to_string());
            item.actual = Some(evidenced.to_string());
            findings.push(item);
        }
        if candidates.iter().any(|candidate| {
            matches!(
                candidate.basis,
                MatchBasis::Drawing {
                    needs_confirmation: true,
                    ..
                }
            )
        }) {
            findings.push(finding(
                line,
                "drawing-variant",
                MaterialAttr::PartNo,
                format!(
                    "{} 有主体图号相同但版次或尾缀缺失的实例，请先确认图号",
                    line.part_no
                ),
            ));
        }
        if candidates
            .iter()
            .any(|candidate| matches!(candidate.basis, MatchBasis::Name { .. }))
        {
            findings.push(finding(
                line,
                "name-only",
                MaterialAttr::PartNo,
                format!("{} 有仅名称相同的实例，须确认后才能计入用量", line.part_no),
            ));
        }
        lines.push(BomMatch {
            row: line.row,
            candidates,
        });
    }
    let mut ambiguous = vec![0; bom.len()];
    for (_, rows) in hits.values().filter(|(_, rows)| rows.len() > 1) {
        for &i in rows {
            ambiguous[i] += 1;
        }
    }
    for (line, count) in bom.iter().zip(ambiguous) {
        if count > 0 {
            findings.push(finding(
                line,
                "ambiguous",
                MaterialAttr::PartNo,
                format!(
                    "{} 有 {count} 个实例同时匹配多条 BOM 行，请确认归属",
                    line.part_no
                ),
            ));
        }
    }
    let unmatched_occurrences = occurrences
        .iter()
        .filter(|occurrence| !hits.contains_key(occurrence.occurrence_id.as_str()))
        .cloned()
        .collect();
    (
        MatchReport {
            lines,
            unmatched_occurrences,
        },
        findings,
    )
}
