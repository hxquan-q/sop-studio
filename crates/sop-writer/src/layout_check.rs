//! 新版式写入公司库前的检查，以及勾选框的登记和母版里要删的形状。

use std::collections::BTreeMap;

use sop_model::{
    CalloutStyle, DraftCheckbox, HeaderFlag, Layout, LayoutIssue, SheetField, SheetPreview,
    TableColumn, TableMap, TextFormats,
};

use crate::cellref::{self, CellRef};
use crate::template::CHECKBOX_PREFIX;

/// 勾选框登记到版式时的形状名，如 `Chk_hsf_yes`。
pub fn checkbox_name(flag: HeaderFlag, value: bool) -> String {
    let flag = match flag {
        HeaderFlag::Hsf => "hsf",
        HeaderFlag::Esd => "esd",
        HeaderFlag::KeyStation => "keyStation",
    };
    format!(
        "{CHECKBOX_PREFIX}{flag}_{}",
        if value { "yes" } else { "no" }
    )
}

/// 把草稿里指认的勾选框登记到版式，返回登记后的版式和（形状编号，登记名）映射。
pub fn register_checkboxes(
    layout: &Layout,
    checkboxes: &[DraftCheckbox],
) -> (Layout, Vec<(u32, String)>) {
    let mut out = layout.clone();
    out.map.checkboxes = checkboxes
        .iter()
        .map(|c| sop_model::CheckboxMap {
            shape: checkbox_name(c.flag, c.value),
            flag: c.flag,
            value: c.value,
            checked_fill: c.checked_fill.clone(),
            unchecked_fill: c.unchecked_fill.clone(),
        })
        .collect();
    let mapping = checkboxes
        .iter()
        .map(|c| (c.shape_id, checkbox_name(c.flag, c.value)))
        .collect();
    (out, mapping)
}

/// 母版里要删的形状：压到放图区域、编号又不在 `keep`（勾选框）里的形状。
/// 标注常从图外起笔，所以按覆盖区域相交判断，不只看左上角。
pub fn panel_shapes(layout: &Layout, keep: &[u32], preview: &SheetPreview) -> Vec<u32> {
    let slots: Vec<(CellRef, CellRef)> = layout
        .map
        .panel_slots
        .iter()
        .filter_map(|s| cellref::parse_range(s).ok())
        .collect();
    preview
        .shapes
        .iter()
        .filter(|s| !keep.contains(&s.id))
        .filter(|s| {
            s.range
                .as_deref()
                .and_then(|r| cellref::parse_range(r).ok())
                .is_some_and(|range| slots.iter().any(|slot| overlaps(range, *slot)))
        })
        .map(|s| s.id)
        .collect()
}

fn overlaps((a, b): (CellRef, CellRef), (c, d): (CellRef, CellRef)) -> bool {
    a.row <= d.row && c.row <= b.row && a.col <= d.col && c.col <= b.col
}

fn shape_ids(checkboxes: &[DraftCheckbox]) -> Vec<u32> {
    checkboxes.iter().map(|c| c.shape_id).collect()
}

fn inside(c: CellRef, (a, b): (CellRef, CellRef)) -> bool {
    (a.row..=b.row).contains(&c.row) && (a.col..=b.col).contains(&c.col)
}

pub fn field_label(field: SheetField) -> &'static str {
    match field {
        SheetField::Product => "产品",
        SheetField::OperationName => "工序名称",
        SheetField::OperationCode => "工序号",
        SheetField::Standard => "工序标准",
        SheetField::Steps => "操作步骤",
        SheetField::MutualCheck => "互检",
        SheetField::SelfCheck => "自检",
        SheetField::Notes => "注意事项",
        SheetField::TechnicalRequirements => "技术要求",
        SheetField::Parameters => "工艺参数",
        SheetField::DocumentNumber => "文件编号",
        SheetField::Drafter => "编制",
        SheetField::Reviewer => "审核",
        SheetField::Rechecker => "复核",
        SheetField::Approver => "批准",
        SheetField::TemplateNo => "模板号",
        SheetField::PageOf => "页码",
    }
}

