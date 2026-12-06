use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub completed: bool,
    pub parent_id: Option<String>,
}

/// All tasks. Order among siblings is their relative order in the vec, so the
/// file needs no separate ordering field.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Tasks(Vec<Task>);

impl Tasks {
    pub fn new(tasks: Vec<Task>) -> Self {
        Self(tasks).normalized()
    }

    pub fn get(&self, id: &str) -> Option<&Task> {
        self.0.iter().find(|t| t.id == id)
    }

    /// All tasks in outline order.
    pub fn iter(&self) -> impl Iterator<Item = &Task> {
        self.0.iter()
    }

    fn get_mut(&mut self, id: &str) -> Result<&mut Task> {
        self.0
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| anyhow!("task {id} not found"))
    }

    fn index_of(&self, id: &str) -> Option<usize> {
        self.0.iter().position(|t| t.id == id)
    }

    pub fn children(&self, parent: Option<&str>) -> Vec<&Task> {
        self.0
            .iter()
            .filter(|t| t.parent_id.as_deref() == parent)
            .collect()
    }

    pub fn descendant_count(&self, id: &str) -> usize {
        self.children(Some(id))
            .iter()
            .map(|c| 1 + self.descendant_count(&c.id))
            .sum()
    }

    /// Task itself plus all its ancestors, root first.
    pub fn lineage(&self, id: &str) -> Vec<&Task> {
        let mut out = Vec::new();
        let mut cur = self.get(id);
        while let Some(t) = cur {
            out.push(t);
            cur = t.parent_id.as_deref().and_then(|p| self.get(p));
        }
        out.reverse();
        out
    }

    pub fn add(&mut self, parent: Option<&str>, title: &str) -> Result<String> {
        let title = title.trim();
        if title.is_empty() {
            bail!("title must not be empty");
        }
        if let Some(p) = parent {
            self.get_mut(p)?;
        }
        let id = new_id(|id| self.get(id).is_some());
        self.0.push(Task {
            id: id.clone(),
            title: title.to_string(),
            completed: false,
            parent_id: parent.map(str::to_string),
        });
        Ok(id)
    }

    pub fn set_title(&mut self, id: &str, title: &str) -> Result<()> {
        let title = title.trim();
        if title.is_empty() {
            bail!("title must not be empty");
        }
        self.get_mut(id)?.title = title.to_string();
        Ok(())
    }

    pub fn set_completed(&mut self, id: &str, completed: bool) -> Result<()> {
        self.get_mut(id)?.completed = completed;
        Ok(())
    }

    /// Removes a task with all its descendants. Returns them, the task first.
    pub fn cut(&mut self, id: &str) -> Result<Vec<Task>> {
        let root = self
            .index_of(id)
            .ok_or_else(|| anyhow!("task {id} not found"))?;
        let mut ids: HashSet<String> = HashSet::from([id.to_string()]);
        let mut frontier = vec![id.to_string()];
        while let Some(cur) = frontier.pop() {
            for c in self.children(Some(&cur)) {
                ids.insert(c.id.clone());
                frontier.push(c.id.clone());
            }
        }
        let mut subtree = vec![self.0.remove(root)];
        let (cut, keep) = std::mem::take(&mut self.0)
            .into_iter()
            .partition(|t| ids.contains(&t.id));
        self.0 = keep;
        subtree.extend::<Vec<Task>>(cut);
        Ok(subtree)
    }

    /// Inserts a subtree returned by [`Tasks::cut`] under `parent`, directly
    /// after the sibling `after`, or as last child when `after` is `None`.
    /// Returns the id of its root, see [`renew_ids`].
    pub fn paste(
        &mut self,
        parent: Option<&str>,
        after: Option<&str>,
        subtree: Vec<Task>,
    ) -> Result<String> {
        let idx = match after {
            Some(a) => {
                self.index_of(a)
                    .ok_or_else(|| anyhow!("task {a} not found"))?
                    + 1
            }
            None => self.0.len(),
        };
        self.insert_subtree(parent, idx, subtree)
    }

    /// Moves a task (with descendants) under `parent` at 0-based sibling
    /// `position`, or as last child when `None`.
    pub fn move_to(
        &mut self,
        id: &str,
        parent: Option<&str>,
        position: Option<usize>,
    ) -> Result<()> {
        if let Some(p) = parent {
            self.get(p).ok_or_else(|| anyhow!("task {p} not found"))?;
            if self.lineage(p).iter().any(|t| t.id == id) {
                bail!("can't move a task into itself or one of its subtasks");
            }
        }
        let subtree = self.cut(id)?;
        let siblings = self.children(parent);
        let idx = match position.and_then(|p| siblings.get(p)) {
            Some(before) => self.index_of(&before.id).expect("sibling exists"),
            None => self.0.len(),
        };
        self.insert_subtree(parent, idx, subtree)?;
        Ok(())
    }

    /// Adds all of `other`, its top-level tasks as the last children of
    /// `parent`. Returns the ids of the added tasks, see [`renew_ids`].
    pub fn append(&mut self, parent: Option<&str>, mut other: Tasks) -> Result<Vec<String>> {
        if let Some(p) = parent {
            self.get_mut(p)?;
        }
        renew_ids(&mut other.0, |id| self.get(id).is_some());
        let ids = other.0.iter().map(|t| t.id.clone()).collect();
        self.0.extend(other.0.into_iter().map(|mut t| {
            if t.parent_id.is_none() {
                t.parent_id = parent.map(str::to_string);
            }
            t
        }));
        *self = std::mem::take(self).normalized();
        Ok(ids)
    }

    /// The same tasks under new ids.
    pub fn with_new_ids(mut self) -> Self {
        let old: HashSet<String> = self.0.iter().map(|t| t.id.clone()).collect();
        renew_ids(&mut self.0, |id| old.contains(id));
        self
    }

    fn insert_subtree(
        &mut self,
        parent: Option<&str>,
        idx: usize,
        mut subtree: Vec<Task>,
    ) -> Result<String> {
        if let Some(p) = parent {
            self.get_mut(p)?;
        }
        renew_ids(&mut subtree, |id| self.get(id).is_some());
        subtree[0].parent_id = parent.map(str::to_string);
        let root = subtree[0].id.clone();
        self.0.splice(idx..idx, subtree);
        Ok(root)
    }

    /// Resolves an index path like `2.1.3` (1-based). `/` is the top level.
    pub fn resolve(&self, path: &str) -> Result<Option<String>> {
        if path == "/" {
            return Ok(None);
        }
        let mut parent: Option<String> = None;
        for (depth, part) in path.split('.').enumerate() {
            let n: usize = part.parse().ok().filter(|n| *n > 0).ok_or_else(|| {
                anyhow!("invalid path '{path}': use e.g. 2.1.3, or / for the top level")
            })?;
            let siblings = self.children(parent.as_deref());
            let task = siblings.get(n - 1).ok_or_else(|| {
                let at = path
                    .split('.')
                    .take(depth + 1)
                    .collect::<Vec<_>>()
                    .join(".");
                anyhow!("no task at {at} (that level has {} tasks)", siblings.len())
            })?;
            parent = Some(task.id.clone());
        }
        Ok(parent)
    }

    pub fn path_of(&self, id: &str) -> String {
        self.lineage(id)
            .iter()
            .map(|t| {
                let siblings = self.children(t.parent_id.as_deref());
                let pos = siblings
                    .iter()
                    .position(|s| s.id == t.id)
                    .expect("in siblings");
                (pos + 1).to_string()
            })
            .collect::<Vec<_>>()
            .join(".")
    }

    /// Outline (depth-first) order. Tasks whose parent is missing, or that sit
    /// in a parent cycle (possible after hand-editing), are moved to the top
    /// level so they can never get lost.
    fn normalized(self) -> Self {
        let ids: HashSet<&str> = self.0.iter().map(|t| t.id.as_str()).collect();
        let mut by_parent: HashMap<Option<&str>, Vec<usize>> = HashMap::new();
        let mut detached = Vec::new();
        for (i, t) in self.0.iter().enumerate() {
            let parent = t.parent_id.as_deref().filter(|p| ids.contains(p));
            if parent.is_none() && t.parent_id.is_some() {
                detached.push(i);
            }
            by_parent.entry(parent).or_default().push(i);
        }
        let mut order = Vec::with_capacity(self.0.len());
        let mut seen = vec![false; self.0.len()];
        fn visit(
            i: usize,
            tasks: &[Task],
            by_parent: &HashMap<Option<&str>, Vec<usize>>,
            seen: &mut [bool],
            order: &mut Vec<usize>,
        ) {
            if std::mem::replace(&mut seen[i], true) {
                return;
            }
            order.push(i);
            for &c in by_parent
                .get(&Some(tasks[i].id.as_str()))
                .into_iter()
                .flatten()
            {
                visit(c, tasks, by_parent, seen, order);
            }
        }
        for &i in by_parent.get(&None).into_iter().flatten() {
            visit(i, &self.0, &by_parent, &mut seen, &mut order);
        }
        for i in 0..self.0.len() {
            if !seen[i] {
                detached.push(i);
                visit(i, &self.0, &by_parent, &mut seen, &mut order);
            }
        }
        let mut tasks: Vec<Option<Task>> = self.0.into_iter().map(Some).collect();
        for i in detached {
            tasks[i].as_mut().expect("present").parent_id = None;
        }
        Self(
            order
                .into_iter()
                .map(|i| tasks[i].take().expect("visited once"))
                .collect(),
        )
    }
}

