//! 将渲染好的图片和 CAD 配方一起挂到工序页。Agent 出的图同时记成该页的草稿。

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sop_model::{
    Actor, Callout, EventBody, FieldRef, Page, PageWrite, Panel, Project, Rect, Source,
    TurnOutcome, View, ViewSource, WriteState,
};
use sop_writer::template::{CALLOUT_PREFIX, PANEL_PREFIX};
use tempfile::NamedTempFile;

use crate::chat::push_event;
use crate::error::{Result, StoreError, io_at};
use crate::review::{mark_operation_edited, required};
use crate::store::{Store, from_json, now, save_page, save_project, sha256_hex, to_json, uint};

/// 一张已渲染的工序图及其版面和标注。图与项目视图使用同一个 ID。
pub struct RenderedPanel {
    pub view: View,
    pub rect: Rect,
    pub callouts: Vec<Callout>,
    pub png: Vec<u8>,
}

/// Agent 在一轮里出的图：挂图时记成草稿的执行者、轮次、理由和出处。
pub struct RenderDraft {
    pub turn_id: String,
    pub actor: Actor,
    /// 这张图要让操作员看清什么。
    pub rationale: String,
    pub sources: Vec<Source>,
}

/// 一个图位上的图、配方和标注；撤回草稿时整体换回挂图前的样子。
#[derive(Clone, PartialEq, Deserialize, Serialize)]
struct PanelSnapshot {
    panel: Option<Panel>,
    view: Option<View>,
    callouts: Vec<Callout>,
}

impl PanelSnapshot {
    fn read(project: &Project, page: &Page, id: &str) -> Self {
        Self {
            panel: page.panels.iter().find(|p| p.id == id).cloned(),
            view: project.views.iter().find(|v| v.id == id).cloned(),
            callouts: page
                .callouts
                .iter()
                .filter(|c| c.panel_id == id)
                .cloned()
                .collect(),
        }
    }

    fn image(&self) -> String {
        self.panel
            .as_ref()
            .map(|p| p.image.clone())
            .unwrap_or_default()
    }

    /// 图和配方还是这一版；标注文字可以单独改，不算换了图。
    fn is_current(&self, project: &Project, page: &Page, id: &str) -> bool {
        page.panels.iter().find(|p| p.id == id) == self.panel.as_ref()
            && project.views.iter().find(|v| v.id == id) == self.view.as_ref()
    }

    fn apply(self, project: &mut Project, page: &mut Page, id: &str) {
        replace(&mut project.views, |v| v.id == id, self.view);
        replace(&mut page.panels, |p| p.id == id, self.panel);
        page.callouts.retain(|c| c.panel_id != id);
        page.callouts.extend(self.callouts);
    }
}

#[derive(Deserialize, Serialize)]
struct PanelChange {
    before: PanelSnapshot,
    after: PanelSnapshot,
}

fn replace<T>(items: &mut Vec<T>, at: impl Fn(&T) -> bool, value: Option<T>) {
    match (items.iter().position(at), value) {
        (Some(i), Some(v)) => items[i] = v,
        (Some(i), None) => {
            items.remove(i);
        }
        (None, Some(v)) => items.push(v),
        (None, None) => {}
    }
}

impl Store {
    /// 更新视图和工序页。同 ID 的面板原位替换，旧图片留给历史修订。
    pub fn attach_view(
        &mut self,
        id: &str,
        page_id: &str,
        rendered: RenderedPanel,
    ) -> Result<Page> {
        self.attach(id, page_id, rendered, None)
    }

    /// 挂 Agent 出的图，同时给这一页记一条图位草稿：署名前要工程师确认，撤回时换回原图。
    /// 这一轮已停止或失败，或对话不归这个项目时不挂。
    pub fn attach_view_draft(
        &mut self,
        id: &str,
        page_id: &str,
        rendered: RenderedPanel,
        draft: &RenderDraft,
    ) -> Result<Page> {
        self.attach(id, page_id, rendered, Some(draft))
    }

