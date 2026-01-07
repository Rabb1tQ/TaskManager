use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyModifiers},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use signal_hook::{consts::SIGINT, iterator::Signals};
use ratatui::{
    backend::{Backend, CrosstermBackend},
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, BorderType, Borders, Cell, Paragraph, Row, Table, TableState, Wrap,
    },
    Frame, Terminal,
};
use std::{
    io,
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};
use sysinfo::System;
use chrono::Local;

#[derive(Debug)]
struct ProcessInfo {
    pid: u32,
    name: String,
    cpu_usage: f32,
    memory: u64,
    memory_mb: String,
    virtual_memory: u64,
    virtual_memory_mb: String,
    status: String,
    user: String,
    command: String,
}

#[derive(Debug, Clone, PartialEq)]
enum SortColumn {
    Pid,
    Name,
    Cpu,
    Memory,
    Status,
    User,
}

#[derive(Debug)]
struct AppState {
    processes: Vec<ProcessInfo>,
    system: System,
    selected_index: usize,
    sort_column: SortColumn,
    sort_reverse: bool,
    filter_text: String,
    filter_input: String,  // 当前正在输入的过滤文本
    is_filtering: bool,   // 是否正在输入过滤条件
    message: Option<String>,
    message_time: Instant,
}

impl AppState {
    fn new() -> Self {
        let mut system = System::new_all();
        system.refresh_processes();
        
        AppState {
            processes: Vec::new(),
            system,
            selected_index: 0,
            sort_column: SortColumn::Cpu,
            sort_reverse: true,
            filter_text: String::new(),
            filter_input: String::new(),
            is_filtering: false,
            message: None,
            message_time: Instant::now(),
        }
    }

    fn refresh_processes(&mut self) {
        self.system.refresh_processes();
        
        self.processes.clear();
        
        for (pid, process) in self.system.processes() {
            let cpu_usage = process.cpu_usage();
            let memory = process.memory();
            let virtual_memory = process.virtual_memory();
            
            let memory_mb = format!("{:.2} MB", memory as f64 / 1024.0 / 1024.0);
            let virtual_memory_mb = format!("{:.2} MB", virtual_memory as f64 / 1024.0 / 1024.0);
            
            let status = format!("{:?}", process.status());
            let user = process.user_id()
                .map(|uid| uid.to_string())
                .unwrap_or_else(|| "unknown".to_string());
            let command = if let Some(cmd) = process.cmd().first() {
                if cmd.len() > 50 {
                    format!("{}...", &cmd[..50])
                } else {
                    cmd.clone()
                }
            } else {
                String::new()
            };
            
            let name = if let Some(exe) = process.exe() {
                exe.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("unknown")
                    .to_string()
            } else {
                command.clone().split_whitespace().next().unwrap_or("unknown").to_string()
            };
            
            self.processes.push(ProcessInfo {
                pid: pid.as_u32(),
                name,
                cpu_usage,
                memory,
                memory_mb,
                virtual_memory,
                virtual_memory_mb,
                status,
                user,
                command,
            });
        }
        
        self.sort_processes();
        self.apply_filter();
    }

    fn sort_processes(&mut self) {
        self.processes.sort_by(|a, b| {
            let cmp = match self.sort_column {
                SortColumn::Pid => a.pid.cmp(&b.pid),
                SortColumn::Name => a.name.cmp(&b.name),
                SortColumn::Cpu => {
                    a.cpu_usage
                        .partial_cmp(&b.cpu_usage)
                        .unwrap_or(std::cmp::Ordering::Equal)
                }
                SortColumn::Memory => a.memory.cmp(&b.memory),
                SortColumn::Status => a.status.cmp(&b.status),
                SortColumn::User => a.user.cmp(&b.user),
            };
            
            if self.sort_reverse {
                cmp.reverse()
            } else {
                cmp
            }
        });
    }

    fn apply_filter(&mut self) {
        if self.filter_text.is_empty() {
            return;
        }
        
        let filter_lower = self.filter_text.to_lowercase();
        self.processes.retain(|p| {
            p.name.to_lowercase().contains(&filter_lower)
                || p.command.to_lowercase().contains(&filter_lower)
                || p.pid.to_string().contains(&filter_lower)
        });
    }

