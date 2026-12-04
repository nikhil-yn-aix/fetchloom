# JSON output

This page lists what `--json` prints: the envelope every command shares, the fields of each command's result, the error and warning kinds, and the work counters.

`--json` prints one document on stdout and nothing else, so a script gets one parseable line. stderr stays empty; add `--progress` to keep plain progress lines there for a person watching a long download. JSON mode never asks a question, so use `--yes` where approval is needed. At a terminal the document is indented. Either way it is ASCII: other characters are written as `\u` escapes. Every command takes `--json` except `completions`, whose script isn't JSON. `fetchloom help agents` is a short version of this page.

```json
{"schema":1,"command":"path","status":"ok","result":{"path":"/home/you/iris-study/data/iris"},"warnings":[],"errors":[],"work":{"requests":0,"bytes_down":0,"retries":0,"resumes":0,"objects_written":0,"downloads_skipped":0,"reflinks":0,"hardlinks":0,"copies":0,"placed_from_cache":0,"mirror_objects":0,"mirror_bytes":0,"data_folder_objects":0,"data_folder_bytes":0,"reused_objects":0,"reused_bytes":0,"elapsed_ms":2}}
```

## Envelope

| Field | Value |
|---|---|
| `schema` | The integer `1`. A change to a field's meaning or type, or its removal, needs a higher schema number |
| `command` | The command that ran, such as `sync` or `cache gc`. `null` when none ran, as for `--version` |
| `status` | `ok` or `error` |
| `result` | The command's fields, listed below. On some failures it keeps the partial result; otherwise `null` |
| `warnings` | Objects with `kind`, `message`, `details` and `help`. Present even with `-q` |
| `errors` | Empty on success, else one object |
| `work` | Counters of what the run did, present on success and failure |

An error object has `kind`, `message`, `details` (an array of lines), `help` (advice for a person, or `null`) and `fix`. A batch of failed downloads, or a `get` of several links, adds `failures`: every failed file or link, in order, each with `file`, `kind`, `message`, `details` and `help`. The first one gives the overall kind and exit code. [Exit codes](exit-codes.md) lists the kinds.

`fix` is the first `fetchloom` command named in `help` that a script may run without asking, or `null`. A command that downloads, writes outside the project, deletes, overwrites, repins, signs in or answers a question for you is never a fix, except in its `--dry-run` form, and `lock --check` is. Under `--locked`, a command that may write `data.lock` is none either. An example, a guess, one of several choices, the command that failed, or one with a secret in it gives `null` too. Parse `kind` and the fields, not the message words.

## Command results

`project` is the project's absolute path. `placement` is described below.

