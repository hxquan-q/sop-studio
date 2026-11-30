use crate::app::{ActiveTab, AppState};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph, Tabs, Wrap};

pub fn draw(frame: &mut Frame, app: &AppState) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(10),
            Constraint::Length(3),
            Constraint::Length(1),
        ])
        .split(frame.area());

    draw_tabs(frame, app, chunks[0]);
    match app.tab {
        ActiveTab::Workbench => draw_workbench(frame, app, chunks[1]),
        ActiveTab::Kernel => draw_kernel(frame, app, chunks[1]),
        ActiveTab::Channels => draw_channels(frame, app, chunks[1]),
    }
    draw_input(frame, app, chunks[2]);
    draw_status(frame, app, chunks[3]);
}

fn draw_tabs(frame: &mut Frame, app: &AppState, area: Rect) {
    let titles = [
        "1: Agent 工作台",
        "2: SolidCraft 内核",
        "3: Agent 渠道与路由",
    ]
    .into_iter()
    .map(Line::from)
    .collect::<Vec<_>>();

    let tabs = Tabs::new(titles)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" SOP Studio · SolidCraft + Agent TUI "),
        )
        .select(app.tab.index())
        .highlight_style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        );
    frame.render_widget(tabs, area);
}

fn draw_workbench(frame: &mut Frame, app: &AppState, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(34), Constraint::Percentage(66)])
        .split(area);

    let op_items: Vec<ListItem> = match &app.job {
        Some(job) => job
            .operations
            .iter()
            .enumerate()
            .map(|(idx, op)| {
                let star = if op.slice.is_critical_star { "★ " } else { "  " };
                let gate = if op.scorecard.overall_pass { "OK" } else { "!!" };
                let signed = if op.signoff.is_some() { "✓" } else { "·" };
                let style = if idx == app.selected_op {
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Cyan)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };
                ListItem::new(format!(
                    "{star}{} {} [{gate}/{signed}]",
                    op.slice.op_code, op.op_name
                ))
                .style(style)
            })
            .collect(),
        None => vec![ListItem::new("未加载作业（输入 /job <id> 或 /eval <stp>）")],
    };

    let op_title = app
        .job
        .as_ref()
        .map(|j| format!(" 工序列表 · {} ({}) ", j.product_code, j.operations.len()))
        .unwrap_or_else(|| " 工序列表 ".to_string());
    let op_list = List::new(op_items).block(Block::default().borders(Borders::ALL).title(op_title));
    frame.render_widget(op_list, cols[0]);

    let right = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
        .split(cols[1]);

    let detail_text = match app.job.as_ref().and_then(|j| j.operations.get(app.selected_op)) {
        Some(op) => {
            let parts = op
                .slice
                .active_parts
                .iter()
                .map(|p| format!("{} x{}", p.bom_name, p.bom_qty))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "工序: {} {}\n物料: {}\n质量标记: {}\n\n{}",
                op.slice.op_code,
                op.op_name,
                if parts.is_empty() { "无" } else { &parts },
                if op.quality_flags.is_empty() {
                    "通过".to_string()
                } else {
                    op.quality_flags.join(", ")
                },
                op.candidate.instructions_text
            )
        }
        None => "选中工序后显示 SOP 工步与物料切片；或直接输入 /eval <path.stp> 检查 3D B-Rep 实体。"
            .to_string(),
    };
    let detail = Paragraph::new(detail_text)
        .wrap(Wrap { trim: false })
        .block(Block::default().borders(Borders::ALL).title(" 当前工序 / 作业指令 "));
    frame.render_widget(detail, right[0]);

    let mut feed_lines: Vec<Line> = app
        .logs
        .iter()
        .map(|l| Line::from(l.as_str()))
        .collect();
    if !app.stream_buffer.is_empty() {
        feed_lines.push(Line::from(Span::styled(
            format!("[Streaming] {}", app.stream_buffer),
            Style::default().fg(Color::Yellow),
        )));
    }
    let inner_height = right[1].height.saturating_sub(2) as usize;
    let inner_width = right[1].width.saturating_sub(2).max(1) as usize;
    let total_visual_lines: usize = feed_lines
        .iter()
        .map(|line| {
            let w = line.width().max(1);
            w.div_ceil(inner_width)
        })
        .sum();
    let scroll_y = total_visual_lines.saturating_sub(inner_height).min(u16::MAX as usize) as u16;
    let feed = Paragraph::new(feed_lines)
        .wrap(Wrap { trim: false })
        .scroll((scroll_y, 0))
        .block(Block::default().borders(Borders::ALL).title(" Agent 对话与事件流 "));
    frame.render_widget(feed, right[1]);
}

