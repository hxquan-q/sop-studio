use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::{
    Callout, FieldRef, Layout, MaterialLine, Page, Panel, SheetField, Signoff, StepCapacity,
};

/// 从逻辑工序页投影的物理工作表，不写入项目或修订。
pub struct PhysicalSheet<'a> {
    pub page: Cow<'a, Page>,
    pub kind: PhysicalSheetKind,
    /// 保留逻辑工步编号的印刷文字；不能用 `page.steps` 重新编号。
    pub steps_text: String,
    /// 每个工步段正文两侧的受控编号和格式；用于区分编辑正文与删除或挪动段落。
    pub step_affixes: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhysicalSheetKind {
    Primary,
    Material(u32),
    Steps(u32),
    Figure(u32),
}

#[derive(Debug)]
pub enum PaginationError {
    NoMaterialSlots { page_id: String, seq: u32 },
    NoStepSpace { page_id: String, step: usize },
}

/// `Panel_<pageId>_<slot>p<figurePage>[_<index>of<count>]`；旧 ID 和不认识的 ID 归首张。
pub fn panel_figure_page(page_id: &str, panel_id: &str) -> u32 {
    fn number(value: &str) -> Option<u32> {
        if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        value.parse().ok()
    }
    fn parse(page_id: &str, panel_id: &str) -> Option<u32> {
        let rest = panel_id
            .strip_prefix("Panel_")?
            .strip_prefix(page_id)?
            .strip_prefix('_')?;
        let slot_page = if let Some((slot_page, cell)) = rest.split_once('_') {
            let (index, count) = cell.split_once("of")?;
            let (index, count) = (number(index)?, number(count)?);
            if !(2..=4).contains(&count) || index >= count {
                return None;
            }
            slot_page
        } else {
            rest
        };
        let (slot, page) = slot_page.split_once('p')?;
        number(slot)?;
        number(page).filter(|&n| n > 1)
    }
    parse(page_id, panel_id).unwrap_or(1)
}

#[derive(Default)]
struct StepsPart {
    steps: Vec<String>,
    text: String,
    affixes: Vec<(String, String)>,
}

#[derive(Default)]
struct FigurePart {
    panels: Vec<Panel>,
    callouts: Vec<Callout>,
}

enum Part {
    Material(Vec<MaterialLine>),
    Steps(StepsPart),
    Figure(FigurePart),
}

struct Projection<'a> {
    page: &'a Page,
    primary_materials: Option<Vec<MaterialLine>>,
    primary_steps: StepsPart,
    primary_figures: Option<FigurePart>,
    extra: Vec<(PhysicalSheetKind, Part)>,
}

