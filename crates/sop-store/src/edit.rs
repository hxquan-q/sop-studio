//! 字段级的读和改：按复审读回的写法取配方里的值，把改后的文字写回配方，
//! 以及 Agent 或工程师提出的修改建议。

use rusqlite::params;
use serde::{Deserialize, Serialize};
use sop_audit::expect::{field_text, part_no, quantity};
use sop_audit::read::checked_text;
use sop_audit::{history_text, tool_text};
use sop_model::{
    Actor, DocumentField, FieldOverride, FieldRef, HeaderField, HistoryEntry, MaterialAttr,
    MaterialRole, Page, Proposal, ProposalState, Quantity, SheetField, SignRole, Source,
    SourceKind, TextFormats, TextSection, ToolLine,
};
use ts_rs::TS;

use crate::error::{Result, StoreError};
use crate::review::mark_operation_edited;
use crate::store::{Store, now, save_page, save_project, to_json};

/// 一条待登记的修改建议。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ProposalDraft {
    pub page_id: String,
    pub target: FieldRef,
    pub after: String,
    pub rationale: String,
    #[serde(default)]
    pub sources: Vec<Source>,
    pub author: String,
}

/// 一个可修改的位置。`value` 与复审从工作簿读回的写法一致。
#[derive(Debug, Clone, Serialize)]
pub struct EditableField {
    pub target: FieldRef,
    pub value: String,
}

/// 列出模型可改的位置：表头、物料、文字段、参数、工具、标注和文件编号。
/// 署名、修订记录和图片不交给 Agent。
pub fn editable_fields(page: &Page, formats: &TextFormats) -> Vec<EditableField> {
    let mut targets = Vec::new();
    for field in [
        HeaderField::Product,
        HeaderField::OperationCode,
        HeaderField::OperationName,
        HeaderField::Hsf,
        HeaderField::Esd,
        HeaderField::KeyStation,
    ] {
        targets.push(FieldRef::Header { field });
    }
    for m in &page.materials {
        for attr in [
            MaterialAttr::PartNo,
            MaterialAttr::Name,
            MaterialAttr::QtyPage,
            MaterialAttr::QtyProduct,
            MaterialAttr::Occurrences,
        ] {
            targets.push(FieldRef::Material {
                part_no: m.part_no.clone(),
                attr,
            });
        }
    }
    targets.push(FieldRef::Text {
        section: TextSection::Standard,
        index: Some(0),
    });
    for (section, list) in [
        (TextSection::Steps, &page.steps),
        (TextSection::MutualCheck, &page.mutual_check),
        (TextSection::SelfCheck, &page.self_check),
        (TextSection::Notes, &page.notes),
        (
            TextSection::TechnicalRequirements,
            &page.technical_requirements,
        ),
    ] {
        // 已有条目加上末尾的追加位。
        for i in 0..=list.len() {
            if let Ok(index) = u32::try_from(i) {
                targets.push(FieldRef::Text {
                    section,
                    index: Some(index),
                });
            }
        }
    }
    for p in &page.parameters {
        targets.push(FieldRef::Parameter {
            name: p.name.clone(),
        });
    }
    for seq in 1..=page.tools.len() + 1 {
        if let Ok(seq) = u32::try_from(seq) {
            targets.push(FieldRef::Tool { seq });
        }
    }
    for c in &page.callouts {
        targets.push(FieldRef::Callout { id: c.id.clone() });
    }
    targets.push(FieldRef::Document {
        field: DocumentField::Number,
    });

    targets
        .into_iter()
        .filter_map(|target| {
            let value = field_value(page, &target, formats)?;
            Some(EditableField { target, value })
        })
        .collect()
}

fn section_list(page: &Page, section: TextSection) -> Option<&Vec<String>> {
    match section {
        TextSection::Standard => None,
        TextSection::Steps => Some(&page.steps),
        TextSection::MutualCheck => Some(&page.mutual_check),
        TextSection::SelfCheck => Some(&page.self_check),
        TextSection::Notes => Some(&page.notes),
        TextSection::TechnicalRequirements => Some(&page.technical_requirements),
    }
}

fn section_list_mut(page: &mut Page, section: TextSection) -> Option<&mut Vec<String>> {
    match section {
        TextSection::Standard => None,
        TextSection::Steps => Some(&mut page.steps),
        TextSection::MutualCheck => Some(&mut page.mutual_check),
        TextSection::SelfCheck => Some(&mut page.self_check),
        TextSection::Notes => Some(&mut page.notes),
        TextSection::TechnicalRequirements => Some(&mut page.technical_requirements),
    }
}

