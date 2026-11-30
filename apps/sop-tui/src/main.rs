mod app;
mod client;
mod commands;
mod pipeline;
mod solidcraft;
mod types;
mod ui;

use app::{AgentAction, AppState};
use clap::Parser;
use client::{OrchestratorClient, StreamUpdate, load_local_settings_fallback};
use commands::{SlashCommand, parse_input};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use pipeline::{AssignmentDecision, Pipeline, StageId, StageStatus};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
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

    #[arg(long)]
    pe: Option<String>,

    #[arg(long)]
    qe: Option<String>,

    #[arg(long)]
    script: Option<PathBuf>,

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
    if let (Some(pe), Some(qe)) = (args.pe, args.qe) {
        state.signer = Some((pe, qe));
    }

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
                state.apply_stream_update(StreamUpdate::JobLoaded(job));
            }
            Err(e) => state.push_log(format!("[Error] {e}")),
        }
    }

    if let Some(script_path) = args.script {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let in_flight = Arc::new(AtomicUsize::new(0));
        if state.pipeline.status(StageId::AgentGenerate) == &StageStatus::Running
            && let Some(job_id) = state.pipeline.job_id.clone()
        {
            run_action(
                AgentAction::StartGenerate(job_id),
                &api,
                &tx,
                state.pipeline.clone(),
                in_flight.clone(),
            );
        }
        let contents = fs::read_to_string(&script_path)?;
        return run_script(
            contents,
            &script_path,
            &mut state,
            &api,
            &tx,
            &mut rx,
            in_flight,
        )
        .await;
    }
    run_tui(state, api).await
}

async fn run_script(
    contents: String,
    path: &Path,
    state: &mut AppState,
    api: &OrchestratorClient,
    tx: &mpsc::UnboundedSender<StreamUpdate>,
    rx: &mut mpsc::UnboundedReceiver<StreamUpdate>,
    in_flight: Arc<AtomicUsize>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut printed_logs = 0;
    let mut had_error = print_new_logs(state, &mut printed_logs);
    for (line_number, line) in contents.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        state.push_log(format!("[Script] {}:{} {trimmed}", path.display(), line_number + 1));
        had_error |= print_new_logs(state, &mut printed_logs);
        if let Some(command) = parse_input(trimmed) {
            let action = handle_command(command, state, api, tx, in_flight.clone()).await;
            if let Some(action) = action {
                run_action(action, api, tx, state.pipeline.clone(), in_flight.clone());
            }
        }
        had_error |= print_new_logs(state, &mut printed_logs);
        if !drain_updates(
            state,
            api,
            tx,
            rx,
            in_flight.clone(),
            &mut printed_logs,
            &mut had_error,
        )
        .await
        {
            state.push_log("[Error] 脚本命令等待后台任务超时（600 秒）");
            had_error |= print_new_logs(state, &mut printed_logs);
            break;
        }
    }
    if had_error {
        std::process::exit(1);
    }
    Ok(())
}

async fn drain_updates(
    state: &mut AppState,
    api: &OrchestratorClient,
    tx: &mpsc::UnboundedSender<StreamUpdate>,
    rx: &mut mpsc::UnboundedReceiver<StreamUpdate>,
    in_flight: Arc<AtomicUsize>,
    printed_logs: &mut usize,
    had_error: &mut bool,
) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(600);
    while in_flight.load(Ordering::SeqCst) > 0 {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return false;
        }
        match tokio::time::timeout(remaining, rx.recv()).await {
            Ok(Some(update)) => {
                process_update(state, update, api, tx, in_flight.clone());
                *had_error |= print_new_logs(state, printed_logs);
            }
            Ok(None) => return false,
            Err(_) => return false,
        }
    }
    while let Ok(update) = rx.try_recv() {
        process_update(state, update, api, tx, in_flight.clone());
        *had_error |= print_new_logs(state, printed_logs);
    }
    true
}