    fn attach(
        &mut self,
        id: &str,
        page_id: &str,
        rendered: RenderedPanel,
        draft: Option<&RenderDraft>,
    ) -> Result<Page> {
        let RenderedPanel {
            view,
            rect,
            mut callouts,
            png,
        } = rendered;
        if !view.id.starts_with(PANEL_PREFIX) {
            return Err(StoreError::Invalid(format!(
                "工序图编号 {} 必须以 {PANEL_PREFIX} 开头",
                view.id
            )));
        }
        if !matches!(&view.source, ViewSource::Cad { .. }) {
            return Err(StoreError::Invalid("工序图必须带有 CAD 配方".into()));
        }
        if let Some(callout) = callouts
            .iter()
            .find(|entry| !entry.id.starts_with(CALLOUT_PREFIX))
        {
            return Err(StoreError::Invalid(format!(
                "标注编号 {} 必须以 {CALLOUT_PREFIX} 开头",
                callout.id
            )));
        }
        if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(StoreError::Invalid("工序图不是 PNG 文件".into()));
        }

        // 先占写锁再读，渲染期间对配方或其他图的改动不会被旧快照覆盖。
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let conversation = draft.map(|d| self.draft_conversation(id, d)).transpose()?;
        let mut project = self.project(id)?;
        let current = self.versioned_page(id, page_id)?;
        let mut page = current.page;
        let view_id = view.id.clone();
        let existing_view = project.views.iter().find(|entry| entry.id == view_id);
        if existing_view.is_some()
            && self.pages(id)?.iter().any(|other| {
                other
                    .panels
                    .iter()
                    .any(|p| p.view_id == view_id && (other.id != page_id || p.id != view_id))
            })
        {
            return Err(StoreError::Conflict(format!(
                "视图 {view_id} 已被其他面板引用"
            )));
        }

        let sha = sha256_hex(&png);
        let prefix = &sha[..Panel::ARCHIVED_PNG_DIGEST_LEN];
        let image = format!(
            "{}{prefix}{}",
            Panel::ARCHIVED_PNG_DIRECTORY,
            Panel::ARCHIVED_PNG_EXTENSION
        );
        let panel = Panel {
            id: view_id.clone(),
            view_id: view_id.clone(),
            image: image.clone(),
            rect,
        };
        // 新图撤下同一图位里被它覆盖的旧图（整图与分格）。
        let covered: Vec<String> = page
            .panels
            .iter()
            .filter(|entry| entry.id != view_id && covers(page_id, entry, &panel))
            .map(|entry| entry.id.clone())
            .collect();
        let replaced =
            |panel_id: &str| panel_id == view_id || covered.iter().any(|c| c == panel_id);
        let mut shape_ids: BTreeSet<_> = page
            .panels
            .iter()
            .filter(|entry| !replaced(&entry.id))
            .map(|entry| entry.id.as_str())
            .chain(
                page.callouts
                    .iter()
                    .filter(|entry| !replaced(&entry.panel_id))
                    .map(|entry| entry.id.as_str()),
            )
            .collect();
        if !shape_ids.insert(&view_id) {
            return Err(StoreError::Conflict(format!(
                "工序页 {page_id} 的图形编号 {view_id} 已被使用"
            )));
        }
        for callout in &mut callouts {
            if !shape_ids.insert(&callout.id) {
                return Err(StoreError::Invalid(format!(
                    "工序页 {page_id} 的图形编号 {} 重复",
                    callout.id
                )));
            }
            callout.panel_id.clone_from(&view_id);
        }

