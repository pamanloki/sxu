//! Drawing. Only the 16 terminal colors, so your theme applies.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, HighlightSpacing, List, ListItem, ListState, Padding, Paragraph};

use crate::app::{Action, App, Mode, TABS, label};
use crate::service::{self, State};

fn panel(title: String) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(Color::DarkGray))
        .padding(Padding::horizontal(1))
        .title(format!(" {title} ").bold().fg(Color::Reset))
}

fn clean(s: &str) -> String {
    s.replace('\t', "    ").chars().filter(|c| !c.is_control()).collect()
}

fn mark(state: &State) -> (&'static str, Color) {
    match state {
        State::Disabled => ("·", Color::DarkGray),
        State::Running { .. } => ("●", Color::Green),
        State::Down { .. } => ("○", Color::Red),
        State::Unknown => ("◐", Color::Yellow),
    }
}

/// Tabs as solid blocks on a strip, the tool's name in a block on the right.
fn top_bar(f: &mut Frame, area: Rect, views: &[(String, bool)]) {
    let row = Rect { height: area.height.min(1), ..area };
    let strip = Style::new().bg(Color::DarkGray).fg(Color::White);
    let block = Style::new().bg(Color::Blue).fg(Color::Black);
    let mut spans = Vec::new();
    for (n, (label, on)) in views.iter().enumerate() {
        let style = if *on { block } else { strip };
        let (name, count) = label.split_once(" (").map_or((label.as_str(), None), |(a, b)| (a, Some(b)));
        let title = Span::styled(format!(" {} {name}", n + 1), style);
        spans.push(if *on { title.bold() } else { title });
        if let Some(count) = count {
            let count = Span::styled(format!(" ({count}"), style);
            spans.push(if *on { count } else { count.fg(Color::Gray).dim() });
        }
        spans.push(Span::styled(" ", style));
        spans.push(Span::styled(" ", strip));
    }
    f.render_widget(Paragraph::new(Line::from(spans)).style(strip), row);
    let name = " sxu ".bold().fg(Color::Black).bg(Color::Blue);
    f.render_widget(Paragraph::new(name).right_aligned(), row);
}

fn keys_line(keys: &[(&str, &str)]) -> Line<'static> {
    let mut spans = vec![Span::raw(" ")];
    for (k, what) in keys {
        spans.push(k.to_string().bold().blue());
        spans.push(format!(" {what}   ").dim());
    }
    Line::from(spans)
}

pub fn draw(app: &mut App, f: &mut Frame) {
    let [head, body, status, keys] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(f.area());

    let views: Vec<(String, bool)> =
        TABS.iter().map(|(tab, name)| (format!("{name} ({})", app.count(*tab)), *tab == app.tab)).collect();
    top_bar(f, head, &views);

    let [left, right] = if body.width >= 80 {
        Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)]).areas(body)
    } else {
        Layout::vertical([Constraint::Percentage(55), Constraint::Percentage(45)]).areas(body)
    };
    list(app, f, left);
    detail(app, f, right);

    let (text, error) = &app.message;
    let line = if app.mode == Mode::Search || !app.query.is_empty() {
        let cursor = if app.mode == Mode::Search { "▏" } else { "" };
        Line::from(vec![format!(" / {}", app.query).yellow(), cursor.blue()])
    } else if !text.is_empty() {
        let text = format!(" {}", clean(text));
        Line::from(if *error { text.red() } else { text.green() })
    } else {
        match app.count(crate::app::Tab::Down) {
            0 => Line::from(" all running".green()),
            n => Line::from(format!(" {n} down → 2 shows them").red().bold()),
        }
    };
    f.render_widget(Paragraph::new(line), status);
    let toggle = match app.current().map(|s| s.enabled()) {
        Some(true) => "disable",
        _ => "enable",
    };
    let run = match app.current().map(|s| &s.state) {
        Some(State::Running { .. }) => "stop",
        _ => "start",
    };
    let other = if app.show_log { "script" } else { "log" };
    f.render_widget(
        Paragraph::new(keys_line(&[("space", toggle), ("enter", run), ("R", "restart"), ("l", other), ("/", "search"), ("?", "help")])),
        keys,
    );
    popup(app, f);
}

