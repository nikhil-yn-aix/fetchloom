---
name: fetchloom
description: find, download and pin research datasets with the fetchloom CLI. Use when a task needs a dataset from Hugging Face, Kaggle, Zenodo, figshare, Dataverse, Dryad, Mendeley Data, OSF, ENA or SRA runs, GEO, DANDI, OpenNeuro, an Internet Archive item, arXiv papers, a GitHub or GitLab release, Google Drive, Dropbox, an S3, GCS or Azure Blob bucket, a DOI or a URL; when a project has data.toml or data.lock; or when code must find where a dataset lives on disk.
license: Apache-2.0
compatibility: needs fetchloom on PATH (`fetchloom --version`)
---

# fetchloom

fetchloom puts the exact files a project needs into `data/`. `data.toml` lists the datasets, `data.lock` pins every file by SHA-256 and size, and one cache folder keeps each file once for every project. commit `data.toml`, `data.lock` and `data.lock.d` when it exists; never commit `data/`.

pass `--json` to every command: stdout is then one JSON document, with no colors and no questions. write `fetchloom` in commands, scripts and docs, never `fl`, a short name some installs give a person, which elsewhere is missing or another program.

## the usual commands

| task | run | then read |
|---|---|---|
| a project needs a dataset | `fetchloom add <ref> --json` | `result.datasets` names it; its files are in `data/<name>` |
| a cloned project has data.toml but no data/ | `fetchloom sync --json` | `result.placement` counts what it placed; files a person edited stay, in `result.placement.kept` |
| one dataset alone | `fetchloom sync <name> --json` | the other datasets keep their pins and files |
| code needs a dataset's path | `fetchloom path <name>`, or `<name>/<file>` | stdout is the absolute path, `result.path` with `--json`. it syncs that dataset first when needed; `fetchloom path <name> --locked` never changes data.lock |
| check data/ against the lock | `fetchloom status --json` | each array in `result` lists one kind of difference. it exits 0 either way. `fetchloom status --verify --json` also hashes every placed file |
| fail unless the data is ready, before a script reads it | `fetchloom status --check --json`, or `fetchloom sync --strict --json` | exit 0, or 1 with `data.not_ready` and each file or dataset in the way, with what makes it ready, in `errors[0].details`. an edited file stays |
| check that every pinned file can still be downloaded, as a weekly CI job does | `fetchloom audit --check --json` | asks each source, then the mirrors, for each file's first byte, downloading none, and each source what it lists now. exit 0; 1 with `data.not_ready` for a file served nowhere, `changed`, `gone` or `imported`, in `result.datasets[].not_served`, or a dataset whose `unlisted.outcome` is `gone`; 1 with `source.changed` for a `newer` version or a `changed` title, license or access; else 40 or 20 for one not checked, `refused` or `unknown` |
| check data.lock against data.toml, as in CI | `fetchloom lock --check --json` | exit 0, or 1 with `lock.outdated` and what changed in `errors[0].details`; it changes nothing |
| words, not a reference | `fetchloom search <words> --json` | a `reference` from `result.candidates`; `--source` with `hf`, `kaggle`, `zenodo`, `ena`, `geo`, `dandi`, `openneuro`, `arxiv` or `s2`, and `--limit <n>`, narrow or widen it, and `ena`, `dandi`, `arxiv` and `s2` are searched only when named; without `--limit` it returns at most 12 |
| download once, without a project | `fetchloom get <ref> --dir <folder> --json`, `--select`, `--exclude`, `--no-extract`, `--decompress` and `--web-page` as with `add`; `fetchloom get -i links.txt --json` reads a list. `--dry-run` writes nothing | `result.folder` and `result.files`; for several links, `result.items`. a dry run gives `result.changes.download`, each size null when unknown, and `result.changes.unpack` |
| one file at a path the user chose | `fetchloom get <link> -o <file> --json` | `result.file`. a link to several files exits 2; `--sha256 <hex>` checks the file before it takes the name, as it downloaded, so still compressed with `--decompress`. a file already there stays: the same bytes exit 0, others exit 50 with `local.not_empty` |