fn flag_label(flag: HeaderFlag) -> &'static str {
    match flag {
        HeaderFlag::Hsf => "HSF",
        HeaderFlag::Esd => "ESD",
        HeaderFlag::KeyStation => "关键工位",
    }
}

fn column_label(column: TableColumn) -> &'static str {
    match column {
        TableColumn::PartNo => "料号",
        TableColumn::Name => "名称",
        TableColumn::Qty => "数量",
        TableColumn::Version => "版本",
        TableColumn::Description => "说明",
        TableColumn::Date => "日期",
    }
}

#[derive(Default)]
struct Issues(Vec<LayoutIssue>);

impl Issues {
    fn at(&mut self, at: impl Into<String>, message: impl Into<String>) {
        self.0.push(LayoutIssue {
            at: Some(at.into()),
            message: message.into(),
        });
    }

    fn general(&mut self, message: impl Into<String>) {
        self.0.push(LayoutIssue {
            at: None,
            message: message.into(),
        });
    }

    fn maybe_at(&mut self, at: Option<String>, message: impl Into<String>) {
        self.0.push(LayoutIssue {
            at,
            message: message.into(),
        });
    }
}

/// 检查一个草稿版式能不能写入公司库：生成器和复审器要用到的每一项都要能落到原件的格子和形状上。
/// `taken` 是公司库里已有的版式编号。
pub fn check_layout(
    layout: &Layout,
    checkboxes: &[DraftCheckbox],
    preview: &SheetPreview,
    taken: &[String],
) -> Vec<LayoutIssue> {
    let mut issues = Issues::default();
    let map = &layout.map;

    let id = layout.id.trim();
    if id.is_empty() {
        issues.general("填写版式编号");
    } else if id.starts_with('.')
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        issues.general("版式编号只能包含字母、数字和 . _ -，且不能以点开头");
    } else if taken.iter().any(|t| t == id) {
        issues.general(format!("公司库里已有版式「{id}」"));
    }
    if layout.name.trim().is_empty() {
        issues.general("填写版式名称");
    }
    if layout.template_no.trim().is_empty() {
        issues.general("填写模板号");
    }

    let area = match cellref::parse_range(&map.print_area) {
        Ok((a, b)) if a.row <= b.row && a.col <= b.col => Some((a, b)),
        _ => {
            issues.general(format!(
                "打印区域「{}」不是从左上到右下的区域",
                map.print_area
            ));
            None
        }
    };
    if map.grid.columns_emu.is_empty() || map.grid.rows_emu.is_empty() {
        issues.general("网格没有列宽或行高");
    } else if let Some((_, end)) = area
        && (map.grid.columns_emu.len() <= end.col as usize
            || map.grid.rows_emu.len() < end.row as usize)
    {
        issues.general("网格没有覆盖打印区域");
    }

    // 受管格：每格只能有一个用处，要在打印区域内，落在合并区里时只能是左上格。
    let mut managed: BTreeMap<CellRef, String> = BTreeMap::new();
    let mut claim = |issues: &mut Issues, at: CellRef, label: String| {
        if let Some(other) = managed.get(&at) {
            issues.at(
                at.to_string(),
                format!("「{other}」和「{label}」用了同一格 {at}"),
            );
        } else {
            managed.insert(at, label);
        }
    };

    let mut seen_fields = Vec::new();
    for f in &map.fields {
        let label = field_label(f.field);
        if seen_fields.contains(&f.field) {
            issues.general(format!("「{label}」指认了不止一格"));
            continue;
        }
        seen_fields.push(f.field);
        match CellRef::parse(&f.cell) {
            Ok(at) => claim(&mut issues, at, label.to_owned()),
            Err(_) => issues.general(format!("「{label}」的格「{}」写法不对", f.cell)),
        }
    }
    if !seen_fields.contains(&SheetField::OperationName) {
        issues.general("指认「工序名称」格：草稿标识写在这一格");
    }
    if !seen_fields.contains(&SheetField::Steps) {
        issues.general("指认「作业步骤」格：工序步骤必须能写入工作簿");
    }

    for (table, name, key) in [
        (&map.materials, "物料表", TableColumn::PartNo),
        (&map.tools, "工具表", TableColumn::Name),
        (&map.history, "版本记录", TableColumn::Version),
    ] {
        if table.groups.is_empty() {
            if key == TableColumn::PartNo {
                issues.general("框选物料表");
            }
            continue;
        }
        if table.first_row == 0 || table.rows == 0 {
            issues.general(format!("{name}没有行"));
            continue;
        }
        check_table(&mut issues, &mut claim, table, name, key);
    }

    let merges: Vec<(CellRef, CellRef)> = preview
        .merges
        .iter()
        .filter_map(|m| cellref::parse_range(m).ok())
        .collect();
    for (at, label) in &managed {
        if let Some((a, b)) = area
            && !inside(*at, (a, b))
        {
            issues.at(at.to_string(), format!("「{label}」的格 {at} 在打印区域外"));
        }
        if let Some((top_left, _)) = merges.iter().find(|m| inside(*at, **m) && m.0 != *at) {
            issues.at(
                at.to_string(),
                format!("「{label}」的格 {at} 在合并区里，要用左上格 {top_left}"),
            );
        }
    }

    check_checkboxes(&mut issues, layout, checkboxes, preview);

    for slot in &map.panel_slots {
        match cellref::parse_range(slot) {
            Ok((a, b))
                if a.row <= b.row
                    && a.col <= b.col
                    && (b.col as usize) < map.grid.columns_emu.len()
                    && (b.row as usize) <= map.grid.rows_emu.len() => {}
            _ => issues.at(slot.clone(), format!("放图区域 {slot} 不在网格内")),
        }
    }

    check_formats(&mut issues, &map.formats);
    check_callout(&mut issues, &map.callout_style);
    issues.0
}

