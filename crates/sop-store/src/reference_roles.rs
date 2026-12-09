//! 原件工作表的本机人工用途。用途单独记账；原件与版式草稿均不重写。

use std::collections::BTreeMap;

use rusqlite::{Connection, TransactionBehavior, params};
use sop_model::{
    EditReferenceRole, LayoutDraft, ReferenceRoleCatalog, ReferenceRoleChange,
    ReferenceRoleDecision, ReferenceRoleSheet, ReferenceSheetClassification, RegisterReferenceRole,
    SheetKind, WorkbookSheetIdentity,
};
use sop_writer::SourceBook;

use crate::error::{Result, StoreError};
use crate::review::required;
use crate::store::{Store, from_json, now, to_json};

const STALE_SHEET: &str = "参考原件或工作表已变化，请重新预览";

impl Store {
    fn reference_role_book(&self, id: &str) -> Result<(LayoutDraft, SourceBook)> {
        let draft = self.layout_draft(id)?;
        let book = SourceBook::open(&self.draft_source(&draft)?)
            .map_err(|_| StoreError::Invalid("参考工作簿无法打开".into()))?;
        Ok((draft, book))
    }

    /// 只读原书中的角色声明和本机登记。
    pub fn reference_role_catalog(&self, id: &str) -> Result<ReferenceRoleCatalog> {
        let (draft, book) = self.reference_role_book(id)?;
        let digest = &draft.source.sha256;
        let mut decisions = role_decisions(&self.db, id, digest)?;
        let sheets = book
            .sheets()
            .iter()
            .enumerate()
            .map(|(index, sheet)| {
                let sheet_index = u32::try_from(index)
                    .map_err(|_| StoreError::Invalid("参考工作簿工作表过多".into()))?;
                let identity = WorkbookSheetIdentity {
                    workbook_sha256: digest.clone(),
                    sheet_index,
                    sheet_name: sheet.name.clone(),
                };
                let decision = decisions
                    .remove(&sheet_index)
                    .filter(|d| d.identity == identity);
                Ok(ReferenceRoleSheet {
                    source_classification: book.reference_classification(&sheet.name),
                    identity,
                    hidden: sheet.hidden,
                    decision,
                })
            })
            .collect::<Result<_>>()?;
        Ok(ReferenceRoleCatalog {
            workbook_sha256: digest.clone(),
            sheets,
        })
    }

    /// 明确登记一个已知身份的工作表。重复登记不能覆盖此前的人工决定。
    pub fn register_reference_role(
        &mut self,
        id: &str,
        input: RegisterReferenceRole,
    ) -> Result<ReferenceRoleDecision> {
        let (draft, book) = self.reference_role_book(id)?;
        verify_sheet(&draft, &book, &input.identity)?;
        let by = required(&input.by, "登记人")?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let latest = role_decisions(&tx, id, &draft.source.sha256)?;
        if latest.contains_key(&input.identity.sheet_index) {
            return Err(StoreError::Conflict("该工作表已有人工用途登记".into()));
        }
        let decision = record_role(&tx, id, input.identity, Some(input.sheet_kind), None, &by)?;
        tx.commit()?;
        Ok(decision)
    }

    /// 历史不覆写，撤销只结束本机用途，不改变原件声明。
    pub fn reference_role_history(
        &self,
        id: &str,
        index: u32,
    ) -> Result<Vec<ReferenceRoleDecision>> {
        let (draft, book) = self.reference_role_book(id)?;
        let entry = book
            .sheets()
            .get(index as usize)
            .ok_or_else(|| StoreError::NotFound("参考工作表".into()))?;
        let mut history = role_history(&self.db, id, &draft.source.sha256, Some(index))?;
        history.retain(|decision| decision.identity.sheet_name == entry.name);
        Ok(history)
    }