fn section_field(section: TextSection) -> SheetField {
    match section {
        TextSection::Standard => SheetField::Standard,
        TextSection::Steps => SheetField::Steps,
        TextSection::MutualCheck => SheetField::MutualCheck,
        TextSection::SelfCheck => SheetField::SelfCheck,
        TextSection::Notes => SheetField::Notes,
        TextSection::TechnicalRequirements => SheetField::TechnicalRequirements,
    }
}

fn signoff_slot(page: &Page, role: SignRole) -> &Option<String> {
    match role {
        SignRole::Drafter => &page.signoff.drafter,
        SignRole::Reviewer => &page.signoff.reviewer,
        SignRole::Rechecker => &page.signoff.rechecker,
        SignRole::Approver => &page.signoff.approver,
    }
}

fn signoff_slot_mut(page: &mut Page, role: SignRole) -> &mut Option<String> {
    match role {
        SignRole::Drafter => &mut page.signoff.drafter,
        SignRole::Reviewer => &mut page.signoff.reviewer,
        SignRole::Rechecker => &mut page.signoff.rechecker,
        SignRole::Approver => &mut page.signoff.approver,
    }
}

fn header_flag_mut(page: &mut Page, field: HeaderField) -> Option<&mut bool> {
    match field {
        HeaderField::Hsf => Some(&mut page.header.hsf),
        HeaderField::Esd => Some(&mut page.header.esd),
        HeaderField::KeyStation => Some(&mut page.header.key_station),
        HeaderField::Product | HeaderField::OperationCode | HeaderField::OperationName => None,
    }
}

/// 下标对应的位置：已有条目、可在末尾追加的空位，或越界。
fn at_index<T>(list: &[T], index: usize, show: impl Fn(&T) -> String) -> Option<String> {
    match list.get(index) {
        Some(item) => Some(show(item)),
        None if index == list.len() => Some(String::new()),
        None => None,
    }
}

/// 配方里某个字段的当前值，写法与复审从工作簿读回的一致。
/// 可在末尾追加的空位返回空串；图片面板和整道工序没有文字值，返回 `None`。
pub fn field_value(page: &Page, target: &FieldRef, f: &TextFormats) -> Option<String> {
    match target {
        FieldRef::Header { field } => Some(match field {
            HeaderField::Product => page.header.product.clone(),
            HeaderField::OperationCode => page.header.operation_code.clone(),
            HeaderField::OperationName => page.header.operation_name.clone(),
            HeaderField::Hsf => checked_text(page.header.hsf),
            HeaderField::Esd => checked_text(page.header.esd),
            HeaderField::KeyStation => checked_text(page.header.key_station),
        }),
        FieldRef::Material { part_no: no, attr } => {
            let m = page.materials.iter().find(|m| &m.part_no == no)?;
            Some(match attr {
                MaterialAttr::PartNo => part_no(m, f),
                MaterialAttr::Name => m.name.clone(),
                MaterialAttr::QtyPage => quantity(&m.qty_page, f),
                MaterialAttr::QtyProduct => m
                    .qty_product
                    .as_ref()
                    .map(|q| quantity(q, f))
                    .unwrap_or_default(),
                MaterialAttr::Occurrences => m.occurrences.join("\n"),
            })
        }
        FieldRef::Text { section, index } => match (section_list(page, *section), index) {
            (_, None) => Some(field_text(page, f, section_field(*section))),
            (Some(list), Some(i)) => at_index(list, usize::try_from(*i).ok()?, Clone::clone),
            (None, Some(0)) => Some(page.standard.clone().unwrap_or_default()),
            (None, Some(_)) => None,
        },
        FieldRef::Parameter { name } => page
            .parameters
            .iter()
            .find(|p| &p.name == name)
            .map(|p| p.value.clone()),
        FieldRef::Tool { seq } => {
            let i = usize::try_from(*seq).ok()?.checked_sub(1)?;
            at_index(&page.tools, i, |t| tool_text(&t.name, &quantity(&t.qty, f)))
        }
        FieldRef::Callout { id } => page
            .callouts
            .iter()
            .find(|c| &c.id == id)
            .map(|c| c.text.clone()),
        FieldRef::Panel { .. } | FieldRef::Operation { .. } => None,
        FieldRef::Document { field } => Some(field_text(
            page,
            f,
            match field {
                DocumentField::Number => SheetField::DocumentNumber,
                DocumentField::TemplateNo => SheetField::TemplateNo,
                DocumentField::PageOf => SheetField::PageOf,
            },
        )),
        FieldRef::Signoff { role } => Some(signoff_slot(page, *role).clone().unwrap_or_default()),
        FieldRef::History { index } => {
            at_index(&page.history, usize::try_from(*index).ok()?, |h| {
                history_text(&h.version, &h.description, &h.date)
            })
        }
    }
}

