use crate::import;
use crate::store::{Store, Tasks};
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use serde::Serialize;
use std::fs;
use std::path::PathBuf;

/// Hierarchical todo list. Run without a command to open the TUI.
///
/// Tasks are addressed by index paths as shown by `ls`: `2.1` is the first
/// subtask of the second top-level task, `/` is the top level itself.
#[derive(Parser)]
#[command(name = "ampfive", version)]
pub struct Cli {
    /// Task file [default: ~/.ampfive/main.jsonl]
    #[arg(long, global = true, env = "AMPFIVE_FILE")]
    pub file: Option<PathBuf>,

    /// Print a JSON array of the listed or changed tasks instead of text
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand)]
pub enum Command {
    /// List the tasks of one level
    Ls {
        /// Level to list [default: /]
        path: Option<String>,
        /// Also list all subtasks
        #[arg(short, long)]
        recursive: bool,
    },
    /// Add a task, at the top level or under PARENT
    #[command(allow_missing_positional = true)]
    Add {
        /// Parent task, e.g. 2.1 [default: /]
        parent: Option<String>,
        title: String,
    },
    /// Mark tasks as done
    Done {
        #[arg(required = true)]
        paths: Vec<String>,
    },
    /// Mark tasks as not done
    Undone {
        #[arg(required = true)]
        paths: Vec<String>,
    },
    /// Change a task's title
    Edit { path: String, title: String },
    /// Delete a task
    Rm {
        path: String,
        /// Required to delete a task that has subtasks
        #[arg(short, long)]
        force: bool,
    },
    /// Move a task (with its subtasks) under PARENT
    Mv {
        path: String,
        /// New parent, `/` for the top level
        parent: String,
        /// Position among the new siblings, 1 = first [default: last]
        #[arg(long)]
        at: Option<usize>,
    },
    /// Add the tasks of a webapp export (Backup → Export data)
    Import {
        /// The exported file, e.g. tasks-backup-2026-12-03.json
        export: PathBuf,
        /// Task to add them under [default: /]
        #[arg(conflicts_with = "replace")]
        parent: Option<String>,
        /// Replace all existing tasks instead of adding to them
        #[arg(long)]
        replace: bool,
    },
}

pub fn run(store: &Store, command: Command, json: bool) -> Result<()> {
    let rows = match command {
        Command::Ls { path, recursive } => {
            let tasks = store.load()?;
            let parent = tasks.resolve(path.as_deref().unwrap_or("/"))?;
            let mut rows = Vec::new();
            collect(&tasks, parent.as_deref(), recursive, 0, &mut rows);
            rows
        }
        Command::Add { parent, title } => store.update(|t| {
            let parent = t.resolve(parent.as_deref().unwrap_or("/"))?;
            let id = t.add(parent.as_deref(), &title)?;
            Ok(vec![Row::new(t, &id, 0)])
        })?,
        Command::Done { paths } => set_completed(store, &paths, true)?,
        Command::Undone { paths } => set_completed(store, &paths, false)?,
        Command::Edit { path, title } => store.update(|t| {
            let id = resolve_task(t, &path)?;
            t.set_title(&id, &title)?;
            Ok(vec![Row::new(t, &id, 0)])
        })?,
        Command::Rm { path, force } => {
            let (removed, n) = store.update(|t| {
                let id = resolve_task(t, &path)?;
                let n = t.descendant_count(&id);
                if n > 0 && !force {
                    bail!("{path} has {n} subtasks, use --force to delete them too");
                }
                let removed = Row::new(t, &id, 0);
                t.cut(&id)?;
                Ok((removed, n))
            })?;
            if !json {
                let extra = if n > 0 {
                    format!(" (and {n} subtasks)")
                } else {
                    String::new()
                };
                println!("deleted {} {}{extra}", removed.path, removed.title);
                return Ok(());
            }
            vec![removed]
        }
        Command::Mv { path, parent, at } => store.update(|t| {
            if at == Some(0) {
                bail!("--at counts from 1");
            }
            let id = resolve_task(t, &path)?;
            let parent = t.resolve(&parent)?;
            t.move_to(&id, parent.as_deref(), at.map(|n| n - 1))?;
            Ok(vec![Row::new(t, &id, 0)])
        })?,
        Command::Import {
            export,
            parent,
            replace,
        } => {
            let content = fs::read_to_string(&export)
                .with_context(|| format!("reading {}", export.display()))?;
            let imported =
                import::parse_web_export(&content).with_context(|| export.display().to_string())?;
            let ids: Vec<String> = imported.iter().map(|t| t.id.clone()).collect();
            // An empty export is more likely the wrong browser profile than
            // the wish to wipe everything with --replace.
            if ids.is_empty() {
                bail!("{} contains no tasks", export.display());
            }
            let (rows, summary) = store.update(|t| {
                let n = ids.len();
                let summary = if replace {
                    let old = t.iter().count();
                    *t = imported;
                    format!("imported {n} tasks, replacing the {old} there were")
                } else {
                    let parent = t.resolve(parent.as_deref().unwrap_or("/"))?;
                    let known = ids.iter().filter(|id| t.get(id).is_some()).count();
                    if known > 0 {
                        bail!(
                            "{known} of the {n} tasks are already in {}: was this export imported before?",
                            store.path().display()
                        );
                    }
                    t.append(parent.as_deref(), imported)?;
                    match parent.as_deref().and_then(|p| t.get(p)) {
                        Some(p) => format!("imported {n} tasks under {} {}", t.path_of(&p.id), p.title),
                        None => format!("imported {n} tasks"),
                    }
                };
                let rows = ids.iter().map(|id| Row::new(t, id, 0)).collect();
                Ok((rows, summary))
            })?;
            if !json {
                println!("{summary}");
                return Ok(());
            }
            rows
        }
    };
    if json {
        println!("{}", serde_json::to_string(&rows)?);
    } else {
        print!("{}", format_rows(&rows));
    }
    Ok(())
}