fn draw_kernel(frame: &mut Frame, app: &AppState, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(area);

    let body_items: Vec<ListItem> = match &app.eval_summary {
        Some(ev) if !ev.bodies.is_empty() => ev
            .bodies
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let sz = b.size_mm();
                let style = if i == app.selected_body {
                    Style::default().fg(Color::Black).bg(Color::Cyan)
                } else {
                    Style::default()
                };
                ListItem::new(format!(
                    "{}  ({:.1} × {:.1} × {:.1} mm)",
                    b.name, sz[0], sz[1], sz[2]
                ))
                .style(style)
            })
            .collect(),
        _ => vec![ListItem::new(
            "尚未加载 STEP 模型。输入 /eval <path.stp> 调用 SolidCraft 内核解析 B-Rep 实体。",
        )],
    };
    let body_title = app
        .eval_summary
        .as_ref()
        .map(|e| format!(" SolidCraft B-Rep 实体 · {} ({}) ", e.source_path, e.bodies.len()))
        .unwrap_or_else(|| " SolidCraft B-Rep 实体 ".to_string());
    frame.render_widget(
        List::new(body_items).block(Block::default().borders(Borders::ALL).title(body_title)),
        cols[0],
    );

    let tool_items: Vec<ListItem> = if app.mcp_tools.is_empty() {
        vec![ListItem::new("输入 /mcp 探测 SolidCraft MCP 工具列表")]
    } else {
        app.mcp_tools
            .iter()
            .map(|t| ListItem::new(format!("{} — {}", t.name, t.description)))
            .collect()
    };
    frame.render_widget(
        List::new(tool_items).block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" SolidCraft MCP 工具 ({}) ", app.mcp_tools.len())),
        ),
        cols[1],
    );
}

fn draw_channels(frame: &mut Frame, app: &AppState, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
        .split(area);

    let ch_items: Vec<ListItem> = if app.models.channels.is_empty() {
        vec![ListItem::new("暂无自定义渠道（输入 /models 刷新，或在 Web/桌面设置页创建）")]
    } else {
        app.models
            .channels
            .iter()
            .map(|ch| {
                let flag = if ch.enabled { "ON " } else { "OFF" };
                let key = if ch.has_api_key {
                    ch.api_key_masked.as_str()
                } else {
                    "no-key"
                };
                ListItem::new(format!(
                    "[{flag}] {} ({}) · {} models · {key}",
                    ch.name,
                    ch.protocol,
                    ch.models.len()
                ))
            })
            .collect()
    };
    frame.render_widget(
        List::new(ch_items).block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" Agent 渠道 ({}) ", app.models.channels.len())),
        ),
        cols[0],
    );

    let mut routes = Vec::new();
    routes.push(Line::from(format!(
        "全局默认: {}",
        app.models
            .default
            .as_ref()
            .map(|d| format!(
                "{}/{} (thinking={})",
                d.provider,
                d.model,
                d.thinking_level.as_deref().unwrap_or("default")
            ))
            .unwrap_or_else(|| "跟随本机 Pi".to_string())
    )));
    routes.push(Line::from(format!(
        "备用回退: {}",
        app.models
            .fallback
            .as_ref()
            .map(|f| format!("{}/{}", f.provider, f.model))
            .unwrap_or_else(|| "未启用".to_string())
    )));
    routes.push(Line::from(""));
    for (task, label) in [
        ("routing", "工艺路线解析"),
        ("material_assign", "未引用物料指派"),
        ("step_author", "工步撰写"),
        ("step_chat", "逐工序对话"),
    ] {
        let val = app
            .models
            .task_routes
            .get(task)
            .map(|r| {
                format!(
                    "{}/{} (thinking={})",
                    r.provider,
                    r.model,
                    r.thinking_level.as_deref().unwrap_or("default")
                )
            })
            .unwrap_or_else(|| "跟随全局默认".to_string());
        routes.push(Line::from(format!("{label}: {val}")));
    }

    frame.render_widget(
        Paragraph::new(routes)
            .wrap(Wrap { trim: false })
            .block(Block::default().borders(Borders::ALL).title(" 模型路由与回退 ")),
        cols[1],
    );
}

fn draw_input(frame: &mut Frame, app: &AppState, area: Rect) {
    let input = Paragraph::new(format!("> {}", app.input)).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Agent 指令 / 对话 (/eval /mcp /job /gen /sign /release /test /models) "),
    );
    frame.render_widget(input, area);
}

fn draw_status(frame: &mut Frame, app: &AppState, area: Rect) {
    let line = Line::from(vec![
        Span::styled(" Orchestrator: ", Style::default().fg(Color::DarkGray)),
        Span::raw(&app.orchestrator_url),
        Span::styled("  |  ", Style::default().fg(Color::DarkGray)),
        Span::styled(&app.status_line, Style::default().fg(Color::Green)),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}