    pub fn edit_reference_role(
        &mut self,
        id: &str,
        input: EditReferenceRole,
    ) -> Result<ReferenceRoleDecision> {
        let (draft, book) = self.reference_role_book(id)?;
        verify_sheet(&draft, &book, &input.identity)?;
        let by = required(&input.by, "登记人")?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let latest = role_decisions(&tx, id, &draft.source.sha256)?;
        let current = latest
            .get(&input.identity.sheet_index)
            .filter(|current| {
                current.identity == input.identity
                    && current.decision_id == input.expected_decision_id
            })
            .ok_or_else(|| StoreError::Conflict("用途登记已变更，请刷新后再改".into()))?;
        let (kind, parent) = match input.change {
            ReferenceRoleChange::Set {
                sheet_kind: SheetKind::Continuation,
                parent_sheet: Some(parent),
            } => {
                verify_sheet(&draft, &book, &parent)?;
                if parent == input.identity || !confirmed_parent(&book, &latest, &parent) {
                    return Err(StoreError::Invalid(
                        "续页须关联本参考书中已人工确认的可见工序页".into(),
                    ));
                }
                (Some(SheetKind::Continuation), Some(parent))
            }
            ReferenceRoleChange::Set {
                sheet_kind: SheetKind::Continuation,
                parent_sheet: None,
            } => {
                return Err(StoreError::Invalid(
                    "请为续页明确选择一张已确认的工序主页".into(),
                ));
            }
            ReferenceRoleChange::Set {
                parent_sheet: Some(_),
                ..
            } => {
                return Err(StoreError::Invalid("只有续页允许登记主页".into()));
            }
            ReferenceRoleChange::Set {
                sheet_kind,
                parent_sheet: None,
            } => (Some(sheet_kind), None),
            ReferenceRoleChange::Revoke if current.sheet_kind.is_some() => (None, None),
            ReferenceRoleChange::Revoke => {
                return Err(StoreError::Conflict("该用途登记已经撤销".into()));
            }
        };
        if kind != Some(SheetKind::Operation)
            && latest.values().any(|d| {
                d.sheet_kind == Some(SheetKind::Continuation)
                    && d.parent_sheet.as_ref() == Some(&input.identity)
            })
        {
            return Err(StoreError::Conflict(
                "请先更正或撤销仍关联这张工序主页的续页登记".into(),
            ));
        }
        let decision = record_role(&tx, id, input.identity, kind, parent, &by)?;
        tx.commit()?;
        Ok(decision)
    }

    pub(crate) fn reviewed_reference_book(&self, draft: &LayoutDraft) -> Result<SourceBook> {
        let book = SourceBook::open(&self.draft_source(draft)?)
            .map_err(|_| StoreError::Invalid("参考工作簿无法打开".into()))?;
        let roles = role_decisions(&self.db, &draft.id, &draft.source.sha256)?
            .into_values()
            .filter_map(|decision| {
                let sheet = book.sheets().get(decision.identity.sheet_index as usize)?;
                (sheet.name == decision.identity.sheet_name)
                    .then_some((decision.identity.sheet_name, decision.sheet_kind))
            })
            .collect();
        Ok(book.with_reviewed_reference_roles(roles))
    }
}

fn confirmed_parent(
    book: &SourceBook,
    latest: &BTreeMap<u32, ReferenceRoleDecision>,
    identity: &WorkbookSheetIdentity,
) -> bool {
    book.sheets()
        .get(identity.sheet_index as usize)
        .is_some_and(|sheet| !sheet.hidden)
        && latest
            .get(&identity.sheet_index)
            .is_some_and(|d| d.identity == *identity && d.sheet_kind == Some(SheetKind::Operation))
        && matches!(
            book.reference_classification(&identity.sheet_name),
            ReferenceSheetClassification::NotDeclared
                | ReferenceSheetClassification::Declared {
                    sheet_kind: SheetKind::Operation
                }
        )
}

