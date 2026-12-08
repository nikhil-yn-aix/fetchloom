# Files

This page lists every key in `data.toml`, the format of `data.lock`, and what fetchloom promises about both.

You write `data.toml`, or `add` does. fetchloom writes `data.lock`, in one fixed shape, so the same inputs give the same bytes. Commit both. [How it works](../concepts/how-it-works.md) says why there are two. `.fetchloom/` holds this machine's own state and is never committed.

## data.toml

```toml
required_version = ">=0.1.0"

[project]
data_dir = "data"

[datasets.iris]
ref = "hf:datasets/scikit-learn/iris"
select = ["*.csv"]
copy = true
```

`required_version` and `[project]` are optional. A key fetchloom doesn't know is an error that lists the keys it does. The file must be UTF-8 text; [platforms](../guides/platforms.md#powershell) shows how to write it in Windows PowerShell.

| Key | Meaning | Default |
|---|---|---|
| `required_version` | The fetchloom versions the project works with, as `">=0.1.0"`. Read before every other key | Any |
| `project.data_dir` | The data folder, inside the project, with `/` between folders | `"data"` |
| `ref` | The reference: a link, a DOI, an id, `list:` and a list, or `"local"`. See [sources](sources.md) | Required |
| `select` | A pattern, or an array of them. Keep only files that match | All files |
| `exclude` | A pattern, or an array of them. Leave out files that match | None |
| `extract` | Unpack archives: zip, tar and 7z. A rar stays packed | `true` |
| `decompress` | Place a single `.gz`, `.bz2`, `.xz` or `.zst` file decompressed | `false` |
| `members` | Tables that keep or leave out files inside one archive | None |
| `web_page` | Keep the web page a link answers with as the data. Otherwise a page where a file was expected is refused | `false` |
| `copy` | Place writable copies, not read-only links. Turning it off makes unchanged copies read-only links again; files you edited stay | `false` |
| `path` | The dataset's folder inside the data folder. `"."` is the data folder itself | The dataset's name |
| `at` | For an output, the folder of your own files, from the project's top. Only with `ref = "local"` | None |

**`required_version`.** A fetchloom outside the range stops with `project.invalid` and says how to update. A range can have two ends, as `">=0.2, <0.4"`.

**`members`.** A table such as `[datasets.pets.members."pets.zip"]` takes `select` and `exclude` for the files inside that archive. A key with `*`, `?` or `[` covers every archive it matches.

`ref = "local"` marks files imported from your machine, or an output. An import's entry never says where the files were, since that path means nothing on a teammate's machine. An output records its folder as `at`. An output takes no `path`, `extract`, `decompress`, `copy`, `web_page` or `members`.

**Names.** A dataset's name is 1 to 64 characters: `a-z`, `0-9`, `-` and `_`, starting with a letter or digit. Names Windows keeps for devices, such as `con` or `nul`, are refused, since the name is a folder on every machine.

**Folders.** `data_dir` and `path` can't be absolute, hold `..`, start with `~` or `$`, or name `.git` or `.fetchloom`. `data_dir = "."` is refused. Two datasets may share a folder if no two files land on one path. Names are compared ignoring letter case, as some disks do, so `Data` and `data` count as the same name.

**Patterns.** Matching is case-sensitive, against the whole path inside the dataset. `*` and `?` stay in one folder, `**` spans folders, and `[ab]` or `[!0-9]` matches one character. `*.csv` is the top-level CSVs; `**/*.csv` is all of them. Each `select` pattern must match something, and braces mean nothing special. Patterns don't reach inside an archive; `members` does.

## data.lock

```toml
version = 1

[[dataset]]
name = "iris"
ref = "hf:datasets/scikit-learn/iris"
spec = "sha256:7b8f44bcd53566e24cae7ede363a6698e4370a908c8553d00e0467db7fdbbb4a"
resolved = "hf:datasets/scikit-learn/iris@0bda0ce801be0fa2f464ff845a9d5ceae99aad7d"
license = "cc0-1.0"
access = "public"
locked = "2026-12-04T06:15:15Z"
files = [
  { path = "Iris.csv", size = 5107, sha256 = "600ac44f23c2e6e0ae37daac8ceb2baba4df963efa580eb31b3b576b28e34c55", url = "https://huggingface.co/datasets/scikit-learn/iris/resolve/0bda0ce801be0fa2f464ff845a9d5ceae99aad7d/Iris.csv" },
  …
]
```

Datasets are sorted by name and files by path. Hashes are lowercase hex. You shouldn't edit the file: the next write puts it back in this shape.

| Key | Meaning |
|---|---|
| `version` | The format: the integer `1` |
| `name`, `ref` | The entry in `data.toml` |
| `spec` | A hash of what decides the download, below |
| `at` | An output's folder |
| `extract`, `decompress`, `web_page` | Written only when they differ from the default: `extract = false`, `decompress = true`, `web_page = true` |
| `resolved` | What the reference named when it was pinned, with the exact version where the site has one |
| `title`, `license`, `doi` | What the site said, when it said |
| `access` | `public`, `login` or `terms`, as the site said. Omitted when unknown |
| `locked` | When the pinned data last changed, in UTC. It stays put when `resolved` and the files do |
| `downloaded` | `false` for a dataset `add --no-sync` pinned by what its site states, before any download |
| `files` | The pinned files |

**`spec`.** `sha256:` plus a hash of `ref`, `select`, `exclude` and `web_page`. While it matches, the entry is kept without asking a data site. `copy`, `path`, `extract` and `decompress` don't change what is downloaded, so they're left out.

A file is `{ path, size, sha256, md5, url, unpacks_to }`. `path` is inside the dataset. `sha256` is always there once a file is downloaded. A dataset pinned by its site's stated checksums, before any download (`downloaded = false`), carries whichever the site gives: `sha256`, `md5` or both, so a file can have `md5` alone. `url` is where it was downloaded, before redirects, and is empty for an import. `unpacks_to` is on an archive and holds a hash of the files it unpacks to.

A link in `data.lock` never holds a login or a secret. If one does, the file was edited, and every command stops with `project.invalid`.

**Big datasets.** Above 50,000 files, a dataset keeps its file list in compressed parts under `data.lock.d/`, and `data.lock` names them with `files_in`, `file_count`, `file_bytes` and `files_sha256`. The rule is part of the format, so every machine writes the same lock. Commit `data.lock.d` too. `git commit -a` leaves out files git hasn't seen, so run `git add data.lock.d`.

**A missing lock.** Delete `data.lock` and the next sync writes a new one from `data.toml`, which resolves every dataset again. When a dataset now pins other bytes than the files placed for it, sync warns with `lock.repinned` and says `git checkout data.lock` restores the old pins.

## The version promise

fetchloom reads `version = 1` and nothing else, and an addition to the format bumps it. A newer fetchloom's lock stops an older one with a request to update. [Stability](../stability.md) has the whole promise, including `required_version`.

## Where next

[add](../commands/add.md) and [lock](../commands/lock.md) write these files. [Teams](../guides/teams.md) covers committing them and merging `data.lock`. [Sources](sources.md) says what goes in `ref`.
