use anyhow::{Context, Result};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// How many files are remembered.
const MAX: usize = 20;

/// The task files the TUI opened, most recent first: one absolute path per
/// line in `~/.ampfive/recent`. Only the TUI writes it, CLI commands would
/// fill it with whatever scripts and tests work on.
pub struct Recent {
    /// `None` (no home directory) remembers nothing.
    path: Option<PathBuf>,
}

impl Recent {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self { path }
    }

    pub fn load(&self) -> Result<Vec<PathBuf>> {
        let Some(path) = &self.path else {
            return Ok(Vec::new());
        };
        match fs::read_to_string(path) {
            Ok(content) => Ok(content
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(PathBuf::from)
                .collect()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Puts `file` first.
    pub fn touch(&self, file: &Path) -> Result<()> {
        let mut files = self.load()?;
        files.retain(|f| f != file);
        files.insert(0, file.to_path_buf());
        files.truncate(MAX);
        self.write(&files)
    }

    pub fn forget(&self, file: &Path) -> Result<()> {
        let mut files = self.load()?;
        files.retain(|f| f != file);
        self.write(&files)
    }

    /// Two TUIs may write at once: each swaps in its own complete file, so the
    /// list is never torn, at worst one of the two changes is lost.
    fn write(&self, files: &[PathBuf]) -> Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let dir = path.parent().context("invalid file path")?;
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        // A path that is not UTF-8 would not survive the text file.
        let lines: String = files
            .iter()
            .filter_map(|f| f.to_str())
            .map(|f| format!("{f}\n"))
            .collect();
        let tmp = dir.join(format!("recent.{}.tmp", std::process::id()));
        fs::write(&tmp, lines).with_context(|| format!("writing {}", tmp.display()))?;
        fs::rename(&tmp, path).with_context(|| format!("writing {}", path.display()))
    }
}

/// `path` made absolute, with its folder resolved (symlinks, `..`), so that a
/// file is listed once however it was spelled on the command line. The file
/// is not followed if it is a symlink. Neither it nor its folder need to
/// exist (`~/.ampfive` before the first task): then the nearest folder that
/// does is resolved.
pub fn absolute(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut names = Vec::new();
    let mut dir = abs.as_path();
    while let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) {
        names.push(name);
        dir = parent;
        if let Ok(real) = dir.canonicalize() {
            return names.iter().rev().fold(real, |path, name| path.join(name));
        }
    }
    abs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn most_recent_first_without_repeats() {
        let dir = tempfile::tempdir().unwrap();
        let recent = Recent::new(Some(dir.path().join("sub/recent")));
        assert!(recent.load().unwrap().is_empty());
        for file in ["/a", "/b", "/a", "/c"] {
            recent.touch(Path::new(file)).unwrap();
        }
        let paths = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(recent.load().unwrap(), paths(&["/c", "/a", "/b"]));
        recent.forget(Path::new("/a")).unwrap();
        assert_eq!(recent.load().unwrap(), paths(&["/c", "/b"]));
    }

    #[test]
    fn drops_the_oldest_beyond_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let recent = Recent::new(Some(dir.path().join("recent")));
        for i in 0..MAX + 3 {
            recent.touch(Path::new(&format!("/f{i}"))).unwrap();
        }
        let files = recent.load().unwrap();
        assert_eq!(files.len(), MAX);
        assert_eq!(files[0], Path::new(&format!("/f{}", MAX + 2)));
        assert_eq!(files[MAX - 1], Path::new("/f3"));
    }

    #[test]
    fn without_a_home_nothing_is_remembered() {
        let recent = Recent::new(None);
        recent.touch(Path::new("/a")).unwrap();
        assert!(recent.load().unwrap().is_empty());
    }

    #[test]
    fn absolute_resolves_the_folder_of_a_file_not_there_yet() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().canonicalize().unwrap();
        fs::create_dir(real.join("sub")).unwrap();
        assert_eq!(
            absolute(&real.join("sub/../new.jsonl")),
            real.join("new.jsonl")
        );
        // Its folder is not there either.
        assert_eq!(
            absolute(&real.join("sub/../new/main.jsonl")),
            real.join("new/main.jsonl")
        );
    }
}
