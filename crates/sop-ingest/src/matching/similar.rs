//! 图号、别名和同名都对不上的行，按名称拼音、尺寸、标准号和件数找组件定义。

use std::collections::{BTreeMap, HashSet};

use pinyin::ToPinyinMulti;
use sop_model::Quantity;

use super::{MatchBasis, MatchCandidate, narrow, without_export_version};
use crate::{BomLine, Occurrence};

struct Number {
    text: String,
    /// 与前一个数字之间是 `_` 或 `-`，既可能是小数点，也可能是分隔符。
    joinable: bool,
}

struct Size {
    metric: bool,
    /// 紧跟汉字，可能是材质牌号（如「不锈钢304」）。
    attached: bool,
    /// 单个数字带直径符号，或前后没有别的编号字符，才当公称尺寸。
    nominal: bool,
    numbers: Vec<Number>,
}

impl Size {
    fn reads_as(&self, metric: bool, values: &[f64]) -> bool {
        self.metric == metric && reads_as(&self.numbers, values)
    }

    fn is_single(&self) -> bool {
        match self.numbers.as_slice() {
            [_] => true,
            [whole, fraction] => joined(whole, fraction).is_some(),
            _ => false,
        }
    }
}

fn joined(whole: &Number, fraction: &Number) -> Option<f64> {
    (fraction.joinable && !whole.text.contains('.') && !fraction.text.contains('.'))
        .then(|| format!("{}.{}", whole.text, fraction.text).parse().ok())
        .flatten()
}

fn reads_as(numbers: &[Number], values: &[f64]) -> bool {
    match (numbers, values) {
        ([], []) => true,
        ([first, rest @ ..], [value, others @ ..]) => {
            (first.text.parse() == Ok(*value) && reads_as(rest, others))
                || rest.split_first().is_some_and(|(second, rest)| {
                    joined(first, second) == Some(*value) && reads_as(rest, others)
                })
        }
        _ => false,
    }
}

fn normalized(raw: &str) -> String {
    raw.chars()
        .map(narrow)
        .flat_map(char::to_uppercase)
        .map(|c| if matches!(c, '×' | '*') { 'X' } else { c })
        .collect()
}

/// `label` 为真时按组件名称读：数字间的 `_` 和 `-` 也接续同一个尺寸。
fn sizes(text: &str, label: bool) -> Vec<Size> {
    let chars: Vec<char> = text.chars().collect();
    let digit = |i: usize| chars.get(i).is_some_and(char::is_ascii_digit);
    let skip = |mut i: usize, skipped: fn(&char) -> bool| {
        while chars.get(i).is_some_and(skipped) {
            i += 1;
        }
        i
    };
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !digit(i) {
            i += 1;
            continue;
        }
        let prefix = i.checked_sub(1).map(|i| chars[i]);
        let mut numbers = Vec::new();
        let mut joinable = false;
        loop {
            let start = i;
            i = skip(i, char::is_ascii_digit);
            if chars.get(i) == Some(&'.') && digit(i + 1) {
                i = skip(i + 1, char::is_ascii_digit);
            }
            numbers.push(Number {
                text: chars[start..i].iter().collect(),
                joinable,
            });
            let separator = skip(i, |c| c.is_whitespace());
            joinable = label && matches!(chars.get(i), Some('_' | '-'));
            let next = if joinable {
                i + 1
            } else if chars.get(separator) == Some(&'X') {
                skip(separator + 1, |c| c.is_whitespace())
            } else {
                break;
            };
            if !digit(next) {
                break;
            }
            i = next;
        }
        found.push(Size {
            metric: prefix == Some('M'),
            attached: prefix.is_some_and(is_han),
            nominal: matches!(prefix, Some('Ø' | 'Φ' | '⌀'))
                || (prefix.is_none_or(|c| c.is_whitespace() || is_han(c))
                    && chars.get(i).is_none_or(|c| c.is_whitespace())),
            numbers,
        });
    }
    found
}

fn without_notes(text: &str) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('(')
        && let Some((_, after)) = after.split_once(')')
    {
        result.push_str(before);
        result.push(' ');
        rest = after;
    }
    result + rest
}

