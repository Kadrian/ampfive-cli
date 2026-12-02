use crate::store::{Store, Task, Tasks};
use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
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
}

pub fn run(store: &Store, command: Command) -> Result<()> {
    match command {
        Command::Ls { path, recursive } => {
            let tasks = store.load()?;
            let parent = tasks.resolve(path.as_deref().unwrap_or("/"))?;
            let mut rows = Vec::new();
            collect(&tasks, parent.as_deref(), recursive, 0, &mut rows);
            print!("{}", format_rows(&tasks, &rows));
        }
        Command::Add { parent, title } => {
            let out = store.update(|t| {
                let parent = t.resolve(parent.as_deref().unwrap_or("/"))?;
                let id = t.add(parent.as_deref(), &title)?;
                Ok(format_rows(t, &[(id, 0)]))
            })?;
            print!("{out}");
        }
        Command::Done { paths } => set_completed(store, &paths, true)?,
        Command::Undone { paths } => set_completed(store, &paths, false)?,
        Command::Edit { path, title } => print!(
            "{}",
            store.update(|t| {
                let id = resolve_task(t, &path)?;
                t.set_title(&id, &title)?;
                Ok(format_rows(t, &[(id, 0)]))
            })?
        ),
        Command::Rm { path, force } => println!(
            "{}",
            store.update(|t| {
                let id = resolve_task(t, &path)?;
                let n = t.descendant_count(&id);
                if n > 0 && !force {
                    bail!("{path} has {n} subtasks, use --force to delete them too");
                }
                let removed = t.cut(&id)?;
                let extra = if n > 0 {
                    format!(" (and {n} subtasks)")
                } else {
                    String::new()
                };
                Ok(format!("deleted {path} {}{extra}", removed[0].title))
            })?
        ),
        Command::Mv { path, parent, at } => print!(
            "{}",
            store.update(|t| {
                if at == Some(0) {
                    bail!("--at counts from 1");
                }
                let id = resolve_task(t, &path)?;
                let parent = t.resolve(&parent)?;
                t.move_to(&id, parent.as_deref(), at.map(|n| n - 1))?;
                Ok(format_rows(t, &[(id, 0)]))
            })?
        ),
    }
    Ok(())
}

fn resolve_task(tasks: &Tasks, path: &str) -> Result<String> {
    match tasks.resolve(path)? {
        Some(id) => Ok(id),
        None => bail!("'/' is the top level, not a task"),
    }
}

fn set_completed(store: &Store, paths: &[String], completed: bool) -> Result<()> {
    let out = store.update(|t| {
        // Resolve all first: a typo in the last path must not apply the others.
        let ids = paths
            .iter()
            .map(|p| resolve_task(t, p))
            .collect::<Result<Vec<_>>>()?;
        for id in &ids {
            t.set_completed(id, completed)?;
        }
        Ok(format_rows(
            t,
            &ids.into_iter().map(|id| (id, 0)).collect::<Vec<_>>(),
        ))
    })?;
    print!("{out}");
    Ok(())
}

fn collect(
    tasks: &Tasks,
    parent: Option<&str>,
    recursive: bool,
    depth: usize,
    rows: &mut Vec<(String, usize)>,
) {
    for child in tasks.children(parent) {
        rows.push((child.id.clone(), depth));
        if recursive {
            collect(tasks, Some(&child.id), true, depth + 1, rows);
        }
    }
}

/// One line per task: `path  [x] title  ▣▣□ 2/3`, title indented by depth.
fn format_rows(tasks: &Tasks, rows: &[(String, usize)]) -> String {
    let mut out = String::new();
    let paths: Vec<String> = rows.iter().map(|(id, _)| tasks.path_of(id)).collect();
    let width = paths.iter().map(String::len).max().unwrap_or(0);
    for ((id, depth), path) in rows.iter().zip(&paths) {
        let task = tasks.get(id).expect("row ids exist");
        let indent = "  ".repeat(*depth);
        let check = if task.completed { "[x]" } else { "[ ]" };
        let progress = progress(&tasks.children(Some(id)));
        out += &format!("{path:<width$}  {indent}{check} {}{progress}\n", task.title);
    }
    out
}

/// `  ▣▣□ 2/3` for a task with subtasks, empty otherwise.
fn progress(children: &[&Task]) -> String {
    if children.is_empty() {
        return String::new();
    }
    const MAX_BOXES: usize = 10;
    let done = children.iter().filter(|c| c.completed).count();
    let boxes: String = children
        .iter()
        .take(MAX_BOXES)
        .map(|c| if c.completed { '▣' } else { '□' })
        .collect();
    let more = if children.len() > MAX_BOXES {
        "…"
    } else {
        ""
    };
    format!("  {boxes}{more} {done}/{}", children.len())
}
