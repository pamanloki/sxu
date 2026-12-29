//! State and key handling.

use std::{
    io,
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::service::{self, Dirs, Service, State};
use crate::view;

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Enabled,
    Down,
    All,
}

pub const TABS: [(Tab, &str); 3] = [(Tab::Enabled, "Enabled"), (Tab::Down, "Down"), (Tab::All, "All")];

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Disable,
    Stop,
}

#[derive(PartialEq)]
pub enum Mode {
    Normal,
    Search,
    Help,
    Confirm(Action, String),
}

pub struct App {
    pub dirs: Dirs,
    pub services: Vec<Service>,
    pub tab: Tab,
    pub mode: Mode,
    pub query: String,
    pub selected: usize,
    pub show_log: bool,
    /// lines scrolled: down in the script, up from the end of the log
    pub scroll: usize,
    pub detail: Vec<String>,
    detail_for: (String, bool),
    /// (text, is error)
    pub message: (String, bool),
    busy: Option<Receiver<(String, bool)>>,
}

impl App {
    pub fn new(dirs: Dirs) -> App {
        let mut app = App {
            dirs,
            services: Vec::new(),
            tab: Tab::Enabled,
            mode: Mode::Normal,
            query: String::new(),
            selected: 0,
            show_log: false,
            scroll: 0,
            detail: Vec::new(),
            detail_for: (String::new(), false),
            message: (String::new(), false),
            busy: None,
        };
        app.refresh();
        app
    }

    pub fn count(&self, tab: Tab) -> usize {
        self.services.iter().filter(|s| in_tab(s, tab)).count()
    }

    pub fn shown(&self) -> Vec<&Service> {
        let query = self.query.to_lowercase();
        self.services.iter().filter(|s| in_tab(s, self.tab) && s.name.to_lowercase().contains(&query)).collect()
    }

    pub fn current(&self) -> Option<&Service> {
        self.shown().get(self.selected).copied()
    }

    fn refresh(&mut self) {
        let name = self.current().map(|s| s.name.clone());
        self.services = self.dirs.list();
        let shown = self.shown();
        let at = shown.iter().position(|s| Some(&s.name) == name.as_ref());
        let last = shown.len().saturating_sub(1);
        self.selected = at.unwrap_or_else(|| self.selected.min(last));
        self.detail_for.0.clear();
        self.sync_detail();
    }

    fn sync_detail(&mut self) {
        let name = self.current().map(|s| s.name.clone()).unwrap_or_default();
        let key = (name, self.show_log);
        if key == self.detail_for && !key.0.is_empty() {
            return;
        }
        // a refresh of the same page keeps the scroll position
        if key.1 != self.detail_for.1 {
            self.scroll = 0;
        }
        self.detail = if self.show_log { self.dirs.log(&key.0) } else { self.dirs.script(&key.0) };
        self.detail_for = key;
    }

    fn moved(&mut self, to: usize) {
        let to = to.min(self.shown().len().saturating_sub(1));
        if to != self.selected {
            self.selected = to;
            self.scroll = 0;
        }
    }

    fn switch(&mut self, tab: Tab) {
        self.tab = tab;
        self.selected = 0;
        self.scroll = 0;
    }

    /// `sv` can take seconds, so it runs beside the interface.
    fn control(&mut self, action: &'static str, name: String) {
        if self.busy.is_some() {
            self.message = ("still busy".into(), true);
            return;
        }
        let (tx, rx) = mpsc::channel();
        let dirs = self.dirs.clone();
        self.message = (format!("{action} {name}…"), false);
        thread::spawn(move || {
            let reply = match dirs.control(action, &name) {
                Ok(()) => (format!("{action} {name}: done"), false),
                Err(e) => (e, true),
            };
            let _ = tx.send(reply);
        });
        self.busy = Some(rx);
    }

    fn toggle_enabled(&mut self) {
        let Some(s) = self.current() else { return };
        let (name, enabled) = (s.name.clone(), s.enabled());
        if enabled {
            self.mode = Mode::Confirm(Action::Disable, name);
        } else {
            self.message = match self.dirs.enable(&name) {
                Ok(()) => (format!("{name} enabled, starting in a few seconds"), false),
                Err(e) => (e, true),
            };
            self.refresh();
        }
    }

    fn start_stop(&mut self) {
        let Some(s) = self.current() else { return };
        let name = s.name.clone();
        match s.state {
            State::Disabled => self.message = ("not enabled: space enables it".into(), true),
            State::Running { .. } => self.mode = Mode::Confirm(Action::Stop, name),
            _ => self.control("start", name),
        }
    }

