//! Draws the app state. Reads nothing from the system.

use crate::app::{App, History, Mode, SortKey};
use crate::format;
use crate::model::{ProcRow, Snapshot};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph};
use ratatui::Frame;
use std::borrow::Cow;

const MIN_WIDTH: u16 = 40;
const MIN_HEIGHT: u16 = 10;
/// Below this size the panels shrink to four plain lines.
const FULL_WIDTH: u16 = 80;
const FULL_HEIGHT: u16 = 22;
/// Width of one `0 ████████ 100%` cell in the CPU panel.
const CORE_WIDTH: u16 = 18;

/// The scales of the text graphs, an eighth of a cell at a time.
const EIGHTHS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

const DIM: Style = Style::new().fg(Color::DarkGray);
const ACCENT: Color = Color::Cyan;

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let text = format!("Too small: needs {MIN_WIDTH}x{MIN_HEIGHT}");
        frame.render_widget(Paragraph::new(text), area);
        return;
    }
    let full = area.width >= FULL_WIDTH && area.height >= FULL_HEIGHT;
    let top_height = match &app.snapshot {
        Some(s) if full => {
            let rows = core_rows(s.cores.len(), cpu_width(area.width) - 2);
            // Borders, core bars, and at least three rows of graph. Ten rows
            // is what memory, network and disk need beside it.
            (rows + 5).clamp(10, area.height / 2)
        }
        _ => 4,
    };
    let [title, top, table, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(top_height),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(area);

    frame.render_widget(title_line(app), title);
    match &app.snapshot {
        None => frame.render_widget("Reading…".dim(), top),
        Some(s) if full => {
            let [cpu, rest] = Layout::horizontal([
                Constraint::Length(cpu_width(area.width)),
                Constraint::Min(0),
            ])
            .areas(top);
            draw_cpu(frame, cpu, s, &app.history.cpu);
            draw_resources(frame, rest, s, app);
        }
        Some(s) => draw_compact(frame, top, s),
    }
    draw_processes(frame, table, app);
    frame.render_widget(footer_line(app), footer);
    if app.mode == Mode::Help {
        draw_help(frame, area);
    }
}

fn title_line(app: &App) -> Line<'static> {
    let mut spans = vec![Span::from(" pulsetop ").bold().fg(ACCENT)];
    if app.demo {
        spans.push(Span::from(" DEMO DATA ").black().on_yellow());
    }
    if let Some(s) = &app.snapshot {
        let [a, b, c] = s.load;
        spans.push(Span::from(format!(
            "  up {}  load {a:.2} {b:.2} {c:.2}",
            format::uptime(s.uptime)
        )));
    }
    let every = app.interval.as_secs_f64();
    spans.push(Span::styled(format!("  every {every}s"), DIM));
    Line::from(spans)
}

fn cpu_width(total: u16) -> u16 {
    total * 3 / 5
}

fn core_columns(cores: usize, width: u16) -> usize {
    usize::from(width / CORE_WIDTH).clamp(1, cores.max(1))
}

fn core_rows(cores: usize, width: u16) -> u16 {
    cores.div_ceil(core_columns(cores, width)) as u16
}

fn panel(title: impl Into<Line<'static>>) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(DIM)
        // Without a colour of its own, a title takes the border's.
        .title_style(Style::new().fg(Color::Reset))
        .title(title)
}

fn draw_cpu(frame: &mut Frame, area: Rect, s: &Snapshot, history: &History) {
    let title = Line::from(vec![
        Span::from(" CPU ").bold(),
        Span::from(format!("{:.0}% ", s.cpu)).fg(heat(s.cpu)),
    ]);
    let block = panel(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = core_rows(s.cores.len(), inner.width).min(inner.height.saturating_sub(1));
    let [graph, cores] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(rows)]).areas(inner);
    draw_graph(frame, graph, history);

    let columns = core_columns(s.cores.len(), cores.width);
    let cell = usize::from(cores.width) / columns;
    let lines = s.cores.chunks(columns).enumerate().map(|(row, chunk)| {
        let mut spans = Vec::new();
        for (i, &usage) in chunk.iter().enumerate() {
            let bar_width = cell.saturating_sub(10);
            spans.push(Span::styled(format!("{:>3} ", row * columns + i), DIM));
            spans.extend(bar(usage / 100.0, bar_width, heat(usage)));
            spans.push(Span::from(format!("{usage:>4.0}% ")));
        }
        Line::from(spans)
    });
    frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()), cores);
}