/// 按格式反解出各占位符的值，如 `第{page}页 共{pages}页` 读回 page 和 pages。
fn unfill(format: &str, value: &str) -> Option<Vec<(String, String)>> {
    let mut literals = Vec::new();
    let mut names = Vec::new();
    let mut rest = format;
    while let Some(open) = rest.find('{') {
        let close = rest[open..].find('}')? + open;
        literals.push(&rest[..open]);
        names.push(rest[open + 1..close].to_owned());
        rest = &rest[close + 1..];
    }
    literals.push(rest);

    let mut text = value.strip_prefix(literals[0])?;
    let mut out = Vec::new();
    for (i, name) in names.into_iter().enumerate() {
        let next = literals[i + 1];
        let last = i + 2 == literals.len();
        let (found, after) = if last {
            (text.strip_suffix(next)?, "")
        } else if next.is_empty() {
            return None;
        } else {
            let at = text.find(next)?;
            (&text[..at], &text[at + next.len()..])
        };
        out.push((name, found.to_owned()));
        text = after;
    }
    Some(out)
}

fn unfill_one(format: &str, key: &str, value: &str) -> Result<String> {
    unfill(format, value)
        .and_then(|pairs| pairs.into_iter().find(|(k, _)| k == key).map(|(_, v)| v))
        .ok_or_else(|| StoreError::Invalid(format!("「{value}」不符合格式「{format}」")))
}

/// 整段文字拆回条目：能接上下一个编号的行开始新条目，其余行并入上一条。
fn split_items(value: &str, f: &TextFormats) -> Vec<String> {
    let mut items: Vec<String> = Vec::new();
    for line in value.lines() {
        let next = (items.len() + 1).to_string();
        let numbered = unfill(&f.item, line).and_then(|pairs| {
            let n = pairs
                .iter()
                .find(|(k, _)| k == "n")
                .map(|(_, v)| v.trim())?;
            let text = pairs.iter().find(|(k, _)| k == "text").map(|(_, v)| v)?;
            (n == next).then(|| text.clone())
        });
        match (numbered, items.last_mut()) {
            (Some(text), _) => items.push(text),
            (None, Some(last)) => {
                last.push('\n');
                last.push_str(line);
            }
            (None, None) => items.push(line.to_owned()),
        }
    }
    items
}

fn parse_quantity(value: &str, f: &TextFormats) -> Result<Quantity> {
    let v = value.trim();
    if v == f.as_needed {
        return Ok(Quantity::AsNeeded);
    }
    if let Ok(n) = v.parse::<u32>() {
        return Ok(Quantity::Count { value: n });
    }
    let split = v
        .char_indices()
        .find(|(_, c)| !(c.is_ascii_digit() || *c == '.'))
        .map_or(v.len(), |(i, _)| i);
    let (number, unit) = v.split_at(split);
    match (number.parse::<f64>(), unit.trim()) {
        (Ok(value), unit) if !unit.is_empty() => Ok(Quantity::Measured {
            value,
            unit: unit.to_owned(),
        }),
        _ => Err(StoreError::Invalid(format!(
            "数量「{v}」应为整数、数值加单位或「{}」",
            f.as_needed
        ))),
    }
}

/// 去掉单条正文开头与条目序号重复的前缀（如 `1、`、`1. `、`1）`），避免渲染成 `1. 1、...`。
fn strip_leading_item_no(value: &str, expected: usize) -> &str {
    let prefix = expected.to_string();
    let Some(rest) = value.strip_prefix(&prefix) else {
        return value;
    };
    for sep in ['、', '.', '．', ')', '）'] {
        if let Some(body) = rest.strip_prefix(sep) {
            return body.trim_start();
        }
    }
    value
}

