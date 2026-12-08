# JSON output

This page lists what `--json` prints: the envelope, each command's result fields, the warning kinds and the work counters.

`--json` prints one document on stdout and nothing else, in ASCII: other characters become `\u` escapes. stderr stays empty, or holds plain progress lines with `--progress`, or log lines with `-vv` or `FETCHLOOM_LOG`. Parse stdout alone. Every command takes it except `completions`. `fetchloom help agents` is a short version of this page.

```json
{"schema":1,"command":"path","status":"ok","result":{"path":"/home/you/iris-study/data/iris"},"warnings":[],"errors":[],"work":{"requests":0,"bytes_down":0,"retries":0,"resumes":0,"objects_written":0,"downloads_skipped":0,"reflinks":0,"hardlinks":0,"copies":0,"placed_from_cache":0,"mirror_objects":0,"mirror_bytes":0,"data_folder_objects":0,"data_folder_bytes":0,"reused_objects":0,"reused_bytes":0,"elapsed_ms":2}}
```

## Envelope

- `schema`: the integer `1`. [Stability](../stability.md) says when it changes
- `command`: the command that ran, such as `sync` or `cache gc`; `null` when none ran, as for `--version`
- `status`: `ok` or `error`
- `result`: the command's fields, listed below; `null` for most failures. When words match several datasets (`reference.ambiguous`), it holds `candidates`, as `search` lists them. A failure that comes after the work keeps the result: a failed `status --check`, `audit --check` or `--strict` run (`data.not_ready`), and a partly done `drop`, `cache gc`, `cache verify`, `push`, `export` or `get`
- `warnings`: objects with `kind`, `message`, `details` and `help`, present even with `-q`
- `errors`: empty on success, else one object
- `work`: counters of what the run did, on success and failure

An error object has `kind`, `message`, `details` (an array of lines), `help` (advice for a person, or `null`) and `fix`. A batch of failed downloads, or a `get` of several links, adds `failures`: every failed file or link, in order, each with `file`, `kind`, `message`, `details` and `help`. The first gives the overall kind and exit code, which [exit codes](exit-codes.md) lists.

`fix` is the first `fetchloom` command named in `help` that a script may run unasked, or `null`. A command that downloads, writes outside the project, deletes, overwrites, repins, signs in or answers a question for you is never a fix. Its `--dry-run` form can be, and so can `lock --check`, which only compares. Under `--locked`, nothing that may write `data.lock` is. An example, a guess, a choice among several, the failed command, or anything with a secret gives `null`. Parse `kind` and the fields, never the message.

A stop is an error too. Ctrl-C, SIGTERM, and on Windows Ctrl-Break or closing the console window each give `status` `error`, kind `interrupted` and exit 130.

## Command results

`project` is the project's absolute path. The table names each command's fields; the sections below it say what the longer ones hold.

