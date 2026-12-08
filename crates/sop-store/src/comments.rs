//! 工序页评论。评论串只追加不改写，是否解决由最后一次解决或重新打开推出；
//! `comments` 表记钉的位置，`comment_entries` 的 `body` 是一条 `CommentEntry`。

use std::collections::{BTreeSet, HashMap};

use rusqlite::{Connection, params};
use sop_model::{
    Actor, Comment, CommentBody, CommentEntry, CommentState, CommentTarget, NewComment,
    RevisionGate, SignGate,
};

use crate::error::{Result, StoreError};
use crate::review::required;
use crate::store::{Store, from_json, now, sql_int, to_json, uint};

impl Store {
    /// 项目里的评论，按钉的先后；`page_id`、`state` 为空时不按它筛。
    pub fn comments(
        &self,
        id: &str,
        page_id: Option<&str>,
        state: Option<CommentState>,
    ) -> Result<Vec<Comment>> {
        self.project(id)?;
        Ok(load(&self.db, id)?
            .into_iter()
            .filter(|c| page_id.is_none_or(|p| c.page_id == p))
            .filter(|c| state.is_none_or(|s| c.state == s))
            .collect())
    }

    pub fn comment(&self, id: &str, comment_id: &str) -> Result<Comment> {
        self.comments(id, None, None)?
            .into_iter()
            .find(|c| c.id == comment_id)
            .ok_or_else(|| StoreError::NotFound(format!("评论 {comment_id}")))
    }

    /// 工程师在工序页上钉一条评论，记下这一页当时的版本。
    pub fn add_comment(&mut self, id: &str, new: NewComment) -> Result<Comment> {
        let by = required(&new.by, "评论人姓名")?;
        let text = required(&new.text, "评论内容")?;
        let current = self.versioned_page(id, &new.page_id)?;
        if let CommentTarget::Slot { slot } = new.target {
            let slots = self
                .library()?
                .layouts
                .into_iter()
                .find(|l| l.id == current.page.layout_id)
                .map_or(0, |l| l.map.panel_slots.len());
            if slot as usize >= slots {
                return Err(StoreError::Invalid(format!(
                    "版式只有 {slots} 个图位，没有第 {slot} 个"
                )));
            }
        }
        let count: i64 = self.db.query_row(
            "SELECT COUNT(*) FROM comments WHERE project_id = ?1",
            [id],
            |r| r.get(0),
        )?;
        let comment_id = format!("C{}", count + 1);
        let at = now()?;
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO comments (project_id, id, page_id, page_version, target, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                comment_id,
                new.page_id,
                sql_int(current.version)?,
                to_json(&new.target)?,
                at,
            ],
        )?;
        append(
            &tx,
            id,
            &comment_id,
            &CommentEntry {
                actor: Actor::Engineer { name: Some(by) },
                turn_id: None,
                at,
                body: CommentBody::Note {
                    text,
                    pages: Vec::new(),
                },
            },
        )?;
        tx.commit()?;
        self.comment(id, &comment_id)
    }

    /// 在未解决的评论下回复。`pages` 是回复里说明改过的草稿页，须是本项目的页。
    pub fn reply_comment(
        &self,
        id: &str,
        comment_id: &str,
        actor: &Actor,
        turn_id: Option<&str>,
        text: &str,
        pages: Vec<String>,
    ) -> Result<Comment> {
        let text = required(text, "回复内容")?;
        let comment = self.comment(id, comment_id)?;
        if comment.state != CommentState::Open {
            return Err(StoreError::Conflict(format!(
                "评论 {comment_id} 已解决，要继续讨论请工程师先重新打开"
            )));
        }
        for page_id in &pages {
            self.page(id, page_id)?;
        }
        append(
            &self.db,
            id,
            comment_id,
            &CommentEntry {
                actor: actor.clone(),
                turn_id: turn_id.map(str::to_owned),
                at: now()?,
                body: CommentBody::Note { text, pages },
            },
        )?;
        self.comment(id, comment_id)
    }

    /// 工程师把评论标为已解决。
    pub fn resolve_comment(&self, id: &str, comment_id: &str, by: &str) -> Result<Comment> {
        self.settle(
            id,
            comment_id,
            by,
            CommentState::Open,
            CommentBody::Resolved,
        )
    }

    /// 工程师重新打开已解决的评论。
    pub fn reopen_comment(&self, id: &str, comment_id: &str, by: &str) -> Result<Comment> {
        self.settle(
            id,
            comment_id,
            by,
            CommentState::Resolved,
            CommentBody::Reopened,
        )
    }

    fn settle(
        &self,
        id: &str,
        comment_id: &str,
        by: &str,
        from: CommentState,
        body: CommentBody,
    ) -> Result<Comment> {
        let by = required(by, "处理人姓名")?;
        if self.comment(id, comment_id)?.state != from {
            let now_state = match from {
                CommentState::Open => "已解决",
                CommentState::Resolved => "未解决",
            };
            return Err(StoreError::Conflict(format!(
                "评论 {comment_id} 现在是{now_state}"
            )));
        }
        append(
            &self.db,
            id,
            comment_id,
            &CommentEntry {
                actor: Actor::Engineer { name: Some(by) },
                turn_id: None,
                at: now()?,
                body,
            },
        )?;
        self.comment(id, comment_id)
    }

    /// 最新修订本可签署、但还有未解决的评论时，改记为待解决评论。
    pub(crate) fn hold_for_comments(&self, id: &str, gates: &mut [RevisionGate]) -> Result<()> {
        if let Some(latest) = gates.last_mut()
            && latest.gate == SignGate::Ready
            && !self
                .comments(id, None, Some(CommentState::Open))?
                .is_empty()
        {
            latest.gate = SignGate::OpenComments;
        }
        Ok(())
    }

    /// 还有未解决的评论时不能署名。
    pub(crate) fn no_open_comments(&self, id: &str) -> Result<()> {
        let open = self.comments(id, None, Some(CommentState::Open))?;
        if open.is_empty() {
            return Ok(());
        }
        let pages: BTreeSet<&str> = open.iter().map(|c| c.page_id.as_str()).collect();
        Err(StoreError::Conflict(format!(
            "还有 {} 条未解决的评论，在 {}",
            open.len(),
            pages.into_iter().collect::<Vec<_>>().join("、")
        )))
    }
}