    fn kill_selected_process(&mut self) {
        if let Some(process) = self.processes.get(self.selected_index) {
            if self.system.processes().contains_key(&sysinfo::Pid::from_u32(process.pid)) {
                use std::process::Command;
                let result = Command::new("kill")
                    .arg("-9")
                    .arg(process.pid.to_string())
                    .output();
                
                match result {
                    Ok(_) => {
                        self.message = Some(format!("进程 {} ({}) 已终止", process.name, process.pid));
                        self.message_time = Instant::now();
                    }
                    Err(e) => {
                        self.message = Some(format!("终止进程失败: {}", e));
                        self.message_time = Instant::now();
                    }
                }
                self.refresh_processes();
            }
        }
    }

    fn set_message(&mut self, msg: String) {
        self.message = Some(msg);
        self.message_time = Instant::now();
    }
}

fn draw(f: &mut Frame, app: &mut AppState) {
    let size = f.size();
    
    // 主布局
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(3),  // 标题栏
            Constraint::Length(5),  // 系统信息
            Constraint::Min(0),     // 进程列表
            Constraint::Length(3),  // 快捷键提示栏
        ])
        .split(size);
    
    // 标题栏
    draw_title_bar(f, app, chunks[0]);
    
    // 系统信息
    draw_system_info(f, app, chunks[1]);
    
    // 进程列表
    draw_process_table(f, app, chunks[2]);
    
    // 快捷键提示栏
    draw_shortcuts_bar(f, app, chunks[3]);
}

fn draw_title_bar(f: &mut Frame, app: &AppState, area: Rect) {
    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    
    let title = vec![
        Span::styled(
            " Task Manager ",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(format!(" - 共 {} 个进程", app.processes.len())),
        Span::raw(" | "),
        Span::styled(
            &now,
            Style::default().fg(Color::Gray),
        ),
    ];
    
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .border_type(BorderType::Rounded);
    
    let paragraph = Paragraph::new(Line::from(title))
        .block(block)
        .alignment(Alignment::Center);
    
    f.render_widget(paragraph, area);
}

fn draw_system_info(f: &mut Frame, app: &AppState, area: Rect) {
    let total_memory = app.system.total_memory();
    let used_memory = app.system.used_memory();
    let total_swap = app.system.total_swap();
    let used_swap = app.system.used_swap();
    
    let memory_usage = (used_memory as f64 / total_memory as f64 * 100.0) as u64;
    let swap_usage = if total_swap > 0 {
        (used_swap as f64 / total_swap as f64 * 100.0) as u64
    } else {
        0
    };
    
    let cpu_count = app.system.cpus().len();
    let cpu_global = app.system.global_cpu_info().cpu_usage();
    
    let info = vec![
        Line::from(vec![
            Span::styled(" CPU", Style::default().fg(Color::Yellow)),
            Span::raw(format!(": {} 核心  |  全局使用率: {:.1}%", cpu_count, cpu_global)),
        ]),
        Line::from(vec![
            Span::styled(" 内存", Style::default().fg(Color::Green)),
            Span::raw(format!(": 已用 {:.2} MB / 总计 {:.2} MB ({:.1}%)",
                used_memory as f64 / 1024.0 / 1024.0,
                total_memory as f64 / 1024.0 / 1024.0,
                memory_usage,
            )),
        ]),
        Line::from(vec![
            Span::styled(" 交换", Style::default().fg(Color::Blue)),
            Span::raw(format!(": 已用 {:.2} MB / 总计 {:.2} MB ({:.1}%)",
                used_swap as f64 / 1024.0 / 1024.0,
                total_swap as f64 / 1024.0 / 1024.0,
                swap_usage,
            )),
        ]),
    ];
    
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Gray))
        .title(" 系统信息 ");
    
    let paragraph = Paragraph::new(info)
        .block(block)
        .wrap(Wrap { trim: true });
    
    f.render_widget(paragraph, area);
}

