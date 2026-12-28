//! Everything the program knows between frames, and what each key does to it.
//! No terminal and no system calls, so all of it can be tested directly.

use crate::model::{ProcRow, Snapshot};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::time::Duration;

/// Refresh rates that `+` and `-` step through.
const INTERVALS_MS: [u64; 6] = [250, 500, 1000, 2000, 5000, 10_000];
/// Samples kept for the graphs. Wider than any likely terminal.
const HISTORY: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SortKey {
    Cpu,
    Memory,
    Pid,
    User,
    Name,
}

impl SortKey {
    fn next(self) -> Self {
        match self {
            Self::Cpu => Self::Memory,
            Self::Memory => Self::Pid,
            Self::Pid => Self::User,
            Self::User => Self::Name,
            Self::Name => Self::Cpu,
        }
    }

    /// The direction people expect first: biggest use, but lowest PID.
    fn starts_descending(self) -> bool {
        matches!(self, Self::Cpu | Self::Memory)
    }
}

/// A process picked by the user. Start time included, so that a reused PID is
/// never mistaken for it.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub pid: i32,
    pub start: u64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Mode {
    Normal,
    /// Typing into the filter.
    Filter,
    /// Asking whether to end this process.
    Confirm(Target),
    Help,
}

/// What a key press asks the rest of the program to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Quit,
    SetInterval(Duration),
    Terminate(Target),
}

/// Recent values, oldest first.
#[derive(Default)]
pub struct History(VecDeque<f64>);

impl History {
    fn push(&mut self, value: f64) {
        if self.0.len() == HISTORY {
            self.0.pop_front();
        }
        self.0.push_back(value);
    }

    /// The latest `n` values, oldest first.
    pub fn last(&self, n: usize) -> impl Iterator<Item = f64> + '_ {
        self.0.iter().skip(self.0.len().saturating_sub(n)).copied()
    }
}

#[derive(Default)]
pub struct Histories {
    pub cpu: History,
    pub net_in: History,
    pub net_out: History,
    pub disk_read: History,
    pub disk_written: History,
}

pub struct App {
    pub demo: bool,
    pub mode: Mode,
    pub interval: Duration,
    pub sort: SortKey,
    pub descending: bool,
    pub filter: String,
    /// One line of feedback, cleared by the next key.
    pub status: Option<String>,
    pub snapshot: Option<Snapshot>,
    pub history: Histories,
    /// Indices into `snapshot.procs` after filtering, in display order.
    rows: Vec<usize>,
    selected: Option<(i32, u64)>,
    offset: usize,
    /// Rows that fit on screen, as of the last frame.
    page: usize,
}

impl App {
    pub fn new(interval: Duration, demo: bool) -> Self {
        Self {
            demo,
            mode: Mode::Normal,
            interval,
            sort: SortKey::Cpu,
            descending: true,
            filter: String::new(),
            status: None,
            snapshot: None,
            history: Histories::default(),
            rows: Vec::new(),
            selected: None,
            offset: 0,
            page: 1,
        }
    }