fn print_new_logs(state: &AppState, printed_logs: &mut usize) -> bool {
    let mut had_error = false;
    for line in state.logs.iter().skip(*printed_logs) {
        println!("{line}");
        had_error |= line.starts_with("[Error]");
    }
    *printed_logs = state.logs.len();
    had_error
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
    let in_flight = Arc::new(AtomicUsize::new(0));
    if state.pipeline.status(StageId::AgentGenerate) == &StageStatus::Running
        && let Some(job_id) = state.pipeline.job_id.clone()
    {
        run_action(
            AgentAction::StartGenerate(job_id),
            &api,
            &tx,
            state.pipeline.clone(),
            in_flight.clone(),
        );
    }

    let result = loop {
        while let Ok(update) = rx.try_recv() {
            process_update(&mut state, update, &api, &tx, in_flight.clone());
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
                    if let Some(command) = parse_input(&raw)
                        && let Some(action) = handle_command(
                            command,
                            &mut state,
                            &api,
                            &tx,
                            in_flight.clone(),
                        )
                        .await
                    {
                        run_action(action, &api, &tx, state.pipeline.clone(), in_flight.clone());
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

fn process_update(
    state: &mut AppState,
    update: StreamUpdate,
    api: &OrchestratorClient,
    tx: &mpsc::UnboundedSender<StreamUpdate>,
    in_flight: Arc<AtomicUsize>,
) {
    if matches!(update, StreamUpdate::ActionFinished) {
        let _ = in_flight.try_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
            count.checked_sub(1)
        });
    }
    if let Some(action) = state.apply_stream_update(update) {
        run_action(action, api, tx, state.pipeline.clone(), in_flight);
    }
}

fn run_action(
    action: AgentAction,
    api: &OrchestratorClient,
    tx: &mpsc::UnboundedSender<StreamUpdate>,
    pipeline: Pipeline,
    in_flight: Arc<AtomicUsize>,
) {
    in_flight.fetch_add(1, Ordering::SeqCst);
    let api = api.clone();
    let tx = tx.clone();
    tokio::spawn(async move {
        match action {
            AgentAction::PollIngest(ingest_id) => {
                tokio::time::sleep(Duration::from_secs(1)).await;
                match api.get_ingest(&ingest_id).await {
                    Ok(status)
                        if [
                            &status.stages.bom,
                            &status.stages.routing,
                            &status.stages.model,
                        ]
                        .iter()
                        .any(|stage| stage.state == "running") =>
                    {
                        let _ = tx.send(StreamUpdate::IngestProgress(status));
                    }
                    Ok(status) => {
                        let _ = tx.send(StreamUpdate::IngestReady(status));
                    }
                    Err(error) => {
                        let _ = tx.send(StreamUpdate::IngestFailed(error));
                    }
                }
            }
            AgentAction::SuggestMaterials => {
                let result = match pipeline.ingest_id.as_deref() {
                    Some(ingest_id) => {
                        api.suggest_materials(ingest_id, &pipeline.routing_steps)
                            .await
                    }
                    None => Err("缺少 ingest_id".to_string()),
                };
                match result {
                    Ok(assignments) => {
                        let _ = tx.send(StreamUpdate::AssignmentsReady(assignments));
                    }
                    Err(error) => {
                        let _ = tx.send(StreamUpdate::Error(error));
                    }
                }
            }
            AgentAction::RefreshJob(job_id) => match api.get_job(&job_id).await {
                Ok(job) => {
                    let _ = tx.send(StreamUpdate::JobLoaded(job));
                }
                Err(error) => {
                    let _ = tx.send(StreamUpdate::Error(error));
                }
            },
            AgentAction::StartGenerate(job_id) => {
                api.stream_generate(&job_id, tx.clone()).await;
                match wait_for_generation(&api, &job_id).await {
                    Ok(job) => {
                        let _ = tx.send(StreamUpdate::JobLoaded(job));
                    }
                    Err(error) => {
                        let _ = tx.send(StreamUpdate::Error(error));
                    }
                }
            }
        }
        let _ = tx.send(StreamUpdate::ActionFinished);
    });
}

async fn wait_for_generation(
    api: &OrchestratorClient,
    job_id: &str,
) -> Result<types::JobDetail, String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(600);
    loop {
        let job = api.get_job(job_id).await?;
        let generation_active = job.operations.iter().any(|operation| {
            operation.generation.as_ref().is_some_and(|generation| {
                generation.state == "queued" || generation.state == "running"
            })
        });
        if !generation_active {
            return Ok(job);
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err("等待工序生成完成超时（600 秒）".to_string());
        }
        tokio::time::sleep(remaining.min(Duration::from_millis(400))).await;
    }
}

fn spawn_tracked<F>(
    future: F,
    tx: mpsc::UnboundedSender<StreamUpdate>,
    in_flight: Arc<AtomicUsize>,
) where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    in_flight.fetch_add(1, Ordering::SeqCst);
    tokio::spawn(async move {
        future.await;
        let _ = tx.send(StreamUpdate::ActionFinished);
    });
}