fn check_table(
    issues: &mut Issues,
    claim: &mut impl FnMut(&mut Issues, CellRef, String),
    table: &TableMap,
    name: &str,
    key: TableColumn,
) {
    for (n, group) in table.groups.iter().enumerate() {
        let group_name = if table.groups.len() > 1 {
            format!("{name}第 {} 组", n + 1)
        } else {
            name.to_owned()
        };
        if !group.iter().any(|c| c.attr == key) {
            issues.general(format!("{group_name}缺少「{}」列", column_label(key)));
        }
        let mut attrs = Vec::new();
        for c in group {
            if attrs.contains(&c.attr) {
                issues.general(format!(
                    "{group_name}的「{}」列指认了两次",
                    column_label(c.attr)
                ));
                continue;
            }
            attrs.push(c.attr);
            let Ok(col) = cellref::col_index(&c.column) else {
                issues.general(format!("{group_name}的列「{}」写法不对", c.column));
                continue;
            };
            for row in table.first_row..table.first_row + table.rows {
                claim(
                    issues,
                    CellRef { row, col },
                    format!("{group_name}·{}", column_label(c.attr)),
                );
            }
        }
    }
}

fn is_color(s: &str) -> bool {
    s.len() == 6 && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn check_checkboxes(
    issues: &mut Issues,
    layout: &Layout,
    checkboxes: &[DraftCheckbox],
    preview: &SheetPreview,
) {
    let removed = panel_shapes(layout, &shape_ids(checkboxes), preview);
    let mut seen_shapes = Vec::new();
    let mut seen_flags = Vec::new();
    for c in checkboxes {
        let label = format!(
            "{}「{}」",
            flag_label(c.flag),
            if c.value { "是" } else { "否" }
        );
        let Some(shape) = preview.shapes.iter().find(|s| s.id == c.shape_id) else {
            issues.general(format!("{label}的形状 #{} 不在这张工作表里", c.shape_id));
            continue;
        };
        let at = || shape.range.clone();
        if seen_shapes.contains(&c.shape_id) {
            issues.maybe_at(
                at(),
                format!("形状「{}」指认成了不止一个勾选框", shape.name),
            );
        }
        seen_shapes.push(c.shape_id);
        if seen_flags.contains(&(c.flag, c.value)) {
            issues.maybe_at(at(), format!("{label}指认了两次"));
        }
        seen_flags.push((c.flag, c.value));
        if shape.fill.is_none() {
            issues.maybe_at(at(), format!("{label}的形状「{}」没有纯色填充", shape.name));
        }
        if !is_color(&c.checked_fill) || !is_color(&c.unchecked_fill) {
            issues.maybe_at(at(), format!("{label}的颜色要写成 6 位十六进制 RRGGBB"));
        } else if c.checked_fill.eq_ignore_ascii_case(&c.unchecked_fill) {
            issues.maybe_at(at(), format!("{label}的选中色和未选中色相同"));
        }
    }
    for s in &preview.shapes {
        if s.name.starts_with(CHECKBOX_PREFIX)
            && !seen_shapes.contains(&s.id)
            && !removed.contains(&s.id)
        {
            issues.maybe_at(
                s.range.clone(),
                format!(
                    "形状「{}」以 {CHECKBOX_PREFIX} 开头，要指认为勾选框",
                    s.name
                ),
            );
        }
    }
}

/// 写法里的 `{占位}`。
fn placeholders(format: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = format;
    while let Some(open) = rest.find('{') {
        let after = rest.get(open + 1..).unwrap_or("");
        let Some(close) = after.find('}') else {
            break;
        };
        out.push(after.get(..close).unwrap_or(""));
        rest = after.get(close + 1..).unwrap_or("");
    }
    out
}

fn check_formats(issues: &mut Issues, f: &TextFormats) {
    let rules: [(&str, &str, &[&str], &[&str]); 7] = [
        ("条目", &f.item, &["n", "text"], &["n", "text"]),
        (
            "工艺参数",
            &f.parameter,
            &["name", "value"],
            &["name", "value", "unit"],
        ),
        ("工序标准", &f.standard, &["standard"], &["standard"]),
        ("模板号", &f.template_no, &["templateNo"], &["templateNo"]),
        ("页码", &f.page_of, &["page", "pages"], &["page", "pages"]),
        (
            "复述料号",
            &f.restated_part_no,
            &["fromOperation"],
            &["fromOperation"],
        ),
        ("适量", &f.as_needed, &[], &[]),
    ];
    for (label, format, required, allowed) in rules {
        let used = placeholders(format);
        for key in required {
            if !used.contains(key) {
                issues.general(format!("「{label}」写法缺少 {{{key}}}"));
            }
        }
        for key in used {
            if !allowed.contains(&key) {
                issues.general(format!("「{label}」写法里的 {{{key}}} 不认识"));
            }
        }
    }
}

fn check_callout(issues: &mut Issues, s: &CalloutStyle) {
    for (label, color) in [
        ("标注填充色", &s.fill),
        ("标注线条色", &s.line),
        ("标注文字色", &s.text_color),
    ] {
        if !is_color(color) {
            issues.general(format!("{label}要写成 6 位十六进制 RRGGBB"));
        }
    }
    if s.line_width < 0 {
        issues.general("标注线宽不能为负");
    }
    if s.font_size == 0 {
        issues.general("标注字号要大于 0");
    }
    if s.east_asian_font.trim().is_empty() || s.latin_font.trim().is_empty() {
        issues.general("填写标注的中文和西文字体");
    }
}