/// A new task id, 5 hex digits like `3fa9c`, that is not `taken`. Ids only
/// have to be unique within one file, which a million of them easily allow.
fn new_id(taken: impl Fn(&str) -> bool) -> String {
    loop {
        let id = format!("{:05x}", fastrand::u32(..0x10_0000));
        if !taken(&id) {
            return id;
        }
    }
}

/// Gives the tasks whose id is `taken` a new one, and keeps the parent links
/// among `tasks` intact. Lets tasks from elsewhere (an import, something cut
/// a while ago) be added to a file that happens to use one of their ids.
fn renew_ids(tasks: &mut [Task], taken: impl Fn(&str) -> bool) {
    let mut used: HashSet<String> = tasks.iter().map(|t| t.id.clone()).collect();
    let mut renamed = HashMap::new();
    for t in tasks.iter().filter(|t| taken(&t.id)) {
        let id = new_id(|id| taken(id) || used.contains(id));
        used.insert(id.clone());
        renamed.insert(t.id.clone(), id);
    }
    for t in tasks.iter_mut() {
        if let Some(id) = renamed.get(&t.id) {
            t.id = id.clone();
        }
        if let Some(id) = t.parent_id.as_ref().and_then(|p| renamed.get(p)) {
            t.parent_id = Some(id.clone());
        }
    }
}