| Command | `result` fields |
|---|---|
| `add`, `remove`, `sync`, `lock` | `project`; `datasets`, the names whose pins changed; `lock_changed`; `placement`, or `null` for `lock`. `sync` adds `selected`, the names given or `null`. With `--dry-run`, also `dry_run` and `changes` (`place`, `replace`, `remove`, `download`, `unpack`, `to_download`). A `lock` that merged a git merge adds `merge` |
| `exclude` | `project`; `excluded`, a `{path, dataset, archive, pattern}` record per file; `copied`; `lock_changed`; `placement` |
| `drop` | `project`; `dropped`, `already`; `files`, `objects` and `bytes` freed; `placement`. With `--dry-run`, `dry_run` |
| `status` | `project`, the arrays [below](#status-arrays), and `to_download`: `files`, `bytes`, `sizes_unknown` and `time` of what a sync would fetch |
| `list` | `datasets`: `name`, `ref`, `resolved`, `files`, `bytes`, `folder`, `title`, `license`, `doi`, `access` (`public`, `login`, `terms` or `unknown`), `locked_files` (`path`, `size`, `sha256`, `url`) and `downloaded`. A dropped dataset has `dropped`, and one waiting for its list has `waiting` |
| `audit` | `project`, `files`, `served`, `unchecked`, and per dataset `name`, `files`, `served`, `on_mirrors`, `no_size`, `not_served`, `unchecked`, `lost_at_source`, `newer`, `changed`, `unlisted`, `latest` |
| `diff` | `project`; `from` and `to`, each with `revision`, `commit` and `has_lock`; `datasets`: `name`, `change` (`added`, `removed` or `changed`), `fields`, `selection_changed`, the counts `added`, `removed`, `changed` and `relinked`, and `files` |
| `export` | `file`; `placed` and `sources`, a record per file; `unlocked`, `not_unpacked`, `no_link`, `left_out`; `citations`, for `bibtex`, `csl` and `ris` |
| `push` | `target`, `started`, `selected`, `datasets`; `objects`, `bytes`; `planned`, `copied`, `present` and their `_bytes`; `replaced`, `trees`, `asks` |
| `search` | `candidates`: `reference`, `title`, `source`, `size`, `downloads`, `note`, `time` |
| `path` | `path` |
| `get` | `file`, `folder`, `files` (`path`, `size`, `sha256`, `url`, `origin`, `method`, `unpacked_from`) and `items`, one per link with `reference`, `status`, `folder`, `files` and `error` |
| `cache` | `path`, `objects`, `bytes`, `on_disk`, `needed`, `linked`, `unneeded`, `freeable`, `copies`, `unlinked_copies`, `cloned`, `budget`, `projects`, `waiting`, `unfinished_downloads`, `unfinished_bytes` |
| `cache gc` | `removed_objects`, `removed_bytes`, `removed_leftovers`, `removed_leftover_bytes`, `not_removed`, `kept_objects`, `kept_bytes`, `forgotten`, `imported_objects`, `imported_bytes`; with `--dry-run`, `dry_run` and `changes` |
| `cache verify` | `objects`, `bytes`, `changed`, `stuck`, `unreadable`. Kept on an `integrity.mismatch` or `local.io` error |
| `settings` | `settings`: `name`, `value`, `origins`, `variable`; `machine`: `processors`, `memory`, `open_files`; `file`: `path`, `found`, `bypassed`, `passed_over` |
| `settings set`, `settings unset` | `key`, `file`, `before`, `after`, `changed`, `created`, `overridden_by` |
| `auth` | `accounts`: `account`, `signed_in`, `from`, `user`, `valid`, `kind` |
| `auth login`, `auth logout` | `account`, with `user` and `saved_to`, or `removed_from` |
| `help` | `options` and `commands`, each with `name`, `about`, `usage`, `arguments` and `examples`. A text topic gives `topic` and `text` |

With no command, `--version` returns `version` and `commit` (40 hex digits, or `null`).

### Placement

`placement` counts `placed`, `replaced`, `removed` and `unchanged`, and lists `kept` and `overwritten` (each `{path, reason}`), `restored`, `changed_copies` and `put_back`. Paths are project-relative. A `kept` reason is `changed`, `shared`, `foreign`, `unneeded` or `blocked`.

### Status arrays

Each is a list of paths or dataset names. All empty means no differences, apart from `adoptable` and `dropped`.

| Array | Entries |
|---|---|
| `unlocked` | Datasets `data.lock` doesn't pin as `data.toml` asks, or that wait for their list |
| `removed` | In `data.lock`, gone from `data.toml` |
| `not_downloaded` | Pinned by a site's stated checksums, as `add --no-sync` leaves them |
| `missing` | Pinned files that are absent |
| `edited` | Placed files whose bytes changed |
| `untracked` | Files fetchloom didn't place, at pinned paths, with other bytes |
| `adoptable` | The same, holding the pinned bytes. No difference |
| `unreadable` | Files at pinned paths this account can't read |
| `outdated` | Unchanged files that a sync replaces |
| `extra` | Files no dataset places, which sync keeps |
| `unneeded` | Placed files no dataset needs, which the next sync removes |
| `not_unpacked` | Archives whose files this machine doesn't know |
| `dropped` | Datasets `drop` freed here. No difference |
| `blocked` | Entries in a pinned file's way |
| `damaged` | Linked files whose cache copy changed |

## Warning kinds

A warning's `kind` is stable; its words may change. `details` lists the paths or names it is about, and `help` says what to do.

| Kind | Says |
|---|---|
| `archive.packed` | An archive stays packed |
| `archive.unproven` | Files sit where an archive's would, but don't prove its list, so it is downloaded anyway |
| `archive.unreadable` | A file named as an archive isn't one fetchloom reads |
| `auth.key_remains` | After sign-out, another place still holds a key |
| `auth.key_unsendable` | A key holds a character no header can carry, so it is never sent |
| `auth.no_keyring` | A key went in fetchloom's own file, as there is no credential store |
| `auth.overridden` | A variable or another file still gives the account a key that runs use first |
| `auth.readable` | Other users may read a file that holds logins or keys |
| `auth.unusable` | Keys or credentials are set up in a way fetchloom can't use |
| `cache.changed` | A cached file changed; it is downloaded again when needed |
| `cache.foreign` | The cache folder belongs to another user, or everyone may write to it |
| `cache.over_budget` | A run with `--yes` goes past `cache_budget` |
| `cache.unreadable` | A cache path, or a project's `data.lock`, couldn't be read or removed |
| `cache.unregistered` | The project couldn't join the cache's list, so `gc` may delete what it needs |
| `cache.unshared` | In a group-shared cache, other members can't add to it |
| `cache.untagged` | The cache had lost its tag |
| `download.encoded` | A server sent a file compressed, kept as it came |
| `download.open_files` | The open-file limit allows fewer downloads than `jobs` |
| `download.unnamed` | A server gave a file no name |
| `download.web_page` | A link meant for a file answered with a web page |
| `export.incomplete` | A citation is built from `data.lock` alone |
| `export.left_out` | A list leaves out files no link holds |
| `git.data_folder_ignored` | A line of `.gitignore` hides the whole data folder |
| `git.data_link_unignored` | Git sees a data folder link that nothing hides |
| `git.dataset_unignored` | A dataset's own `.gitignore` isn't hidden by the project's |
| `git.folder_in_tree` | A folder fetchloom writes in sits in a work tree, unignored |
| `git.import_in_tree` | Imported files are in the work tree |
| `git.lock_part_untracked` | Git doesn't have lists in `data.lock.d` that `data.lock` names |
| `import.skipped` | An import left out links or special files |
| `license.restricted` | A license doesn't allow some use |
| `lock.list_missing` | A dataset waits for a list `data.lock.d` lacks |
| `lock.stale_part` | `data.lock.d` holds lists `data.lock` no longer names |
| `merge.formatting` | A merge kept one side's entry that differs only in comments or spacing |
| `merge.left_out` | A chosen side left out the other's change |
| `merge.unpinned` | After a merge, neither lock pins datasets as `data.toml` asks |
| `mirror.damaged` | A mirror holds a damaged copy, so it wasn't used |
| `mirror.skipped` | A mirror is missing or unreachable, so the run skips it |
| `name.taken` | The chosen name was taken, so the dataset got a number |
| `network.private_origin` | A later run reaches a private address only once `allowed_origins` lists it |
| `network.retry` | A request failed and is tried again |
| `output.changed` | An output's folder changed since it was pinned |
| `output.elsewhere` | An output's files are in no cache or mirror this machine reaches |
| `path.tilde` | A path starts with a folder named `~` |
| `place.adopted_removed` | A removal deletes files that were there before fetchloom adopted them |
| `place.blocked` | Something in the way keeps files out |
| `place.copied` | Files were copied, not linked |
| `place.exclude_unreached` | An `exclude` names files inside an archive, which only `members` reaches |
| `place.kept` | A file differs from `data.lock` and stays |
| `place.left_behind` | Files stay in a folder no dataset uses |
| `place.overwritten` | A dry run of `sync --force` would replace a kept file |
| `place.path_folder` | `path` makes a folder named like the one file it holds |
| `place.restored` | A changed file was put back as pinned |
| `place.set_aside` | A file moved aside by `sync --force` is kept under a hidden name |
| `place.unportable` | Names Windows and FAT disks can't store |
| `project.not_restored` | A stopped `add` couldn't put the project files back |
| `project.owner_removed` | `.fetchloom/owner` held no record fetchloom writes |
| `project.r_package` | The project starts in an R package, whose `data/` R keeps |
| `push.left_out` | A push leaves out a dataset only its site's digests pin |
| `search.partial` | A site didn't answer a search |
| `settings.broken` | The settings file holds a problem every run stops at |
| `settings.colors_unread` | `FETCHLOOM_COLORS` holds entries fetchloom can't read |
| `settings.missing_folder` | `settings set` saved a folder that doesn't exist |
| `settings.overridden` | A variable keeps its value over the file's |
| `settings.switch_unread` | A display variable is neither true nor false |
| `settings.unknown_variable` | A variable set is one typo from one fetchloom reads |
| `source.archived` | A file is gone from its link and came from a web archive |
| `source.exclude_unmatched` | An `exclude` pattern matches no listed file |
| `source.modified` | A server says a pinned file changed at the same size |
| `source.moved` | A file came from the place its site lists for it |
| `source.partial` | A listing may not hold all of the dataset |
| `space.short` | A run with `--yes` goes on though a disk may lack room |
| `trace.unwritable` | `FETCHLOOM_TRACE` names a file fetchloom can't write |

## Work counters

`work` holds the integer counters in the example above. `reflinks`, `hardlinks` and `copies` count how files were placed, and `elapsed_ms` is the run's time.

## Where next

[Scripts and CI](../guides/scripts-and-ci.md) uses `--json` and exit codes in pipelines. [Exit codes](exit-codes.md) lists every error kind. [Python and R](python-and-r.md) wraps this envelope for notebooks.
