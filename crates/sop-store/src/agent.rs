//! 与 Agent 的逐页对话记录。每轮记下问题、回复全文、工具许可和结果；
//! Agent 提出的单字段修改另登记为建议，配方草案只留在这里，等工程师在编审面板
//! 采用后以本人名义保存。

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::author::RecipeUpdate;
use crate::error::{Result, StoreError};
use crate::store::{Store, from_json, now, to_json};

/// 与 Agent 的一轮问答。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct AgentTurn {
    /// 项目内编号，如 `T3`。
    pub id: String,
    pub page_id: String,
    pub question: String,
    /// 模型回复全文；进行中或未收到回复时为空。
    pub reply: String,
    pub status: TurnStatus,
    /// 本轮获准调用的工具。
    pub allowed: Vec<String>,
    /// 本轮被拒绝的工具许可请求。
    pub denied: Vec<String>,
    /// RFC 3339 时间。
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
}

/// 一轮问答的状态与结果。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export, optional_fields)]
pub enum TurnStatus {
    Running,
    /// 登记为待处理的单字段建议。
    Proposal {
        proposal_id: String,
    },
    /// 整页配方草案。`problem` 是按保存规则核对时的问题，工程师采用前要先补正。
    RecipeDraft {
        draft: RecipeUpdate,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        problem: Option<String>,
    },
    /// Agent 说明依据不足，没有提出修改。
    Declined {
        reason: String,
    },
    Failed {
        message: String,
    },
    Cancelled,
}

impl Store {
    /// 登记一轮新问题，状态为进行中。同一页一次只进行一轮，后一问要带上前一问的结果。
    pub fn add_agent_turn(&self, id: &str, page_id: &str, question: &str) -> Result<AgentTurn> {
        self.page(id, page_id)?;
        let question = question.trim();
        if question.is_empty() {
            return Err(StoreError::Invalid("请写下要问 Agent 的问题".into()));
        }
        if let Some(running) = self
            .agent_turns(id, Some(page_id))?
            .into_iter()
            .find(|t| matches!(t.status, TurnStatus::Running))
        {
            return Err(StoreError::Conflict(format!(
                "本页第 {} 轮问答还没结束，请等它答完或先取消",
                running.id
            )));
        }
        let count: i64 = self.db.query_row(
            "SELECT COUNT(*) FROM agent_turns WHERE project_id = ?1",
            [id],
            |row| row.get(0),
        )?;
        let turn = AgentTurn {
            id: format!("T{}", count + 1),
            page_id: page_id.to_owned(),
            question: question.to_owned(),
            reply: String::new(),
            status: TurnStatus::Running,
            allowed: Vec::new(),
            denied: Vec::new(),
            created_at: now()?,
            finished_at: None,
        };
        self.db.execute(
            "INSERT INTO agent_turns (project_id, id, page_id, body) VALUES (?1, ?2, ?3, ?4)",
            params![id, turn.id, page_id, to_json(&turn)?],
        )?;
        Ok(turn)
    }

    /// 结束一轮进行中的问答，记下完成时间。已结束的轮次不能再改。
    pub fn finish_agent_turn(&self, id: &str, mut turn: AgentTurn) -> Result<AgentTurn> {
        if matches!(turn.status, TurnStatus::Running) {
            return Err(StoreError::Invalid("结束问答时须给出结果".into()));
        }
        if !matches!(self.agent_turn(id, &turn.id)?.status, TurnStatus::Running) {
            return Err(StoreError::Conflict(format!("第 {} 轮问答已结束", turn.id)));
        }
        turn.finished_at = Some(now()?);
        self.db.execute(
            "UPDATE agent_turns SET body = ?3 WHERE project_id = ?1 AND id = ?2",
            params![id, turn.id, to_json(&turn)?],
        )?;
        Ok(turn)
    }

    /// 项目的问答记录，按提问先后；给出 `page_id` 时只列该页。
    pub fn agent_turns(&self, id: &str, page_id: Option<&str>) -> Result<Vec<AgentTurn>> {
        self.project(id)?;
        let turns: Vec<AgentTurn> = self.bodies(
            "SELECT body FROM agent_turns WHERE project_id = ?1 ORDER BY rowid",
            id,
        )?;
        Ok(match page_id {
            Some(page) => turns.into_iter().filter(|t| t.page_id == page).collect(),
            None => turns,
        })
    }

    pub fn agent_turn(&self, id: &str, turn_id: &str) -> Result<AgentTurn> {
        let body: Option<String> = self
            .db
            .query_row(
                "SELECT body FROM agent_turns WHERE project_id = ?1 AND id = ?2",
                params![id, turn_id],
                |row| row.get(0),
            )
            .optional()?;
        let body = body.ok_or_else(|| StoreError::NotFound(format!("问答 {turn_id}")))?;
        from_json(&body)
    }

    /// 应用启动时把上次没跑完的问答记为中断，返回处理的轮数。
    pub fn fail_running_turns(&self) -> Result<usize> {
        let rows: Vec<(String, String)> = {
            let mut stmt = self
                .db
                .prepare("SELECT project_id, body FROM agent_turns ORDER BY rowid")?;
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut failed = 0;
        for (project, body) in rows {
            let mut turn: AgentTurn = from_json(&body)?;
            if matches!(turn.status, TurnStatus::Running) {
                turn.status = TurnStatus::Failed {
                    message: "应用重启，本轮中断".into(),
                };
                self.finish_agent_turn(&project, turn)?;
                failed += 1;
            }
        }
        Ok(failed)
    }
}