/// 输入顺序决定装订顺序；已有名称和工序内页码决定名称让位和编号，不依赖输入顺序。
pub fn physical_sheets<'a>(
    input: impl IntoIterator<Item = (&'a Page, &'a Layout)>,
) -> Result<Vec<PhysicalSheet<'a>>, PaginationError> {
    let logical = input
        .into_iter()
        .map(|(page, layout)| project(page, layout))
        .collect::<Result<Vec<_>, _>>()?;
    let extra = |i: usize| logical[i].extra.len() as u32;
    let mut names: BTreeSet<_> = logical
        .iter()
        .map(|p| p.page.sheet_name.to_lowercase())
        .collect();
    let mut order: Vec<_> = (0..logical.len()).collect();
    order.sort_unstable_by_key(|&i| &logical[i].page.sheet_name);
    let mut continuation_names = vec![Vec::new(); logical.len()];
    for (rank, &i) in order.iter().enumerate() {
        let base = &logical[i].page.sheet_name;
        for (kind, _) in &logical[i].extra {
            continuation_names[i].push(continuation_name(base, *kind, rank + 1, &mut names));
        }
    }

    // 旧项目也可能按整本编号。只有原配方明确覆盖完整的 1..=N 才沿用它。
    order.sort_by_key(|&i| logical[i].page.document.page);
    let whole_book = order.iter().enumerate().all(|(n, &i)| {
        let document = &logical[i].page.document;
        document.pages as usize == logical.len() && document.page as usize == n + 1
    });
    let mut totals: BTreeMap<Option<&str>, u32> = BTreeMap::new();
    for (i, item) in logical.iter().enumerate() {
        *totals
            .entry((!whole_book).then_some(item.page.operation_id.as_str()))
            .or_default() += extra(i);
    }
    let mut offsets = vec![0; logical.len()];
    let mut preceding: BTreeMap<Option<&str>, u32> = BTreeMap::new();
    for i in order {
        let count = preceding
            .entry((!whole_book).then_some(logical[i].page.operation_id.as_str()))
            .or_default();
        offsets[i] = *count;
        *count += extra(i);
    }

    let mut out = Vec::new();
    for (i, item) in logical.into_iter().enumerate() {
        let page = item.page;
        let total = totals[&(!whole_book).then_some(page.operation_id.as_str())];
        let mut first = Cow::Borrowed(page);
        if total > 0 {
            let first = first.to_mut();
            first.document.page = first.document.page.saturating_add(offsets[i]);
            first.document.pages = first.document.pages.saturating_add(total);
        }
        if let Some(materials) = item.primary_materials {
            first.to_mut().materials = materials;
        }
        if item.primary_steps.steps != page.steps {
            first.to_mut().steps = item.primary_steps.steps;
        }
        if let Some(figure) = item.primary_figures {
            first.to_mut().panels = figure.panels;
            first.to_mut().callouts = figure.callouts;
        }
        let document = first.document.clone();
        out.push(PhysicalSheet {
            page: first,
            kind: PhysicalSheetKind::Primary,
            steps_text: item.primary_steps.text,
            step_affixes: item.primary_steps.affixes,
        });
        for (n, (name, (kind, part))) in continuation_names[i].drain(..).zip(item.extra).enumerate()
        {
            let mut document = document.clone();
            document.page = document.page.saturating_add(n as u32 + 1);
            let mut next = Page {
                id: page.id.clone(),
                operation_id: page.operation_id.clone(),
                sheet_name: name,
                layout_id: page.layout_id.clone(),
                header: page.header.clone(),
                materials: Vec::new(),
                standard: None,
                steps: Vec::new(),
                mutual_check: Vec::new(),
                self_check: Vec::new(),
                notes: Vec::new(),
                technical_requirements: Vec::new(),
                parameters: Vec::new(),
                tools: Vec::new(),
                panels: Vec::new(),
                callouts: Vec::new(),
                overview: None,
                continuation: None,
                overrides: page
                    .overrides
                    .iter()
                    .filter(|entry| matches!(&entry.field, FieldRef::Header { .. }))
                    .cloned()
                    .collect(),
                document,
                signoff: Signoff::default(),
                history: Vec::new(),
            };
            let mut steps_text = String::new();
            let mut step_affixes = Vec::new();
            match part {
                Part::Material(materials) => next.materials = materials,
                Part::Steps(steps) => {
                    next.steps = steps.steps;
                    steps_text = steps.text;
                    step_affixes = steps.affixes;
                }
                Part::Figure(figure) => {
                    next.panels = figure.panels;
                    next.callouts = figure.callouts;
                }
            }
            out.push(PhysicalSheet {
                page: Cow::Owned(next),
                kind,
                steps_text,
                step_affixes,
            });
        }
    }
    Ok(out)
}