/// A task as printed, as text line or JSON object.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    path: String,
    id: String,
    title: String,
    completed: bool,
    subtasks: usize,
    subtasks_done: usize,
    #[serde(skip)]
    depth: usize,
    /// Completion of each direct subtask, for the text output's boxes.
    #[serde(skip)]
    subtask_states: Vec<bool>,
}

impl Row {
    fn new(tasks: &Tasks, id: &str, depth: usize) -> Self {
        let task = tasks.get(id).expect("row ids exist");
        let subtask_states: Vec<bool> = tasks
            .children(Some(id))
            .iter()
            .map(|c| c.completed)
            .collect();
        Self {
            path: tasks.path_of(id),
            id: task.id.clone(),
            title: task.title.clone(),
            completed: task.completed,
            subtasks: subtask_states.len(),
            subtasks_done: subtask_states.iter().filter(|done| **done).count(),
            depth,
            subtask_states,
        }
    }
}

fn resolve_task(tasks: &Tasks, path: &str) -> Result<String> {
    match tasks.resolve(path)? {
        Some(id) => Ok(id),
        None => bail!("'/' is the top level, not a task"),
    }
}

fn set_completed(store: &Store, paths: &[String], completed: bool) -> Result<Vec<Row>> {
    store.update(|t| {
        // Resolve all first: a typo in the last path must not apply the others.
        let ids = paths
            .iter()
            .map(|p| resolve_task(t, p))
            .collect::<Result<Vec<_>>>()?;
        for id in &ids {
            t.set_completed(id, completed)?;
        }
        Ok(ids.iter().map(|id| Row::new(t, id, 0)).collect())
    })
}

fn collect(
    tasks: &Tasks,
    parent: Option<&str>,
    recursive: bool,
    depth: usize,
    rows: &mut Vec<Row>,
) {
    for child in tasks.children(parent) {
        rows.push(Row::new(tasks, &child.id, depth));
        if recursive {
            collect(tasks, Some(&child.id), true, depth + 1, rows);
        }
    }
}

/// One line per task: `path  [x] title  ▣▣□ 2/3`, title indented by depth.
fn format_rows(rows: &[Row]) -> String {
    let width = rows.iter().map(|r| r.path.len()).max().unwrap_or(0);
    let mut out = String::new();
    for row in rows {
        let indent = "  ".repeat(row.depth);
        let check = if row.completed { "[x]" } else { "[ ]" };
        let progress = progress(row);
        out += &format!(
            "{:<width$}  {indent}{check} {}{progress}\n",
            row.path, row.title
        );
    }
    out
}

/// `  ▣▣□ 2/3` for a task with subtasks, empty otherwise.
fn progress(row: &Row) -> String {
    if row.subtasks == 0 {
        return String::new();
    }
    const MAX_BOXES: usize = 10;
    let boxes: String = row
        .subtask_states
        .iter()
        .take(MAX_BOXES)
        .map(|done| if *done { '▣' } else { '□' })
        .collect();
    let more = if row.subtasks > MAX_BOXES { "…" } else { "" };
    format!("  {boxes}{more} {}/{}", row.subtasks_done, row.subtasks)
}