fn append(db: &Connection, id: &str, comment_id: &str, entry: &CommentEntry) -> Result<()> {
    let seq: i64 = db.query_row(
        "SELECT COALESCE(MAX(seq) + 1, 0) FROM comment_entries
         WHERE project_id = ?1 AND comment_id = ?2",
        [id, comment_id],
        |r| r.get(0),
    )?;
    db.execute(
        "INSERT INTO comment_entries (project_id, comment_id, seq, body) VALUES (?1, ?2, ?3, ?4)",
        params![id, comment_id, seq, to_json(entry)?],
    )?;
    Ok(())
}

fn load(db: &Connection, id: &str) -> Result<Vec<Comment>> {
    let mut threads: HashMap<String, Vec<CommentEntry>> = HashMap::new();
    let mut stmt = db.prepare(
        "SELECT comment_id, body FROM comment_entries WHERE project_id = ?1 ORDER BY seq",
    )?;
    let rows = stmt.query_map([id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (comment_id, body) = row?;
        threads
            .entry(comment_id)
            .or_default()
            .push(from_json(&body)?);
    }
    let mut stmt = db.prepare(
        "SELECT id, page_id, page_version, target, created_at FROM comments
         WHERE project_id = ?1 ORDER BY rowid",
    )?;
    let rows = stmt.query_map([id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (comment_id, page_id, page_version, target, created_at) = row?;
        let thread = threads.remove(&comment_id).unwrap_or_default();
        out.push(Comment {
            state: state_of(&thread),
            id: comment_id,
            project_id: id.to_owned(),
            page_id,
            target: from_json(&target)?,
            created_at,
            page_version: uint(page_version)?,
            thread,
        });
    }
    Ok(out)
}

fn state_of(thread: &[CommentEntry]) -> CommentState {
    thread
        .iter()
        .rev()
        .find_map(|e| match e.body {
            CommentBody::Resolved => Some(CommentState::Resolved),
            CommentBody::Reopened => Some(CommentState::Open),
            CommentBody::Note { .. } => None,
        })
        .unwrap_or(CommentState::Open)
}