fn standards(text: &str) -> HashSet<String> {
    let mut found = HashSet::new();
    for body in ["DIN", "GB", "ISO"] {
        for (at, _) in text.match_indices(body) {
            let number: String = text[at + body.len()..]
                .trim_start_matches(|c: char| {
                    c.is_whitespace() || matches!(c, '/' | 'T' | '-' | '_')
                })
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            if !number.is_empty() && !text[..at].ends_with(|c: char| c.is_ascii_alphabetic()) {
                found.insert(format!("{body}{number}"));
            }
        }
    }
    found
}

pub(super) fn is_han(c: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&c)
}

fn words(text: &str, letter: fn(char) -> bool) -> impl Iterator<Item = &str> {
    text.split(move |c| !letter(c))
        .filter(|word| word.chars().nth(1).is_some())
}

fn readings(c: char) -> Vec<String> {
    let mut found: Vec<_> = c
        .to_pinyin_multi()
        .into_iter()
        .flatten()
        .flat_map(|reading| {
            let plain = reading.plain();
            [plain.replace('ü', "v"), plain.replace('ü', "u")]
        })
        .map(|plain| plain.to_uppercase())
        .filter(|plain| plain.is_ascii())
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

/// 名称中任意连续几个字的读音恰好写满整个词。
fn spells(name: &[Vec<String>], word: &str, initials: bool) -> bool {
    let least = if initials { 3 } else { 2 };
    (0..name.len()).any(|start| {
        let mut ends = vec![0];
        for (count, readings) in (1..).zip(&name[start..]) {
            let mut next: Vec<_> = ends
                .iter()
                .flat_map(|&end| {
                    readings.iter().filter_map(move |reading| {
                        let written = if initials { &reading[..1] } else { reading };
                        word[end..]
                            .starts_with(written)
                            .then_some(end + written.len())
                    })
                })
                .collect();
            next.sort_unstable();
            next.dedup();
            if count >= least && next.contains(&word.len()) {
                return true;
            }
            if next.is_empty() {
                return false;
            }
            ends = next;
        }
        false
    })
}

struct Wanted {
    text: String,
    names: Vec<Vec<Vec<String>>>,
    letters: Vec<String>,
    standards: HashSet<String>,
    sizes: Vec<(bool, Vec<f64>)>,
    /// 写明了尺寸，尺寸不符就不算线索。紧跟汉字的单个数字只能加分，不能否决名称。
    sized: bool,
    quantity: Option<u32>,
}

impl Wanted {
    fn new(line: &BomLine) -> Self {
        let text = normalized(&format!(
            "{} {}",
            line.name,
            line.specification.as_deref().unwrap_or_default()
        ));
        let nut = text.contains("螺母");
        let mut wanted = Vec::new();
        let mut sized = false;
        for size in sizes(&without_notes(&text), false) {
            let values: Vec<f64> = size
                .numbers
                .iter()
                .filter_map(|number| number.text.parse().ok())
                .collect();
            let nominal = match values.as_slice() {
                [value] => (size.metric || size.nominal).then_some(*value),
                [a, b] => (a == b || (nut && size.metric)).then_some(*a),
                _ => None,
            };
            sized |= values.len() > 1 || (nominal.is_some() && !size.attached);
            wanted.extend(nominal.map(|value| (size.metric, vec![value])));
            if values.len() > 1 {
                wanted.push((size.metric, values));
            }
        }
        Self {
            names: words(&text, is_han)
                .map(|word| word.chars().map(readings).collect())
                .collect(),
            // 紧跟数字的字母是图号前缀，不是名称。
            letters: words(&text, |c| c.is_ascii_alphanumeric())
                .filter(|word| word.len() > 2 && word.bytes().all(|b| b.is_ascii_uppercase()))
                .map(String::from)
                .collect(),
            standards: standards(&text),
            sizes: wanted,
            sized,
            quantity: match line.qty_product {
                Some(Quantity::Count { value }) => Some(value),
                _ => None,
            },
            text,
        }
    }

    /// 依据和分数；分数只用来在几个组件定义、几行 BOM 之间比先后。
    fn compare(&self, part: &Definition) -> Option<(f64, MatchBasis)> {
        let fits = |single: bool| {
            self.sizes
                .iter()
                .filter(|(_, values)| (values.len() == 1) == single)
                .any(|(metric, values)| part.sizes.iter().any(|s| s.reads_as(*metric, values)))
        };
        let full = fits(false);
        let nominal = !full && part.sizes.iter().all(Size::is_single) && fits(true);
        if self.sized && !full && !nominal {
            return None;
        }

        let same_text = part.han.iter().any(|word| self.text.contains(word));
        if !part.han.is_empty() && !same_text {
            return None;
        }
        let spelled = |initials: bool| {
            part.letters
                .iter()
                .any(|word| self.names.iter().any(|name| spells(name, word, initials)))
        };
        let named = same_text || spelled(false);
        let gap = self.quantity.map(|wanted| {
            f64::from(wanted.abs_diff(part.count)) / f64::from(wanted.max(part.count))
        });
        let equal = gap == Some(0.0);
        let initials = !named && spelled(true);
        let prefixed = !self.sized
            && part.letters.iter().any(|a| {
                a.len() > 2
                    && self
                        .letters
                        .iter()
                        .any(|b| a.starts_with(b.as_str()) || b.starts_with(a.as_str()))
            });
        let accepted = if nominal {
            named || initials || gap.is_some_and(|gap| gap <= 0.02)
        } else {
            full || named || (equal && (initials || prefixed))
        };
        if !accepted {
            return None;
        }

        let mut score = match (full, nominal) {
            (true, _) => 6.0,
            (_, true) => 4.0,
            _ => 0.0,
        };
        if !self.standards.is_disjoint(&part.standards) {
            score += 3.0;
        }
        if named || initials {
            score += 3.0;
        } else if prefixed {
            score += 2.0;
        }
        score += match gap {
            Some(_) if equal => 3.0,
            Some(gap) => -4.0 * gap,
            None => 0.0,
        };
        let basis = MatchBasis::Similar {
            name: named || initials || prefixed,
            size: full || nominal,
        };
        Some((score, basis))
    }
}

struct Definition<'a> {
    occurrences: Vec<&'a Occurrence>,
    /// 不重复计入同名组件内部的同名实例。
    count: u32,
    letters: Vec<String>,
    han: Vec<String>,
    standards: HashSet<String>,
    sizes: Vec<Size>,
}

