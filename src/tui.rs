use crate::store::{Store, Task, Tasks};
use anyhow::{Context, Result};
use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    layout::{Constraint, Layout, Position, Rect},
    style::{Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{List, ListItem, ListState, Paragraph},
};
use std::time::{Duration, SystemTime};

const HELP: &[(&str, &str)] = &[
    ("j / ↓", "select next"),
    ("k / ↑", "select previous"),
    ("l / → / Enter", "open: show subtasks"),
    ("h / ←", "back to parent"),
    ("a", "add tasks (Enter adds, Esc stops)"),
    ("e", "edit title"),
    ("Space", "toggle done"),
    ("x / Delete", "cut: delete, keep for pasting"),
    ("p", "paste last cut task below selection"),
    ("?", "this help"),
    ("q / Ctrl-C", "quit"),
];

pub fn run(store: Store) -> Result<()> {
    let tasks = store.load()?;
    let mut app = App {
        seen: store.modified(),
        store,
        tasks,
        parent: None,
        list: ListState::default(),
        mode: Mode::Normal,
        clipboard: Vec::new(),
        message: None,
        quit: false,
    };
    app.fix_selection(None);
    ratatui::run(|terminal| app.run(terminal))
}

enum Mode {
    Normal,
    Add(Input),
    Edit(String, Input),
    ConfirmCut(String),
    Help,
}

struct App {
    store: Store,
    tasks: Tasks,
    /// mtime of the file when last loaded, to notice changes by the CLI.
    seen: Option<SystemTime>,
    /// The task whose subtasks are shown; `None` is the top level.
    parent: Option<String>,
    list: ListState,
    mode: Mode,
    /// Cut subtrees, last on top.
    clipboard: Vec<Vec<Task>>,
    message: Option<String>,
    quit: bool,
}