fn draw_process_table(f: &mut Frame, app: &AppState, area: Rect) {
    // 显示过滤文本（使用当前输入或已应用的过滤）
    let filter_display = if app.is_filtering {
        &app.filter_input
    } else {
        &app.filter_text
    };
    
    // 表头 - 显示列名和对应的排序键，只用箭头图标表示排序方向
    let header = vec![
        if app.sort_column == SortColumn::Pid {
            format!("[1]PID {}", if app.sort_reverse { "▼" } else { "▲" })
        } else {
            "[1]PID".to_string()
        },
        if app.sort_column == SortColumn::Name {
            format!("[2]名称{}", if app.sort_reverse { "▼" } else { "▲" })
        } else {
            "[2]名称".to_string()
        },
        if app.sort_column == SortColumn::Cpu {
            format!("[3]CPU% {}", if app.sort_reverse { "▼" } else { "▲" })
        } else {
            "[3]CPU%".to_string()
        },
        if app.sort_column == SortColumn::Memory {
            format!("[4]内存 {}", if app.sort_reverse { "▼" } else { "▲" })
        } else {
            "[4]内存".to_string()
        },
        if app.sort_column == SortColumn::Status {
            format!("[5]状态{}", if app.sort_reverse { "▼" } else { "▲" })
        } else {
            "[5]状态".to_string()
        },
        if app.sort_column == SortColumn::User {
            format!("[6]用户{}", if app.sort_reverse { "▼" } else { "▲" })
        } else {
            "[6]用户".to_string()
        },
        "命令".to_string(),
    ];
    
    // 表格行
    let rows: Vec<Row> = app.processes
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let cpu_style = if p.cpu_usage > 80.0 {
                Style::default().fg(Color::Red)
            } else if p.cpu_usage > 50.0 {
                Style::default().fg(Color::Yellow)
            } else {
                Style::default()
            };
            
            let is_selected = i == app.selected_index;
            let row_style = if is_selected {
                Style::default()
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            
            Row::new(vec![
                Cell::from(p.pid.to_string()),
                Cell::from(p.name.clone()),
                Cell::from(format!("{:.1}", p.cpu_usage)).style(cpu_style),
                Cell::from(p.memory_mb.clone()),
                Cell::from(p.status.clone()),
                Cell::from(p.user.clone()),
                Cell::from(p.command.clone()),
            ]).style(row_style)
        })
        .collect();
    
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Gray))
        .title(format!(" 进程列表 - 过滤: {} ", filter_display));
    
    let table = Table::new(rows, [
        Constraint::Length(10),
        Constraint::Length(20),
        Constraint::Length(10),
        Constraint::Length(12),
        Constraint::Length(10),
        Constraint::Length(10),
        Constraint::Min(0),
    ])
    .header(Row::new(header.iter().map(|h| {
        Cell::from(h.as_str())
            .style(Style::default().fg(Color::Cyan))
    }).collect::<Vec<_>>()))
    .block(block)
    .highlight_style(Style::default().add_modifier(Modifier::BOLD));
    
    let mut table_state = TableState::default();
    table_state.select(Some(app.selected_index.min(app.processes.len().saturating_sub(1))));
    
    f.render_stateful_widget(table, area, &mut table_state);
}

fn draw_shortcuts_bar(f: &mut Frame, app: &mut AppState, area: Rect) {
    let message = if let Some(msg) = &app.message {
        if app.message_time.elapsed() < Duration::from_secs(3) {
            Some(msg.clone())
        } else {
            app.message = None;
            None
        }
    } else {
        None
    };
    
    // 快捷键提示（分两行显示）
    let shortcuts = if app.is_filtering {
        // 过滤模式：显示正在输入的文本
        vec![
            Line::from(vec![
                Span::styled("过滤模式", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
                Span::raw(": "),
                Span::styled(&app.filter_input, Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
                Span::raw("_"), // 光标
            ]),
            Line::from(vec![
                Span::styled("Enter", Style::default().fg(Color::Green)),
                Span::raw(" 确认 | "),
                Span::styled("Esc", Style::default().fg(Color::Red)),
                Span::raw(" 取消"),
            ]),
        ]
    } else if let Some(ref msg) = message {
        // 如果有消息，只显示消息
        vec![
            Line::from(vec![
                Span::styled(msg, Style::default().fg(Color::Green).add_modifier(Modifier::BOLD)),
            ]),
            Line::from(vec![
                Span::styled("提示: 按 / 进入过滤模式", Style::default().fg(Color::Gray)),
            ]),
        ]
    } else {
        // 显示快捷键
        vec![
            Line::from(vec![
                Span::styled("1-6", Style::default().fg(Color::Cyan)),
                Span::raw("排序(再次按切换) | "),
                Span::styled("r", Style::default().fg(Color::Cyan)),
                Span::raw("切换升/降序 | "),
                Span::styled("/", Style::default().fg(Color::Cyan)),
                Span::raw("过滤 | "),
                Span::styled("Esc", Style::default().fg(Color::Cyan)),
                Span::raw("清除过滤"),
            ]),
            Line::from(vec![
                Span::styled("↑/↓", Style::default().fg(Color::Cyan)),
                Span::raw("移动 | "),
                Span::styled("PgUp/PgDn", Style::default().fg(Color::Cyan)),
                Span::raw("翻页 | "),
                Span::styled("Enter", Style::default().fg(Color::Cyan)),
                Span::raw("终止进程 | "),
                Span::styled("R", Style::default().fg(Color::Cyan)),
                Span::raw("刷新 | "),
                Span::styled("q", Style::default().fg(Color::Cyan)),
                Span::raw("退出"),
            ]),
        ]
    };
    
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Gray))
        .title(" 快捷键提示 ");
    
    let paragraph = Paragraph::new(shortcuts)
        .block(block)
        .alignment(Alignment::Center)
        .wrap(Wrap { trim: true });
    
    f.render_widget(paragraph, area);
}