fn not_found(what: String) -> StoreError {
    StoreError::NotFound(what)
}

/// 把在一个字段上改后的文字写回配方。值的写法与 [`field_value`] 一致。
pub fn apply_value(page: &mut Page, target: &FieldRef, value: &str, f: &TextFormats) -> Result<()> {
    let value = value.trim();
    match target {
        FieldRef::Header { field } => {
            if let Some(flag) = header_flag_mut(page, *field) {
                *flag = match value {
                    v if v == checked_text(true) => true,
                    v if v == checked_text(false) => false,
                    _ => {
                        return Err(StoreError::Invalid(format!(
                            "勾选项只能填「{}」或「{}」",
                            checked_text(true),
                            checked_text(false)
                        )));
                    }
                };
                return Ok(());
            }
            let slot = match field {
                HeaderField::Product => &mut page.header.product,
                HeaderField::OperationCode => &mut page.header.operation_code,
                _ => &mut page.header.operation_name,
            };
            *slot = value.to_owned();
        }
        FieldRef::Material { part_no: no, attr } => {
            let m = page
                .materials
                .iter_mut()
                .find(|m| &m.part_no == no)
                .ok_or_else(|| not_found(format!("物料 {no}（新增物料行待后续版本）")))?;
            match attr {
                MaterialAttr::PartNo => {
                    if matches!(m.role, MaterialRole::Restated { .. }) {
                        return Err(StoreError::Invalid(
                            "复述上道工序的预制件，料号栏由工序号生成，不能直接改".into(),
                        ));
                    }
                    if value.is_empty() {
                        return Err(StoreError::Invalid("料号不能为空".into()));
                    }
                    m.part_no = value.to_owned();
                }
                MaterialAttr::Name => m.name = value.to_owned(),
                MaterialAttr::QtyPage => m.qty_page = parse_quantity(value, f)?,
                MaterialAttr::QtyProduct => {
                    m.qty_product = if value.is_empty() {
                        None
                    } else {
                        Some(parse_quantity(value, f)?)
                    };
                }
                MaterialAttr::Occurrences => {
                    m.occurrences = value
                        .split(|c: char| c.is_whitespace() || matches!(c, '、' | ',' | '，'))
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect();
                }
            }
        }
        FieldRef::Text { section, index } => {
            let standard_format = f.standard.clone();
            match (section_list_mut(page, *section), index) {
                (Some(list), None) => *list = split_items(value, f),
                (Some(list), Some(i)) => {
                    let i = usize::try_from(*i).map_err(|_| not_found("条目".into()))?;
                    let cleaned = strip_leading_item_no(value, i + 1);
                    if i < list.len() {
                        if cleaned.is_empty() {
                            list.remove(i);
                        } else {
                            list[i] = cleaned.to_owned();
                        }
                    } else if i == list.len() {
                        if !cleaned.is_empty() {
                            list.push(cleaned.to_owned());
                        }
                    } else {
                        return Err(not_found(format!("第 {} 条", i + 1)));
                    }
                }
                (None, index) => {
                    let text = match index {
                        None if value.is_empty() => String::new(),
                        None => unfill_one(&standard_format, "standard", value)?,
                        Some(0) => value.to_owned(),
                        Some(i) => return Err(not_found(format!("工序标准第 {} 条", i + 1))),
                    };
                    let text = text.trim();
                    page.standard = (!text.is_empty()).then(|| text.to_owned());
                }
            }
        }
        FieldRef::Parameter { name } => {
            let i = page
                .parameters
                .iter()
                .position(|p| &p.name == name)
                .ok_or_else(|| not_found(format!("参数「{name}」（新增参数待后续版本）")))?;
            if value.is_empty() {
                page.parameters.remove(i);
            } else {
                page.parameters[i].value = value.to_owned();
            }
        }
        FieldRef::Tool { seq } => {
            let i = usize::try_from(*seq)
                .ok()
                .and_then(|s| s.checked_sub(1))
                .filter(|i| *i <= page.tools.len())
                .ok_or_else(|| not_found(format!("工具第 {seq} 行")))?;
            if value.is_empty() {
                if i < page.tools.len() {
                    page.tools.remove(i);
                    for (n, t) in page.tools.iter_mut().enumerate() {
                        t.seq = u32::try_from(n + 1).unwrap_or(u32::MAX);
                    }
                }
                return Ok(());
            }
            let (name, qty) = value.rsplit_once(" × ").ok_or_else(|| {
                StoreError::Invalid(format!("工具应写成「名称 × 数量」，收到「{value}」"))
            })?;
            let name = name.trim().to_owned();
            if name.contains(" × ") || name.contains("× ") || name.contains(" ×") {
                return Err(StoreError::Invalid(
                    "每件工具单独写一行（seq 从 1 递增），不要把多件工具合并在一格".into(),
                ));
            }
            let qty = parse_quantity(qty, f)?;
            match page.tools.get_mut(i) {
                Some(t) => {
                    if t.name != name {
                        t.tool_id = None;
                    }
                    t.name = name;
                    t.qty = qty;
                }
                None => page.tools.push(ToolLine {
                    seq: *seq,
                    name,
                    qty,
                    tool_id: None,
                }),
            }
        }
        FieldRef::Callout { id } => {
            let c = page
                .callouts
                .iter_mut()
                .find(|c| &c.id == id)
                .ok_or_else(|| not_found(format!("标注 {id}")))?;
            c.text = value.to_owned();
        }
        FieldRef::Panel { .. } => {
            return Err(StoreError::Invalid("图片面板不能用文字修改".into()));
        }
        FieldRef::Operation { .. } => {
            return Err(StoreError::Invalid(
                "整道工序不是页面上的单个字段，不能用文字修改".into(),
            ));
        }
        FieldRef::Document { field } => match field {
            DocumentField::Number => page.document.number = value.to_owned(),
            DocumentField::TemplateNo => {
                page.document.template_no = unfill_one(&f.template_no, "templateNo", value)?;
            }
            DocumentField::PageOf => {
                let number = |key: &str| -> Result<u32> {
                    unfill_one(&f.page_of, key, value)?
                        .trim()
                        .parse()
                        .map_err(|_| StoreError::Invalid(format!("页码「{value}」不是整数")))
                };
                page.document.page = number("page")?;
                page.document.pages = number("pages")?;
            }
        },
        FieldRef::Signoff { role } => {
            *signoff_slot_mut(page, *role) = (!value.is_empty()).then(|| value.to_owned());
        }
        FieldRef::History { index } => {
            let i = usize::try_from(*index)
                .ok()
                .filter(|i| *i <= page.history.len())
                .ok_or_else(|| not_found(format!("版本记录第 {} 行", index + 1)))?;
            if value.is_empty() {
                if i < page.history.len() {
                    page.history.remove(i);
                }
                return Ok(());
            }
            let parts: Vec<&str> = value.splitn(3, " | ").map(str::trim).collect();
            let [version, description, date] = parts.as_slice() else {
                return Err(StoreError::Invalid(format!(
                    "版本记录应写成「版本 | 说明 | 日期」，收到「{value}」"
                )));
            };
            let entry = HistoryEntry {
                version: (*version).to_owned(),
                description: (*description).to_owned(),
                date: (*date).to_owned(),
            };
            match page.history.get_mut(i) {
                Some(h) => *h = entry,
                None => page.history.push(entry),
            }
        }
    }
    Ok(())
}