impl<'a> Definition<'a> {
    fn new(component: &str, occurrences: Vec<&'a Occurrence>) -> Self {
        let ids: HashSet<_> = occurrences
            .iter()
            .map(|o| o.occurrence_id.as_str())
            .collect();
        let count = ids
            .iter()
            .filter(|id| {
                !id.match_indices('/')
                    .any(|(end, _)| ids.contains(&id[..end]))
            })
            .map(|_| 1)
            .sum();
        let label = normalized(without_export_version(component));
        Self {
            count,
            letters: words(&label, |c| c.is_ascii_uppercase())
                .map(String::from)
                .collect(),
            han: words(&label, is_han).map(String::from).collect(),
            standards: standards(&label),
            sizes: sizes(&label, true),
            occurrences,
        }
    }
}

/// 全局按分数先高后低认领：一个组件定义只作一行的线索，同分并列的都保留。
pub(super) fn clues(
    bom: &[BomLine],
    lines: &[usize],
    occurrences: &[&Occurrence],
) -> Vec<(usize, MatchCandidate)> {
    let mut by_component = BTreeMap::<&str, Vec<&Occurrence>>::new();
    for &occurrence in occurrences {
        by_component
            .entry(&occurrence.component_name)
            .or_default()
            .push(occurrence);
    }
    let parts: Vec<_> = by_component
        .into_iter()
        .map(|(component, occurrences)| Definition::new(component, occurrences))
        .collect();
    let mut pairs = Vec::new();
    for &line in lines {
        let wanted = Wanted::new(&bom[line]);
        for (part, definition) in parts.iter().enumerate() {
            if let Some((score, basis)) = wanted.compare(definition) {
                pairs.push((score, line, part, basis));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut taken_lines = HashSet::new();
    let mut taken_parts = HashSet::new();
    let mut found = Vec::new();
    for tied in pairs.chunk_by(|a, b| a.0 == b.0) {
        let open: Vec<_> = tied
            .iter()
            .filter(|(_, line, part, _)| !taken_lines.contains(line) && !taken_parts.contains(part))
            .collect();
        for (_, line, part, basis) in open {
            taken_lines.insert(*line);
            taken_parts.insert(*part);
            found.extend(
                parts[*part]
                    .occurrences
                    .iter()
                    .map(|occurrence| (*line, MatchCandidate::new(occurrence, basis.clone()))),
            );
        }
    }
    found
}