    pub fn on_snapshot(&mut self, snapshot: Snapshot) {
        self.history.cpu.push(snapshot.cpu);
        self.history.net_in.push(snapshot.net.read);
        self.history.net_out.push(snapshot.net.written);
        self.history.disk_read.push(snapshot.disk.read);
        self.history.disk_written.push(snapshot.disk.written);
        // Row numbers refer to the old snapshot, so look before replacing it.
        let old_row = self.selected_row();
        self.snapshot = Some(snapshot);
        self.arrange_near(old_row);
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Option<Action> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            return Some(Action::Quit);
        }
        self.status = None;
        match std::mem::replace(&mut self.mode, Mode::Normal) {
            Mode::Normal => self.on_normal_key(key.code),
            Mode::Filter => {
                self.on_filter_key(key.code, ctrl);
                None
            }
            Mode::Confirm(target) => match key.code {
                KeyCode::Char('y') => Some(Action::Terminate(target)),
                _ => {
                    self.status = Some("Cancelled".into());
                    None
                }
            },
            // Any key closes the help.
            Mode::Help => None,
        }
    }

    fn on_normal_key(&mut self, code: KeyCode) -> Option<Action> {
        let page = self.page as isize;
        match code {
            KeyCode::Char('q') => return Some(Action::Quit),
            KeyCode::Char('?') | KeyCode::Char('h') => self.mode = Mode::Help,
            KeyCode::Char('/') => self.mode = Mode::Filter,
            KeyCode::Char('s') => {
                self.sort = self.sort.next();
                self.descending = self.sort.starts_descending();
                self.arrange();
            }
            KeyCode::Char('r') => {
                self.descending = !self.descending;
                self.arrange();
            }
            KeyCode::Char('+') | KeyCode::Char('=') => return self.step_interval(true),
            KeyCode::Char('-') => return self.step_interval(false),
            KeyCode::Char('k') => match self.target() {
                Some(target) => self.mode = Mode::Confirm(target),
                None => self.status = Some("Select a process first with ↑ ↓".into()),
            },
            KeyCode::Up => self.move_by(-1),
            KeyCode::Down => self.move_by(1),
            KeyCode::PageUp => self.move_by(-page),
            KeyCode::PageDown => self.move_by(page),
            KeyCode::Home => self.move_by(isize::MIN),
            KeyCode::End => self.move_by(isize::MAX),
            // First give up the selection, then the filter.
            KeyCode::Esc if self.selected.is_some() => {
                self.selected = None;
                self.offset = 0;
            }
            KeyCode::Esc => {
                self.filter.clear();
                self.arrange();
            }
            _ => {}
        }
        None
    }

    fn on_filter_key(&mut self, code: KeyCode, ctrl: bool) {
        match code {
            KeyCode::Enter => return,
            KeyCode::Esc => {
                self.filter.clear();
                self.arrange();
                return;
            }
            KeyCode::Backspace => {
                self.filter.pop();
            }
            KeyCode::Char(c) if !ctrl => self.filter.push(c),
            _ => {}
        }
        self.mode = Mode::Filter;
        self.arrange();
    }

    fn step_interval(&mut self, longer: bool) -> Option<Action> {
        let now = self.interval.as_millis() as u64;
        let next = if longer {
            INTERVALS_MS.into_iter().find(|&ms| ms > now)
        } else {
            INTERVALS_MS.into_iter().rev().find(|&ms| ms < now)
        }?;
        self.interval = Duration::from_millis(next);
        Some(Action::SetInterval(self.interval))
    }

    fn arrange(&mut self) {
        self.arrange_near(self.selected_row());
    }

    /// Filters and sorts the current snapshot. If the selected process is no
    /// longer listed, the selection moves to `old_row`.
    fn arrange_near(&mut self, old_row: Option<usize>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let procs = &snapshot.procs;
        let filter = self.filter.to_lowercase();
        self.rows.clear();
        self.rows
            .extend((0..procs.len()).filter(|&i| matches(&procs[i], &filter)));
        sort(&mut self.rows, procs, self.sort, self.descending);
        if self.selected.is_some() && self.selected_row().is_none() {
            self.select(old_row.unwrap_or(0));
        }
        self.scroll();
    }

    fn move_by(&mut self, delta: isize) {
        let row = match self.selected_row() {
            Some(row) => row.saturating_add_signed(delta),
            // The first press selects the top row instead of moving past it.
            None if delta == isize::MAX => usize::MAX,
            None => 0,
        };
        self.select(row);
        self.scroll();
    }

    /// Selects a row, or the last one if there are not that many.
    fn select(&mut self, row: usize) {
        let row = row.min(self.rows.len().saturating_sub(1));
        self.selected = self.row(row).map(|p| (p.pid, p.start));
    }

    fn scroll(&mut self) {
        let row = self.selected_row().unwrap_or(0);
        self.offset = self
            .offset
            .min(row)
            .max((row + 1).saturating_sub(self.page))
            .min(self.rows.len().saturating_sub(self.page));
    }

    fn row(&self, row: usize) -> Option<&ProcRow> {
        self.snapshot.as_ref()?.procs.get(*self.rows.get(row)?)
    }

    fn selected_row(&self) -> Option<usize> {
        let id = self.selected?;
        let procs = &self.snapshot.as_ref()?.procs;
        self.rows
            .iter()
            .position(|&i| procs.get(i).is_some_and(|p| (p.pid, p.start) == id))
    }

    fn target(&self) -> Option<Target> {
        let p = self.row(self.selected_row()?)?;
        Some(Target {
            pid: p.pid,
            start: p.start,
            name: p.name.to_string(),
        })
    }

    /// Tells the state how many rows fit, and returns the ones to draw with a
    /// flag for the selected one.
    pub fn visible_rows(&mut self, page: usize) -> impl Iterator<Item = (&ProcRow, bool)> {
        self.page = page.max(1);
        self.scroll();
        let selected = self.selected;
        self.rows
            .iter()
            .skip(self.offset)
            .take(page)
            .filter_map(|&i| self.snapshot.as_ref()?.procs.get(i))
            .map(move |p| (p, selected == Some((p.pid, p.start))))
    }

    /// Processes that pass the filter, and all of them.
    pub fn counts(&self) -> (usize, usize) {
        let all = self.snapshot.as_ref().map_or(0, |s| s.procs.len());
        (self.rows.len(), all)
    }
}