async fn handle_command(
    cmd: SlashCommand,
    state: &mut AppState,
    api: &OrchestratorClient,
    tx: &mpsc::UnboundedSender<StreamUpdate>,
    in_flight: Arc<AtomicUsize>,
) -> Option<AgentAction> {
    match cmd {
        SlashCommand::Quit => {
            state.should_quit = true;
            None
        }
        SlashCommand::Help => {
            state.push_log("命令: /import <stp> <bom> <routing> <产品编码> <版本> | /assign accept <n|all> | /assign reject <n> | /confirm <job_id> | /whoami <pe> <qe> | /approve [--clear <原因>] | /revise <反馈> | /adopt | /release [out.xlsx] | /pipeline | /job <id> | /gen | /eval <stp> | /mcp | /models | /test <provider> <model> | /quit");
            None
        }
        SlashCommand::Import {
            stp_path,
            bom_path,
            routing_path,
            product_code,
            bom_version,
        } => {
            match api
                .start_ingest(
                    Path::new(&stp_path),
                    Path::new(&routing_path),
                    Path::new(&bom_path),
                    &product_code,
                    &bom_version,
                )
                .await
            {
                Ok(ingest_id) => {
                    state.pipeline.ingest_id = Some(ingest_id.clone());
                    state.pipeline.product_code = product_code;
                    state.pipeline.bom_version = bom_version;
                    state.pipeline.set(StageId::Import, StageStatus::Done);
                    state.pipeline.set(StageId::AgentParse, StageStatus::Running);
                    state.tab = app::ActiveTab::Pipeline;
                    state.push_log(format!("[Import] 导入已启动: {ingest_id}"));
                    Some(AgentAction::PollIngest(ingest_id))
                }
                Err(error) => {
                    state.push_log(format!("[Error] {error}"));
                    None
                }
            }
        }
        SlashCommand::AssignAccept(index) => {
            if state.pipeline.current() != StageId::HumanConfirmRouting {
                state.push_log("[Error] 仅可在人工确认工艺路线阶段决定物料建议");
            } else {
                match state.pipeline.decide(index.map(|value| value - 1), AssignmentDecision::Accepted) {
                    Ok(()) => state.push_log("[Assignment] 已接受物料建议"),
                    Err(error) => state.push_log(format!("[Error] {error}")),
                }
            }
            None
        }
        SlashCommand::AssignReject(index) => {
            if state.pipeline.current() != StageId::HumanConfirmRouting {
                state.push_log("[Error] 仅可在人工确认工艺路线阶段决定物料建议");
            } else {
                match state.pipeline.decide(Some(index - 1), AssignmentDecision::Rejected) {
                    Ok(()) => state.push_log(format!("[Assignment] 已拒绝第 {index} 条建议")),
                    Err(error) => state.push_log(format!("[Error] {error}")),
                }
            }
            None
        }
        SlashCommand::Confirm(job_id) => {
            if state.pipeline.current() != StageId::HumanConfirmRouting {
                state.push_log("[Error] 当前阶段不能确认导入作业");
                return None;
            }
            let Some(ingest_id) = state.pipeline.ingest_id.clone() else {
                state.push_log("[Error] 缺少导入记录");
                return None;
            };
            if state
                .pipeline
                .assignments
                .iter()
                .any(|(_, decision)| *decision == AssignmentDecision::Pending)
            {
                state.push_log("[Error] 请先逐条接受或拒绝所有物料建议");
                return None;
            }
            if let Err(error) = state.pipeline.merge_accepted_assignments() {
                state.push_log(format!("[Error] {error}"));
                return None;
            }
            match api
                .confirm_ingest(&ingest_id, &job_id, &state.pipeline.routing_steps)
                .await
            {
                Ok((confirmed_id, operation_count)) => {
                    state.pipeline.job_id = Some(confirmed_id.clone());
                    state
                        .pipeline
                        .set(StageId::HumanConfirmRouting, StageStatus::Done);
                    state.push_log(format!(
                        "[Confirm] 作业 {confirmed_id} 已确认，包含 {operation_count} 道工序"
                    ));
                    match api.get_job(&confirmed_id).await {
                        Ok(job) => {
                            state.apply_stream_update(StreamUpdate::JobLoaded(job)).or(Some(
                                AgentAction::StartGenerate(confirmed_id),
                            ))
                        }
                        Err(error) => {
                            state.push_log(format!("[Error] 作业确认成功，但读取作业失败: {error}"));
                            None
                        }
                    }
                }
                Err(error) => {
                    state.push_log(format!("[Error] {error}"));
                    None
                }
            }
        }
        SlashCommand::Whoami { pe, qe } => {
            state.signer = Some((pe.clone(), qe.clone()));
            state.push_log(format!("[Signer] PE: {pe} / QE: {qe}"));
            None
        }
        SlashCommand::Approve { reason } => {
            let Some((pe, qe)) = state.signer.clone() else {
                state.push_log("[Error] 请先使用 /whoami <pe> <qe> 设置签署人");
                return None;
            };
            let Some(job_id) = state.job.as_ref().map(|job| job.job_id.clone()) else {
                state.push_log("[Error] 尚未加载作业");
                return None;
            };
            let Some(op_code) = state.current_op_code().map(str::to_string) else {
                state.push_log("[Error] 当前无选中工序");
                return None;
            };
            match api
                .signoff(&job_id, &op_code, &pe, &qe, reason.as_deref())
                .await
            {
                Ok(message) => {
                    state.push_log(format!("[Signoff] {message}"));
                    Some(AgentAction::RefreshJob(job_id))
                }
                Err(error) => {
                    state.push_log(format!("[Error] {error}"));
                    None
                }
            }
        }
        SlashCommand::Revise(feedback) => {
            chat_with_agent(feedback, state, api, tx, in_flight);
            None
        }
        SlashCommand::Adopt => {
            let Some(job_id) = state.job.as_ref().map(|job| job.job_id.clone()) else {
                state.push_log("[Error] 尚未加载作业");
                return None;
            };
            match api.get_job(&job_id).await {
                Ok(job) => {
                    state.apply_stream_update(StreamUpdate::JobLoaded(job));
                    let Some(op_code) = state.current_op_code().map(str::to_string) else {
                        state.push_log("[Error] 当前无选中工序");
                        return None;
                    };
                    let proposal = state
                        .job
                        .as_ref()
                        .and_then(|job| job.operations.get(state.selected_op))
                        .and_then(|op| {
                            op.chat
                                .iter()
                                .rev()
                                .find(|entry| entry.role == "assistant" && entry.proposal.is_some())
                        })
                        .and_then(|entry| entry.proposal.clone());
                    let Some(proposal) = proposal else {
                        state.push_log("[Error] 当前工序没有可采纳的修改稿");
                        return None;
                    };
                    match api.patch_instructions(&job_id, &op_code, &proposal).await {
                        Ok(()) => {
                            state.push_log(format!("[Adopt] 已采纳工序 {op_code} 的修改稿"));
                            Some(AgentAction::RefreshJob(job_id))
                        }
                        Err(error) => {
                            state.push_log(format!("[Error] {error}"));
                            None
                        }
                    }
                }
                Err(error) => {
                    state.push_log(format!("[Error] {error}"));
                    None
                }
            }
        }
        SlashCommand::Pipeline => {
            state.tab = app::ActiveTab::Pipeline;
            None
        }
        SlashCommand::EvalStp(stp) => {
            let Some(cli) = state.solidcraft_cli.clone() else {
                state.push_log("[Error] 未找到 solidcraft-cli");
                return None;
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
                Err(error) => state.push_log(format!("[Error] {error}")),
            }
            None
        }
        SlashCommand::SnapshotStp { stp_path, out_path } => {
            let Some(cli) = state.solidcraft_cli.clone() else {
                state.push_log("[Error] 未找到 solidcraft-cli");
                return None;
            };
            match solidcraft::snapshot_stp_file(&cli, &stp_path, &out_path).await {
                Ok(out) => state.push_log(format!("[SolidCraft] 截图已保存: {out}")),
                Err(error) => state.push_log(format!("[Error] {error}")),
            }
            None
        }
        SlashCommand::ProbeMcp => {
            let Some(cli) = state.solidcraft_cli.clone() else {
                state.push_log("[Error] 未找到 solidcraft-cli");
                return None;
            };
            state.status_line = "正在探测 SolidCraft MCP 工具…".to_string();
            match solidcraft::probe_mcp_tools(&cli).await {
                Ok(tools) => {
                    state.push_log(format!("[SolidCraft MCP] 发现 {} 个 CAD 工具", tools.len()));
                    state.mcp_tools = tools;
                    state.tab = app::ActiveTab::Kernel;
                    state.status_line = "MCP 工具列表已更新".to_string();
                }
                Err(error) => state.push_log(format!("[Error] {error}")),
            }
            None
        }
        SlashCommand::LoadJob(job_id) => match api.get_job(&job_id).await {
            Ok(job) => {
                state.push_log(format!(
                    "[Job] 已加载 {} ({} 道工序)",
                    job.job_id,
                    job.operations.len()
                ));
                let action = state.apply_stream_update(StreamUpdate::JobLoaded(job));
                state.tab = app::ActiveTab::Workbench;
                action
            }
            Err(error) => {
                state.push_log(format!("[Error] {error}"));
                None
            }
        },
        SlashCommand::GenerateSop => state
            .job
            .as_ref()
            .map(|job| AgentAction::StartGenerate(job.job_id.clone()))
            .or_else(|| {
                state.push_log("[Error] 请先 /job <id> 加载作业");
                None
            }),
        SlashCommand::Signoff { pe, qe, reason } => {
            let Some(job_id) = state.job.as_ref().map(|job| job.job_id.clone()) else {
                state.push_log("[Error] 请先 /job <id> 加载作业");
                return None;
            };
            let Some(op_code) = state.current_op_code().map(str::to_string) else {
                state.push_log("[Error] 当前无选中工序");
                return None;
            };
            match api
                .signoff(&job_id, &op_code, &pe, &qe, reason.as_deref())
                .await
            {
                Ok(message) => {
                    state.push_log(format!("[Signoff] {message}"));
                    Some(AgentAction::RefreshJob(job_id))
                }
                Err(error) => {
                    state.push_log(format!("[Error] {error}"));
                    None
                }
            }
        }
        SlashCommand::Release(out_path) => {
            let Some(job_id) = state.job.as_ref().map(|job| job.job_id.clone()) else {
                state.push_log("[Error] 尚未加载作业");
                return None;
            };
            let output = out_path
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(format!("{job_id}.xlsx")));
            match api.release_job(&job_id).await {
                Ok(message) => match api.download_export(&job_id, &output).await {
                    Ok(path) => {
                        state.push_log(format!("[Release] {message} · 已下载 {}", path.display()));
                        state.pipeline.set(StageId::Release, StageStatus::Done);
                    }
                    Err(error) => state.push_log(format!("[Error] {error}")),
                },
                Err(error) => state.push_log(format!("[Error] {error}")),
            }
            None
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
                None
            }
            Err(error) => {
                state.push_log(format!("[Error] {error}"));
                None
            }
        },
        SlashCommand::TestModel { provider, model } => match api.test_model(&provider, &model).await {
            Ok(result) if result.ok => {
                state.push_log(format!(
                    "[Test OK] {provider}/{model} ({} ms): {}",
                    result.latency_ms,
                    result.reply.unwrap_or_default()
                ));
                None
            }
            Ok(result) => {
                state.push_log(format!(
                    "[Test FAIL] {provider}/{model} ({} ms): {}",
                    result.latency_ms,
                    result.error.unwrap_or_default()
                ));
                None
            }
            Err(error) => {
                state.push_log(format!("[Error] {error}"));
                None
            }
        },
        SlashCommand::Chat(text) => {
            chat_with_agent(text, state, api, tx, in_flight);
            None
        }
    }
}