        let existing_panel = page.panels.iter().find(|entry| entry.id == view_id);
        let existing_callouts = page
            .callouts
            .iter()
            .filter(|entry| entry.panel_id == view_id);
        if existing_view != Some(&view)
            || existing_panel != Some(&panel)
            || !existing_callouts.eq(callouts.iter())
            || !covered.is_empty()
        {
            for other in &covered {
                let change = PanelChange {
                    before: PanelSnapshot::read(&project, &page, other),
                    after: PanelSnapshot {
                        panel: None,
                        view: None,
                        callouts: Vec::new(),
                    },
                };
                change.after.clone().apply(&mut project, &mut page, other);
                if let (Some(draft), Some(cid)) = (draft, &conversation) {
                    record_panel_draft(
                        &tx,
                        id,
                        page_id,
                        other,
                        cid,
                        draft,
                        current.version,
                        &change,
                    )?;
                }
            }
            let before = PanelSnapshot::read(&project, &page, &view_id);
            let after = PanelSnapshot {
                panel: Some(panel),
                view: Some(view),
                callouts,
            };
            after.clone().apply(&mut project, &mut page, &view_id);
            mark_operation_edited(&mut project, &page.operation_id);
            save_project(&tx, &project)?;
            save_page(
                &tx,
                id,
                &page,
                draft.map_or(&Actor::Studio, |d| &d.actor),
                draft.map(|d| d.turn_id.as_str()),
                None,
            )?;
            if let (Some(draft), Some(cid)) = (draft, &conversation) {
                let change = PanelChange { before, after };
                record_panel_draft(
                    &tx,
                    id,
                    page_id,
                    &view_id,
                    cid,
                    draft,
                    current.version,
                    &change,
                )?;
            }
        }
        // 先发布不可变图片再提交引用，失败时页面和视图仍指向原来的图片。
        self.store_panel_png(id, &image, &png)?;
        tx.commit()?;
        Ok(page)
    }

    /// Agent 出图所在的对话；这一轮已停止或失败、对话不归这个项目时拒绝。
    fn draft_conversation(&self, id: &str, draft: &RenderDraft) -> Result<String> {
        required(&draft.rationale, "出图用途")?;
        let turn = self.turn(&draft.turn_id)?;
        if self.turn_stop_requested(&draft.turn_id)?
            || matches!(
                turn.outcome,
                Some(TurnOutcome::Stopped | TurnOutcome::Failed { .. })
            )
        {
            return Err(StoreError::Conflict(format!(
                "第 {} 轮已停止或失败，这张图不再挂到页上",
                turn.seq
            )));
        }
        if self
            .conversation(&turn.conversation_id)?
            .project_id
            .as_deref()
            != Some(id)
        {
            return Err(StoreError::Invalid(format!(
                "对话 {} 没有归到项目 {id}",
                turn.conversation_id
            )));
        }
        Ok(turn.conversation_id)
    }

    fn panel_change(&self, write: &PageWrite) -> Result<PanelChange> {
        let body: Option<String> = self
            .db
            .query_row(
                "SELECT body FROM panel_writes WHERE project_id = ?1 AND id = ?2",
                params![write.project_id, write.id],
                |r| r.get(0),
            )
            .optional()?;
        let body = body.ok_or_else(|| {
            StoreError::Integrity(format!("图位草稿 {} 缺少挂图前后的记录", write.id))
        })?;
        from_json(&body)
    }

    /// 图位草稿 `next` 写入前的图位正是 `prior` 挂上的样子：图、视图和标注都一样。
    pub(crate) fn panel_follows(&self, prior: &PageWrite, next: &PageWrite) -> Result<bool> {
        let (prior, next) = (
            self.panel_change(prior)?.after,
            self.panel_change(next)?.before,
        );
        Ok(prior.panel == next.panel && prior.view == next.view && prior.callouts == next.callouts)
    }

    /// 图位草稿挂上的图是否还在：之后又出过图或被撤回过就不在了。
    pub(crate) fn panel_draft_holds(
        &self,
        write: &PageWrite,
        project: &Project,
        page: &Page,
    ) -> Result<bool> {
        let FieldRef::Panel { id } = &write.target else {
            return Ok(false);
        };
        Ok(self
            .panel_change(write)?
            .after
            .is_current(project, page, id))
    }

    /// 撤回一条图位草稿：它挂上的图还在时换回 `origin` 挂图前的样子，返回是否改了页。
    /// `origin` 是要退回到的那次写入：前面被撤回的草稿挂的图不会再挂回来。
    pub(crate) fn revert_panel_draft(
        &self,
        write: &PageWrite,
        origin: &PageWrite,
        project: &mut Project,
        page: &mut Page,
    ) -> Result<bool> {
        let FieldRef::Panel { id } = &write.target else {
            return Ok(false);
        };
        if !self
            .panel_change(write)?
            .after
            .is_current(project, page, id)
        {
            return Ok(false);
        }
        let before = self.panel_change(origin)?.before;
        // 被新图撤下的图要挂回的地方已有别的图时不挂回，免得叠在一起。挡着的是还没确认的草稿图时，
        // 先撤那张草稿，原图才放得回来，这里拒绝；挡着的是工程师出的或已确认的图，原图就不再挂回。
        if let Some(panel) = &before.panel {
            let blocking: Vec<&Panel> = page
                .panels
                .iter()
                .filter(|other| other.id != *id && covers(&page.id, other, panel))
                .collect();
            for draft in self.page_drafts(&write.project_id, &write.page_id)? {
                let FieldRef::Panel { id: target } = &draft.target else {
                    continue;
                };
                if blocking.iter().any(|other| other.id == *target)
                    && self.panel_draft_holds(&draft, project, page)?
                {
                    let turn = self.turn(&draft.turn_id)?;
                    let title = self.conversation(&turn.conversation_id)?.title;
                    return Err(StoreError::Conflict(format!(
                        "工序页 {} 的图 {id} 要挂回的位置被对话「{title}」第 {} 轮的草稿图 {target} 占着，请先撤回那一轮，或撤回整页草稿",
                        page.id, turn.seq
                    )));
                }
            }
            if !blocking.is_empty() {
                return Ok(false);
            }
        }
        before.apply(project, page, id);
        Ok(true)
    }

    fn store_panel_png(&self, id: &str, image: &str, png: &[u8]) -> Result<()> {
        let path = self.project_file(id, image)?;
        let dir = self.project_file(id, "media")?;
        fs::create_dir_all(&dir).map_err(io_at(&dir))?;
        let mut tmp = NamedTempFile::new_in(&dir).map_err(io_at(&dir))?;
        tmp.write_all(png).map_err(io_at(tmp.path()))?;
        tmp.as_file().sync_all().map_err(io_at(tmp.path()))?;
        match tmp.persist_noclobber(&path) {
            Ok(_) => Ok(()),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
                if fs::read(&path).map_err(io_at(&path))? == png {
                    Ok(())
                } else {
                    Err(StoreError::Integrity(format!("{image} 已存在但内容不同")))
                }
            }
            Err(e) => Err(io_at(&path)(e.error)),
        }
    }
}