/// CPU history filling `area`, newest on the right, 0 to 100%.
fn draw_graph(frame: &mut Frame, area: Rect, history: &History) {
    let width = usize::from(area.width);
    let values: Vec<f64> = history.last(width).collect();
    let pad = width - values.len();
    let lines = (0..area.height).map(|row| {
        let below = f64::from(area.height - 1 - row);
        // Coloured by height, so the shape reads the same as the core bars.
        let color = heat((below + 1.0) / f64::from(area.height) * 100.0);
        let text: String = std::iter::repeat_n(' ', pad)
            .chain(values.iter().map(|v| {
                let height = v / 100.0 * f64::from(area.height);
                eighth((height - below).clamp(0.0, 1.0))
            }))
            .collect();
        Line::from(text).fg(color)
    });
    frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()), area);
}

fn draw_resources(frame: &mut Frame, area: Rect, s: &Snapshot, app: &App) {
    let [mem_area, io_area] =
        Layout::vertical([Constraint::Length(4), Constraint::Min(0)]).areas(area);
    let block = panel(" Memory ".bold());
    let inner = block.inner(mem_area);
    frame.render_widget(block, mem_area);
    let width = usize::from(inner.width);
    let lines = vec![
        usage_line("RAM ", s.mem.used, s.mem.total, width),
        usage_line("Swap", s.mem.swap_used, s.mem.swap_total, width),
    ];
    frame.render_widget(Paragraph::new(lines), inner);

    let block = panel(" Network and disk ".bold());
    let inner = block.inner(io_area);
    frame.render_widget(block, io_area);
    let width = usize::from(inner.width);
    let h = &app.history;
    let lines = vec![
        io_line("Net ↓  ", s.net.read, &h.net_in, width, Color::Green),
        io_line("Net ↑  ", s.net.written, &h.net_out, width, Color::Magenta),
        io_line("Disk R ", s.disk.read, &h.disk_read, width, Color::Blue),
        io_line(
            "Disk W ",
            s.disk.written,
            &h.disk_written,
            width,
            Color::Yellow,
        ),
    ];
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_compact(frame: &mut Frame, area: Rect, s: &Snapshot) {
    let width = usize::from(area.width);
    let mut cpu = vec![Span::from("CPU  ")];
    cpu.extend(bar(s.cpu / 100.0, width.saturating_sub(18), heat(s.cpu)));
    cpu.push(Span::from(format!(" {:>10.0}%", s.cpu)));
    let io = |name: &str, a: &str, b: &str, rate: crate::model::IoRate| {
        let (r, w) = (format::rate(rate.read), format::rate(rate.written));
        Line::from(format!("{name} {a} {r:<9} {b} {w}"))
    };
    let lines = vec![
        Line::from(cpu),
        usage_line("RAM ", s.mem.used, s.mem.total, width),
        io("Net ", "↓", "↑", s.net),
        io("Disk", "R", "W", s.disk),
    ];
    frame.render_widget(Paragraph::new(lines), area);
}

fn usage_line(label: &'static str, used: u64, total: u64, width: usize) -> Line<'static> {
    let share = if total == 0 {
        0.0
    } else {
        used as f64 / total as f64
    };
    let mut spans = vec![Span::from(format!("{label} "))];
    spans.extend(bar(share, width.saturating_sub(18), heat(share * 100.0)));
    let amount = if total == 0 {
        "none".to_owned()
    } else {
        format!("{}/{}", format::bytes(used), format::bytes(total))
    };
    spans.push(Span::from(format!(" {amount:>11}")));
    Line::from(spans)
}

/// A rate with its recent history, scaled to the highest value in view.
fn io_line(
    label: &'static str,
    now: f64,
    history: &History,
    width: usize,
    color: Color,
) -> Line<'static> {
    let graph_width = width.saturating_sub(18);
    let values: Vec<f64> = history.last(graph_width).collect();
    let max = values.iter().copied().fold(1.0, f64::max);
    let graph: String = values.iter().map(|v| eighth(v / max)).collect();
    Line::from(vec![
        Span::from(label),
        Span::from(format!("{:>8}  ", format::rate(now))),
        Span::from(format!("{graph:>graph_width$}")).fg(color),
    ])
}

fn draw_processes(frame: &mut Frame, area: Rect, app: &mut App) {
    let (shown, all) = app.counts();
    let count = if app.snapshot.is_none() {
        " Processes ".to_owned()
    } else if shown == all {
        format!(" {all} processes ")
    } else {
        format!(" {shown} of {all} processes ")
    };
    let mut title = vec![Span::from(count).bold()];
    if !app.filter.is_empty() {
        title.push(Span::from(format!("matching \"{}\" ", clean(&app.filter))).fg(ACCENT));
    }
    let block = panel(Line::from(title));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let header = header_line(app.sort, app.descending);
    let width = usize::from(inner.width);
    let page = usize::from(inner.height.saturating_sub(1));
    let mut lines = vec![header];
    lines.extend(
        app.visible_rows(page)
            .map(|(p, selected)| process_line(p, selected, width)),
    );
    frame.render_widget(Paragraph::new(lines), inner);
}

fn header_line(sort: SortKey, descending: bool) -> Line<'static> {
    let arrow = if descending { "▼" } else { "▲" };
    let title = |key, name: &str| {
        if key == sort {
            format!("{name}{arrow}")
        } else {
            name.to_owned()
        }
    };
    Line::from(format!(
        "{:>7} {:<10} {:>7} {:>6}  {}",
        title(SortKey::Pid, "PID"),
        title(SortKey::User, "USER"),
        title(SortKey::Cpu, "CPU%"),
        title(SortKey::Memory, "MEM"),
        title(SortKey::Name, "COMMAND"),
    ))
    .style(Style::new().fg(ACCENT).add_modifier(Modifier::BOLD))
}