fn chat_with_agent(
    text: String,
    state: &mut AppState,
    api: &OrchestratorClient,
    tx: &mpsc::UnboundedSender<StreamUpdate>,
    in_flight: Arc<AtomicUsize>,
) {
    let Some(job_id) = state.job.as_ref().map(|job| job.job_id.clone()) else {
        state.push_log("[Error] 未加载作业");
        return;
    };
    let Some(op_code) = state.current_op_code().map(str::to_string) else {
        state.push_log("[Error] 当前无选中工序");
        return;
    };
    state.push_log(format!("[You/{op_code}] {text}"));
    let api = api.clone();
    let tx = tx.clone();
    let tx_for_stream = tx.clone();
    spawn_tracked(
        async move {
            api.stream_chat(&job_id, &op_code, &text, tx_for_stream).await;
        },
        tx,
        in_flight,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::{StageId, StageStatus};

    #[test]
    fn script_action_completion_updates_counter_and_not_pipeline() {
        let mut state = AppState::new("http://127.0.0.1:8787".to_string(), None);
        let api = OrchestratorClient::new("http://127.0.0.1:8787".to_string(), None);
        let (tx, _rx) = mpsc::unbounded_channel();
        let count = Arc::new(AtomicUsize::new(1));
        process_update(
            &mut state,
            StreamUpdate::ActionFinished,
            &api,
            &tx,
            count.clone(),
        );
        assert_eq!(count.load(Ordering::SeqCst), 0);
        assert_eq!(
            state.pipeline.status(StageId::Import),
            &StageStatus::AwaitingHuman
        );
    }
}