fn project<'a>(page: &'a Page, layout: &Layout) -> Result<Projection<'a>, PaginationError> {
    let capacity = layout.map.materials.capacity();
    if capacity == 0
        && let Some(line) = page.materials.first()
    {
        return Err(PaginationError::NoMaterialSlots {
            page_id: page.id.clone(),
            seq: line.seq,
        });
    }
    let mut extra = Vec::new();
    let primary_materials = if page.materials.iter().any(|line| line.seq > capacity) {
        let mut sheets: BTreeMap<u32, Vec<MaterialLine>> = BTreeMap::from([(0, Vec::new())]);
        for line in &page.materials {
            let slot = line.seq.saturating_sub(1);
            let mut local = line.clone();
            if line.seq != 0 {
                local.seq = slot % capacity + 1;
            }
            sheets.entry(slot / capacity).or_default().push(local);
        }
        let mut sheets = sheets.into_values();
        let first = sheets.next();
        extra.extend(sheets.enumerate().map(|(i, lines)| {
            (
                PhysicalSheetKind::Material(i as u32 + 2),
                Part::Material(lines),
            )
        }));
        first
    } else {
        None
    };

    let mut steps = step_parts(page, layout)?.into_iter();
    let primary_steps = steps.next().unwrap_or_default();
    extra.extend(
        steps
            .enumerate()
            .map(|(i, step)| (PhysicalSheetKind::Steps(i as u32 + 2), Part::Steps(step))),
    );

    let figure_page = |id: &str| panel_figure_page(&page.id, id);
    let primary_figures = if page.panels.iter().any(|panel| figure_page(&panel.id) > 1)
        || page
            .callouts
            .iter()
            .any(|callout| figure_page(&callout.panel_id) > 1)
    {
        let mut pages: BTreeMap<u32, FigurePart> = BTreeMap::new();
        for panel in &page.panels {
            pages
                .entry(figure_page(&panel.id))
                .or_default()
                .panels
                .push(panel.clone());
        }
        for callout in &page.callouts {
            pages
                .entry(figure_page(&callout.panel_id))
                .or_default()
                .callouts
                .push(callout.clone());
        }
        let first = pages.remove(&1).unwrap_or_default();
        extra.extend(
            pages
                .into_iter()
                .map(|(n, figure)| (PhysicalSheetKind::Figure(n), Part::Figure(figure))),
        );
        Some(first)
    } else {
        None
    };
    Ok(Projection {
        page,
        primary_materials,
        primary_steps,
        primary_figures,
        extra,
    })
}

fn step_parts(page: &Page, layout: &Layout) -> Result<Vec<StepsPart>, PaginationError> {
    if page.steps.is_empty() {
        return Ok(Vec::new());
    }
    let no_space = |step| PaginationError::NoStepSpace {
        page_id: page.id.clone(),
        step,
    };
    let pattern = &layout.map.formats.item;
    if !layout
        .map
        .fields
        .iter()
        .any(|field| field.field == SheetField::Steps)
    {
        return Ok(vec![StepsPart {
            steps: page.steps.clone(),
            ..StepsPart::default()
        }]);
    }
    // 旧版式没有合并区和字号资料，不能从网格猜页数；保留完整原文，写入器仍检查 Excel 上限。
    // 复审另从实际 XLSX 的合并区检查可印刷性，不把这份兼容行为当成已标定的容量。
    let Some(capacity) = &layout.map.steps_capacity else {
        return Ok(vec![StepsPart {
            steps: page.steps.clone(),
            text: page
                .steps
                .iter()
                .enumerate()
                .map(|(i, text)| {
                    pattern
                        .replace("{n}", &(i + 1).to_string())
                        .replace("{text}", text)
                })
                .collect::<Vec<_>>()
                .join("\n"),
            affixes: Vec::new(),
        }]);
    };
    if capacity.columns < 2 || capacity.rows == 0 || !pattern.contains("{n}") {
        return Err(no_space(1));
    }
    let mut out = Vec::new();
    let mut current = StepsPart::default();
    let mut used = StepUse::default();
    for (index, step) in page.steps.iter().enumerate() {
        let n = index + 1;
        let formatted = pattern.replace("{n}", &n.to_string());
        let (before, after) = formatted
            .split_once("{text}")
            .filter(|(_, after)| !after.contains("{text}"))
            .ok_or_else(|| no_space(n))?;
        let original = format!("{before}{step}{after}");
        let whole = StepUse::measure(&original, capacity.columns);
        if !used.fits(whole, capacity) && !current.steps.is_empty() {
            out.push(std::mem::take(&mut current));
            used = StepUse::default();
        }
        if used.fits(whole, capacity) {
            current.add(step, &original, (before.to_owned(), after.to_owned()));
            used = used.combined(whole);
            continue;
        }

        let mut rest = step.as_str();
        let mut marker = "";
        while !rest.is_empty() {
            let prefix = format!("{before}{marker}");
            let Some(end) = split_step(rest, &prefix, after, capacity) else {
                return Err(no_space(n));
            };
            let (piece, tail) = rest.split_at(end);
            let text = format!("{prefix}{piece}{after}");
            current.add(piece, &text, (prefix, after.to_owned()));
            if !tail.is_empty() {
                out.push(std::mem::take(&mut current));
            } else {
                used = StepUse::measure(&text, capacity.columns);
            }
            marker = "（续）";
            rest = tail;
        }
        if step.is_empty() {
            return Err(no_space(n));
        }
    }
    if !current.steps.is_empty() {
        out.push(current);
    }
    Ok(out)
}