/// `~/.ampfive`: the folder of the default task file and of the TUI's list of
/// recent files.
pub fn data_dir() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").context("HOME is not set")?;
    Ok(PathBuf::from(home).join(".ampfive"))
}

pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn default_path() -> Result<PathBuf> {
        Ok(data_dir()?.join("main.jsonl"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn modified(&self) -> Option<SystemTime> {
        fs::metadata(&self.path).and_then(|m| m.modified()).ok()
    }

    /// Writes replace the file atomically, so reading needs no lock.
    pub fn load(&self) -> Result<Tasks> {
        let content = match fs::read_to_string(&self.path) {
            Ok(c) => c,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Tasks::default()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", self.path.display())),
        };
        let mut tasks = Vec::new();
        let mut ids = HashSet::new();
        for (n, line) in content.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let task: Task = serde_json::from_str(line)
                .with_context(|| format!("{}:{}: invalid task", self.path.display(), n + 1))?;
            if !ids.insert(task.id.clone()) {
                bail!(
                    "{}:{}: duplicate id {}",
                    self.path.display(),
                    n + 1,
                    task.id
                );
            }
            tasks.push(task);
        }
        Ok(Tasks::new(tasks))
    }

    /// Lock, re-read, modify, write. Re-reading under the lock means changes
    /// made meanwhile by another process (CLI vs. open TUI) are never lost.
    pub fn update<T>(&self, f: impl FnOnce(&mut Tasks) -> Result<T>) -> Result<T> {
        let dir = self.path.parent().context("invalid file path")?;
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.sibling(".lock"))
            .context("opening lock file")?;
        lock.lock().context("locking task file")?;

        let before = self.load()?;
        let mut tasks = before.clone();
        let out = f(&mut tasks)?;
        let tasks = tasks.normalized();
        if tasks != before {
            self.write(&tasks)?;
        }
        Ok(out)
    }

    fn write(&self, tasks: &Tasks) -> Result<()> {
        let tmp = self.sibling(".tmp");
        let file = File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
        let mut w = BufWriter::new(file);
        for t in &tasks.0 {
            serde_json::to_writer(&mut w, t)?;
            w.write_all(b"\n")?;
        }
        w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        fs::rename(&tmp, &self.path).with_context(|| format!("writing {}", self.path.display()))
    }

    fn sibling(&self, suffix: &str) -> PathBuf {
        let mut s = self.path.clone().into_os_string();
        s.push(suffix);
        PathBuf::from(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, parent: Option<&str>) -> Task {
        Task {
            id: id.into(),
            title: id.into(),
            completed: false,
            parent_id: parent.map(Into::into),
        }
    }

    fn ids(tasks: &[&Task]) -> Vec<String> {
        tasks.iter().map(|t| t.id.clone()).collect()
    }

    fn sample() -> Tasks {
        // a(a1, a2(a2x)), b
        Tasks::new(vec![
            task("a", None),
            task("b", None),
            task("a1", Some("a")),
            task("a2", Some("a")),
            task("a2x", Some("a2")),
        ])
    }

    #[test]
    fn normalizes_to_outline_order() {
        let t = sample();
        assert_eq!(
            ids(&t.0.iter().collect::<Vec<_>>()),
            ["a", "a1", "a2", "a2x", "b"]
        );
    }

    #[test]
    fn reattaches_orphans_and_cycles() {
        let t = Tasks::new(vec![
            task("o", Some("gone")),
            task("x", Some("y")),
            task("y", Some("x")),
        ]);
        assert_eq!(ids(&t.children(None)), ["o", "x"]);
        assert!(t.0.iter().filter(|t| t.parent_id.is_none()).count() == 2);
        assert_eq!(ids(&t.children(Some("x"))), ["y"]);
    }

    #[test]
    fn resolves_paths() {
        let t = sample();
        assert_eq!(t.resolve("/").unwrap(), None);
        assert_eq!(t.resolve("1.2.1").unwrap().as_deref(), Some("a2x"));
        assert_eq!(t.path_of("a2x"), "1.2.1");
        assert_eq!(t.path_of("b"), "2");
        assert!(
            t.resolve("1.3")
                .unwrap_err()
                .to_string()
                .contains("no task at 1.3")
        );
        assert!(t.resolve("0").is_err());
        assert!(t.resolve("1..2").is_err());
    }

    #[test]
    fn cut_and_paste_after_sibling() {
        let mut t = sample();
        let sub = t.cut("a2").unwrap();
        assert_eq!(ids(&sub.iter().collect::<Vec<_>>()), ["a2", "a2x"]);
        assert_eq!(t.0.len(), 3);
        t.paste(None, Some("a"), sub).unwrap();
        assert_eq!(ids(&t.children(None)), ["a", "a2", "b"]);
        assert_eq!(ids(&t.children(Some("a2"))), ["a2x"]);
    }

    #[test]
    fn move_with_position_and_cycle_check() {
        let mut t = sample();
        t.move_to("b", Some("a"), Some(0)).unwrap();
        assert_eq!(ids(&t.children(Some("a"))), ["b", "a1", "a2"]);
        t.move_to("a2", Some("a"), Some(0)).unwrap();
        assert_eq!(ids(&t.children(Some("a"))), ["a2", "b", "a1"]);
        assert!(t.move_to("a", Some("a2x"), None).is_err());
        assert!(t.move_to("a", Some("a"), None).is_err());
    }

    #[test]
    fn new_ids_are_short_and_unique() {
        let mut t = Tasks::default();
        for i in 0..300 {
            t.add(None, &format!("task {i}")).unwrap();
        }
        let all: HashSet<&str> = t.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(all.len(), 300);
        let hex = |id: &&str| id.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'));
        assert!(all.iter().all(|id| id.len() == 5 && hex(id)));
    }

    #[test]
    fn append_under_parent() {
        let mut t = sample();
        let other = Tasks::new(vec![
            task("n", None),
            task("n1", Some("n")),
            task("m", None),
        ]);
        let added = t.append(Some("b"), other).unwrap();
        assert_eq!(added, ["n", "n1", "m"]);
        assert_eq!(ids(&t.children(Some("b"))), ["n", "m"]);
        assert_eq!(ids(&t.children(Some("n"))), ["n1"]);
        assert_eq!(
            ids(&t.iter().collect::<Vec<_>>()),
            ["a", "a1", "a2", "a2x", "b", "n", "n1", "m"]
        );
        assert!(t.append(Some("nope"), Tasks::default()).is_err());
    }

    #[test]
    fn added_tasks_get_new_ids_where_theirs_are_taken() {
        // "b" exists already: the incoming "b" is renamed and "b1" follows it.
        let mut t = sample();
        let other = Tasks::new(vec![
            task("b", None),
            task("b1", Some("b")),
            task("n", None),
        ]);
        let added = t.append(None, other).unwrap();
        assert_ne!(added[0], "b");
        assert_eq!(added[1..], ["b1", "n"]);
        assert_eq!(ids(&t.children(None)), ["a", "b", &added[0], "n"]);
        assert_eq!(ids(&t.children(Some(&added[0]))), ["b1"]);
        assert!(t.children(Some("b")).is_empty());

        // Same for a pasted subtree, e.g. one cut before its id was reused.
        let subtree = vec![task("a", None), task("ax", Some("a"))];
        let root = t.paste(None, Some("a"), subtree).unwrap();
        assert_ne!(root, "a");
        assert_eq!(ids(&t.children(None))[..2], ["a", &root]);
        assert_eq!(ids(&t.children(Some(&root))), ["ax"]);
        assert_eq!(ids(&t.children(Some("a"))), ["a1", "a2"]);
    }

    #[test]
    fn store_roundtrip_and_skips_unchanged_writes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("sub/main.jsonl"));
        assert_eq!(store.load().unwrap(), Tasks::default());
        let id = store.update(|t| t.add(None, "  hello ")).unwrap();
        store.update(|t| t.add(Some(&id), "child")).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.get(&id).unwrap().title, "hello");
        assert_eq!(loaded.descendant_count(&id), 1);

        let mtime = store.modified();
        std::thread::sleep(std::time::Duration::from_millis(20));
        store.update(|t| t.set_title(&id, "hello")).unwrap();
        assert_eq!(store.modified(), mtime);
    }
}