impl Store {
    /// 页面所用版式的文字格式。
    pub fn formats(&self, page: &Page) -> Result<TextFormats> {
        self.library()?
            .layouts
            .into_iter()
            .find(|l| l.id == page.layout_id)
            .map(|l| l.map.formats)
            .ok_or_else(|| StoreError::NotFound(format!("版式 {}", page.layout_id)))
    }

    pub fn proposals(&self, id: &str) -> Result<Vec<Proposal>> {
        self.bodies(
            "SELECT body FROM proposals WHERE project_id = ?1 ORDER BY rowid",
            id,
        )
    }

    pub fn proposal(&self, id: &str, proposal_id: &str) -> Result<Proposal> {
        self.proposals(id)?
            .into_iter()
            .find(|p| p.id == proposal_id)
            .ok_or_else(|| StoreError::NotFound(format!("建议 {proposal_id}")))
    }

    /// 登记一条建议。先在页面副本上试改，改不进去或与现值相同的不登记。
    pub fn add_proposal(&self, id: &str, draft: ProposalDraft) -> Result<Proposal> {
        self.project(id)?;
        let author = draft.author.trim();
        if author.is_empty() {
            return Err(StoreError::Invalid("建议须注明提出人".into()));
        }
        let page = self.page(id, &draft.page_id)?;
        let f = self.formats(&page)?;
        let before = field_value(&page, &draft.target, &f)
            .ok_or_else(|| StoreError::Invalid("这个位置不能用文字修改".into()))?;
        let mut trial = page.clone();
        apply_value(&mut trial, &draft.target, &draft.after, &f)
            .map_err(|e| StoreError::Invalid(format!("建议无法写入配方：{e}")))?;
        let after = draft.after.trim().to_owned();
        if after == before.trim() {
            return Err(StoreError::Invalid("建议的值与现值相同".into()));
        }
        let count = self.proposals(id)?.len();
        let proposal = Proposal {
            id: format!("P{}", count + 1),
            project_id: id.to_owned(),
            page_id: draft.page_id,
            target: draft.target,
            before,
            after,
            rationale: draft.rationale.trim().to_owned(),
            sources: draft.sources,
            author: author.to_owned(),
            created_at: now()?,
            state: ProposalState::Open,
        };
        self.db.execute(
            "INSERT INTO proposals (project_id, id, body) VALUES (?1, ?2, ?3)",
            params![id, proposal.id, to_json(&proposal)?],
        )?;
        Ok(proposal)
    }

