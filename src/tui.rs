use crate::recent::{self, Recent};
use crate::store::{self, Store, Task, Tasks};
use anyhow::{Context, Result};
use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    layout::{Constraint, Layout, Position, Rect},
    style::{Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{List, ListItem, ListState, Paragraph},
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const HELP: &[(&str, &str)] = &[
    ("j / ↓", "select next"),
    ("k / ↑", "select previous"),
    ("l / → / Enter", "open: show subtasks"),
    ("h / ←", "back to parent"),
    ("a", "add a task"),
    ("e", "edit title"),
    ("Space", "toggle done"),
    ("x / Delete", "cut: delete, keep for pasting"),
    ("p", "paste last cut task below selection"),
    ("f", "files: switch to a recently opened one"),
    ("?", "this help"),
    ("q / Ctrl-C", "quit"),
];

/// The footer's key hints. In a narrow terminal the first ones go, so that
/// help and quit stay visible.
const HINTS: &[&str] = &[
    "j/k move",
    "l/h in/out",
    "a add",
    "e edit",
    "space done",
    "x cut",
    "p paste",
    "f files",
    "? help",
    "q quit",
];
const FILES_HINT: &str = "j/k move  l open  h back  1-9 open directly  x forget  q quit";

pub fn run(path: &Path) -> Result<()> {
    // Resolved the way the task files are, to tell which of them are in it.
    let dir = store::data_dir()
        .ok()
        .map(|d| d.canonicalize().unwrap_or_else(|_| recent::absolute(&d)));
    let mut app = App::new(recent::absolute(path), dir)?;
    ratatui::run(|terminal| app.run(terminal))
}

enum Mode {
    Normal,
    Add(Input),
    Edit(String, Input),
    ConfirmCut(String),
    Help,
    Files(Files),
}

/// The file list: the level above a file's top level.
struct Files {
    entries: Vec<FileEntry>,
    list: ListState,
}

struct FileEntry {
    path: PathBuf,
    /// The file's tasks, for its progress boxes. `None` if it can't be read:
    /// opening it says why.
    tasks: Option<Tasks>,
}

/// Where the view was in a file, to get back there when switching back.
#[derive(Default, Clone)]
struct Place {
    parent: Option<String>,
    selected: Option<String>,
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
    /// Cut subtrees, last on top. Not tied to a file: what is cut in one can
    /// be pasted into another.
    clipboard: Vec<Vec<Task>>,
    message: Option<String>,
    quit: bool,
    recent: Recent,
    /// `~/.ampfive`, if there is a home directory.
    dir: Option<PathBuf>,
    /// Of the files left during this run.
    places: HashMap<PathBuf, Place>,
}

impl App {
    fn new(path: PathBuf, dir: Option<PathBuf>) -> Result<Self> {
        let store = Store::new(path);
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
            recent: Recent::new(dir.as_ref().map(|d| d.join("recent"))),
            dir,
            places: HashMap::new(),
        };
        app.fix_selection(None);
        app.remember();
        Ok(app)
    }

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
            Mode::Files(files) => self.on_files_key(files, key, ctrl),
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
                if added {
                    Mode::Normal
                } else {
                    Mode::Add(input)
                }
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
            KeyCode::Char('f') => self.mode = Mode::Files(self.files()),
            KeyCode::Char('?') => self.mode = Mode::Help,
            _ => {}
        }
    }

    /// The recent files that still exist, and the open one in any case.
    fn files(&mut self) -> Files {
        let current = self.store.path().to_path_buf();
        let mut paths = self.recent.load().unwrap_or_else(|e| {
            self.message = Some(format!("{e:#}"));
            Vec::new()
        });
        paths.retain(|p| *p == current || p.exists());
        if !paths.contains(&current) {
            paths.insert(0, current.clone());
        }
        let entries: Vec<FileEntry> = paths
            .into_iter()
            .map(|path| FileEntry {
                tasks: Store::new(path.clone()).load().ok(),
                path,
            })
            .collect();
        // Starts on the file opened before this one: f, Enter flips between two.
        let previous = entries.iter().position(|e| e.path != current);
        Files {
            entries,
            list: ListState::default().with_selected(Some(previous.unwrap_or(0))),
        }
    }

    fn on_files_key(&mut self, mut files: Files, key: KeyEvent, ctrl: bool) -> Mode {
        let len = files.entries.len();
        let row = files.list.selected().unwrap_or(0);
        let mut open = None;
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('c') if ctrl => self.quit = true,
            KeyCode::Esc | KeyCode::Char('h' | 'f') | KeyCode::Left => return Mode::Normal,
            KeyCode::Char('j') | KeyCode::Down => files.list.select(Some((row + 1) % len)),
            KeyCode::Char('k') | KeyCode::Up => files.list.select(Some((row + len - 1) % len)),
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Enter => open = Some(row),
            KeyCode::Char(n @ '1'..='9') => {
                let i = n.to_digit(10).map_or(0, |d| d as usize - 1);
                open = Some(i).filter(|i| *i < len);
            }
            KeyCode::Char('x') | KeyCode::Delete => self.forget(&mut files, row),
            _ => {}
        }
        match open {
            Some(i) if self.open(files.entries[i].path.clone()) => Mode::Normal,
            _ => Mode::Files(files),
        }
    }

    /// Takes a file off the list. The file itself stays.
    fn forget(&mut self, files: &mut Files, row: usize) {
        let path = &files.entries[row].path;
        if path == self.store.path() {
            self.message = Some("this file is open, so it stays in the list".into());
            return;
        }
        match self.recent.forget(path) {
            Ok(()) => {
                let name = label(path, self.dir.as_deref());
                self.message = Some(format!("forgot {name}, its file is untouched"));
                files.entries.remove(row);
                files.list.select(Some(row.min(files.entries.len() - 1)));
            }
            Err(e) => self.message = Some(format!("{e:#}")),
        }
    }

    /// Switches to another task file, back to where the view was in it.
    /// Returns whether that worked.
    fn open(&mut self, path: PathBuf) -> bool {
        if path == self.store.path() {
            return true;
        }
        let store = Store::new(path);
        let seen = store.modified();
        let tasks = match store.load() {
            Ok(tasks) => tasks,
            Err(e) => {
                // The path in it is long: with `~` more of the reason fits.
                let home = self.dir.as_deref().and_then(Path::parent);
                let home = home.map(|h| format!("{}/", h.display()));
                let reason = format!("{e:#}");
                self.message = Some(match home {
                    Some(home) => reason.replace(&home, "~/"),
                    None => reason,
                });
                return false;
            }
        };
        let left = Place {
            selected: self.selected_id(),
            parent: self.parent.take(),
        };
        self.places.insert(self.store.path().to_path_buf(), left);
        let place = self.places.get(store.path()).cloned();
        let Place { parent, selected } = place.unwrap_or_default();
        (self.store, self.tasks, self.seen) = (store, tasks, seen);
        self.parent = parent;
        self.list = ListState::default();
        self.fix_selection(selected);
        self.remember();
        true
    }

    /// Puts the open file first in the list of recent files.
    fn remember(&mut self) {
        if let Err(e) = self.recent.touch(self.store.path()) {
            self.message = Some(format!("{e:#}"));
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
        let (parent, after) = (self.parent.clone(), self.selected_id());
        if self.apply(move |t| {
            t.paste(parent.as_deref(), after.as_deref(), subtree)
                .map(Some)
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
        match &mut self.mode {
            Mode::Help => frame.render_widget(self.help(), body),
            Mode::Files(files) => {
                render_files(frame, body, files, self.store.path(), self.dir.as_deref());
            }
            _ => self.render_level(frame, body),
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
            Mode::Normal | Mode::Files(_) => {
                let line = match &self.message {
                    Some(m) => Span::from(m.as_str()).yellow(),
                    None if matches!(self.mode, Mode::Normal) => {
                        Span::from(hints(footer.width)).dim()
                    }
                    None => Span::from(FILES_HINT).dim(),
                };
                frame.render_widget(line, footer);
            }
        }
    }

    /// `ampfive › main › Work › Project X  1.3`, and `ampfive` alone above
    /// the file list.
    fn breadcrumbs(&self) -> Line<'_> {
        let mut spans = vec![Span::from("ampfive").bold()];
        if matches!(self.mode, Mode::Files(_)) {
            spans.push(Span::from("  recent files").dim());
            return Line::from(spans);
        }
        spans.push(Span::from(" › ").dim());
        spans.push(Span::from(label(self.store.path(), self.dir.as_deref())));
        let lineage = self.parent.as_deref().map(|p| self.tasks.lineage(p));
        for t in lineage.into_iter().flatten() {
            spans.push(Span::from(" › ").dim());
            spans.push(Span::from(t.title.as_str()));
        }
        if let Some(last) = spans.last_mut() {
            *last = last.clone().bold();
        }
        if let Some(p) = &self.parent {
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

/// One row per file, laid out like a level of tasks:
/// `1  ● website/tasks  ~/code/website/tasks.jsonl  ▣□□ 1/3`, the dot on the
/// open file, the boxes its top-level tasks.
fn render_files(
    frame: &mut Frame,
    area: Rect,
    files: &mut Files,
    current: &Path,
    dir: Option<&Path>,
) {
    let home = dir.and_then(Path::parent);
    let names: Vec<(String, String)> = files
        .entries
        .iter()
        .map(|e| (label(&e.path, dir), tilde(&e.path, home)))
        .collect();
    let widest = |column: fn(&(String, String)) -> &str| {
        let widths = names.iter().map(|n| Span::from(column(n)).width());
        widths.max().unwrap_or(0)
    };
    let (label_width, path_width) = (widest(|n| &n.0), widest(|n| &n.1));
    let padded = |text: &str, width: usize| {
        let pad = width.saturating_sub(Span::from(text).width());
        format!("{text}{}", " ".repeat(pad))
    };
    let digits = files.entries.len().to_string().len();
    let items: Vec<ListItem> = files
        .entries
        .iter()
        .zip(&names)
        .enumerate()
        .map(|(i, (entry, (label, path)))| {
            let mut spans = vec![
                Span::from(format!("{:>digits$}  ", i + 1)).dim(),
                if entry.path == current {
                    Span::from("● ").green()
                } else {
                    Span::from("  ")
                },
                Span::from(padded(label, label_width)),
                Span::from("  "),
                Span::from(padded(path, path_width)).dim(),
            ];
            match &entry.tasks {
                Some(tasks) => spans.extend(progress(&tasks.children(None))),
                None => spans.push(Span::from("  can't be read").red()),
            }
            ListItem::new(Line::from(spans))
        })
        .collect();
    let list = List::new(items)
        .highlight_symbol("> ")
        .highlight_style(Modifier::BOLD);
    frame.render_stateful_widget(list, area, &mut files.list);
}

/// What a task file is called in the header and in the file list. A file in
/// `dir` (`~/.ampfive`) goes by its name: `main`. One elsewhere, say in a
/// repository, is `website/tasks`: there the folder says more than the name.
fn label(path: &Path, dir: Option<&Path>) -> String {
    let name = path.file_stem().unwrap_or(path.as_os_str());
    let name = name.to_string_lossy();
    match path.parent().and_then(Path::file_name) {
        Some(folder) if path.parent() != dir => {
            format!("{}/{name}", folder.to_string_lossy())
        }
        _ => name.into_owned(),
    }
}

/// The path with `~` for the home directory.
fn tilde(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

fn hints(width: u16) -> String {
    let mut hints = HINTS;
    while hints.len() > 1 && hints.join("  ").len() > usize::from(width) {
        hints = &hints[1..];
    }
    hints.join("  ")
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Two task files `a/tasks.jsonl` and `b/tasks.jsonl` next to a home
    /// folder, the app open on the first.
    fn app() -> (tempfile::TempDir, App, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (a, b) = (root.join("a/tasks.jsonl"), root.join("b/tasks.jsonl"));
        let app = App::new(a.clone(), Some(root.join("home/.ampfive"))).unwrap();
        (tmp, app, a, b)
    }

    /// Presses the keys of `keys`, `\n` being Enter and `\x1b` Esc.
    fn press(app: &mut App, keys: &str) {
        for c in keys.chars() {
            let code = match c {
                '\n' => KeyCode::Enter,
                '\x1b' => KeyCode::Esc,
                c => KeyCode::Char(c),
            };
            app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
        }
    }

    fn titles(app: &App) -> Vec<&str> {
        app.level().iter().map(|t| t.title.as_str()).collect()
    }

    fn listed(app: &App) -> Vec<&Path> {
        match &app.mode {
            Mode::Files(files) => files.entries.iter().map(|e| e.path.as_path()).collect(),
            _ => panic!("the file list is not open"),
        }
    }

    #[test]
    fn adding_a_task_closes_the_input() {
        let (_tmp, mut app, ..) = app();
        press(&mut app, "aone\n");
        assert!(matches!(app.mode, Mode::Normal));
        assert_eq!(titles(&app), ["one"]);

        // Nothing to add: the input stays open until Esc.
        press(&mut app, "a \n");
        assert!(matches!(app.mode, Mode::Add(_)));
        press(&mut app, "\x1b");
        assert!(matches!(app.mode, Mode::Normal));
        assert_eq!(titles(&app), ["one"]);
    }

    #[test]
    fn switches_files_and_gets_back_to_where_it_was() {
        let (_tmp, mut app, a, b) = app();
        press(&mut app, "aone\natwo\nla sub\n");
        assert_eq!(titles(&app), ["sub"]);

        assert!(app.open(b.clone()));
        assert!(titles(&app).is_empty());
        press(&mut app, "aother\n");

        // The list starts on the file opened before: Enter flips back.
        press(&mut app, "f");
        assert_eq!(listed(&app), [b.as_path(), a.as_path()]);
        press(&mut app, "\n");
        assert_eq!(app.store.path(), a);
        assert_eq!(titles(&app), ["sub"]);

        // By number, and h leaves the list without switching.
        press(&mut app, "f2");
        assert_eq!(app.store.path(), b);
        assert_eq!(titles(&app), ["other"]);
        press(&mut app, "fh");
        assert!(matches!(app.mode, Mode::Normal));
        assert_eq!(app.store.path(), b);
    }

    #[test]
    fn pastes_into_another_file_what_was_cut_in_one() {
        let (_tmp, mut app, a, b) = app();
        press(&mut app, "aone\nla sub\nh");
        assert!(app.open(b.clone()));
        press(&mut app, "aother\n");

        press(&mut app, "f\nxy");
        assert!(Store::new(a).load().unwrap().iter().next().is_none());
        press(&mut app, "f\np");
        let moved = Store::new(b).load().unwrap();
        let top = moved.children(None);
        assert_eq!(
            top.iter().map(|t| &t.title).collect::<Vec<_>>(),
            ["other", "one"]
        );
        assert_eq!(moved.children(Some(&top[1].id))[0].title, "sub");
    }

    #[test]
    fn lists_only_files_that_exist_and_forgets_on_x() {
        let (_tmp, mut app, a, b) = app();
        // Neither file has tasks yet, so neither exists: only the open one shows.
        assert!(app.open(b.clone()));
        press(&mut app, "f");
        assert_eq!(listed(&app), [b.as_path()]);
        press(&mut app, "x");
        assert_eq!(
            listed(&app),
            [b.as_path()],
            "the open file can't be forgotten"
        );

        press(&mut app, "haother\n");
        assert!(app.open(a.clone()));
        press(&mut app, "aone\nf");
        assert_eq!(listed(&app), [a.as_path(), b.as_path()]);
        // The selection is on the other file, b.
        press(&mut app, "x");
        assert_eq!(listed(&app), [a.as_path()]);
        assert!(b.exists());
        assert_eq!(app.recent.load().unwrap(), [a]);
    }

    #[test]
    fn names_files_by_folder_unless_they_are_in_the_home_folder() {
        let dir = Path::new("/home/me/.ampfive");
        let name = |path: &str| label(Path::new(path), Some(dir));
        assert_eq!(name("/home/me/.ampfive/main.jsonl"), "main");
        assert_eq!(name("/home/me/code/website/tasks.jsonl"), "website/tasks");
        assert_eq!(name("/tasks"), "tasks");
        let short = |path: &str| tilde(Path::new(path), dir.parent());
        assert_eq!(short("/home/me/code/tasks.jsonl"), "~/code/tasks.jsonl");
        assert_eq!(short("/tmp/tasks.jsonl"), "/tmp/tasks.jsonl");
    }

    #[test]
    fn narrow_footer_drops_the_first_hints() {
        assert!(hints(200).starts_with("j/k move"));
        let narrow = hints(78);
        assert!(narrow.len() <= 78 && narrow.ends_with("f files  ? help  q quit"));
        assert!(!narrow.contains("j/k"));
    }
}