fn matches(p: &ProcRow, lowercase_filter: &str) -> bool {
    lowercase_filter.is_empty()
        || p.name.to_lowercase().contains(lowercase_filter)
        || p.user.to_lowercase().contains(lowercase_filter)
        || p.pid.to_string().contains(lowercase_filter)
}

fn sort(rows: &mut [usize], procs: &[ProcRow], key: SortKey, descending: bool) {
    let directed = |o: Ordering| if descending { o.reverse() } else { o };
    // Unknown is not a small number: it goes last whichever way we sort.
    fn known_first<T>(a: Option<T>, b: Option<T>, cmp: impl Fn(T, T) -> Ordering) -> Ordering {
        match (a, b) {
            (Some(a), Some(b)) => cmp(a, b),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
    }
    // The sorts below are stable, so this decides ties and keeps idle
    // processes from swapping places.
    rows.sort_unstable_by_key(|&i| procs[i].pid);
    match key {
        SortKey::Cpu => rows.sort_by(|&a, &b| {
            known_first(procs[a].cpu, procs[b].cpu, |a, b| directed(a.total_cmp(&b)))
        }),
        SortKey::Memory => rows
            .sort_by(|&a, &b| known_first(procs[a].mem, procs[b].mem, |a, b| directed(a.cmp(&b)))),
        SortKey::Pid if descending => rows.reverse(),
        SortKey::Pid => {}
        SortKey::User => rows.sort_by(|&a, &b| directed(procs[a].user.cmp(&procs[b].user))),
        // Lowercasing inside a comparison would do it thousands of times.
        SortKey::Name => {
            rows.sort_by_cached_key(|&i| procs[i].name.to_lowercase());
            if descending {
                rows.reverse();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pid: i32, name: &str, cpu: Option<f64>, mem: Option<u64>) -> ProcRow {
        ProcRow {
            pid,
            start: 1,
            user: "alex".into(),
            name: name.into(),
            cpu,
            mem,
        }
    }

    fn snapshot(procs: Vec<ProcRow>) -> Snapshot {
        Snapshot {
            cpu: 0.0,
            cores: vec![],
            mem: Default::default(),
            net: Default::default(),
            disk: Default::default(),
            load: [0.0; 3],
            uptime: Duration::ZERO,
            procs,
        }
    }

    fn app(procs: Vec<ProcRow>) -> App {
        let mut app = App::new(Duration::from_secs(1), false);
        app.on_snapshot(snapshot(procs));
        app
    }

    fn three() -> Vec<ProcRow> {
        vec![
            row(1, "init", None, None),
            row(20, "Editor", Some(5.0), Some(900)),
            row(300, "build", Some(80.0), Some(100)),
        ]
    }

    fn press(app: &mut App, code: KeyCode) -> Option<Action> {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn typed(app: &mut App, text: &str) {
        for c in text.chars() {
            press(app, KeyCode::Char(c));
        }
    }

    fn pids(app: &mut App) -> Vec<i32> {
        app.visible_rows(100).map(|(p, _)| p.pid).collect()
    }

    fn selected(app: &mut App) -> Option<i32> {
        app.visible_rows(100).find(|(_, s)| *s).map(|(p, _)| p.pid)
    }

    #[test]
    fn unknown_values_sort_last_in_both_directions() {
        let mut app = app(three());
        assert_eq!(pids(&mut app), [300, 20, 1]);
        typed(&mut app, "r");
        assert_eq!(pids(&mut app), [20, 300, 1]);
    }

    #[test]
    fn s_cycles_through_the_columns_and_back() {
        let mut app = app(three());
        let mut seen = vec![];
        for _ in 0..5 {
            typed(&mut app, "s");
            seen.push(pids(&mut app));
        }
        assert_eq!(seen[0], [20, 300, 1], "memory");
        assert_eq!(seen[1], [1, 20, 300], "pid");
        assert_eq!(seen[3], [300, 20, 1], "name, ignoring case");
        assert_eq!(app.sort, SortKey::Cpu);
    }

    #[test]
    fn filter_matches_name_user_or_pid_as_you_type() {
        let mut app = app(three());
        typed(&mut app, "/EDIT");
        assert_eq!(pids(&mut app), [20]);
        press(&mut app, KeyCode::Esc);
        assert_eq!(pids(&mut app).len(), 3);
        typed(&mut app, "/30");
        assert_eq!(pids(&mut app), [300]);
        press(&mut app, KeyCode::Backspace);
        press(&mut app, KeyCode::Backspace);
        typed(&mut app, "alex");
        assert_eq!(pids(&mut app).len(), 3);
    }

    #[test]
    fn letters_typed_into_the_filter_are_not_commands() {
        let mut app = app(three());
        typed(&mut app, "/q");
        assert_eq!(app.mode, Mode::Filter);
        assert_eq!(app.filter, "q");
        press(&mut app, KeyCode::Enter);
        assert_eq!(press(&mut app, KeyCode::Char('q')), Some(Action::Quit));
    }

    #[test]
    fn selection_follows_the_process_not_the_row() {
        let mut app = app(three());
        press(&mut app, KeyCode::Down);
        assert_eq!(selected(&mut app), Some(300));
        let mut later = three();
        later[1].cpu = Some(99.0);
        app.on_snapshot(snapshot(later));
        assert_eq!(pids(&mut app), [20, 300, 1]);
        assert_eq!(selected(&mut app), Some(300));
    }

    #[test]
    fn when_the_selected_process_ends_the_selection_stays_nearby() {
        let mut app = app(three());
        press(&mut app, KeyCode::End);
        assert_eq!(selected(&mut app), Some(1));
        app.on_snapshot(snapshot(three()[1..].to_vec()));
        assert_eq!(selected(&mut app), Some(20));
        app.on_snapshot(snapshot(vec![]));
        assert_eq!(selected(&mut app), None);
    }

    #[test]
    fn a_reused_pid_is_not_the_selected_process() {
        let mut app = app(three());
        press(&mut app, KeyCode::Down);
        let mut later = three();
        later[2].start = 2;
        later[2].cpu = Some(0.0);
        app.on_snapshot(snapshot(later));
        assert_ne!(selected(&mut app), Some(300));
    }

    #[test]
    fn ending_a_process_needs_a_selection_and_a_y() {
        let mut app = app(three());
        press(&mut app, KeyCode::Char('k'));
        assert_eq!(app.mode, Mode::Normal);
        assert!(app.status.is_some());

        press(&mut app, KeyCode::Down);
        let keys = [
            KeyCode::Enter,
            KeyCode::Char('Y'),
            KeyCode::Char('k'),
            KeyCode::Esc,
        ];
        for code in keys {
            press(&mut app, KeyCode::Char('k'));
            assert!(matches!(app.mode, Mode::Confirm(_)));
            assert_eq!(press(&mut app, code), None, "{code:?}");
            assert_eq!(app.mode, Mode::Normal);
        }

        press(&mut app, KeyCode::Char('k'));
        let want = Target {
            pid: 300,
            start: 1,
            name: "build".into(),
        };
        assert_eq!(
            press(&mut app, KeyCode::Char('y')),
            Some(Action::Terminate(want))
        );
    }

    #[test]
    fn the_prompt_keeps_its_target_when_the_list_changes() {
        let mut app = app(three());
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('k'));
        app.on_snapshot(snapshot(three()[..2].to_vec()));
        let action = press(&mut app, KeyCode::Char('y'));
        assert!(matches!(action, Some(Action::Terminate(t)) if t.pid == 300));
    }

    #[test]
    fn intervals_stop_at_both_ends() {
        let mut app = App::new(Duration::from_millis(700), false);
        let ms = |a: Option<Action>| match a {
            Some(Action::SetInterval(d)) => d.as_millis(),
            _ => 0,
        };
        assert_eq!(ms(press(&mut app, KeyCode::Char('+'))), 1000);
        assert_eq!(ms(press(&mut app, KeyCode::Char('-'))), 500);
        assert_eq!(ms(press(&mut app, KeyCode::Char('-'))), 250);
        assert_eq!(press(&mut app, KeyCode::Char('-')), None);
        assert_eq!(app.interval, Duration::from_millis(250));
    }

    #[test]
    fn ctrl_c_quits_from_anywhere() {
        for keys in ["", "/", "?"] {
            let mut app = app(three());
            typed(&mut app, keys);
            let key = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
            assert_eq!(app.on_key(key), Some(Action::Quit), "{keys:?}");
        }
    }

    #[test]
    fn scrolling_keeps_the_selection_on_screen() {
        let mut app = app((1..=50).map(|i| row(i, "p", Some(0.0), None)).collect());
        let view = |app: &mut App| app.visible_rows(10).map(|(p, _)| p.pid).collect::<Vec<_>>();
        view(&mut app);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::PageDown);
        assert_eq!(view(&mut app), (2..=11).collect::<Vec<_>>());
        press(&mut app, KeyCode::End);
        assert_eq!(view(&mut app), (41..=50).collect::<Vec<_>>());
        press(&mut app, KeyCode::Home);
        assert_eq!(view(&mut app), (1..=10).collect::<Vec<_>>());
    }

    #[test]
    fn keys_before_the_first_reading_are_harmless() {
        let mut app = App::new(Duration::from_secs(1), false);
        for code in [
            KeyCode::Down,
            KeyCode::End,
            KeyCode::PageUp,
            KeyCode::Char('s'),
            KeyCode::Char('k'),
        ] {
            press(&mut app, code);
        }
        assert_eq!(app.visible_rows(5).count(), 0);
    }
}
