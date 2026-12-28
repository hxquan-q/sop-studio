//! 按证据给出 BOM 行与装配实例的候选，不把名称相似或候选数量当成人工裁定。

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use sop_model::{FieldRef, Finding, MaterialAttr, Quantity, Severity};
use ts_rs::TS;

use crate::{
    Alias, BomLine, Occurrence,
    bom::{leading_drawing, part_no},
};

mod review;
mod similar;
#[cfg(test)]
mod tests;

pub use review::{
    Judgement, apply_reviews, confirmed_elsewhere, judge_bom, only_unsettled_shown,
    refresh_matches, same_part, unassigned_components, unsettled_claim,
};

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
        /// 图号主体一致，但版次或尾缀缺失、不同，或图号只写在规格文字开头。
        needs_confirmation: bool,
    },
    ControlledAlias {
        alias: Alias,
    },
    Name {
        name: String,
    },
    /// 名称的拼音或字母、尺寸写法对得上的查找线索，不算命中。
    Similar {
        name: bool,
        size: bool,
    },
    /// 工程师确认的实例，裁定单独存库，不写进归档。
    Confirmed {
        by: String,
        at: String,
    },
}

impl MatchBasis {
    /// 完整图号、受控别名或工程师确认，能当身份依据。
    pub fn is_sure(&self) -> bool {
        matches!(
            self,
            Self::Drawing {
                needs_confirmation: false,
                ..
            } | Self::ControlledAlias { .. }
                | Self::Confirmed { .. }
        )
    }

    fn rank(&self) -> u32 {
        match self {
            Self::Drawing {
                needs_confirmation: false,
                ..
            }
            | Self::Confirmed { .. } => 1,
            Self::ControlledAlias { .. } => 2,
            Self::Drawing {
                needs_confirmation: true,
                ..
            } => 3,
            Self::Name { .. } => 4,
            Self::Similar {
                name: true,
                size: true,
            } => 5,
            Self::Similar { .. } => 6,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MatchCandidate {
    pub occurrence_id: String,
    pub path: Vec<String>,
    /// 实例所属组件定义的名称，图号和版次常写在这里；早于此字段的归档为空串。
    #[serde(default)]
    pub component: String,
    pub body_count: usize,
    /// 实例及全部后代的几何体总数；旧归档缺此字段时为 0。
    #[serde(default)]
    pub subtree_body_count: usize,
    pub basis: MatchBasis,
    /// 同级证据并列；顺序由实例 ID 稳定排序，不推断工序归属。
    pub rank: u32,
}

impl MatchCandidate {
    fn new(occurrence: &Occurrence, basis: MatchBasis) -> Self {
        Self {
            occurrence_id: occurrence.occurrence_id.clone(),
            path: occurrence.path.clone(),
            component: occurrence.component_name.clone(),
            body_count: occurrence.bodies.len(),
            subtree_body_count: occurrence.effective_body_count(),
            rank: basis.rank(),
            basis,
        }
    }

    /// 兼容旧归档的有效实体数：子装配节点看后代实体数，旧数据回退到直属实体数。
    pub fn effective_body_count(&self) -> usize {
        self.subtree_body_count.max(self.body_count)
    }

    /// 自身没有直属实体但后代有实体的子装配容器节点。
    pub fn is_assembly(&self) -> bool {
        self.body_count == 0 && self.subtree_body_count > 0
    }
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
    /// 没有图号、别名或同名依据的实例；只作查找线索的候选仍列在这里。
    pub unmatched_occurrences: Vec<Occurrence>,
    /// 裁定后不再是候选、但上级仍归某行的实例，不算未匹配。只在内存里，归档没有。
    #[serde(skip)]
    pub absorbed: Vec<Occurrence>,
}

impl MatchReport {
    /// 有直属实体的全部实例。裁定只改归属，不改变这份集合。
    fn solids(&self) -> impl Iterator<Item = &str> {
        let candidates = self
            .lines
            .iter()
            .flat_map(|line| &line.candidates)
            .map(|c| (c.occurrence_id.as_str(), c.body_count));
        let others = self
            .unmatched_occurrences
            .iter()
            .chain(&self.absorbed)
            .map(|o| (o.occurrence_id.as_str(), o.bodies.len()));
        candidates
            .chain(others)
            .filter(|(_, bodies)| *bodies > 0)
            .map(|(id, _)| id)
    }
}

fn key(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '.' | '_'))
        .flat_map(char::to_uppercase)
        .collect()
}

/// 只差大小写、全半角、空白、分隔符或看不见的字符的料号是同一个。
pub fn same_part_no(a: &str, b: &str) -> bool {
    let unseen = |c: &char| {
        matches!(
            c,
            '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
        )
    };
    let key = |raw: &str| {
        let shown = raw.chars().filter(|c| !unseen(c));
        key(&shown.map(narrow).collect::<String>())
    };
    key(a) == key(b)
}

/// 全角字符和各种横线换成对应的半角字符。
fn narrow(c: char) -> char {
    match c {
        '\u{2010}'..='\u{2015}' | '−' | '─' | '━' | '﹘' | '﹣' => '-',
        '！'..='～' => char::from((c as u32 - 0xfee0) as u8),
        _ => c,
    }
}

// 名称允许排版差异，但不能像图号那样去掉小数点，或把相邻的两段数字拼起来。
fn name_key(raw: &str) -> String {
    let mut result = String::new();
    let mut separated = false;
    let mut chars = raw
        .chars()
        .map(narrow)
        .flat_map(char::to_uppercase)
        .peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace()
            || "-_:,;/\\()[]{}、。【】·".contains(c)
            || (c == '.' && !chars.peek().is_some_and(char::is_ascii_digit))
        {
            separated = true;
            continue;
        }
        if separated && c.is_ascii_digit() && result.ends_with(|prev: char| prev.is_ascii_digit()) {
            result.push(' ');
        }
        separated = false;
        result.push(match c {
            '×' | '*' => 'X',
            _ => c,
        });
    }
    result
}