fn list(app: &App, f: &mut Frame, area: Rect) {
    let shown = app.shown();
    let width = area.width.saturating_sub(8) as usize;
    let items: Vec<ListItem> = shown
        .iter()
        .map(|s| {
            let (dot, color) = mark(&s.state);
            let note = label(&s.state);
            let name = clean(&s.name);
            let gap = width.saturating_sub(name.chars().count() + note.len()).max(1);
            ListItem::new(Line::from(vec![
                format!("{dot} ").fg(color),
                name.into(),
                " ".repeat(gap).into(),
                note.fg(color),
            ]))
        })
        .collect();
    let empty = items.is_empty();
    let title = TABS.iter().find(|t| t.0 == app.tab).map_or("", |t| t.1);
    let list = List::new(items)
        .block(panel(title.to_string()))
        .highlight_symbol(Line::from("▌".blue()))
        .highlight_spacing(HighlightSpacing::Always)
        .highlight_style(Style::new().bg(Color::DarkGray).bold());
    let mut state = ListState::default();
    state.select((!empty).then_some(app.selected));
    f.render_stateful_widget(list, area, &mut state);
    if empty {
        let text = if app.query.is_empty() { "nothing here, all good" } else { "nothing found" };
        let middle = Rect { x: area.x + 1, y: area.y + area.height / 2, width: area.width.saturating_sub(2), height: 1 };
        f.render_widget(Paragraph::new(text.dim()).centered(), middle);
    }
}

fn detail(app: &mut App, f: &mut Frame, area: Rect) {
    let Some(s) = app.current().cloned() else {
        f.render_widget(panel("info".into()), area);
        return;
    };
    let (_, color) = mark(&s.state);
    let what = match s.state {
        State::Disabled => "not enabled".to_string(),
        State::Running { pid, seconds } => format!("running for {}, pid {pid}", service::duration(seconds)),
        _ => label(&s.state),
    };
    let mut head = vec![Line::from(what.fg(color).bold())];
    if service::critical(&s.name) {
        head.push(Line::from("system service, be careful".yellow()));
    }
    head.push(Line::default());
    head.push(Line::from(if app.show_log { "log".cyan().bold() } else { "run script".cyan().bold() }));

    let rows = (area.height.saturating_sub(2) as usize).saturating_sub(head.len());
    let max = app.detail.len().saturating_sub(rows);
    app.scroll = app.scroll.min(max);
    // a log is read from its end, a script from its start
    let from = if app.show_log { max - app.scroll } else { app.scroll };
    if app.detail.is_empty() {
        head.push(Line::from(if app.show_log { "no log found (is socklog enabled?)" } else { "no run script" }.dim()));
    }
    head.extend(app.detail.iter().skip(from).take(rows).map(|l| Line::from(clean(l))));
    f.render_widget(Paragraph::new(head).block(panel(clean(&s.name))), area);
}

fn popup(app: &App, f: &mut Frame) {
    let (title, lines): (&str, Vec<Line>) = match &app.mode {
        Mode::Normal | Mode::Search => return,
        Mode::Help => ("keys", [
            "j k        move          g G    top / bottom",
            "tab 1 2 3  change view   J K    scroll right panel",
            "/          search        esc    clear search",
            "space      enable / disable",
            "enter      start / stop  R      restart",
            "l          log / script  r      refresh",
            "q          quit",
        ]
        .map(Line::from)
        .to_vec()),
        Mode::Confirm(action, name) => {
            let title = match action {
                Action::Disable => "disable service",
                Action::Stop => "stop service",
            };
            let warn = if service::critical(name) {
                "System service: this can cut your network or login."
            } else if *action == Action::Disable {
                "It stops now and stays off after reboot."
            } else {
                "It starts again on the next boot."
            };
            (title, vec![
                Line::from(clean(name).bold()),
                Line::from(warn.red()),
                Line::from("y = yes, any other key = cancel".dim()),
            ])
        }
    };
    let area = f.area();
    let w = 58.min(area.width);
    let h = (lines.len() as u16 + 2).min(area.height);
    let rect = Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h);
    f.render_widget(Clear, rect);
    f.render_widget(Paragraph::new(lines).block(panel(title.into())), rect);
}
