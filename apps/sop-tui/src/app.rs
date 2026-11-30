use crate::client::StreamUpdate;
use crate::types::{JobDetail, McpToolInfo, ModelsResponse, SolidCraftEvalSummary};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Workbench,
    Kernel,
    Channels,
}

impl ActiveTab {
    pub fn next(self) -> Self {
        match self {
            Self::Workbench => Self::Kernel,
            Self::Kernel => Self::Channels,
            Self::Channels => Self::Workbench,
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Workbench => 0,
            Self::Kernel => 1,
            Self::Channels => 2,
        }
    }
}

pub struct AppState {
    pub tab: ActiveTab,
    pub solidcraft_cli: Option<PathBuf>,
    pub orchestrator_url: String,
    pub models: ModelsResponse,
    pub job: Option<JobDetail>,
    pub selected_op: usize,
    pub selected_body: usize,
    pub eval_summary: Option<SolidCraftEvalSummary>,
    pub mcp_tools: Vec<McpToolInfo>,
    pub input: String,
    pub stream_buffer: String,
    pub logs: Vec<String>,
    pub status_line: String,
    pub should_quit: bool,
}

impl AppState {
    pub fn new(orchestrator_url: String, solidcraft_cli: Option<PathBuf>) -> Self {
        let cli_status = solidcraft_cli
            .as_ref()
            .map(|p| format!("SolidCraft CLI: {}", p.display()))
            .unwrap_or_else(|| "SolidCraft CLI 未发现（可设 SOLIDCRAFT_CLI_BIN）".to_string());
        Self {
            tab: ActiveTab::Workbench,
            solidcraft_cli,
            orchestrator_url,
            models: ModelsResponse::default(),
            job: None,
            selected_op: 0,
            selected_body: 0,
            eval_summary: None,
            mcp_tools: Vec::new(),
            input: String::new(),
            stream_buffer: String::new(),
            logs: vec![
                "SOP Studio Rust TUI (SolidCraft Kernel + Agent Driven)".to_string(),
                cli_status,
                "输入 /help 查看斜杠命令，Tab 切换视图，Ctrl+C 退出".to_string(),
            ],
            status_line: "就绪".to_string(),
            should_quit: false,
        }
    }

    pub fn push_log(&mut self, line: impl Into<String>) {
        self.logs.push(line.into());
        if self.logs.len() > 200 {
            let overflow = self.logs.len() - 200;
            self.logs.drain(..overflow);
        }
    }

    pub fn current_op_code(&self) -> Option<&str> {
        self.job
            .as_ref()?
            .operations
            .get(self.selected_op)
            .map(|o| o.slice.op_code.as_str())
    }

    pub fn select_next(&mut self) {
        match self.tab {
            ActiveTab::Workbench => {
                if let Some(job) = &self.job
                    && !job.operations.is_empty()
                {
                    self.selected_op = (self.selected_op + 1) % job.operations.len();
                }
            }
            ActiveTab::Kernel => {
                if let Some(ev) = &self.eval_summary
                    && !ev.bodies.is_empty()
                {
                    self.selected_body = (self.selected_body + 1) % ev.bodies.len();
                }
            }
            ActiveTab::Channels => {}
        }
    }

    pub fn select_prev(&mut self) {
        match self.tab {
            ActiveTab::Workbench => {
                if let Some(job) = &self.job
                    && !job.operations.is_empty()
                {
                    self.selected_op = if self.selected_op == 0 {
                        job.operations.len() - 1
                    } else {
                        self.selected_op - 1
                    };
                }
            }
            ActiveTab::Kernel => {
                if let Some(ev) = &self.eval_summary
                    && !ev.bodies.is_empty()
                {
                    self.selected_body = if self.selected_body == 0 {
                        ev.bodies.len() - 1
                    } else {
                        self.selected_body - 1
                    };
                }
            }
            ActiveTab::Channels => {}
        }
    }

    pub fn apply_stream_update(&mut self, update: StreamUpdate) {
        match update {
            StreamUpdate::ChatDelta(delta) => {
                self.stream_buffer.push_str(&delta);
                self.status_line = "Agent 回复中…".to_string();
            }
            StreamUpdate::ChatDone(reply) => {
                let final_text = if reply.is_empty() {
                    std::mem::take(&mut self.stream_buffer)
                } else {
                    self.stream_buffer.clear();
                    reply
                };
                self.push_log(format!("[Agent] {final_text}"));
                self.status_line = "回复完成".to_string();
            }
            StreamUpdate::GenDelta { op_code, text } => {
                self.stream_buffer.push_str(&text);
                self.status_line = format!("正在生成工序 {op_code}…");
            }
            StreamUpdate::GenOpDone { op_code, state } => {
                self.stream_buffer.clear();
                self.push_log(format!("[Generate] {op_code} -> {state}"));
            }
            StreamUpdate::Status(msg) => {
                self.status_line = msg.clone();
                self.push_log(format!("[System] {msg}"));
            }
            StreamUpdate::Error(err) => {
                self.stream_buffer.clear();
                self.status_line = format!("错误: {err}");
                self.push_log(format!("[Error] {err}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_tabs_and_handles_stream_updates() {
        let mut app = AppState::new("http://127.0.0.1:8787".to_string(), None);
        assert_eq!(app.tab, ActiveTab::Workbench);
        app.tab = app.tab.next();
        assert_eq!(app.tab, ActiveTab::Kernel);
        app.tab = app.tab.next();
        assert_eq!(app.tab, ActiveTab::Channels);
        app.tab = app.tab.next();
        assert_eq!(app.tab, ActiveTab::Workbench);

        app.apply_stream_update(StreamUpdate::ChatDelta("步骤 1: ".to_string()));
        app.apply_stream_update(StreamUpdate::ChatDelta("锁紧 M2.5".to_string()));
        assert_eq!(app.stream_buffer, "步骤 1: 锁紧 M2.5");
        app.apply_stream_update(StreamUpdate::ChatDone(String::new()));
        assert!(app.stream_buffer.is_empty());
        assert!(app.logs.iter().any(|l| l.contains("步骤 1: 锁紧 M2.5")));
    }
}