fn process_line(p: &ProcRow, selected: bool, width: usize) -> Line<'static> {
    let user: String = clean(&p.user).chars().take(10).collect();
    let cpu = p.cpu.map_or("-".into(), |c| format!("{c:.1}"));
    let mem = p.mem.map_or("-".into(), format::bytes);
    let color = match p.cpu {
        Some(c) if c >= 1.0 => heat(c),
        _ => Color::Reset,
    };
    let line = Line::from(vec![
        Span::from(format!("{:>7} {user:<10} ", p.pid)),
        Span::from(format!("{cpu:>7}")).fg(color),
        Span::from(format!(" {mem:>6}  ")),
        Span::from(format!("{:<width$}", clean(&p.name))),
    ]);
    if selected {
        line.style(Style::new().add_modifier(Modifier::REVERSED))
    } else {
        line
    }
}

fn footer_line(app: &App) -> Line<'static> {
    match &app.mode {
        Mode::Confirm(target) => {
            let name = clean(&target.name).into_owned();
            Line::from(format!(
                " End {name} ({})?  y = yes, any other key = no",
                target.pid
            ))
            .black()
            .on_yellow()
        }
        Mode::Filter => Line::from(vec![
            Span::from(" Filter: ").fg(ACCENT),
            Span::from(clean(&app.filter).into_owned()),
            Span::from("█").fg(ACCENT),
            Span::styled("  Enter keep  Esc clear", DIM),
        ]),
        _ => match &app.status {
            Some(status) => Line::from(format!(" {}", clean(status))).fg(Color::Yellow),
            None => {
                let mut spans = Vec::new();
                for (key, what) in [
                    ("↑↓", "select"),
                    ("/", "filter"),
                    ("s", "sort"),
                    ("k", "end"),
                    ("?", "help"),
                    ("q", "quit"),
                ] {
                    spans.push(Span::from(format!(" {key}")).bold().fg(ACCENT));
                    spans.push(Span::styled(format!(" {what} "), DIM));
                }
                Line::from(spans)
            }
        },
    }
}

fn draw_help(frame: &mut Frame, area: Rect) {
    const HELP: &[(&str, &str)] = &[
        ("↑ ↓ PgUp PgDn", "select a process"),
        ("Home End", "first, last"),
        ("/", "filter by name, user, PID"),
        ("s", "sort by the next column"),
        ("r", "reverse the order"),
        ("k", "end the selected process"),
        ("+ -", "refresh slower, faster"),
        ("Esc", "clear selection, filter"),
        ("q Ctrl-C", "quit"),
    ];
    let width = 46.min(area.width);
    let height = (HELP.len() as u16 + 2).min(area.height);
    let popup = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };
    let lines: Vec<Line> = HELP
        .iter()
        .map(|(key, what)| {
            Line::from(vec![
                Span::from(format!(" {key:<14} ")).fg(ACCENT),
                Span::from(*what),
            ])
        })
        .collect();
    let block = panel(" Keys ".bold())
        .title_bottom(Line::from(" any key closes ").alignment(Alignment::Right));
    frame.render_widget(Clear, popup);
    frame.render_widget(Paragraph::new(lines).block(block), popup);
}

/// `width` cells, `share` of them filled.
fn bar(share: f64, width: usize, color: Color) -> [Span<'static>; 2] {
    let filled = ((share.clamp(0.0, 1.0) * width as f64).round() as usize).min(width);
    [
        Span::from("█".repeat(filled)).fg(color),
        Span::styled("░".repeat(width - filled), DIM),
    ]
}

fn eighth(share: f64) -> char {
    EIGHTHS[(share.clamp(0.0, 1.0) * 8.0).round() as usize]
}

/// Terminal palette colours, so the user's own theme applies.
fn heat(percent: f64) -> Color {
    match percent {
        p if p < 50.0 => Color::Green,
        p if p < 80.0 => Color::Yellow,
        _ => Color::Red,
    }
}