    fn open_proposal(&self, id: &str, proposal_id: &str) -> Result<Proposal> {
        let p = self.proposal(id, proposal_id)?;
        if p.state != ProposalState::Open {
            return Err(StoreError::Conflict(format!("建议 {proposal_id} 已处理过")));
        }
        Ok(p)
    }

    /// 采纳建议：写回配方、记一条字段覆盖，该工序回到草稿，等下次生成。
    pub fn accept_proposal(&mut self, id: &str, proposal_id: &str, by: &str) -> Result<Proposal> {
        let by = by.trim();
        if by.is_empty() {
            return Err(StoreError::Invalid("请填写采纳人姓名".into()));
        }
        let mut proposal = self.open_proposal(id, proposal_id)?;
        let mut page = self.page(id, &proposal.page_id)?;
        let f = self.formats(&page)?;
        let current = field_value(&page, &proposal.target, &f).unwrap_or_default();
        if current.trim() != proposal.before.trim() {
            return Err(StoreError::Conflict(format!(
                "建议已过期：提出时为「{}」，现在是「{}」",
                proposal.before, current
            )));
        }
        apply_value(&mut page, &proposal.target, &proposal.after, &f)?;
        let next = self.latest_revision(id)?.map_or(1, |r| r.number + 1);
        page.overrides.push(FieldOverride {
            field: proposal.target.clone(),
            before: proposal.before.clone(),
            after: proposal.after.clone(),
            basis: Source {
                kind: SourceKind::Engineer,
                reference: by.to_owned(),
                note: Some(format!("采纳建议 {}：{}", proposal.id, proposal.rationale)),
            },
            revision: next,
        });
        let mut project = self.project(id)?;
        mark_operation_edited(&mut project, &page.operation_id);
        proposal.state = ProposalState::Accepted {
            by: by.to_owned(),
            at: now()?,
        };
        let writer = Actor::Engineer {
            name: Some(by.to_owned()),
        };
        let tx = self.db.transaction()?;
        save_page(&tx, id, &page, &writer, None, None)?;
        save_project(&tx, &project)?;
        update_proposal(&tx, id, &proposal)?;
        tx.commit()?;
        Ok(proposal)
    }

    pub fn reject_proposal(
        &self,
        id: &str,
        proposal_id: &str,
        by: &str,
        reason: Option<&str>,
    ) -> Result<Proposal> {
        let by = by.trim();
        if by.is_empty() {
            return Err(StoreError::Invalid("请填写处理人姓名".into()));
        }
        let mut proposal = self.open_proposal(id, proposal_id)?;
        proposal.state = ProposalState::Rejected {
            by: by.to_owned(),
            at: now()?,
            reason: reason
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(str::to_owned),
        };
        update_proposal(&self.db, id, &proposal)?;
        Ok(proposal)
    }
}

fn update_proposal(db: &rusqlite::Connection, id: &str, proposal: &Proposal) -> Result<()> {
    db.execute(
        "UPDATE proposals SET body = ?3 WHERE project_id = ?1 AND id = ?2",
        params![id, proposal.id, to_json(proposal)?],
    )?;
    Ok(())
}
