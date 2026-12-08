//! 原件工作表的本机人工用途。用途单独记账；原件与版式草稿均不重写。

use std::collections::BTreeMap;

use rusqlite::{Connection, TransactionBehavior, params};
use sop_model::{
    LayoutDraft, ReferenceRoleCatalog, ReferenceRoleDecision, ReferenceRoleSheet,
    RegisterReferenceRole, SheetKind, WorkbookSheetIdentity,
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
        let decision = record_role(&tx, id, input.identity, Some(input.sheet_kind), &by)?;
        tx.commit()?;
        Ok(decision)
    }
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
    let mut stmt = db.prepare(
        "SELECT id, sheet_index, sheet_name, sheet_kind, decided_by, decided_at
         FROM reference_sheet_roles WHERE draft_id = ?1 AND workbook_sha256 = ?2 ORDER BY id",
    )?;
    let mut rows = stmt.query(params![id, digest])?;
    let mut decisions = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let index = row.get(1)?;
        let raw: Option<String> = row.get(3)?;
        decisions.insert(
            index,
            ReferenceRoleDecision {
                decision_id: row.get(0)?,
                identity: WorkbookSheetIdentity {
                    workbook_sha256: digest.into(),
                    sheet_index: index,
                    sheet_name: row.get(2)?,
                },
                sheet_kind: raw.as_deref().map(from_json).transpose()?,
                by: row.get(4)?,
                at: row.get(5)?,
            },
        );
    }
    Ok(decisions)
}

fn record_role(
    db: &Connection,
    id: &str,
    identity: WorkbookSheetIdentity,
    kind: Option<SheetKind>,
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
    Ok(ReferenceRoleDecision {
        decision_id,
        identity,
        sheet_kind: kind,
        by: by.to_owned(),
        at,
    })
}
