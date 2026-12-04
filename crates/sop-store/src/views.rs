//! 将渲染好的图片和 CAD 配方一起挂到工序页。

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};

use rusqlite::{Transaction, TransactionBehavior};
use sop_model::{Actor, Callout, Page, Panel, Rect, View, ViewSource};
use sop_writer::template::{CALLOUT_PREFIX, PANEL_PREFIX};
use tempfile::NamedTempFile;

use crate::error::{Result, StoreError, io_at};
use crate::review::mark_operation_edited;
use crate::store::{Store, save_page, save_project, sha256_hex};

/// 一张已渲染的工序图及其版面和标注。图与项目视图使用同一个 ID。
pub struct RenderedPanel {
    pub view: View,
    pub rect: Rect,
    pub callouts: Vec<Callout>,
    pub png: Vec<u8>,
}

impl Store {
    /// 更新视图和工序页。同 ID 的面板原位替换，旧图片留给历史修订。
    pub fn attach_view(
        &mut self,
        id: &str,
        page_id: &str,
        rendered: RenderedPanel,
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
        let mut project = self.project(id)?;
        let mut page = self.page(id, page_id)?;
        let view_id = &view.id;
        let existing_view = project.views.iter_mut().find(|entry| &entry.id == view_id);
        if existing_view.is_some()
            && self.pages(id)?.iter().any(|other| {
                other
                    .panels
                    .iter()
                    .any(|p| &p.view_id == view_id && (other.id != page_id || &p.id != view_id))
            })
        {
            return Err(StoreError::Conflict(format!(
                "视图 {view_id} 已被其他面板引用"
            )));
        }

        let sha = sha256_hex(&png);
        let image = format!("media/{}.png", &sha[..16]);
        let panel = Panel {
            id: view_id.clone(),
            view_id: view_id.clone(),
            image: image.clone(),
            rect,
        };
        let mut shape_ids: BTreeSet<_> = page
            .panels
            .iter()
            .filter(|entry| &entry.id != view_id)
            .map(|entry| entry.id.as_str())
            .chain(
                page.callouts
                    .iter()
                    .filter(|entry| &entry.panel_id != view_id)
                    .map(|entry| entry.id.as_str()),
            )
            .collect();
        if !shape_ids.insert(view_id) {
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
            callout.panel_id.clone_from(view_id);
        }

        let existing_panel = page.panels.iter_mut().find(|entry| &entry.id == view_id);
        let existing_callouts = page
            .callouts
            .iter()
            .filter(|entry| &entry.panel_id == view_id);
        if existing_view.as_deref() != Some(&view)
            || existing_panel.as_deref() != Some(&panel)
            || !existing_callouts.eq(callouts.iter())
        {
            match existing_panel {
                Some(existing) => *existing = panel,
                None => page.panels.push(panel),
            }
            page.callouts.retain(|entry| &entry.panel_id != view_id);
            page.callouts.extend(callouts);
            match existing_view {
                Some(existing) => *existing = view,
                None => project.views.push(view),
            }
            mark_operation_edited(&mut project, &page.operation_id);
            save_project(&tx, &project)?;
            save_page(&tx, id, &page, &Actor::Studio, None, None)?;
        }
        // 先发布不可变图片再提交引用，失败时页面和视图仍指向原来的图片。
        self.store_panel_png(id, &image, &png)?;
        tx.commit()?;
        Ok(page)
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
