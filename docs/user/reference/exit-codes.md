# Exit codes

This page lists every exit code, the error kinds behind it, and what to do about each.

A code groups failures; a kind names the cause. A script can branch on the code, and `--json` carries the kind as `errors[0].kind`. With `-v`, the text output shows the kind too. Match on kinds, not on message words, which may change. `fetchloom help exit-codes` prints the same codes in the terminal.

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

Exit 1 means a check or a question said no, and nothing was wrong with the machine. Exit 10 is fetchloom's own refusal or a name that leads nowhere, so a retry won't change it. Exit 20 may pass on a later try. Exit 50 is the disk, permissions or a project file.

## Next steps

| Kind | What to do |
|---|---|
| `unconfirmed` | A question got no yes. Check the download's size and pass `--yes` if you approve. After a git merge, choose a side with `lock --ours <name>` or `--theirs <name>`, which `--yes` never does. |
| `lock.outdated` | `data.lock` is behind `data.toml`. Run `fetchloom lock` on purpose and commit the result. |
| `source.changed` | `audit --check` found a newer version or a changed title, license or access. Read what changed, then `fetchloom lock --upgrade <name>` pins it. |
| `data.not_ready` | `sync --strict` or `status --check` found data that isn't ready, or `audit --check` found a pinned file no site serves. The details name each file and what makes it ready. |
| `usage` | The command line is wrong, or a setting holds a bad value. The error names which. |
| `reference.invalid` | The link or id can't be read. Check how it is written in [sources](sources.md). |
| `reference.unresolved` | The data site has nothing under that name, or none you can see. Check the name and your account. |
| `reference.ambiguous` | Several datasets match. Pick one reference; `--yes` never chooses. |
| `source.invalid` | A data site answered in a way fetchloom can't use, or listed something it refuses. The help says who can fix it. |
| `network.refused` | The link leads where fetchloom won't go, such as a private address that `allowed_origins` doesn't list. |
| `network.unreachable` | No answer. Check the connection and run it again. A resumed download keeps what it has. |
| `network.status` | The server answered with an error status. Check the link in a browser. |
| `network.rate_limited` | The site asked for a wait longer than fetchloom keeps. Run the same command again later. |
| `offline.missing` | The run needs something this machine lacks while `--offline` is on. Prepare it online. |
| `integrity.mismatch` | Bytes differ from the pin, or `cache verify` found a changed file. Don't repin by reflex. Get the right bytes from a mirror; `lock --upgrade` only if the other bytes are what you want. |
| `auth.required` | Sign in with `fetchloom auth login <account>`, or accept the data's terms on the site. |
| `local.io` | The disk or permissions said no. Check free space, permissions and files held open. |
| `local.not_empty` | A folder or file is in the way. Choose another `get --dir` or `-o`, or add `--force` to replace a file. For `push`, name an empty folder. |
| `project.not_found` | No `data.toml` here or above. Go into the project, use `-C <folder>`, or start one with `add`. |
| `project.invalid` | `data.toml`, `data.lock` or a project folder is wrong. Fix it, or restore it from git. |
| `project.changed` | `data.toml` or `data.lock` changed while the command ran, so it wrote neither. Run it again. |
| `interrupted` | You pressed Ctrl-C, or a scheduler sent SIGTERM. Run it again; downloads resume. |

## Good to know

- `status` and `sync` exit 0 even when they find differences or keep an edited file. For scripts, add `status --check` or `sync --strict`, which exit 1 with `data.not_ready`.
- `cache verify` exits 30 when it finds changed bytes, or 50 when paths were unreadable. `cache gc` exits 50 if any removal fails.
- A batch of downloads reports the first failed file in job order, and keeps every failure in `errors[0].failures`.
- A person who cancels a question, or presses Ctrl-C, sees a `Cancelled` or `Stopped` line, not `error:`. The code and the `--json` kind still report it.

## Where next

[JSON output](json-output.md) shows where the kind sits in the envelope. [Scripts and CI](../guides/scripts-and-ci.md) uses these codes in pipelines. [Troubleshooting](../troubleshooting.md) pairs common messages with fixes.
