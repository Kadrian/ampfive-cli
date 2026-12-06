# ampfive-cli

Terminal version of [ampfive](https://ampfive.com), the hierarchical todo app: a TUI plus a CLI, one binary, Rust + ratatui. Independent of the webapp's data.

![ampfive in the terminal: adding tasks in the TUI, breaking one down into subtasks, then listing and completing them from the CLI](demo.gif)

## Install

With Homebrew, on a Mac with Apple Silicon:

```sh
brew install kadrian/tap/ampfive
```

Or with Cargo, anywhere (needs Rust 1.89+):

```sh
cargo install --git https://github.com/Kadrian/ampfive-cli
```

Then run `ampfive` for the TUI, or `ampfive --help` for the CLI.

## TUI

One level at a time, like the webapp. Same keys, rotated for a vertical list:

| Key | Action |
|---|---|
| `j` `↓` / `k` `↑` | select next / previous |
| `l` `→` `Enter` / `h` `←` | open (show subtasks) / back to parent |
| `a` | add tasks (Enter adds and keeps the input open, Esc stops) |
| `e` | edit title |
| `Space` | toggle done |
| `x` `Delete` | cut (asks first if it has subtasks) |
| `p` | paste last cut task below the selection |
| `f` | files: switch to another task file, see [below](#switching-files-in-the-tui) |
| `?` / `q` | help / quit |

The cut stack lives in memory, like in the webapp: anything still cut when you quit is gone.

## CLI

Tasks are addressed by index path as shown by `ls`: `2.1` is the first subtask of the second top-level task, `/` is the top level.

```sh
ampfive ls [PATH] [-r]          # one level, -r for the whole subtree
ampfive add [PARENT] TITLE
ampfive done PATH...  /  undone PATH...
ampfive edit PATH TITLE
ampfive rm PATH [-f]            # -f needed if it has subtasks
ampfive mv PATH PARENT [--at N]
ampfive import EXPORT [PARENT]  # tasks from the webapp, see below
```

Paths shift when tasks are added, removed or moved, so run `ls` again after changing things.

`--json` prints the listed or changed tasks (for `rm`: the deleted one, with its old path) as a JSON array instead:

```sh
$ ampfive ls --json
[{"path":"1","id":"d2410","title":"Work","completed":false,"subtasks":2,"subtasksDone":1}]
$ ampfive ls -r --json | jq -r '.[] | select(.completed | not) | .path'
```

Errors stay plain text on stderr, with a non-zero exit code.

## Import from the webapp

The webapp and the terminal version don't share data, but the webapp's tasks can be brought over: in the webapp, Backup → Export data, then

```sh
ampfive import tasks-backup-2026-12-03.json        # adds them at the top level
ampfive import tasks-backup-2026-12-03.json 2.1    # adds them under task 2.1
ampfive import tasks-backup-2026-12-03.json --replace
```

`--replace` drops all existing tasks first; there is no undo, so copy `main.jsonl` before if in doubt. Imported tasks get new ids, so importing the same export twice adds everything twice. There is no way back into the webapp.

## Storage

All tasks live in one file, `~/.ampfive/main.jsonl`, one task per line:

```json
{"id":"d2410","title":"Work","completed":false,"parentId":null}
{"id":"07577","title":"Write report","completed":true,"parentId":"d2410"}
{"id":"7654e","title":"Plan sprint","completed":false,"parentId":"d2410"}
```

A task is followed by its subtasks. Siblings are ordered the way their lines are, so there is no position field.

### Using another file

To keep a separate list, for example one per project, pass `--file`. The file is created on the first change. Any name works; `.jsonl` just says what is inside.

Open the TUI on it:

```sh
ampfive --file work.jsonl
```

Or use it with any CLI command:

```sh
ampfive --file work.jsonl add "Write report"
```

To use it for a whole shell session without repeating the flag, set `AMPFIVE_FILE`:

```sh
export AMPFIVE_FILE=~/lists/work.jsonl
```

### Switching files in the TUI

The TUI remembers the files it has opened. `f` lists them, the most recently opened first:

```
ampfive  recent files

  1  ● website/tasks  ~/code/website/tasks.jsonl  ▣□□ 1/3
> 2    main           ~/.ampfive/main.jsonl       ▣▣□□□ 2/5
  3    lists/work     ~/lists/work.jsonl          □ 0/1
```

The dot marks the open file, the boxes are a file's top-level tasks. The selection starts on the file opened before this one, so `f` `Enter` flips between two files.

| Key | Action |
|---|---|
| `j` `↓` / `k` `↑` | select next / previous |
| `l` `→` `Enter` | open the file |
| `1` … `9` | open the file in that row |
| `h` `←` `Esc` | back to the open file |
| `x` `Delete` | take the file off the list (the file itself stays) |

A file gets onto the list by being opened in the TUI once, for example with `--file`; files that don't exist are left out. A file in `~/.ampfive` is listed by its name, any other one by its folder and name.

Coming back to a file, you are where you left it. Cut tasks come along: cut in one file, switch, paste into another.

Switching changes what this TUI shows and nothing else: `ampfive` without `--file` still opens `main.jsonl`, and so do the CLI commands. The list is `~/.ampfive/recent`, one path per line; only the TUI writes it.

### Concurrent changes

Every write takes `main.jsonl.lock`, re-reads the file, applies the change and swaps in the new file atomically, so the CLI and an open TUI never overwrite each other. The TUI checks the file every 500 ms and picks up changes made elsewhere.

The lock file sits next to the task file and stays there. For a task file kept in a git repository, add its `.lock` to `.gitignore`.