fn verify_sheet(
    draft: &LayoutDraft,
    book: &SourceBook,
    identity: &WorkbookSheetIdentity,
) -> Result<()> {
    if draft.source.sha256 != identity.workbook_sha256
        || book
            .sheets()
            .get(identity.sheet_index as usize)
            .is_none_or(|entry| entry.name != identity.sheet_name)
        || book
            .sheets()
            .iter()
            .filter(|entry| entry.name == identity.sheet_name)
            .count()
            != 1
    {
        return Err(StoreError::Conflict(STALE_SHEET.into()));
    }
    book.sheet_xml(&identity.sheet_name)
        .map_err(|_| StoreError::Invalid("该参考表不是可读的工作表".into()))?;
    Ok(())
}

fn role_decisions(
    db: &Connection,
    id: &str,
    digest: &str,
) -> Result<BTreeMap<u32, ReferenceRoleDecision>> {
    Ok(role_history(db, id, digest, None)?
        .into_iter()
        .map(|decision| (decision.identity.sheet_index, decision))
        .collect())
}

fn role_history(
    db: &Connection,
    id: &str,
    digest: &str,
    index: Option<u32>,
) -> Result<Vec<ReferenceRoleDecision>> {
    let mut stmt = db.prepare(
        "SELECT d.id, d.sheet_index, d.sheet_name, d.sheet_kind, d.decided_by, d.decided_at,
                p.sheet_index, p.sheet_name
         FROM reference_sheet_roles d LEFT JOIN reference_sheet_role_parents p ON p.decision_id = d.id
         WHERE d.draft_id = ?1 AND d.workbook_sha256 = ?2 AND (?3 IS NULL OR d.sheet_index = ?3)
         ORDER BY d.id",
    )?;
    let mut rows = stmt.query(params![id, digest, index])?;
    let mut history = Vec::new();
    while let Some(row) = rows.next()? {
        let raw: Option<String> = row.get(3)?;
        let parent_sheet = match row.get::<_, Option<u32>>(6)? {
            Some(sheet_index) => Some(WorkbookSheetIdentity {
                workbook_sha256: digest.into(),
                sheet_index,
                sheet_name: row.get(7)?,
            }),
            None => None,
        };
        history.push(ReferenceRoleDecision {
            decision_id: row.get(0)?,
            identity: WorkbookSheetIdentity {
                workbook_sha256: digest.into(),
                sheet_index: row.get(1)?,
                sheet_name: row.get(2)?,
            },
            sheet_kind: raw.as_deref().map(from_json).transpose()?,
            parent_sheet,
            by: row.get(4)?,
            at: row.get(5)?,
        });
    }
    Ok(history)
}

fn record_role(
    db: &Connection,
    id: &str,
    identity: WorkbookSheetIdentity,
    kind: Option<SheetKind>,
    parent: Option<WorkbookSheetIdentity>,
    by: &str,
) -> Result<ReferenceRoleDecision> {
    let at = now()?;
    let serialized = kind.as_ref().map(to_json).transpose()?;
    db.execute(
        "INSERT INTO reference_sheet_roles (
            draft_id, workbook_sha256, sheet_index, sheet_name, sheet_kind, decided_by, decided_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            id,
            identity.workbook_sha256,
            identity.sheet_index,
            identity.sheet_name,
            serialized,
            by,
            at
        ],
    )?;
    let decision_id = u32::try_from(db.last_insert_rowid())
        .map_err(|_| StoreError::Integrity("参考页登记编号无效".into()))?;
    if let Some(parent) = &parent {
        db.execute(
            "INSERT INTO reference_sheet_role_parents (decision_id, sheet_index, sheet_name) VALUES (?1, ?2, ?3)",
            params![decision_id, parent.sheet_index, parent.sheet_name],
        )?;
    }
    Ok(ReferenceRoleDecision {
        decision_id,
        identity,
        sheet_kind: kind,
        parent_sheet: parent,
        by: by.to_owned(),
        at,
    })
}