impl StepsPart {
    fn add(&mut self, step: &str, text: &str, affixes: (String, String)) {
        if !self.steps.is_empty() {
            self.text.push('\n');
        }
        self.steps.push(step.to_owned());
        self.affixes.push(affixes);
        self.text.push_str(text);
    }
}

const STEP_LINE_EMU: f64 = 12_700.0 * 1.30;
const STEP_VERTICAL_PADDING_EMU: f64 = 6_350.0;

impl StepCapacity {
    /// 之前预留字体字宽、行距和合并格内边距的同一口径也用于读回的实际尺寸。
    pub fn from_geometry(range: String, width_emu: f64, height_emu: f64, font_pt: f64) -> Self {
        let font_emu = font_pt * 12_700.0;
        Self {
            range,
            columns: ((width_emu - 6.0 * 9_525.0) / (font_emu * 0.65)) as u32,
            rows: ((height_emu - STEP_VERTICAL_PADDING_EMU) / (font_pt * STEP_LINE_EMU)) as u32,
        }
    }

    /// 从实际工作表读出的步骤格能否印出给定文字。
    pub fn fits_text(&self, text: &str, wrap: bool) -> bool {
        self.columns > 0
            && (!wrap || self.columns >= 2)
            && (wrap
                || text
                    .split(['\r', '\n'])
                    .all(|line| line.chars().map(character_width).sum::<u32>() <= self.columns))
            && StepUse::default().fits(StepUse::measure(text, self.columns), self)
    }

    /// 混合字号以每行的最大字号保守估计，不放大没有改动的其它行。
    pub fn fits_with_line_sizes(
        text: &str,
        wrap: bool,
        width_emu: f64,
        height_emu: f64,
        font_size: impl Fn(usize) -> f64,
    ) -> bool {
        let mut remaining = height_emu - STEP_VERTICAL_PADDING_EMU;
        for (i, line) in text.split('\n').enumerate() {
            let size = font_size(i);
            let capacity = Self::from_geometry(
                String::new(),
                width_emu,
                remaining + STEP_VERTICAL_PADDING_EMU,
                size,
            );
            if !capacity.fits_text(line, wrap) {
                return false;
            }
            remaining -=
                f64::from(StepUse::measure(line, capacity.columns).rows) * size * STEP_LINE_EMU;
        }
        true
    }
}

fn character_width(c: char) -> u32 {
    match c {
        '\t' => 8,
        ' '..='~' if !matches!(c, 'M' | 'W' | '@' | '%' | '&') => 1,
        _ => 2,
    }
}

#[derive(Clone, Copy, Default)]
struct StepUse {
    rows: u32,
    width: u32,
    word: u32,
    utf16: usize,
    breaks: u32,
    cr: bool,
}

impl StepUse {
    fn measure(text: &str, columns: u32) -> Self {
        let mut use_ = Self {
            rows: 1,
            ..Self::default()
        };
        for c in text.chars() {
            use_.push(c, columns);
        }
        use_
    }

