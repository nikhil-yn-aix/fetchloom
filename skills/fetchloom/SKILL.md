---
name: fetchloom
description: find, download and pin research datasets with the fetchloom CLI. Use when a task needs data from a data site such as Hugging Face, Kaggle, Zenodo or an S3 bucket, or from a DOI or a link; when a project has data.toml or data.lock; or when code must find where a dataset lives on disk.
license: Apache-2.0
compatibility: needs fetchloom on PATH (`fetchloom --version`)
---

# fetchloom

fetchloom puts the exact files a project needs into `data/`. `data.toml` lists the datasets, `data.lock` pins every file by size and checksum (SHA-256 once downloaded), and one cache keeps each file once. Commit `data.toml`, `data.lock` and `data.lock.d` if present; never commit `data/`.

Pass `--json` to every command but `completions`. Stdout is then one JSON document, with no colors and no questions. Write `fetchloom`, never `fl`, which exists only on some installs. Never parse stderr.

Every document has `schema`, `command`, `status` (`ok` or `error`), `result`, `warnings`, `errors` and `work`. A failure has `errors[0].kind`, `message`, `details`, `help` and `fix`. `fix` is a runnable command fetchloom wrote itself, or null when the next step is the user's call. [JSON output](https://nikhil-yn-aix.github.io/fetchloom/user/reference/json-output/) has every field.

## Task, command, field

| Task | Run | Read |
|---|---|---|
| Find a dataset from words | `fetchloom search <words> --json` | `result.candidates[].reference` |
| Add a dataset to a project | `fetchloom add <ref> --json` | `result.datasets`; its files are in `data/<name>` by default, so ask `path` |
| Preview a change | `--dry-run` (`-n`) on `add`, `remove`, `exclude`, `sync`, `lock`, `get`, `cache gc`, `drop` or `push` | `result.dry_run`; `result.changes` too, except for `drop`. `push` has its own plan there (`copy`, `trees`, `download`, `unpack`), and `changes.to_download` gives the bytes where a preview would fetch some, as for `add`, `lock` and `get` |
| Fill `data/` in a clone, or one dataset | `fetchloom sync [<name>] --json` | `result.placement`; edited files stay and are listed in `result.placement.kept` |
| Find a dataset's path for code | `fetchloom path <name>` or `<name>/<file>`; it places missing files and may download them | stdout, or `result.path` with `--json` |
| See where a dataset is recorded, without placing it | `fetchloom list --json` | `result.datasets[].folder` |
| Compare `data/` with the lock | `fetchloom status --json` | each array in `result` is one kind of difference; `--verify` hashes every file |
| Fail unless the data is ready | `fetchloom status --check --json` or `fetchloom sync --strict --json` | exit 1 with `data.not_ready`; `errors[0].details` names at most 20; `status --json` lists all |
| Check the lock against `data.toml`, as CI does | `fetchloom lock --check --json` | exit 1 with `lock.outdated`; changes nothing |
| Check pinned files are still served | `fetchloom audit --check --json` | `result.datasets[].not_served`; exit 1 with `data.not_ready` or `source.changed` |
| Download once, no project | `fetchloom get <ref> --dir <folder> --json` | `result.folder`, `result.files`; `result.items` for several links |
| One file at a chosen path | `fetchloom get <link> -o <file> --json` | `result.file`; `--sha256 <hex>` checks it first |
| Free cache space | `fetchloom cache gc --dry-run --json`, then without `--dry-run` | `fetchloom cache --json`: `result.freeable` |
| Copy pinned files to a mirror | `fetchloom push --to <folder> --dry-run --json` | `result.asks`: datasets needing a decision |

A `<ref>` is a link, a DOI or an id such as `hf:datasets/org/name` or `zenodo:3608990`. [Sources](https://nikhil-yn-aix.github.io/fetchloom/user/reference/sources/) shows every kind. Plain words given to `add` are a search; with no terminal fetchloom exits 10 with `reference.ambiguous` and lists `result.candidates`, so run again with the chosen `reference`. No match is `reference.unresolved` with no candidates.

Project commands find `data.toml` from the current folder up to the top of its git repository. `-C <folder>` names another project.

## Exit codes

| Exit | What to do |
|---|---|
| 1 `unconfirmed` | Nobody answered a question. Ask the user, then `--yes` |
| 1 `lock.outdated`, `source.changed`, `data.not_ready` | Report it. Newer pins and `sync --force` are the user's call |
| 2 `usage` | Fix the command line; `help` says how |
| 10 `reference.*`, `source.invalid`, `network.refused` | Check the id or link; choose from `result.candidates` if any. A refused address stays refused |
| 20 `network.unreachable`, `network.status`, `network.rate_limited`, `offline.missing` | Retry later, or name a mirror |
| 30 `integrity.mismatch` | The bytes differ from the pin. Never upgrade on your own |
| 40 `auth.required` | Relay `errors[0].help`: either a sign-in, which the user runs in their own terminal, or terms the user accepts on the site |
| 50 `local.*`, `project.*` | Report the cause; `project.not_found`: run from the project or pass `-C` |
| 130 `interrupted` | Run again; downloads resume |

[Exit codes](https://nikhil-yn-aix.github.io/fetchloom/user/reference/exit-codes/) lists every kind. `status` and a `sync` that keeps edits exit 0 either way; use `--check` or `--strict`.

## In CI and offline

Set `FETCHLOOM_CACHE` to a folder the job keeps, keyed on a hash of `data.lock` and, when present, `data.lock.d`. Where automated downloads are approved, run `fetchloom sync --locked --yes --json`, which fails with `lock.outdated` instead of changing the lock. `fetchloom --offline sync --json` uses only what is on the machine; a missing file exits 20 with `offline.missing`. [Scripts and CI](https://nikhil-yn-aix.github.io/fetchloom/user/guides/scripts-and-ci/) has the rest.

## Ask the user first

- `--yes`, unless the user already approved this exact run. It answers every confirmation prompt, such as a download above the `ask_above` setting (10 GiB by default), one the disk lacks room for, a project started in the home folder, or `push` sharing files. It never chooses a dataset or a merge side. An `unconfirmed` exit is that question.
- `--force`, `lock --upgrade`, `cache gc --now` and `push`. Never choose a mirror folder yourself.
- Signing in. The user runs `fetchloom auth login <source>`. Never ask for a key in chat, or put one in `data.toml`, a command or a link.
- Trust settings: `allowed_origins`, `s3_buckets`, `gcs_buckets`, `azure_containers`, `drive_folders`, `mirrors_only` and `--no-config`. They decide who gets the user's keys.

## Rules that keep data safe

- Never delete or change the mode of placed files. A file can be a hardlink shared with other projects, and the next sync puts it back. `fetchloom exclude <path>` leaves a file out for good.
- Never delete `data.lock` to get past an error. Relocking pins newer data.
- After a git merge leaves `<<<<<<<` lines, run `fetchloom lock --json`. On `unconfirmed`, ask the user, then `fetchloom lock --ours <name>` or `--theirs <name>`.

## Python

```python
import fetchloom
path = fetchloom.path("iris")  # syncs iris alone if needed and returns its folder
iris = fetchloom.get("https://example.org/iris.csv", "iris.csv")  # one file, no project
```