`<ref>` is a link, a DOI or an id: `hf:datasets/org/name`, `kaggle:owner/name`, `kaggle:competitions/slug`, `zenodo:3608990`, `invenio:host/record-id` for another invenioRDM install, `figshare:34744689`, `dataverse:host/doi:10.7910/DVN/X`, `dryad:10.5061/dryad.j1fd7`, `mendeley:rscbjbr9sj@2`, `osf:3eunr`, `ena:SRR390728`, `geo:GSE1000`, `ia:iris_20240626` for an internet archive item, `dandi:000027@0.210831.2033`, `openneuro:ds000001@1.0.0`, `arxiv:1706.03762`, `arxiv:cs.LG/2401` for a category's month, `s2:DOI:10.1371/journal.pcbi.1003285` for a paper's open-access pdf, `s2:papers` for a semantic scholar dataset, whose files need `S2_API_KEY`, `github:owner/repo@tag`, `gitlab:group/project@tag`, `gitlab://host/group/project@tag` on another gitlab server, `s3://bucket/prefix/`, `s3:https://host:port/bucket/prefix/` for another S3 service, `gs://bucket/prefix/`, `azure:account/container/prefix/` or `doi:10.5281/zenodo.3608990`. a dataset's page link works too.

plain words given to `add` or `get` are a search. without a terminal fetchloom does not guess: it exits 10 with `reference.ambiguous` and lists `result.candidates`; run again with the chosen `reference`. a path such as `./x` or `~/x` is never searched or sent anywhere: `add` copies its files into the cache and pins them by their bytes, and `get` refuses it. a folder imported from inside the git repository stays there, so `git add .` would commit it: the `git.import_in_tree` warning's `help` says how to keep it out. a plain word naming a file or folder here exits 2; write it as `./name`. so does a word written as a path that names nothing here, such as `x/`, `a/b/c` or `visits.csv`, with the near name in `help`; only `fetchloom search` sends such words to a site. prefer the published link, DOI or id, since only that lets a teammate download the data.

project commands look for `data.toml` from the current folder up to the top of its git repository, never above it; `-C <folder>` names another project.

## reading the JSON