/// 只撤下同一物理图页、同一图位内被覆盖的图；`pN` 与图位一起匹配，分格后缀不参与。
fn covers(page_id: &str, a: &Panel, b: &Panel) -> bool {
    if sop_model::panel_figure_page(page_id, &a.id) != sop_model::panel_figure_page(page_id, &b.id)
    {
        return false;
    }
    let prefix = format!("{PANEL_PREFIX}{page_id}_");
    let slot = |panel: &Panel| {
        let place = panel.id.strip_prefix(&prefix)?;
        Some(place.split('_').next()?.to_owned())
    };
    slot(a).is_some_and(|s| slot(b) == Some(s)) && overlaps(a.rect, b.rect)
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.cx && b.x < a.x + a.cx && a.y < b.y + b.cy && b.y < a.y + a.cy
}

/// 图位草稿：页上记一条待确认的改动（前后是图片路径），另存挂图前后的整组图位内容供撤回。
#[allow(clippy::too_many_arguments)]
fn record_panel_draft(
    db: &Connection,
    id: &str,
    page_id: &str,
    panel: &str,
    cid: &str,
    draft: &RenderDraft,
    base_version: u64,
    change: &PanelChange,
) -> Result<()> {
    let count: i64 = db.query_row(
        "SELECT COUNT(*) FROM page_writes WHERE project_id = ?1",
        [id],
        |r| r.get(0),
    )?;
    let write = PageWrite {
        id: format!("W{}", uint(count)? + 1),
        project_id: id.to_owned(),
        page_id: page_id.to_owned(),
        turn_id: draft.turn_id.clone(),
        actor: draft.actor.clone(),
        target: FieldRef::Panel {
            id: panel.to_owned(),
        },
        before: change.before.image(),
        after: change.after.image(),
        rationale: draft.rationale.trim().to_owned(),
        sources: draft.sources.clone(),
        base_version,
        at: now()?,
        state: WriteState::Draft,
    };
    db.execute(
        "INSERT INTO page_writes (project_id, id, page_id, turn_id, state, body)
         VALUES (?1, ?2, ?3, ?4, 'draft', ?5)",
        params![id, write.id, page_id, draft.turn_id, to_json(&write)?],
    )?;
    db.execute(
        "INSERT INTO panel_writes (project_id, id, body) VALUES (?1, ?2, ?3)",
        params![id, write.id, to_json(change)?],
    )?;
    push_event(
        db,
        cid,
        Some(&draft.turn_id),
        &draft.actor,
        EventBody::Write { write },
    )?;
    Ok(())
}
