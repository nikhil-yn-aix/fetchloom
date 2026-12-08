# Exit codes

This page lists every exit code, the error kinds behind it, and what to do about each.

A code groups failures; a kind names the cause. A script can branch on the code, and `--json` carries the kind as `errors[0].kind`. With `-v`, the text output shows the kind too. Match kinds, not message words. `fetchloom help exit-codes` prints the same codes in the terminal.

| Exit | Error kinds |
|---|---|
| 0 | success |
| 1 | `unconfirmed`, `lock.outdated`, `source.changed`, `data.not_ready` |
| 2 | `usage` |
| 10 | `reference.invalid`, `reference.unresolved`, `reference.ambiguous`, `source.invalid`, `network.refused` |
| 20 | `network.unreachable`, `network.status`, `network.rate_limited`, `offline.missing` |
| 30 | `integrity.mismatch` |
| 40 | `auth.required` |
| 50 | `local.io`, `local.not_empty`, `project.not_found`, `project.invalid`, `project.changed` |
| 130 | `interrupted` |

Exit 1 means a check or a question said no, and the machine is fine. Exit 10 is fetchloom's own refusal or a reference that leads nowhere, so a retry won't change it. A dataset name that `data.toml` doesn't have, as in `fetchloom path nosuch`, is a mistake on the command line: exit 2, `usage`. Exit 20 may pass on a later try. Exit 50 is the disk, permissions or a project file.

## Next steps

| Kind | What to do |
|---|---|
| `unconfirmed` | A question got no yes. Check the download's size and pass `--yes` if you approve. |
| `lock.outdated` | `data.lock` is behind `data.toml`. Run `fetchloom lock` on purpose and commit the result. |
| `source.changed` | `audit --check` found a newer version or a changed title, license or access. Read what changed, then `fetchloom lock --upgrade <name>` pins it. |
| `data.not_ready` | `sync --strict` or `status --check` found data that isn't ready, or `audit --check` found a pinned file no site serves. |
| `usage` | The command line is wrong, such as a dataset name `data.toml` doesn't have, or a setting holds a bad value. The error names which. For a missing name, the help names datasets `data.toml` has. |
| `reference.invalid` | The link or id can't be read. Check how it is written in [sources](sources.md). |
| `reference.unresolved` | The data site has nothing under that name, or none you can see. Check the name and your account. |
| `reference.ambiguous` | Several datasets match. Pick one reference; `--yes` never chooses. |
| `source.invalid` | A data site answered in a way fetchloom can't use, or listed something it refuses. The help says who can fix it. |
| `network.refused` | The link leads where fetchloom won't go, such as a private address that `allowed_origins` doesn't list. |
| `network.unreachable` | No answer. Check the connection and run it again. A resumed download keeps what it has. |
| `network.status` | The server answered with an error status. Check the link in a browser. |
| `network.rate_limited` | The site asked for a wait longer than fetchloom keeps. Run the same command again later. |
| `offline.missing` | The run needs something this machine lacks while `--offline` is on. Prepare it online. |
| `integrity.mismatch` | Bytes differ from the pin, or `cache verify` found a changed file. Don't repin just to clear the error. |
| `auth.required` | Sign in with `fetchloom auth login <account>`, or accept the data's terms on the site. |
| `local.io` | The disk or permissions said no. Check free space, permissions and files held open. |
| `local.not_empty` | A folder or file is in the way. Choose another `get --dir` or `-o`, or add `--force` to replace a file. For `push`, name an empty folder. |
| `project.not_found` | No `data.toml` here or above. Go into the project, use `-C <folder>`, or start one with `add`. |
| `project.invalid` | `data.toml`, `data.lock` or a project folder is wrong. Fix it, or restore it from git. |
| `project.changed` | `data.toml` or `data.lock` changed while the command ran, so it wrote neither. Run it again. |
| `interrupted` | You pressed Ctrl-C, or a scheduler sent SIGTERM. On Windows, Ctrl-Break and closing the console window count too. Run it again; downloads resume. |

Three of these need more than a line:

- `unconfirmed` after a git merge: choose a side with `lock --ours <name>` or `--theirs <name>`. `--yes` never does.
- `data.not_ready`: the details summarize what's wrong and name up to 20 files. With `--json`, the `result` lists every one.
- `integrity.mismatch`: get the right bytes from a mirror, and use `lock --upgrade` only if the other bytes are what you want.

## Good to know

- `status` and `sync` exit 0 even when they find differences or keep an edited file. [Scripts and CI](../guides/scripts-and-ci.md#fail-when-the-data-isnt-ready) shows the flags that turn that into exit 1.
- `cache verify` exits 30 when it finds changed bytes, even if some paths were also unreadable. It exits 50 only when unreadable paths are all it found, so check both `changed` and `unreadable`. `cache gc` exits 50 if any removal fails.
- A person who cancels a question, or presses Ctrl-C, sees a `Cancelled` or `Stopped` line, not `error:`. On Windows, Ctrl-Break and closing the console window stop a run the same way: the `Stopped` line, exit 130, and with `--json` an `interrupted` document. Windows ends the run about five seconds after its window closes, so a stop that needs longer than that is cut short.

## Where next

[JSON output](json-output.md) shows where the kind sits in the envelope. [Scripts and CI](../guides/scripts-and-ci.md) uses these codes in pipelines. [Troubleshooting](../troubleshooting.md) pairs common messages with fixes.