impl App {
    fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        let mut redraw = true;
        while !self.quit {
            if redraw {
                terminal.draw(|f| self.render(f))?;
            }
            // Any event can change what is shown (a key, a resize), an idle
            // tick cannot: it only looks at the file's mtime.
            redraw = event::poll(Duration::from_millis(500))?;
            if redraw
                && let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                self.message = None;
                self.on_key(key);
            }
            if self.store.modified() != self.seen {
                self.reload(self.selected_id());
                redraw = true;
            }
        }
        Ok(())
    }

    fn level(&self) -> Vec<&Task> {
        self.tasks.children(self.parent.as_deref())
    }

    fn selected(&self) -> Option<&Task> {
        self.list
            .selected()
            .and_then(|i| self.level().get(i).copied())
    }

    fn selected_id(&self) -> Option<String> {
        self.selected().map(|t| t.id.clone())
    }

    fn reload(&mut self, prefer: Option<String>) {
        self.seen = self.store.modified();
        match self.store.load() {
            Ok(tasks) => {
                self.tasks = tasks;
                self.fix_selection(prefer);
            }
            Err(e) => self.message = Some(format!("{e:#}")),
        }
    }

    /// Keeps the view valid after tasks changed: back to the top level if the
    /// shown level is gone; select `prefer`, else stay on the same row.
    fn fix_selection(&mut self, prefer: Option<String>) {
        if self
            .parent
            .as_deref()
            .is_some_and(|p| self.tasks.get(p).is_none())
        {
            self.parent = None;
        }
        let level = self.level();
        let row = prefer
            .and_then(|id| level.iter().position(|t| t.id == id))
            .or(self.list.selected())
            .unwrap_or(0)
            .min(level.len().saturating_sub(1));
        let selection = (!level.is_empty()).then_some(row);
        self.list.select(selection);
    }

    /// Applies a change via the store (which re-reads the file first), then
    /// selects the returned task id. Returns whether it succeeded.
    fn apply(&mut self, f: impl FnOnce(&mut Tasks) -> Result<Option<String>>) -> bool {
        let keep = self.selected_id();
        match self.store.update(f) {
            Ok(select) => {
                self.reload(select.or(keep));
                true
            }
            Err(e) => {
                self.message = Some(format!("{e:#}"));
                false
            }
        }
    }

    fn on_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let cancel = key.code == KeyCode::Esc || (ctrl && key.code == KeyCode::Char('c'));
        self.mode = match std::mem::replace(&mut self.mode, Mode::Normal) {
            Mode::Normal => return self.on_normal_key(key, ctrl),
            Mode::Help => Mode::Normal,
            Mode::ConfirmCut(id) => {
                if key.code == KeyCode::Char('y') {
                    self.cut(id);
                }
                Mode::Normal
            }
            Mode::Add(_) | Mode::Edit(..) if cancel => Mode::Normal,
            Mode::Add(input) if key.code == KeyCode::Enter => {
                let (parent, title) = (self.parent.clone(), input.text.clone());
                let added = !title.trim().is_empty()
                    && self.apply(move |t| Ok(Some(t.add(parent.as_deref(), &title)?)));
                Mode::Add(if added { Input::default() } else { input })
            }
            Mode::Edit(id, input) if key.code == KeyCode::Enter => {
                let title = input.text.clone();
                if title.trim().is_empty()
                    || !self.apply(|t| t.set_title(&id, &title).map(|_| None))
                {
                    Mode::Edit(id, input)
                } else {
                    Mode::Normal
                }
            }
            Mode::Add(mut input) => {
                input.handle(key, ctrl);
                Mode::Add(input)
            }
            Mode::Edit(id, mut input) => {
                input.handle(key, ctrl);
                Mode::Edit(id, input)
            }
        };
    }

    fn on_normal_key(&mut self, key: KeyEvent, ctrl: bool) {
        let len = self.level().len();
        let row = self.list.selected();
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('c') if ctrl => self.quit = true,
            KeyCode::Char('j') | KeyCode::Down if len > 0 => {
                self.list.select(Some(row.map_or(0, |i| (i + 1) % len)));
            }
            KeyCode::Char('k') | KeyCode::Up if len > 0 => {
                self.list
                    .select(Some(row.map_or(len - 1, |i| (i + len - 1) % len)));
            }
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Enter => {
                if let Some(id) = self.selected_id() {
                    self.parent = Some(id);
                    self.list.select(None);
                    self.fix_selection(None);
                }
            }
            KeyCode::Char('h') | KeyCode::Left => {
                if let Some(current) = self.parent.take() {
                    self.parent = self.tasks.get(&current).and_then(|t| t.parent_id.clone());
                    self.fix_selection(Some(current));
                }
            }
            KeyCode::Char('a') => self.mode = Mode::Add(Input::default()),
            KeyCode::Char('e') => {
                if let Some(t) = self.selected() {
                    self.mode = Mode::Edit(t.id.clone(), Input::new(&t.title));
                }
            }
            KeyCode::Char(' ') => {
                if let Some(id) = self.selected_id() {
                    self.apply(move |t| {
                        let done = t.get(&id).context("task was deleted")?.completed;
                        t.set_completed(&id, !done)?;
                        Ok(None)
                    });
                }
            }
            KeyCode::Char('x') | KeyCode::Delete => {
                if let Some(id) = self.selected_id() {
                    if self.tasks.descendant_count(&id) > 0 {
                        self.mode = Mode::ConfirmCut(id);
                    } else {
                        self.cut(id);
                    }
                }
            }
            KeyCode::Char('p') => self.paste(),
            KeyCode::Char('?') => self.mode = Mode::Help,
            _ => {}
        }
    }

    fn cut(&mut self, id: String) {
        let mut removed = None;
        if self.apply(|t| {
            removed = Some(t.cut(&id)?);
            Ok(None)
        }) && let Some(subtree) = removed
        {
            self.message = Some(format!("cut \"{}\", p pastes it", subtree[0].title));
            self.clipboard.push(subtree);
        }
    }

    fn paste(&mut self) {
        let Some(subtree) = self.clipboard.last().cloned() else {
            self.message = Some("nothing to paste".into());
            return;
        };
        let (parent, after, id) = (
            self.parent.clone(),
            self.selected_id(),
            subtree[0].id.clone(),
        );
        if self.apply(move |t| {
            t.paste(parent.as_deref(), after.as_deref(), subtree)?;
            Ok(Some(id))
        }) {
            self.clipboard.pop();
        }
    }

    fn render(&mut self, frame: &mut Frame) {
        let [header, _, body, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .horizontal_margin(1)
        .areas(frame.area());

        frame.render_widget(self.breadcrumbs(), header);
        if matches!(self.mode, Mode::Help) {
            frame.render_widget(self.help(), body);
        } else {
            self.render_level(frame, body);
        }
        match &self.mode {
            Mode::Add(input) => render_input(frame, footer, "add: ", input),
            Mode::Edit(_, input) => render_input(frame, footer, "edit: ", input),
            Mode::ConfirmCut(id) => {
                let task = self.tasks.get(id).map_or("", |t| t.title.as_str());
                let n = self.tasks.descendant_count(id);
                let question = format!("Delete \"{task}\" and its {n} subtasks? y/n");
                frame.render_widget(Span::from(question).bold(), footer);
            }
            Mode::Help => frame.render_widget(Span::from("any key closes help").dim(), footer),
            Mode::Normal => {
                let line = match &self.message {
                    Some(m) => Span::from(m.as_str()).yellow(),
                    None => Span::from("j/k move  l/h in/out  a add  e edit  space done  x cut  p paste  ? help  q quit").dim(),
                };
                frame.render_widget(line, footer);
            }
        }
    }

    /// `ampfive › Work › Project X  1.3`
    fn breadcrumbs(&self) -> Line<'_> {
        let mut spans = vec![Span::from("ampfive").bold()];
        if let Some(p) = &self.parent {
            for t in self.tasks.lineage(p) {
                spans.push(Span::from(" › ").dim());
                spans.push(Span::from(t.title.as_str()));
            }
            if let Some(last) = spans.last_mut() {
                *last = last.clone().bold();
            }
            spans.push(Span::from(format!("  {}", self.tasks.path_of(p))).dim());
        }
        Line::from(spans)
    }

    fn render_level(&mut self, frame: &mut Frame, area: Rect) {
        let level = self.tasks.children(self.parent.as_deref());
        if level.is_empty() {
            let empty = Span::from("No tasks at this level. Press a to add one.").dim();
            frame.render_widget(empty, area);
            return;
        }
        let width = level.len().to_string().len();
        let items: Vec<ListItem> = level
            .iter()
            .enumerate()
            .map(|(i, task)| {
                let mut spans = vec![
                    Span::from(format!("{:>width$}  ", i + 1)).dim(),
                    if task.completed {
                        Span::from("[x] ").green()
                    } else {
                        Span::from("[ ] ").dim()
                    },
                    Span::styled(
                        task.title.as_str(),
                        if task.completed {
                            Style::new().dim()
                        } else {
                            Style::new()
                        },
                    ),
                ];
                spans.extend(progress(&self.tasks.children(Some(&task.id))));
                ListItem::new(Line::from(spans))
            })
            .collect();
        let list = List::new(items)
            .highlight_symbol("> ")
            .highlight_style(Modifier::BOLD);
        frame.render_stateful_widget(list, area, &mut self.list);
    }

    fn help(&self) -> Paragraph<'_> {
        let mut lines: Vec<Line> = HELP
            .iter()
            .map(|(keys, what)| {
                Line::from(vec![
                    Span::from(format!("{keys:<16}")).bold(),
                    Span::from(*what),
                ])
            })
            .collect();
        lines.push(Line::default());
        lines.push(Line::from(format!("file: {}", self.store.path().display())).dim());
        lines.push(Line::from("cli:  ampfive --help").dim());
        Paragraph::new(lines)
    }
}