    fn confirmed(&mut self, action: Action, name: String) {
        match action {
            Action::Stop => self.control("stop", name),
            Action::Disable => {
                self.message = match self.dirs.disable(&name) {
                    Ok(()) => (format!("{name} disabled"), false),
                    Err(e) => (e, true),
                };
                self.refresh();
            }
        }
    }

    /// Returns false to quit.
    fn key(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            return false;
        }
        match std::mem::replace(&mut self.mode, Mode::Normal) {
            Mode::Help => {}
            Mode::Confirm(action, name) => {
                if key.code == KeyCode::Char('y') {
                    self.confirmed(action, name);
                }
            }
            Mode::Search => {
                self.mode = Mode::Search;
                match key.code {
                    KeyCode::Enter => self.mode = Mode::Normal,
                    KeyCode::Esc => {
                        self.query.clear();
                        self.mode = Mode::Normal;
                    }
                    KeyCode::Backspace => {
                        self.query.pop();
                        self.selected = 0;
                    }
                    KeyCode::Down => self.moved(self.selected + 1),
                    KeyCode::Up => self.moved(self.selected.saturating_sub(1)),
                    KeyCode::Char(c) if !ctrl => {
                        self.query.push(c);
                        self.selected = 0;
                    }
                    _ => {}
                }
            }
            Mode::Normal => match key.code {
                KeyCode::Char('q') => return false,
                KeyCode::Esc => {
                    self.query.clear();
                    self.selected = 0;
                }
                KeyCode::Char('j') | KeyCode::Down => self.moved(self.selected + 1),
                KeyCode::Char('k') | KeyCode::Up => self.moved(self.selected.saturating_sub(1)),
                KeyCode::Char('g') => self.moved(0),
                KeyCode::Char('G') => self.moved(usize::MAX),
                KeyCode::Char('J') | KeyCode::PageDown => {
                    self.scroll = if self.show_log { self.scroll.saturating_sub(5) } else { self.scroll + 5 };
                }
                KeyCode::Char('K') | KeyCode::PageUp => {
                    self.scroll = if self.show_log { self.scroll + 5 } else { self.scroll.saturating_sub(5) };
                }
                KeyCode::Tab => {
                    let at = TABS.iter().position(|t| t.0 == self.tab).unwrap_or(0);
                    self.switch(TABS[(at + 1) % TABS.len()].0);
                }
                KeyCode::Char('1') => self.switch(Tab::Enabled),
                KeyCode::Char('2') => self.switch(Tab::Down),
                KeyCode::Char('3') => self.switch(Tab::All),
                KeyCode::Char('/') => self.mode = Mode::Search,
                KeyCode::Char('?') => self.mode = Mode::Help,
                KeyCode::Char('r') => {
                    self.message.0.clear();
                    self.refresh();
                }
                KeyCode::Char('l') => self.show_log = !self.show_log,
                KeyCode::Char(' ') => self.toggle_enabled(),
                KeyCode::Enter => self.start_stop(),
                KeyCode::Char('R') => match self.current() {
                    Some(s) if s.enabled() => self.control("restart", s.name.clone()),
                    Some(_) => self.message = ("not enabled: space enables it".into(), true),
                    None => {}
                },
                _ => {}
            },
        }
        self.sync_detail();
        true
    }

    pub fn run(mut self, term: &mut DefaultTerminal) -> io::Result<()> {
        let mut refreshed = Instant::now();
        loop {
            let reply = self.busy.as_ref().and_then(|rx| rx.try_recv().ok());
            if let Some(reply) = reply {
                self.busy = None;
                self.message = reply;
                self.refresh();
            }
            term.draw(|f| view::draw(&mut self, f))?;
            if event::poll(Duration::from_millis(200))?
                && let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
                && !self.key(key)
            {
                return Ok(());
            }
            if refreshed.elapsed() > Duration::from_secs(2) {
                self.refresh();
                refreshed = Instant::now();
            }
        }
    }
}

fn in_tab(s: &Service, tab: Tab) -> bool {
    match tab {
        Tab::Enabled => s.enabled(),
        Tab::Down => s.enabled() && !matches!(s.state, State::Running { .. }),
        Tab::All => true,
    }
}

/// "up 3h", for the list and the detail panel.
pub fn label(state: &State) -> String {
    match state {
        State::Disabled => "off".into(),
        State::Running { seconds, .. } => format!("up {}", service::duration(*seconds)),
        State::Down { seconds } => format!("down {}", service::duration(*seconds)),
        State::Unknown => "starting".into(),
    }
}