fn instance_name_key(label: &str) -> String {
    name_key(without_instance_number(label))
}

fn without_instance_number(label: &str) -> &str {
    let label = label.trim_end();
    label
        .rsplit_once([':', '：'])
        .filter(|(_, n)| !n.is_empty() && n.chars().all(|c| narrow(c).is_ascii_digit()))
        .map_or(label, |(stem, _)| stem)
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

/// 导出版本不是图号；保留图号本身的 -A、-B 等区分。
fn without_export_version(label: &str) -> &str {
    let export_label = label.strip_suffix('-').unwrap_or(label);
    export_label
        .match_indices('_')
        .find(|(i, _)| {
            export_label[i + 1..]
                .split('_')
                .next()
                .is_some_and(is_export_version)
        })
        .map_or(label, |(offset, _)| &label[..offset])
}

fn drawing_variant(label: &str) -> Option<&str> {
    let label = label.trim_end_matches(['-', '_', '.']);
    let (stem, variant) = label.rsplit_once(['-', '_'])?;
    (variant.len() == 1
        && variant.bytes().all(|b| b.is_ascii_alphabetic())
        && stem.bytes().filter(u8::is_ascii_digit).count() >= 4)
        .then_some(stem)
}

/// 图号主体和版次；已去掉导出版本，看不出版次时为 `None`。
fn revision_of(label: &str) -> Option<(&str, &str)> {
    if let Some(stem) = drawing_variant(label) {
        let revision = label[stem.len() + 1..].trim_end_matches(['-', '_', '.']);
        return Some((stem, revision));
    }
    let (stem, suffix) = label.split_once('_')?;
    let suffix = suffix.trim_end_matches(['-', '_']);
    (suffix.bytes().all(|b| b.is_ascii_alphabetic())
        && stem.bytes().filter(u8::is_ascii_digit).count() >= 4)
        .then_some((stem, suffix))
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
            .chain(occurrence.bodies.iter().map(String::as_str));
        let mut names = HashSet::new();
        let mut drawings = HashSet::new();
        let mut stems = HashSet::new();
        for label in labels {
            // 括号里可能是规格，不能先按图号的导出规则截断。
            names.insert(instance_name_key(label));
            let label = placement_name(label);
            drawings.insert(key(label));
            let no_export_version = without_export_version(label);
            drawings.insert(key(no_export_version));
            if let Some((stem, _)) = revision_of(no_export_version) {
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

    // 同一实例的组件、末级放置和直属几何体可能同时给出裸名和带尺寸的名称。
    fn conflicts_with_spec(&self, name: &str, (spec, prefix): (&str, &str)) -> bool {
        self.names.iter().any(|label| {
            if let Some(suffix) = label.strip_prefix(name) {
                return suffix.bytes().any(|b| b.is_ascii_digit());
            }
            // 单独标出的同类规格只能否决裸名，不跨标签拼出新的匹配依据。
            label != spec
                && (!prefix.is_empty()
                    || (spec.contains('X') && label.contains('X'))
                    || (spec.parse::<f64>().is_ok() && label.parse::<f64>().is_ok()))
                && label
                    .strip_prefix(prefix)
                    .is_some_and(|tail| tail.starts_with(|c: char| c.is_ascii_digit()))
        })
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

/// 给没有完整图号和受控别名实据的行补查找线索。线索不进 `hits`，实例仍算未匹配。
fn add_clues(
    bom: &[BomLine],
    parts: &[Prepared],
    by_key: &HashMap<&str, Vec<usize>>,
    hits: &BTreeMap<&str, (u32, Vec<usize>)>,
    found: &mut [Vec<MatchCandidate>],
) {
    let rank = |i: usize| {
        hits.get(parts[i].occurrence.occurrence_id.as_str())
            .map(|(rank, _)| *rank)
    };
    let mut claimed: Vec<bool> = (0..parts.len()).map(|i| rank(i).is_some()).collect();
    for (line, candidates) in bom.iter().zip(&mut *found) {
        if candidates.iter().any(|c| c.rank < 3) {
            continue;
        }
        let Some(number) = line
            .drawing_no
            .as_deref()
            .or_else(|| leading_drawing(line.specification.as_deref()?))
        else {
            continue;
        };
        let mut indices: Vec<_> = [Some(key(number)), drawing_variant(number).map(key)]
            .iter()
            .flatten()
            .filter_map(|k| Some((k, by_key.get(k.as_str())?)))
            .flat_map(|(k, indices)| indices.iter().map(move |&i| (k, i)))
            .filter(|&(k, i)| parts[i].drawings.contains(k) || parts[i].stems.contains(k))
            .map(|(_, i)| i)
            .collect();
        indices.sort_unstable();
        indices.dedup();
        for i in indices {
            let occurrence = parts[i].occurrence;
            if rank(i).is_some_and(|rank| rank < 3)
                || candidates
                    .iter()
                    .any(|c| c.occurrence_id == occurrence.occurrence_id)
            {
                continue;
            }
            claimed[i] = true;
            candidates.push(MatchCandidate::new(
                occurrence,
                MatchBasis::Drawing {
                    drawing_no: number.to_owned(),
                    needs_confirmation: true,
                },
            ));
        }
    }

    let open_lines: Vec<_> = (0..bom.len()).filter(|&i| found[i].is_empty()).collect();
    let free: Vec<_> = parts
        .iter()
        .zip(claimed)
        .filter(|(_, claimed)| !claimed)
        .map(|(part, _)| part.occurrence)
        .collect();
    for (index, candidate) in similar::clues(bom, &open_lines, &free) {
        found[index].push(candidate);
    }
}

/// 从 BOM 到实例的关联是多对多。重复命中的零件不被自动分配，亦不会填入工序用量。
pub fn match_bom(
    bom: &[BomLine],
    occurrences: &[Occurrence],
    aliases: &[Alias],
) -> (MatchReport, Vec<Finding>) {
    let parts: Vec<_> = occurrences.iter().map(Prepared::new).collect();
    // 共用倒排表只缩小查找范围；每种证据仍只比对自己的键。
    let mut by_key = HashMap::<&str, Vec<usize>>::new();
    for (i, part) in parts.iter().enumerate() {
        for k in part.drawings.iter().chain(&part.stems).chain(&part.names) {
            if !k.is_empty() {
                by_key.entry(k).or_default().push(i);
            }
        }
    }
    let mut found = Vec::new();
    let mut hits: BTreeMap<&str, (u32, Vec<usize>)> = BTreeMap::new();

    for (index, line) in bom.iter().enumerate() {
        let drawing = line
            .drawing_no
            .as_deref()
            .map(|number| (number, key(number), drawing_variant(number).map(key)));
        let name = if line.name.chars().any(char::is_alphanumeric) {
            name_key(&line.name)
        } else {
            String::new()
        };
        let description = line
            .specification
            .as_ref()
            .filter(|_| !name.is_empty())
            .map(|spec| format!("{}\\{spec}", line.name))
            .map(|text| (name_key(&text), text))
            .filter(|(full, _)| full != &name);
        let dimension = description.as_ref().and_then(|(full, _)| {
            let spec = full.strip_prefix(&name)?.trim_start();
            let (prefix, _) = spec.split_once(|c: char| c.is_ascii_digit())?;
            Some((spec, prefix))
        });
        let aliases: Vec<_> = aliases
            .iter()
            .filter(|alias| part_no(&alias.to) == line.part_no)
            .map(|alias| (alias, key(&alias.from)))
            .filter(|(_, alias_key)| !alias_key.is_empty())
            .collect();
        let mut keys = vec![&name];
        if let Some((full, _)) = &description {
            keys.push(full);
        }
        if let Some((_, number, stem)) = &drawing {
            keys.push(number);
            keys.extend(stem);
        }
        keys.extend(aliases.iter().map(|(_, alias)| alias));
        let indices: HashSet<_> = keys
            .into_iter()
            .filter_map(|k| by_key.get(k.as_str()))
            .flatten()
            .collect();
        let mut candidates = Vec::new();
        for &i in indices {
            let part = &parts[i];
            let basis = if let Some((drawing_no, _, _)) =
                drawing.as_ref().filter(|(_, drawing_key, _)| {
                    !drawing_key.is_empty() && part.drawings.contains(drawing_key)
                }) {
                MatchBasis::Drawing {
                    drawing_no: (*drawing_no).to_owned(),
                    needs_confirmation: false,
                }
            } else if let Some((alias, _)) = aliases
                .iter()
                .find(|(_, alias_key)| part.drawings.contains(alias_key))
            {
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
            } else if let Some((full, text)) = &description
                && part.names.contains(full)
            {
                MatchBasis::Name { name: text.clone() }
            } else if !name.is_empty()
                && part.names.contains(&name)
                && !dimension.is_some_and(|size| part.conflicts_with_spec(&name, size))
            {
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
            candidates.push(MatchCandidate::new(occurrence, basis));
        }
        found.push(candidates);
    }
    add_clues(bom, &parts, &by_key, &hits, &mut found);

    let mut lines = Vec::new();
    let mut findings = Vec::new();
    for (line, mut candidates) in bom.iter().zip(found) {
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
                    "{} 有图号主体相同，但版次缺失或不同，或图号只写在规格里的实例，请先确认图号",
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
            absorbed: Vec::new(),
        },
        findings,
    )
}
