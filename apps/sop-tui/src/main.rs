mod app;
mod client;
mod commands;
mod solidcraft;
mod types;
mod ui;

use app::AppState;
use clap::Parser;
use client::{OrchestratorClient, StreamUpdate, load_local_settings_fallback};
use commands::{SlashCommand, parse_input};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use crossterm::execute;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::io;
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Debug, Parser)]
#[command(name = "sop-tui", about = "SolidCraft-kernel Agent-driven SOP Studio TUI")]
struct Args {
    #[arg(long, env = "SOP_ORCHESTRATOR_URL", default_value = "http://127.0.0.1:8787")]
    url: String,

    #[arg(long, env = "SOP_ORCHESTRATOR_TOKEN")]
    token: Option<String>,

    #[arg(long, env = "SOLIDCRAFT_CLI_BIN")]
    solidcraft_cli: Option<String>,

    #[arg(long)]
    job: Option<String>,

    /// Non-interactive probe of SolidCraft MCP tools and exit.
    #[arg(long)]
    probe_mcp: bool,

    /// Non-interactive SolidCraft B-Rep eval of a STEP file and exit.
    #[arg(long)]
    eval: Option<String>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let cli_path = solidcraft::resolve_solidcraft_cli(args.solidcraft_cli.as_deref());

    if args.probe_mcp {
        let Some(cli) = cli_path else {
            eprintln!("solidcraft-cli not found; pass --solidcraft-cli or set SOLIDCRAFT_CLI_BIN");
            std::process::exit(1);
        };
        match solidcraft::probe_mcp_tools(&cli).await {
            Ok(tools) => {
                println!("{}", serde_json::to_string_pretty(&tools)?);
                return Ok(());
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }

    if let Some(stp) = args.eval {
        let Some(cli) = cli_path else {
            eprintln!("solidcraft-cli not found; pass --solidcraft-cli or set SOLIDCRAFT_CLI_BIN");
            std::process::exit(1);
        };
        match solidcraft::eval_stp_file(&cli, &stp).await {
            Ok(summary) => {
                println!("{}", serde_json::to_string_pretty(&summary)?);
                return Ok(());
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }

    let api = OrchestratorClient::new(args.url.clone(), args.token.clone());
    let mut state = AppState::new(args.url, cli_path);

    match api.fetch_models().await {
        Ok(models) => {
            state.models = models;
            state.status_line = "已连接 Orchestrator".to_string();
        }
        Err(_) => {
            if let Some(local) = load_local_settings_fallback() {
                state.models = local;
                state.status_line = "离线模式（已读取本机 ~/.sop-studio/settings.json）".to_string();
            } else {
                state.status_line = "离线内核模式（仅 SolidCraft CLI 可用）".to_string();
            }
        }
    }

    if let Some(job_id) = args.job {
        match api.get_job(&job_id).await {
            Ok(job) => {
                state.push_log(format!("已加载作业 {}", job.job_id));
                state.job = Some(job);
            }
            Err(e) => state.push_log(format!("[Error] {e}")),
        }
    }

    run_tui(state, api).await
}

async fn run_tui(
    mut state: AppState,
    api: OrchestratorClient,
) -> Result<(), Box<dyn std::error::Error>> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let (tx, mut rx) = mpsc::unbounded_channel::<StreamUpdate>();

    let result = loop {
        while let Ok(update) = rx.try_recv() {
            state.apply_stream_update(update);
        }

        if let Err(e) = terminal.draw(|f| ui::draw(f, &state)) {
            break Err(e.into());
        }

        if state.should_quit {
            break Ok(());
        }

        if event::poll(Duration::from_millis(50))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
                state.should_quit = true;
                continue;
            }
            match key.code {
                KeyCode::Esc => state.should_quit = true,
                KeyCode::Tab => state.tab = state.tab.next(),
                KeyCode::Up => state.select_prev(),
                KeyCode::Down => state.select_next(),
                KeyCode::Backspace => {
                    state.input.pop();
                }
                KeyCode::Char(c) => state.input.push(c),
                KeyCode::Enter => {
                    let raw = std::mem::take(&mut state.input);
                    if let Some(cmd) = parse_input(&raw) {
                        handle_command(cmd, &mut state, &api, &tx).await;
                    }
                }
                _ => {}
            }
        }
    };

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    result
}

async fn handle_command(
    cmd: SlashCommand,
    state: &mut AppState,
    api: &OrchestratorClient,
    tx: &mpsc::UnboundedSender<StreamUpdate>,
) {
    match cmd {
        SlashCommand::Quit => state.should_quit = true,
        SlashCommand::Help => {
            state.push_log("命令: /eval <stp> | /snapshot <stp> [out.png] | /mcp | /job <id> | /gen | /sign <pe> <qe> | /release | /models | /test <provider> <model> | /quit");
        }
        SlashCommand::EvalStp(stp) => {
            let Some(cli) = state.solidcraft_cli.clone() else {
                state.push_log("[Error] 未找到 solidcraft-cli");
                return;
            };
            state.status_line = format!("SolidCraft 正在解析 {stp}…");
            match solidcraft::eval_stp_file(&cli, &stp).await {
                Ok(summary) => {
                    state.push_log(format!(
                        "[SolidCraft] {} -> {}",
                        summary.source_path, summary.raw_summary
                    ));
                    state.eval_summary = Some(summary);
                    state.tab = app::ActiveTab::Kernel;
                    state.status_line = "B-Rep 解析完成".to_string();
                }
                Err(e) => state.push_log(format!("[Error] {e}")),
            }
        }
        SlashCommand::SnapshotStp { stp_path, out_path } => {
            let Some(cli) = state.solidcraft_cli.clone() else {
                state.push_log("[Error] 未找到 solidcraft-cli");
                return;
            };
            match solidcraft::snapshot_stp_file(&cli, &stp_path, &out_path).await {
                Ok(out) => state.push_log(format!("[SolidCraft] 截图已保存: {out}")),
                Err(e) => state.push_log(format!("[Error] {e}")),
            }
        }
        SlashCommand::ProbeMcp => {
            let Some(cli) = state.solidcraft_cli.clone() else {
                state.push_log("[Error] 未找到 solidcraft-cli");
                return;
            };
            state.status_line = "正在探测 SolidCraft MCP 工具…".to_string();
            match solidcraft::probe_mcp_tools(&cli).await {
                Ok(tools) => {
                    state.push_log(format!("[SolidCraft MCP] 发现 {} 个 CAD 工具", tools.len()));
                    state.mcp_tools = tools;
                    state.tab = app::ActiveTab::Kernel;
                    state.status_line = "MCP 工具列表已更新".to_string();
                }
                Err(e) => state.push_log(format!("[Error] {e}")),
            }
        }
        SlashCommand::LoadJob(job_id) => match api.get_job(&job_id).await {
            Ok(job) => {
                state.push_log(format!(
                    "[Job] 已加载 {} ({} 道工序)",
                    job.job_id,
                    job.operations.len()
                ));
                state.job = Some(job);
                state.selected_op = 0;
                state.tab = app::ActiveTab::Workbench;
            }
            Err(e) => state.push_log(format!("[Error] {e}")),
        },
        SlashCommand::GenerateSop => {
            let Some(job_id) = state.job.as_ref().map(|j| j.job_id.clone()) else {
                state.push_log("[Error] 请先 /job <id> 加载作业");
                return;
            };
            let api_clone = api.clone();
            let tx_clone = tx.clone();
            state.status_line = "已触发 Agent 流式生成…".to_string();
            tokio::spawn(async move {
                api_clone.stream_generate(&job_id, tx_clone).await;
            });
        }
        SlashCommand::Signoff { pe, qe, reason } => {
            let Some(job_id) = state.job.as_ref().map(|j| j.job_id.clone()) else {
                state.push_log("[Error] 请先 /job <id> 加载作业");
                return;
            };
            let Some(op_code) = state.current_op_code().map(str::to_string) else {
                state.push_log("[Error] 当前无选中工序");
                return;
            };
            match api
                .signoff(&job_id, &op_code, &pe, &qe, reason.as_deref())
                .await
            {
                Ok(msg) => state.push_log(format!("[Signoff] {msg}")),
                Err(e) => state.push_log(format!("[Error] {e}")),
            }
        }
        SlashCommand::Release => {
            let Some(job_id) = state.job.as_ref().map(|j| j.job_id.clone()) else {
                state.push_log("[Error] 请先 /job <id> 加载作业");
                return;
            };
            match api.release_job(&job_id).await {
                Ok(msg) => state.push_log(format!("[Release] {msg}")),
                Err(e) => state.push_log(format!("[Error] {e}")),
            }
        }
        SlashCommand::RefreshModels => match api.fetch_models().await {
            Ok(models) => {
                state.push_log(format!(
                    "[Channels] {} 个自定义渠道，{} 个提供方",
                    models.channels.len(),
                    models.providers.len()
                ));
                state.models = models;
                state.tab = app::ActiveTab::Channels;
            }
            Err(e) => state.push_log(format!("[Error] {e}")),
        },
        SlashCommand::TestModel { provider, model } => {
            match api.test_model(&provider, &model).await {
                Ok(r) if r.ok => state.push_log(format!(
                    "[Test OK] {provider}/{model} ({} ms): {}",
                    r.latency_ms,
                    r.reply.unwrap_or_default()
                )),
                Ok(r) => state.push_log(format!(
                    "[Test FAIL] {provider}/{model} ({} ms): {}",
                    r.latency_ms,
                    r.error.unwrap_or_default()
                )),
                Err(e) => state.push_log(format!("[Error] {e}")),
            }
        }
        SlashCommand::Chat(text) => {
            let Some(job_id) = state.job.as_ref().map(|j| j.job_id.clone()) else {
                state.push_log("[Error] 未加载作业；输入 /job <id> 加载后再与 Agent 对话，或 /eval <stp> 检查 3D 模型");
                return;
            };
            let Some(op_code) = state.current_op_code().map(str::to_string) else {
                state.push_log("[Error] 当前无选中工序");
                return;
            };
            state.push_log(format!("[You/{op_code}] {text}"));
            let api_clone = api.clone();
            let tx_clone = tx.clone();
            tokio::spawn(async move {
                api_clone.stream_chat(&job_id, &op_code, &text, tx_clone).await;
            });
        }
    }
}
