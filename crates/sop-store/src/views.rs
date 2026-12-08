//! 将渲染好的图片和 CAD 配方一起挂到工序页。

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sop_model::{
    Actor, Callout, EventBody, FieldRef, Page, PageWrite, Panel, Project, Rect, Source,
    SubAgentScope, SubAgentState, TurnOutcome, View, ViewSource, WriteState,
};
use sop_writer::template::{CALLOUT_PREFIX, PANEL_PREFIX};
use tempfile::NamedTempFile;

use crate::chat::push_event;
use crate::error::{Result, StoreError, io_at};
use crate::review::{mark_operation_edited, required};
use crate::store::{
    Store, from_json, now, page_conflict, save_page, save_project, sha256_hex, to_json, uint,
};

const PANEL_ARCHIVE_DIR: &str = "media/";
const PANEL_ARCHIVE_SUFFIX: &str = ".png";
const PANEL_DIGEST_LEN: usize = 16;

/// 不把普通旧照片的文件名当成内容摘要。
pub(crate) fn panel_archive_digest(image: &str) -> Option<&str> {
    let prefix = image
        .strip_prefix(PANEL_ARCHIVE_DIR)?
        .strip_suffix(PANEL_ARCHIVE_SUFFIX)?;
    (prefix.len() == PANEL_DIGEST_LEN
        && prefix
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
    .then_some(prefix)
}

/// 一张已渲染的工序图及其版面和标注。图与项目视图使用同一个 ID。
pub struct RenderedPanel {
    pub view: View,
    pub rect: Rect,
    pub callouts: Vec<Callout>,
    pub png: Vec<u8>,
}

/// Agent 提交图位草稿时所依据的页面版本以及出处。
pub struct RenderDraft {
    pub turn_id: String,
    pub actor: Actor,
    pub base_version: u64,
    pub rationale: String,
    pub sources: Vec<Source>,
    pub step_sha256: String,
}

#[derive(Clone, Deserialize, Serialize)]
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

    fn apply(self, project: &mut Project, page: &mut Page, id: &str) {
        replace(&mut project.views, |v| v.id == id, self.view);
        replace(&mut page.panels, |p| p.id == id, self.panel);
        page.callouts.retain(|c| c.panel_id != id);
        page.callouts.extend(self.callouts);
    }

    fn is_current(&self, project: &Project, page: &Page, id: &str) -> bool {
        // 标注文字可以独立裁定；判断是否已替换图需要同时比较配方和图片。
        page.panels.iter().find(|p| p.id == id) == self.panel.as_ref()
            && project.views.iter().find(|v| v.id == id) == self.view.as_ref()
    }
}