    fn push(&mut self, c: char, columns: u32) {
        self.utf16 += c.len_utf16();
        if matches!(c, '\r' | '\n') {
            if c != '\n' || !self.cr {
                self.rows += 1;
                self.breaks += 1;
            }
            self.width = 0;
            self.word = 0;
            self.cr = c == '\r';
            return;
        }
        self.cr = false;
        let width = character_width(c);
        self.width += width;
        self.word = if c.is_ascii_alphanumeric() {
            self.word + width
        } else {
            0
        };
        if self.width > columns {
            self.rows += 1;
            self.width = if self.word > 0 && self.word <= columns {
                self.word
            } else {
                width
            };
        }
    }

    fn combined(self, next: Self) -> Self {
        let separator = u32::from(self.rows > 0);
        Self {
            rows: self.rows + next.rows,
            utf16: self.utf16 + next.utf16 + separator as usize,
            breaks: self.breaks + next.breaks + separator,
            ..Self::default()
        }
    }

    fn fits(self, next: Self, capacity: &StepCapacity) -> bool {
        let all = self.combined(next);
        all.rows <= capacity.rows && all.utf16 <= 32_767 && all.breaks <= 253
    }
}

fn split_step(text: &str, prefix: &str, suffix: &str, capacity: &StepCapacity) -> Option<usize> {
    let columns = capacity.columns;
    let mut used = StepUse::measure(prefix, columns);
    let mut end = None;
    for (at, c) in text.char_indices() {
        used.push(c, columns);
        if !StepUse::default().fits(used, capacity) {
            break;
        }
        let next = at + c.len_utf8();
        if c == '\r' && text[next..].starts_with('\n') {
            continue;
        }
        let mut with_suffix = used;
        for c in suffix.chars() {
            with_suffix.push(c, columns);
        }
        if StepUse::default().fits(with_suffix, capacity) {
            end = Some(next);
        }
    }
    end
}

fn continuation_name(
    base: &str,
    kind: PhysicalSheetKind,
    owner: usize,
    names: &mut BTreeSet<String>,
) -> String {
    let (tag, ordinal) = match kind {
        PhysicalSheetKind::Material(n) => ('M', n),
        PhysicalSheetKind::Steps(n) => ('S', n),
        PhysicalSheetKind::Figure(n) => ('F', n),
        PhysicalSheetKind::Primary => unreachable!(),
    };
    for attempt in 1.. {
        let suffix = if attempt == 1 {
            format!("~{tag}{ordinal}")
        } else {
            format!("~{tag}{ordinal}-{attempt}")
        };
        // 长名截断后，放入父表在命名全集中的序号，避免其他工序开始续页时抢占原名。
        let suffix = if base.encode_utf16().count() + suffix.len() > 31 {
            format!("~{owner}{suffix}")
        } else {
            suffix
        };
        let mut room = 31 - suffix.len();
        let prefix: String = base
            .chars()
            .take_while(|c| {
                if room < c.len_utf16() {
                    return false;
                }
                room -= c.len_utf16();
                true
            })
            .collect();
        let name = prefix + &suffix;
        if names.insert(name.to_lowercase()) {
            return name;
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::panel_figure_page;

    #[test]
    fn only_recognizes_figure_pages_in_the_owner_id() {
        for (name, want) in [
            ("Panel_OP_A_0", 1),
            ("Panel_OP_A_0_1of2", 1),
            ("Panel_OP_A_0p2", 2),
            ("Panel_OP_A_1p4_0of4", 4),
            ("Panel_OP_A_1p4_4of4", 1),
            ("Panel_OP_A_0p0", 1),
            ("Panel_OP_A_0p1", 1),
            ("Panel_OP_A_0p2_other", 1),
            ("Panel_OP_B_0p2", 1),
            ("Panel_OP_A_0p4294967296", 1),
        ] {
            assert_eq!(panel_figure_page("OP_A", name), want, "{name}");
        }
    }
}