| Command | `result` fields |
|---|---|
| `add`, `remove`, `sync`, `lock` | `project`, `datasets`, `lock_changed`, `placement`; [more](#add-remove-sync-and-lock) |
| `exclude` | `project`, `excluded`, `copied`, `lock_changed`, `placement`; [more](#exclude) |
| `drop` | `project`, `dropped`, `already`, `absent`, `files`, `objects`, `bytes`, `placement`, `not_removed`; [more](#drop) |
| `status` | `project`, the [status arrays](#status-arrays), `to_download` (`files`, `bytes`, `sizes_unknown`, `time` of what a sync would fetch) |
| `list` | `datasets`, one record per dataset; [more](#list) |
| `audit` | `project`, `files`, `served`, `unchecked`, `datasets`; [more](#audit) |
| `diff` | `project`, `from`, `to`, `datasets`; [more](#diff) |
| `export` | `file`, `placed`, `sources`, `unlocked`, `not_unpacked`, `no_link`, `left_out`, `citations` |
| `push` | `target`, `started`, `selected`, `datasets`, `objects`, `bytes`; [more](#push) |
| `search` | `candidates`: `reference`, `title`, `source`, `size`, `downloads`, `note`, `time` |
| `path` | `path` |
| `get` | `file`, `folder`, `files`, `items`; [more](#get) |
| `cache` | `path`, `objects`, `bytes`, `on_disk`, `projects`; [all fields](#cache) |
| `cache gc` | `removed_objects`, `removed_bytes`, `not_removed`, `kept_objects`; [all fields](#cache-gc) |
| `cache verify` | `objects`, `bytes`, `changed`, `stuck`, `unreadable`. Kept on an `integrity.mismatch` or `local.io` error |
| `settings` | `settings`, `machine`, `file`; [more](#settings) |
| `settings set`, `settings unset` | `key`, `file`, `before`, `after`, `changed`, `created`, `overridden_by` |
| `auth` | `accounts`: `account`, `signed_in`, `from`, `user`, `valid`, `kind` |
| `auth login`, `auth logout` | `account`, with `user` and `saved_to`, or `removed_from` |
| `help` | `options` and `commands`; [more](#help). A text topic gives `topic` and `text` |

With no command, `--version` returns `version` and `commit` (40 hex digits, or `null`).

### add, remove, sync and lock

- `datasets`: the names whose pins changed.
- `placement`: what the run did to the project's files, [below](#placement). `null` for `lock`.
- `sync` adds `selected`, the names given or `null`.
- A `lock` that merged a git merge adds `merge`.
- With `--dry-run`, `dry_run` and `changes` as [described below](#dry-runs).

### Dry runs

With `--dry-run`, a result has `dry_run: true` and, for most commands, a `changes` object. `place`, `replace`, `remove`, `download` and `unpack` are lists of what the run would do.

- `to_download` is there only when the preview works out a download: `files`, `bytes`, `sizes_unknown` and `time`. `add`, `lock` and `get` have it, and `sync` has it when there is something to fetch. `remove` and `exclude` don't.
- `cache gc` has `changes.remove`, and nothing else.
- `push` has its own plan: `changes` holds `copy`, `trees`, `download` and `unpack`.
- `drop` has `dry_run` and its usual fields, and no `changes`.

### exclude

`excluded` has a `{path, dataset, archive, pattern}` record per file.

### drop

- `dropped`, `already`, and `absent` when a name has nothing here.
- `files`, `objects` and `bytes` freed.
- `not_removed`: cache files that couldn't be removed.
- A run where some datasets were refused still frees the rest and keeps this result on the error.

### list

Each dataset has `name`, `ref`, `resolved`, `files`, `bytes`, `folder`, `title`, `license`, `doi`, `access` (`public`, `login`, `terms` or `unknown`), `locked_files` (`path`, `size`, `sha256`, `url`) and `downloaded`. A dropped dataset has `dropped`, and one waiting for its list has `waiting`.

### audit

- Per dataset: `name`, `files`, `served`, `on_mirrors`, `no_size`, `not_served`, `unchecked`, `lost_at_source`, `newer`, `changed`, `unlisted` and `latest`.

### diff

- `from` and `to` each have `revision`, `commit` and `has_lock`.
- Each of `datasets` has `name`, `change` (`added`, `removed` or `changed`), `fields`, `selection_changed`, the counts `added`, `removed`, `changed` and `relinked`, and `files`.
- `renamed_from` is there when only the name changed.
- `unlisted` names the sides, `from` or `to`, whose commit lacks the file list, so their files weren't compared.

### push

- `planned`, `copied`, `present`, each with a `_bytes` twin. With `--dry-run`, `copied` and `copied_bytes` count what would be copied, since nothing is written.
- `replaced`, `trees` and `asks`: the datasets that need a decision before they are copied.

### get

- `files` records `path`, `size`, `sha256`, `url`, `origin`, `method` and `unpacked_from`.
- `items` has one entry per link, with `reference`, `status`, `folder`, `files` and `error`.

### cache

`path`, `objects`, `bytes`, `on_disk`, `needed`, `linked`, `unneeded`, `freeable`, `copies`, `unlinked_copies`, `cloned`, `budget`, `projects`, `waiting`, `unfinished_downloads` and `unfinished_bytes`.

### cache gc

- `removed_objects` and `removed_bytes`, `removed_leftovers` and `removed_leftover_bytes`, `not_removed`.
- `kept_objects` and `kept_bytes`, `forgotten`, `imported_objects` and `imported_bytes`.
- With `--dry-run`, `dry_run` and `changes`, [as above](#dry-runs).

### settings

- `settings`: `name`, `value`, `origins`, `variable`.
- `machine`: `processors`, `memory`, `open_files`.
- `file`: `path`, `found`, `bypassed`, `passed_over`.

### help

- Each of `options` has `name`, `short`, `value`, `required`, `repeats` and `help`.
- Each of `commands` has `name`, `about`, `usage`, `arguments` and `examples`.

### Placement

`placement` counts `placed`, `replaced`, `removed` and `unchanged`, and lists `kept` and `overwritten` (each `{path, reason}`), `restored`, `changed_copies` and `put_back`, with project-relative paths. `changed_copies` holds each restored file whose edited copy was kept aside, as `{path, kept_as}`, with `kept_as` naming that copy. `put_back` holds the files fetchloom had placed that someone deleted or moved, placed again; `placed` counts them too. A `kept` reason is `changed`, `shared`, `foreign`, `unneeded`, `blocked` or `tracked` (git tracks it, in an output's folder).

### Status arrays

Each is a list of paths or dataset names. No differences means every array is empty, except perhaps `adoptable` and `dropped`, which aren't differences.

- `unlocked`: datasets `data.lock` doesn't pin as `data.toml` asks, or that wait for their list
- `removed`: in `data.lock`, gone from `data.toml`
- `not_downloaded`: pinned by a site's stated checksums, as `add --no-sync` leaves them
- `missing`: pinned files that are absent
- `edited`: placed files whose bytes changed
- `untracked`: files fetchloom didn't place, at pinned paths, with other bytes
- `adoptable`: the same, holding the pinned bytes. No difference
- `unreadable`: files at pinned paths this account can't read
- `outdated`: unchanged files that a sync replaces
- `extra`: files no dataset places, which sync keeps
- `unneeded`: placed files no dataset needs, which the next sync removes
- `not_unpacked`: archives whose files this machine doesn't know
- `dropped`: datasets `drop` freed here. No difference
- `blocked`: entries in a pinned file's way
- `damaged`: linked files whose cache copy changed

## Warning kinds

A warning's `kind` is stable; its words may change.

- `archive.packed`: an archive stays packed
- `archive.unproven`: files sit where an archive's files go but don't match the list `data.lock` pins, so the archive downloads
- `archive.unreadable`: a file named as an archive isn't one fetchloom reads
- `auth.key_remains`: after sign-out, another place still holds a key
- `auth.key_unsendable`: a key holds a character no header can carry, so it isn't sent
- `auth.no_keyring`: a key went in fetchloom's own file, as no credential store exists
- `auth.overridden`: a variable or file still gives the account a key that wins
- `auth.readable`: other users may read a file that holds keys
- `auth.unusable`: keys are set up in a way fetchloom can't use
- `cache.changed`: a cached file changed; it downloads again when needed
- `cache.foreign`: the cache belongs to another user, or everyone may write to it; on Windows, a cache outside your profile whose permissions let others write, or can't be read
- `cache.over_budget`: a run with `--yes` passes `cache_budget`
- `cache.unreadable`: a cache path or a project's `data.lock` couldn't be read or removed
- `cache.unregistered`: the project couldn't join the cache's list, so `gc` may delete what it needs
- `cache.unshared`: in a group-shared cache, other members can no longer add files
- `cache.untagged`: the cache lost its `CACHEDIR.TAG` file
- `download.encoded`: a server sent a file compressed, kept as it came
- `download.open_files`: the open-file limit allows fewer downloads than `jobs`
- `download.unnamed`: a server gave a file no name
- `download.web_page`: a link meant for a file answered with a web page
- `export.incomplete`: a citation is built from `data.lock` alone
- `export.left_out`: a list leaves out files no link holds
- `git.data_folder_ignored`: a `.gitignore` line hides the whole data folder
- `git.data_link_unignored`: git sees a data folder link nothing hides
- `git.dataset_unignored`: a dataset's `.gitignore` isn't hidden by the project's
- `git.folder_in_tree`: a folder fetchloom writes in sits unignored in a work tree
- `git.import_in_tree`: imported files are in the work tree
- `git.lock_part_untracked`: git lacks lists in `data.lock.d` that `data.lock` names
- `import.skipped`: an import left out links or special files
- `license.restricted`: a license doesn't allow some use
- `lock.list_missing`: a dataset waits for a list `data.lock.d` lacks
- `lock.repinned`: `data.lock` was missing, and a dataset now pins other bytes than the files placed before
- `lock.stale_part`: `data.lock.d` holds lists `data.lock` no longer names
- `merge.formatting`: a merge kept an entry differing only in comments or spacing
- `merge.left_out`: a chosen side left out the other's change
- `merge.unpinned`: after a merge, neither lock pins datasets as `data.toml` asks
- `mirror.damaged`: a mirror holds a damaged copy, so it wasn't used
- `mirror.skipped`: a mirror is missing or unreachable, so the run skips it
- `name.taken`: the name was taken, so the dataset got a number
- `network.private_origin`: a private address works once `allowed_origins` lists it
- `network.retry`: a request failed and is tried again
- `output.changed`: an output's folder changed since it was pinned
- `output.elsewhere`: an output's files are in no cache or mirror this machine reaches
- `path.tilde`: a path starts with a folder named `~`
- `place.adopted_removed`: a removal deletes files that were there before fetchloom adopted them
- `place.blocked`: something in the way keeps files out
- `place.copied`: files were copied, not linked
- `place.exclude_unreached`: an `exclude` names files inside an archive; only `members` reaches them
- `place.kept`: a file differs from `data.lock` and stays
- `place.left_behind`: files stay in a folder no dataset uses
- `place.overwritten`: a dry run of `sync --force` would replace a kept file
- `place.path_folder`: `path` makes a folder named like the one file it holds
- `place.restored`: a changed file was put back as pinned
- `place.set_aside`: `sync --force` moved a file aside under a hidden name
- `place.unportable`: names Windows and FAT disks can't store
- `project.not_restored`: a stopped `add` couldn't put the project files back
- `project.owner_removed`: `.fetchloom/owner` held no record fetchloom writes
- `project.r_package`: the project starts in an R package, whose `data/` R keeps
- `push.left_out`: a push leaves out a dataset pinned only by its site's checksums, until a sync downloads it
- `search.partial`: a site didn't answer a search
- `settings.broken`: the settings file holds a problem every run stops at
- `settings.colors_unread`: `FETCHLOOM_COLORS` holds entries fetchloom can't read
- `settings.missing_folder`: `settings set` saved a folder that doesn't exist
- `settings.overridden`: a variable keeps its value over the file's
- `settings.switch_unread`: a display variable is neither true nor false
- `settings.unknown_variable`: a variable's name is one typo away from one fetchloom reads
- `source.archived`: a file gone from its link came from a web archive
- `source.exclude_unmatched`: an `exclude` pattern matches no listed file
- `source.modified`: a server says a pinned file changed at the same size
- `source.moved`: a file gone from its pinned link came from where its site lists it now
- `source.partial`: a listing may not hold all of the dataset
- `space.short`: a run with `--yes` goes on though a disk may lack room
- `trace.unwritable`: `FETCHLOOM_TRACE` names a file fetchloom can't write

## Work counters

`work` holds the integer counters in the example above: `reflinks`, `hardlinks` and `copies` count how files were placed, and `elapsed_ms` is the run's time.

## Where next

[Scripts and CI](../guides/scripts-and-ci.md) uses `--json` and exit codes in pipelines. [Exit codes](exit-codes.md) lists every error kind. [Python and R](python-and-r.md) wraps this envelope for notebooks.