#[derive(Clone, Deserialize, Serialize)]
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
        self.attach_views(id, page_id, vec![rendered], None)
    }

    /// 同一委托的所有图一起挂到工序页；Agent 图位与草稿记录同一事务提交。
    pub fn attach_views(
        &mut self,
        id: &str,
        page_id: &str,
        rendered: Vec<RenderedPanel>,
        draft: Option<&RenderDraft>,
    ) -> Result<Page> {
        self.attach_checked_views(id, page_id, rendered, draft, None)
    }

    /// 渲染发生在事务外；工序页和待确认图位必须在发布时仍允许写入。
    pub fn attach_checked_views(
        &mut self,
        id: &str,
        page_id: &str,
        rendered: Vec<RenderedPanel>,
        draft: Option<&RenderDraft>,
        expected_version: Option<u64>,
    ) -> Result<Page> {
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let mut project = self.project(id)?;
        let current = self.versioned_page(id, page_id)?;
        if expected_version.is_some_and(|version| version != current.version) {
            return Err(page_conflict(&tx, id, page_id)?);
        }
        let mut page = current.page;
        let mut next = 0;
        let conversation = if let Some(draft) = draft {
            if current.version != draft.base_version {
                return Err(page_conflict(&tx, id, page_id)?);
            }
            let turn = self.turn(&draft.turn_id)?;
            let cid = turn.conversation_id;
            if !matches!(turn.outcome, None | Some(TurnOutcome::Completed))
                || self.conversation(&cid)?.project_id.as_deref() != Some(id)
            {
                return Err(StoreError::Conflict(
                    "出图所属对话已停止、失败或项目已变更".into(),
                ));
            }
            match &draft.actor {
                Actor::Agent { model } if *model == turn.model => {}
                Actor::SubAgent { agent_id } => {
                    let sub = self
                        .events(&cid, 0)?
                        .into_iter()
                        .rev()
                        .find_map(|e| match e.body {
                            EventBody::SubAgent { agent }
                                if agent.id == *agent_id && agent.turn_id == turn.id =>
                            {
                                Some(agent)
                            }
                            _ => None,
                        });
                    if !sub.is_some_and(|agent| {
                        matches!(agent.state, SubAgentState::Running | SubAgentState::Completed { .. })
                            && matches!(agent.scope, SubAgentScope::Draft { operation_ids } if operation_ids.contains(&page.operation_id))
                    }) {
                        return Err(StoreError::Conflict("出图所属子 Agent 已停用或不负责本工序".into()));
                    }
                }
                _ => return Err(StoreError::Invalid("图位草稿缺少有效的执行者".into())),
            }
            required(&draft.rationale, "出图用途")?;
            next = uint(tx.query_row(
                "SELECT COUNT(*) FROM page_writes WHERE project_id = ?1",
                [id],
                |r| r.get(0),
            )?)? + 1;
            Some(cid)
        } else {
            let pending = self.page_drafts(id, page_id)?;
            if pending.iter().any(|write| {
                matches!(&write.target, FieldRef::Panel { id } if rendered.iter().any(|panel| panel.view.id == *id))
            }) {
                return Err(StoreError::Conflict("图位有待确认的 Agent 配图，请先确认或撤回".into()));
            }
            None
        };
        let pages = self.pages(id)?;
        let mut changed = false;
        let mut seen = BTreeSet::new();
        for RenderedPanel {
            view,
            rect,
            mut callouts,
            png,
        } in rendered
        {
            let view_id = view.id.clone();
            if !view_id.starts_with(PANEL_PREFIX) {
                return Err(StoreError::Invalid(format!(
                    "工序图编号 {view_id} 必须以 {PANEL_PREFIX} 开头"
                )));
            }
            if !seen.insert(view_id.clone()) {
                return Err(StoreError::Invalid(format!("工序图编号 {view_id} 重复")));
            }
            if !matches!(&view.source, ViewSource::Cad { .. }) {
                return Err(StoreError::Invalid("工序图必须带有 CAD 配方".into()));
            }
            if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
                return Err(StoreError::Invalid("工序图不是 PNG 文件".into()));
            }
            if pages.iter().any(|other| {
                other
                    .panels
                    .iter()
                    .any(|p| p.view_id == view_id && (other.id != page_id || p.id != view_id))
            }) {
                return Err(StoreError::Conflict(format!(
                    "视图 {view_id} 已被其他面板引用"
                )));
            }
            let before = PanelSnapshot::read(&project, &page, &view_id);
            let mut shape_ids: BTreeSet<_> = page
                .panels
                .iter()
                .filter(|p| p.id != view_id)
                .map(|p| p.id.as_str())
                .chain(
                    page.callouts
                        .iter()
                        .filter(|c| c.panel_id != view_id)
                        .map(|c| c.id.as_str()),
                )
                .collect();
            if !shape_ids.insert(&view_id) {
                return Err(StoreError::Conflict(format!(
                    "工序页 {page_id} 的图形编号 {view_id} 已被使用"
                )));
            }
            for callout in &mut callouts {
                if !callout.id.starts_with(CALLOUT_PREFIX) {
                    return Err(StoreError::Invalid(format!(
                        "标注编号 {} 必须以 {CALLOUT_PREFIX} 开头",
                        callout.id
                    )));
                }
                if !shape_ids.insert(&callout.id) {
                    return Err(StoreError::Invalid(format!(
                        "工序页 {page_id} 的图形编号 {} 重复",
                        callout.id
                    )));
                }
                callout.panel_id.clone_from(&view_id);
            }
            let sha = sha256_hex(&png);
            let prefix = &sha[..PANEL_DIGEST_LEN];
            let image = format!("{PANEL_ARCHIVE_DIR}{prefix}{PANEL_ARCHIVE_SUFFIX}");
            let after = PanelSnapshot {
                panel: Some(Panel {
                    id: view_id.clone(),
                    view_id: view_id.clone(),
                    image: image.clone(),
                    rect,
                }),
                view: Some(view),
                callouts,
            };
            // 不可变图片先发布，SQL 回滚后不会有失效的引用。
            self.store_panel_png(id, &image, &png)?;
            if after.is_current(&project, &page, &view_id) && after.callouts == before.callouts {
                continue;
            }
            if let (Some(draft), Some(cid)) = (draft, &conversation) {
                let write = PageWrite {
                    id: format!("W{next}"),
                    project_id: id.to_owned(),
                    page_id: page_id.to_owned(),
                    turn_id: draft.turn_id.clone(),
                    actor: draft.actor.clone(),
                    target: FieldRef::Panel {
                        id: view_id.clone(),
                    },
                    before: before.image(),
                    after: image,
                    rationale: draft.rationale.clone(),
                    sources: draft.sources.clone(),
                    base_version: draft.base_version,
                    at: now()?,
                    state: WriteState::Draft,
                };
                tx.execute(
                    "INSERT INTO page_writes (project_id, id, page_id, turn_id, state, body)
                     VALUES (?1, ?2, ?3, ?4, 'draft', ?5)",
                    params![id, write.id, page_id, draft.turn_id, to_json(&write)?],
                )?;
                tx.execute(
                    "INSERT INTO panel_writes (project_id, id, body) VALUES (?1, ?2, ?3)",
                    params![
                        id,
                        write.id,
                        to_json(&PanelChange {
                            before,
                            after: after.clone()
                        })?
                    ],
                )?;
                push_event(
                    &tx,
                    cid,
                    Some(&draft.turn_id),
                    &draft.actor,
                    EventBody::Write { write },
                )?;
                next += 1;
            }
            after.apply(&mut project, &mut page, &view_id);
            changed = true;
        }
        if changed {
            mark_operation_edited(&mut project, &page.operation_id);
            save_project(&tx, &project)?;
            save_page(
                &tx,
                id,
                &page,
                draft.map_or(&Actor::Studio, |d| &d.actor),
                draft.map(|d| d.turn_id.as_str()),
                draft.map(|d| d.base_version),
            )?;
        }
        tx.commit()?;
        Ok(page)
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
        let body = body
            .ok_or_else(|| StoreError::Integrity(format!("图位草稿 {} 缺少前后版本", write.id)))?;
        from_json(&body)
    }

    pub(crate) fn panel_draft_is_current(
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

    pub(crate) fn restore_panel_draft(
        &self,
        write: &PageWrite,
        project: &mut Project,
        page: &mut Page,
    ) -> Result<bool> {
        let FieldRef::Panel { id } = &write.target else {
            return Ok(false);
        };
        let PanelChange { before, after } = self.panel_change(write)?;
        if !after.is_current(project, page, id) {
            return Ok(false);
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