fn handle_input(app: &mut AppState, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Char('q') => return false,
        KeyCode::Char('R') => {
            app.refresh_processes();
            app.set_message("已刷新进程列表".to_string());
        }
        KeyCode::Up => {
            if app.selected_index > 0 {
                app.selected_index -= 1;
            }
        }
        KeyCode::Down => {
            if app.selected_index < app.processes.len().saturating_sub(1) {
                app.selected_index += 1;
            }
        }
        KeyCode::PageUp => {
            app.selected_index = app.selected_index.saturating_sub(10);
        }
        KeyCode::PageDown => {
            app.selected_index = (app.selected_index + 10).min(app.processes.len().saturating_sub(1));
        }
        // 数字键1-6：排序（仅在非过滤模式下生效）
        KeyCode::Char('1') if !app.is_filtering => {
            if app.sort_column == SortColumn::Pid {
                // 如果已经是该字段，切换排序方向
                app.sort_reverse = !app.sort_reverse;
                let status = if app.sort_reverse { "降序" } else { "升序" };
                app.refresh_processes();
                app.set_message(format!("已切换为{}排序", status));
            } else {
                // 否则选择新字段
                app.sort_column = SortColumn::Pid;
                app.sort_reverse = true; // 默认降序
                app.refresh_processes();
            }
        }
        KeyCode::Char('2') if !app.is_filtering => {
            if app.sort_column == SortColumn::Name {
                app.sort_reverse = !app.sort_reverse;
                let status = if app.sort_reverse { "降序" } else { "升序" };
                app.refresh_processes();
                app.set_message(format!("已切换为{}排序", status));
            } else {
                app.sort_column = SortColumn::Name;
                app.sort_reverse = true;
                app.refresh_processes();
            }
        }
        KeyCode::Char('3') if !app.is_filtering => {
            if app.sort_column == SortColumn::Cpu {
                app.sort_reverse = !app.sort_reverse;
                let status = if app.sort_reverse { "降序" } else { "升序" };
                app.refresh_processes();
                app.set_message(format!("已切换为{}排序", status));
            } else {
                app.sort_column = SortColumn::Cpu;
                app.sort_reverse = true;
                app.refresh_processes();
            }
        }
        KeyCode::Char('4') if !app.is_filtering => {
            if app.sort_column == SortColumn::Memory {
                app.sort_reverse = !app.sort_reverse;
                let status = if app.sort_reverse { "降序" } else { "升序" };
                app.refresh_processes();
                app.set_message(format!("已切换为{}排序", status));
            } else {
                app.sort_column = SortColumn::Memory;
                app.sort_reverse = true;
                app.refresh_processes();
            }
        }
        KeyCode::Char('5') if !app.is_filtering => {
            if app.sort_column == SortColumn::Status {
                app.sort_reverse = !app.sort_reverse;
                let status = if app.sort_reverse { "降序" } else { "升序" };
                app.refresh_processes();
                app.set_message(format!("已切换为{}排序", status));
            } else {
                app.sort_column = SortColumn::Status;
                app.sort_reverse = true;
                app.refresh_processes();
            }
        }
        KeyCode::Char('6') if !app.is_filtering => {
            if app.sort_column == SortColumn::User {
                app.sort_reverse = !app.sort_reverse;
                let status = if app.sort_reverse { "降序" } else { "升序" };
                app.refresh_processes();
                app.set_message(format!("已切换为{}排序", status));
            } else {
                app.sort_column = SortColumn::User;
                app.sort_reverse = true;
                app.refresh_processes();
            }
        }
        KeyCode::Char('r') if !app.is_filtering => {
            app.sort_reverse = !app.sort_reverse;
            let status = if app.sort_reverse { "降序" } else { "升序" };
            app.refresh_processes();
            app.set_message(format!("已切换为{}排序", status));
        }
        KeyCode::Char('/') => {
            app.filter_text.clear();
            app.filter_input.clear();
            app.is_filtering = true;
            app.set_message("输入过滤条件 (PID/名称/命令)，按 Enter 确认，Esc 取消".to_string());
        }
        KeyCode::Enter => {
            if app.is_filtering {
                // 确认过滤
                app.filter_text = app.filter_input.clone();
                app.is_filtering = false;
                app.refresh_processes();
                if app.filter_text.is_empty() {
                    app.set_message("已清除过滤".to_string());
                } else {
                    app.set_message(format!("已应用过滤: {}", app.filter_text));
                }
            } else {
                app.kill_selected_process();
            }
        }
        KeyCode::Esc => {
            if app.is_filtering {
                // 取消过滤输入，恢复之前的过滤
                app.is_filtering = false;
                app.filter_input = app.filter_text.clone();
                app.set_message("已取消过滤输入".to_string());
            } else if !app.filter_text.is_empty() {
                // 清除过滤
                app.filter_text.clear();
                app.filter_input.clear();
                app.refresh_processes();
                app.set_message("已清除过滤".to_string());
            }
        }
        KeyCode::Backspace => {
            // 删除过滤输入的最后一个字符
            if app.is_filtering && !app.filter_input.is_empty() {
                app.filter_input.pop();
            }
        }
        KeyCode::Char('\x08') | KeyCode::Char('\x7f') => {
            // 处理退格字符（某些终端下 Backspace 可能被识别为这些字符）
            if app.is_filtering && !app.filter_input.is_empty() {
                app.filter_input.pop();
            }
        }
        KeyCode::Char(c) => {
            // 在某些终端中，Backspace 可能被映射为 Ctrl+h
            // 检查是否是 Ctrl+h（带有 control 修饰符的 'h'）
            if key.modifiers.contains(KeyModifiers::CONTROL) && c == 'h' {
                if app.is_filtering && !app.filter_input.is_empty() {
                    app.filter_input.pop();
                }
            } else if app.is_filtering && !c.is_control() {
                // 过滤输入（排除控制字符）
                app.filter_input.push(c);
            }
        }
        _ => {}
    }
    
    true
}

fn main() -> Result<(), io::Error> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    
    let mut app = AppState::new();
    app.refresh_processes();
    
    // 设置 Ctrl+C 信号处理
    let running = Arc::new(AtomicBool::new(true));
    let r = running.clone();
    
    let mut signals = Signals::new([SIGINT])?;
    std::thread::spawn(move || {
        for _ in signals.forever() {
            r.store(false, Ordering::Relaxed);
        }
    });
    
    let mut last_refresh = Instant::now();
    let refresh_interval = Duration::from_secs(2);
    
    let result = loop {
        // 检查是否收到 Ctrl+C 信号，直接退出
        if !running.load(Ordering::Relaxed) {
            break Ok(());
        }
        
        terminal.draw(|f| draw(f, &mut app))?;
        
        if last_refresh.elapsed() >= refresh_interval {
            app.refresh_processes();
            last_refresh = Instant::now();
        }
        
        if event::poll(Duration::from_millis(100))? {
            if let Event::Key(key) = event::read()? {
                if !handle_input(&mut app, key) {
                    break Ok(());
                }
            }
        }
    };
    
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;
    
    result
}
