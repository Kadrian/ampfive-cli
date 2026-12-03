# ampfive-cli

Terminal version of [ampfive](https://ampfive.com), the hierarchical todo app: a TUI plus a CLI, one binary, Rust + ratatui. Independent of the webapp's data.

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
[{"path":"1","id":"aaac…","title":"Work","completed":false,"subtasks":2,"subtasksDone":1}]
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

`--replace` drops all existing tasks first; there is no undo, so copy `main.jsonl` before if in doubt. Without it, importing the same export twice is refused instead of duplicating everything. There is no way back into the webapp.

## Storage

All tasks live in one file, `~/.ampfive/main.jsonl`, one task per line:

```json
{"id":"7f3c…","title":"Work","completed":false,"parentId":null}
{"id":"b21e…","title":"Write report","completed":true,"parentId":"7f3c…"}
```

A task is followed by its subtasks. Siblings are ordered the way their lines are, so there is no position field.

### Editing by hand

The file is safe to edit in a text editor:

- For a new line, `id` and `title` are enough. The id can be any text that is not used yet.
- Lines can be in any order; the next change made through ampfive puts every task back in front of its subtasks.
- A task whose parent does not exist shows up at the top level instead of getting lost.
- An invalid line or a duplicate id stops ampfive with the file name and line number.

### Concurrent changes

Every write takes `main.jsonl.lock`, re-reads the file, applies the change and swaps in the new file atomically, so the CLI and an open TUI never overwrite each other. The TUI checks the file every 500 ms and picks up changes made elsewhere.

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