read all of stdout as one document: in a pipe it is one line, at a terminal it is indented over many. every document has `schema` (1), `command`, `status` (`ok` or `error`), `result`, `warnings`, `errors` and `work` (counters). a warning has `kind`, `message`, `details` and `help`; act on its `kind`, such as `git.lock_part_untracked` or `git.code_untracked` (run the `git add` its help names), `place.kept` (an edit stayed), `license.restricted` (tell the user before sharing) or `network.private_origin` (a later run needs `allowed_origins`, the user's call).

on failure, `errors[0]` has `kind`, `message`, `details`, `help` and `fix`: a runnable `fetchloom` command fetchloom wrote itself, never one a name in a project file or a server spells out, or null when the next step is the user's call. a `fix` never deletes, overwrites or repins data, runs a build, signs in or answers with `--yes`, and a `help` that offers a choice of ways with `or` has none; check that it fits what the user wants before running it.

never parse stderr. `-q`, `-v`, `--color` and `--progress` change only what a person reads there; `--progress` keeps plain progress lines beside the JSON. `fetchloom help --json` lists every command and option.

a `status` that finds differences and a `sync` that keeps edits both exit 0, so read the arrays and `result.placement.kept` first, or ask for `--check` and `--strict`. a successful `path` does not prove the bytes match the lock. `cache gc` and `cache verify` keep partial results in `result.not_removed` and `result.unreadable`.

## exit codes

| exit | kinds | what to do |
|---|---|---|
| 1 | `unconfirmed` | a question no one answered: a big download, too little disk, data to `push` that asked for an account or terms, the `remove` of an imported dataset, imported files `cache gc --now` would free, an `auth logout` that signs other tools out too, or a side to keep after a git merge. ask the user; then `--yes`, or `fetchloom lock --ours <name>` or `--theirs <name>` |
| 1 | `lock.outdated` | data.lock is missing or does not pin what data.toml asks. review the change with the user before `fetchloom lock`, which pins what the sources serve today. a clone with no data.lock should get it from the project's owner |
| 1 | `source.changed` | `audit --check` found a source that lists a `newer` version or a `changed` title, license or access. `fetchloom lock` keeps the pins: review the change with the user, then `fetchloom lock --upgrade <name>` |
| 1 | `data.not_ready` | tell the user each line of `errors[0].details`: replacing an edit with `fetchloom sync --force` is their call. `fix` is null, since a sync downloads; when a plain sync puts everything in place, `help` names `fetchloom sync` |
| 2 | `usage` | fix the command line as `help` says |
| 10 | `reference.*`, `source.invalid` | check the id or link, and ask the user about a name `help` guesses with "did you mean"; for `reference.ambiguous`, choose from `result.candidates`. a file data.lock pins whose link is gone: tell the user the folder mirror way on that `help` gives |
| 20 | `network.*`, `offline.missing` | retry later; offline, go online or name a folder mirror that holds the files. `network.refused` for a private address quotes the `allowed_origins` value that would let it through: ask the user whether they trust that server |
| 30 | `integrity.mismatch` | bytes differ from the pin, and `fix` is null. tell the user the two ways on: the pinned bytes from a folder mirror (`fetchloom push --to <folder>` where they are, then `fetchloom sync --mirror <folder>`), or `fetchloom lock --upgrade <name>` if the new bytes are intended. never upgrade on your own |
| 40 | `auth.required` | ask the user to sign in in their own terminal with the command in `help`, or to accept terms at the page it names |
| 50 | `local.*`, `project.*` | report the cause. `project.not_found`: no data.toml in the folder or above it; run from the project's folder or pass `-C <folder>`. `project.changed`: data.toml or data.lock changed during an add, which wrote neither; run it again. git's `<<<<<<<` lines in data.toml or data.lock: run `fetchloom lock --json`. a hand-edited or damaged data.lock: `fix` is null, and the user restores it from git |
| 130 | `interrupted` | running it again continues the downloads |

## offline and CI

- prepare online with `fetchloom sync --json`. then `fetchloom --offline sync --json`, or `FETCHLOOM_OFFLINE=1`, uses only the cache, the data folder and folder mirrors; a file none holds exits 20 with `offline.missing`. search needs the network, and so does a dataset data.lock does not pin yet, unless it is a link an earlier `get` or `add` on this machine downloaded.
- in CI, set `FETCHLOOM_CACHE` to a folder the CI cache keeps, keyed on a hash of `data.lock`, run `fetchloom sync --locked --yes --json`, then `fetchloom cache gc --now` before the cache is saved. `--locked` fails with `lock.outdated` rather than change data.lock; `fetchloom sync --locked --verify --yes --json` also hashes every placed file and each cached file it places.
- a job's keys come from the CI system's secrets, in the source's own variables such as `HF_TOKEN` or `KAGGLE_API_TOKEN`. never write a key into data.toml, code, a command or the repository.
- in a container or a hosted notebook, set `FETCHLOOM_CACHE` to a folder that lasts, since the default can be read-only or lost with the session.

## ask the user first

- `--yes` (`-y`): a download over 10 GiB, or `FETCHLOOM_ASK_ABOVE`, or one the cache's disk lacks room for, exits 1 with `unconfirmed`. ask before adding `--yes`, which never picks a dataset, and never raise `FETCHLOOM_ASK_ABOVE` to avoid asking.
- `--force`: on `sync` it replaces files a person edited, on `get -o` and `export -o` a file already at the path.
- `fetchloom lock --upgrade` pins what the sources serve now, and `fetchloom cache gc --now` frees files less than a day old.
- signing in: the user runs `fetchloom auth login <source>` in their own terminal, and for private buckets and containers the cloud's own sign-in, such as `aws sso login`, `gcloud auth application-default login` or `az login`. never ask for a key in chat, and never put a SAS, a signed link or a link holding a key, such as dataverse's `?key=`, in data.toml: `add` refuses one.
- trust settings are the user's. never set `allowed_origins`, `s3_buckets`, `gcs_buckets`, `azure_containers` or `drive_folders`, with `fetchloom settings set` or their `FETCHLOOM_` variables: they decide which private servers, buckets, containers and drive folders get the user's keys, and a drive token reads their whole drive. never turn off `mirrors_only`, and never pass `--no-config` or set `FETCHLOOM_NO_CONFIG` unless the user asks: it leaves their whole settings file unread.
- `push` puts data where everyone who can read the folder can copy it: never choose the folder yourself.

## rules that keep data safe

- preview with `--dry-run` (`-n`): `add`, `remove`, `exclude`, `sync`, `lock`, `push`, `cache gc` and `get` then change nothing and list the paths in `result.changes`.
- to free a dataset's space on this machine and keep it pinned, `fetchloom drop <name> --json`: it refuses, freeing nothing, while a mirror or the source lacks a file; `--dry-run` shows what it would free; `fetchloom sync <name>` brings it back.
- never delete or chmod placed files: they come back at the next sync, and one can be a hardlink shared with other projects. `fetchloom exclude <path>` leaves files out for good; `copy = true` on a dataset in data.toml, then `fetchloom sync --json`, gives writable copies.
- messages and `--json` show each query or fragment value of a link as `***` unless its name is known to be harmless, such as `dl` or `version`: take a link from the user or from data.toml, never from output.
- write results outside `data/`. sync keeps files written inside it, but `status` lists them as extra.
- `remove`, `exclude` and `sync` delete only unchanged files fetchloom placed, inside the data folder. a warning names each folder they leave holding other files; tell the user rather than delete them. an imported dataset (`ref = "local"`) has no source to give its files back, so its `remove` needs `--yes`: ask the user whether a copy is kept elsewhere first.
- to rename a dataset, rename its table in data.toml; the next `fetchloom lock --json` keeps its pin. `remove` then `add --as` resolves it again and may pin newer data.
- never delete data.lock to get past an error: relocking pins newer data.
- an archive fetchloom cannot unpack, such as a `.rar`, stays packed with a warning whose help unpacks it: show that command rather than run it. parts such as `scans.zip.001` to `.003` unpack only when one dataset lists every part. add webdataset `.tar` shards with `--no-extract`, since loaders read them packed.
- a failed add names recovery files under `.fetchloom/`: keep them, and never paste their contents, which may hold credentials. never delete cache change marks to get past a refusal; ask the user to repair the storage, then run `fetchloom cache verify`.

## other tasks

| task | run |
|---|---|
| several datasets at once | `fetchloom add <ref> <ref> --json`. any failure writes nothing. `--as`, `--select` and `--exclude` are for one dataset |
| the files a list names, as one dataset | `fetchloom add <link to a SHA256SUMS or MD5SUMS> --json`, `fetchloom add list:<link> --json` for a list of another name, or `fetchloom add -i links.txt --as <name> --json` for a list in the project, a file's link a line with an optional MD5 or SHA-256. data.toml names it `list:links.txt`, so commit the list |
| choose a dataset's files and name | `fetchloom add <ref> --as <name> --select "**/*.csv" --exclude "raw/**" --no-extract --dry-run --json`; `--dry-run` (`-n`) lists the changes in `result.changes`. `--decompress` places single `.gz`, `.bz2`, `.xz` and `.zst` files decompressed. a link that answers with a web page exits 10 unless the user wants the page itself, which `add <link> --web-page` pins. the same add again exits 0 and changes nothing; a name the project has for another link exits 2 |
| pin a dataset too big to download here | `fetchloom add <ref> --no-sync --json` writes data.toml and data.lock from the size and SHA-256 or MD5 its source states, downloading nothing; `fetchloom sync <name>` where the data can download completes the pin. a source that states neither for some file exits 2 |
| files only on this machine | `fetchloom add ./folder --json` pins them with `ref = "local"`. a clone whose cache lacks them exits 10 with `reference.unresolved`; ask the user where they are, then `fetchloom add <folder> --as <name> --json` checks them against data.lock |
| check a pipeline's output against its pin, as CI does after a rerun | `fetchloom status --verify --check --json` hashes every placed file and judges an output's whole folder: exit 0, or 1 with `data.not_ready` and, in `errors[0].details`, each output whose folder holds other files than it pins. `fetchloom add data/processed --as processed --dry-run --json` shows what pinning it again would change; pinning a rerun is the user's call: `--yes` repins it |
| scripts already read `data/train.csv` | set `path = "."` on the dataset in data.toml, then `fetchloom sync --json` |
| leave bad samples out for good | `fetchloom exclude <path>... --dry-run --json`, then without `--dry-run`: paths in data/, never patterns. `result.excluded` names each file and the pattern written to data.toml |
| stop using datasets | `fetchloom remove <name>... --dry-run --json`, then without `--dry-run` |
| newer versions | `fetchloom lock --upgrade <name> --dry-run --json` shows them; only the user decides to pin them |
| a git merge left `<<<<<<<` lines | `fetchloom lock --json` merges both sides. on `unconfirmed`, `result.merge.conflicts` names the datasets to choose for: ask the user, then `fetchloom lock --ours <name>` or `--theirs <name>`. in a rebase, ours is the branch rebased onto |
| what a commit or a branch changes in the pins | `fetchloom diff <from> <to> --json`, from HEAD and to the project folder as it is now when none are named: `result.datasets` names each dataset added, removed or changed, its `fields` (flags as booleans), `selection_changed` and each of its `files` with `before` and `after` |
| what the project uses | `fetchloom list --json`: each dataset's `ref`, `files`, `bytes`, `folder`, `placed`, `access` (`public`, `login`, `terms` or `unknown`) and `locked_files` |
| restore from a mirror | `fetchloom sync --locked --mirror <folder or url> --json`; files the mirror lacks come from their sources, and a folder mirror works offline |
| fill a folder mirror for others | `fetchloom push --to <folder> --dry-run --json`, then without `--dry-run`; `--verify` reads back the copies there and replaces damaged ones. data whose source wanted an account or terms, or did not say, exits 1 with `unconfirmed`, listed in `result.asks` |
| how much the cache takes | `fetchloom cache --json`: tell the user `result.freeable`, what `cache gc` frees now, not `result.bytes` |
| free cache space | `fetchloom cache gc --dry-run --json`, then `fetchloom cache gc --json`. `--now` also frees files less than a day old |
| check cached bytes | `fetchloom cache verify --json`: exit 30 with `result.changed` when bytes changed |
| checksums or links for another tool | `fetchloom export --json`: `result.placed` and `result.sources`. `fetchloom export -o data.sha256` writes `sha256sum -c` lines, `--format links` or `--format aria2` the links; `--force` replaces a file at the `-o` path |
| signed-in accounts | `fetchloom auth --json`, including where the AWS keys, google credentials and azure credentials buckets and containers use come from, in `kind` and `from`, without running anything. the user runs `fetchloom auth login <source>`, with `--with-token` to read a key from stdin; for any other website, `fetchloom auth login <host>` saves a username and password, `--token` a token sent as `Authorization: Bearer`, `--header <name>` a key the site reads from that header, as `--header x-dataverse-key` does for a dataverse installation, `--browser <name>` the cookies of a session the user signed in to in firefox, chrome, chromium, brave, edge, vivaldi or opera and `--cookies <file>` those of a cookies.txt file, for that host alone; `fetchloom auth logout <source>` signs out |
| why a run uses some cache, mirror or limit | `fetchloom settings --json`: each setting's `value` and `origins` |
| keep a setting for every run, when the user asks | `fetchloom settings set <key> <value>... --json` saves it in the settings file, a list's values replacing the whole list; `fetchloom settings unset <key> --json` takes it out. `result.overridden_by` names a variable that still wins where it is set |
| a slow run from far away, or a small machine | `FETCHLOOM_RESOURCES=max` or `lean` before the command; a setting the user set by name still wins |
| shell completion | `fetchloom completions <shell>` for bash, zsh, fish, powershell or elvish; where the script goes is the user's choice |

## python

```python
import fetchloom
path = fetchloom.path("iris")  # syncs iris alone if needed and returns its folder
fetchloom.sync(names=["iris"])  # syncs iris alone and returns the project folder
iris = fetchloom.get("https://example.org/iris.csv", "iris.csv")  # one file, no project
```