/// `  ▣▣□ 2/3` for a task with subtasks, like the webapp's mini checkboxes.
fn progress(children: &[&Task]) -> Vec<Span<'static>> {
    if children.is_empty() {
        return Vec::new();
    }
    const MAX_BOXES: usize = 10;
    let mut spans = vec![Span::from("  ")];
    for child in children.iter().take(MAX_BOXES) {
        spans.push(if child.completed {
            Span::from("▣").green()
        } else {
            Span::from("□").dim()
        });
    }
    if children.len() > MAX_BOXES {
        spans.push(Span::from("…").dim());
    }
    let done = children.iter().filter(|c| c.completed).count();
    spans.push(Span::from(format!(" {done}/{}", children.len())).dim());
    spans
}

fn render_input(frame: &mut Frame, area: Rect, label: &str, input: &Input) {
    let label = Span::from(label).bold();
    let [label_area, text_area] = Layout::horizontal([
        Constraint::Length(label.width() as u16),
        Constraint::Fill(1),
    ])
    .areas(area);
    let before = Span::from(&input.text[..input.byte(input.cursor)]).width() as u16;
    let scroll = before.saturating_sub(text_area.width.saturating_sub(1));
    frame.render_widget(label, label_area);
    frame.render_widget(
        Paragraph::new(input.text.as_str()).scroll((0, scroll)),
        text_area,
    );
    frame.set_cursor_position(Position::new(text_area.x + before - scroll, text_area.y));
}

/// Single-line text input. `cursor` counts chars, not bytes.
#[derive(Default)]
struct Input {
    text: String,
    cursor: usize,
}

impl Input {
    fn new(text: &str) -> Self {
        Self {
            text: text.into(),
            cursor: text.chars().count(),
        }
    }

    fn len(&self) -> usize {
        self.text.chars().count()
    }

    fn byte(&self, cursor: usize) -> usize {
        self.text
            .char_indices()
            .nth(cursor)
            .map_or(self.text.len(), |(b, _)| b)
    }

    fn handle(&mut self, key: KeyEvent, ctrl: bool) {
        match key.code {
            KeyCode::Char('a') if ctrl => self.cursor = 0,
            KeyCode::Char('e') if ctrl => self.cursor = self.len(),
            KeyCode::Char('u') if ctrl => {
                self.text.drain(..self.byte(self.cursor));
                self.cursor = 0;
            }
            KeyCode::Char('w') if ctrl => {
                let chars: Vec<char> = self.text.chars().collect();
                let mut start = self.cursor;
                while start > 0 && chars[start - 1] == ' ' {
                    start -= 1;
                }
                while start > 0 && chars[start - 1] != ' ' {
                    start -= 1;
                }
                self.text.drain(self.byte(start)..self.byte(self.cursor));
                self.cursor = start;
            }
            KeyCode::Char(c) if !ctrl => {
                self.text.insert(self.byte(self.cursor), c);
                self.cursor += 1;
            }
            KeyCode::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                self.text.remove(self.byte(self.cursor));
            }
            KeyCode::Delete if self.cursor < self.len() => {
                self.text.remove(self.byte(self.cursor));
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.len()),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.len(),
            _ => {}
        }
    }
}