/// Process names are chosen by whoever wrote the program. Control characters
/// in one must not reach the terminal, where they could move the cursor or
/// worse.
fn clean(text: &str) -> Cow<'_, str> {
    if text.contains(char::is_control) {
        text.replace(char::is_control, "?").into()
    } else {
        text.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{IoRate, Memory};
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::Terminal;
    use std::time::Duration;

    fn app() -> App {
        let row = |pid, name: &str, cpu, mem| ProcRow {
            pid,
            start: 1,
            user: "a-very-long-user".into(),
            name: name.into(),
            cpu,
            mem,
        };
        let mut app = App::new(Duration::from_secs(1), false);
        app.on_snapshot(Snapshot {
            cpu: 42.0,
            cores: vec![10.0, 90.0, 0.0, 100.0, 55.0, 42.0, 1.0, 2.0],
            mem: Memory {
                total: 16 << 30,
                used: 11 << 30,
                swap_total: 0,
                swap_used: 0,
            },
            net: IoRate {
                read: 2048.0,
                written: 100.0,
            },
            disk: IoRate {
                read: 0.0,
                written: 5e6,
            },
            load: [1.0, 2.0, 3.0],
            uptime: Duration::from_secs(90_000),
            procs: vec![
                row(77, "compiler", Some(1234.5), Some(3 << 30)),
                row(1, "init", None, None),
                row(9, "bad\x1b[2Jname\n", Some(0.0), Some(1)),
            ],
        });
        app
    }

    fn screen(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| draw(f, app)).unwrap();
        terminal.backend().to_string()
    }

    fn press(app: &mut App, code: KeyCode) {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn line<'a>(screen: &'a str, needle: &str) -> &'a str {
        screen
            .lines()
            .find(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("no {needle:?} in\n{screen}"))
    }

    #[test]
    fn shows_every_resource_and_process() {
        let s = screen(&mut app(), 100, 30);
        assert!(line(&s, "CPU").contains("42%"));
        assert!(line(&s, "RAM").contains("11G/16G"));
        assert!(line(&s, "Swap").contains("none"));
        assert!(line(&s, "Net ↓").contains("2.0K/s"));
        assert!(line(&s, "Disk W").contains("4.8M/s"));
        assert!(s.contains("up 1d 01:00") && s.contains("load 1.00 2.00 3.00"));
        assert!(line(&s, "compiler").contains("1234.5   3.0G"));
        assert!(s.contains("CPU%▼"));
    }

    #[test]
    fn unknown_values_are_dashes_not_zeros() {
        let s = screen(&mut app(), 100, 30);
        let init = line(&s, "init");
        assert_eq!(init.matches(" - ").count(), 2, "{init}");
        assert!(!init.contains('0'), "{init}");
    }

    #[test]
    fn control_characters_never_reach_the_terminal() {
        let mut app = app();
        press(&mut app, KeyCode::End);
        press(&mut app, KeyCode::Up);
        press(&mut app, KeyCode::Char('k'));
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        for cell in terminal.backend().buffer().content() {
            assert!(!cell.symbol().contains(char::is_control));
        }
        assert!(terminal
            .backend()
            .to_string()
            .contains("End bad?[2Jname? (9)?"));
    }

    #[test]
    fn every_size_and_mode_draws_without_panicking() {
        for keys in ["", "/x", "?", "k"] {
            let mut app = app();
            press(&mut app, KeyCode::Down);
            keys.chars().for_each(|c| press(&mut app, KeyCode::Char(c)));
            // Both sides of every size where the layout changes.
            for width in [1, 2, 3, 39, 40, 41, 79, 80, 81, 120, 250] {
                for height in (1..=30).chain([60, 100]) {
                    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                    terminal.draw(|f| draw(f, &mut app)).unwrap();
                }
            }
        }
        screen(&mut App::new(Duration::from_secs(1), true), 100, 30);
    }

    #[test]
    fn many_cores_leave_room_for_processes() {
        let mut app = app();
        let mut s = app.snapshot.clone().unwrap();
        s.cores = vec![50.0; 256];
        app.on_snapshot(s);
        assert!(screen(&mut app, 100, 30).contains("compiler"));
    }

    #[test]
    fn small_terminals_get_the_compact_view_or_a_message() {
        let s = screen(&mut app(), 60, 14);
        assert!(s.contains("RAM") && s.contains("compiler"));
        assert!(screen(&mut app(), 30, 5).contains("Too small"));
    }

    #[test]
    fn demo_data_is_labelled() {
        assert!(!screen(&mut app(), 100, 30).contains("DEMO DATA"));
        let mut app = App::new(Duration::from_secs(1), true);
        assert!(screen(&mut app, 100, 30).contains("DEMO DATA"));
    }

    #[test]
    fn before_the_first_reading_nothing_is_claimed() {
        let mut app = App::new(Duration::from_secs(1), false);
        let s = screen(&mut app, 100, 30);
        assert!(s.contains("Reading…") && !s.contains("0 processes"), "{s}");
    }
}
