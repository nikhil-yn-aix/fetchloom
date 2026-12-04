# Architecture

This page shows how fetchloom fits together, then follows one `sync` from `data.toml` to files on disk, naming the modules and functions it passes through. Read it before your first change. Each module's `//!` comment holds the detail this page skips.

## The shape

fetchloom is one Rust crate. `main` in `src/lib.rs` calls `cli::run`, and almost everything else is a private module with one job:

```text
cli        read arguments, run a command, print           src/cli.rs, src/cli/
plan       where each locked file lands, clashes refused  src/plan.rs
project    data.toml, data.lock, .fetchloom/state         src/project/
source     turn a name into a list of files               src/source/
net        requests, retries, resume, hashing             src/net/
cache      files stored by SHA-256, claims, publishing    src/cache/
place      reflink, hardlink or copy into the project     src/place.rs
volume     every open, rename and flush on a disk         src/volume.rs
```

Read the list top to bottom: each module leans on the ones under it. The one loop is `source` and `net`, which lean on each other, since a source's rules (which links expire, which host wants which key) are rules `net` follows. Printing (`src/output/`) and failures (`src/error.rs`) sit beside all of them. The rest, such as `mirror`, `archive`, `auth`, `reuse` and `settings`, serve these; the [developer guide](README.md) names each.

`volume` is the floor. Every layer opens, renames and flushes files through it, never through a link and never over a file that already exists, because anyone who can write a folder could plant a link there.

The commands share one engine. `add`, `lock`, `sync`, `path`, `push` and `import` each build a `Loop` (`src/cli/sync.rs`) with different switches. A sync is the loop run over the whole project; an add is the same loop, told which entry was added. So understanding one sync buys you most of the rest.

## Three files, three jobs

- **`data.toml`** is what a person wants: a name and a reference such as `hf:datasets/scikit-learn/iris`. It's the only file you edit by hand.
- **`data.lock`** is what fetchloom found: the exact version, and for each file its size, SHA-256 and link. It's committed, so every machine gets the same bytes.
- **`.fetchloom/state`** is what fetchloom did on this machine: every file it placed, and how that file looked right after. It's never committed. It lets `status` and `sync` spot a hand edit by comparing size and time, without hashing a byte.

They're separate because each answers a different question and changes for a different reason: you change the wish, a source changes the finding, and your disk changes the local facts. Mixing the wish with the finding would make every edit look like a fresh resolution; mixing either with local facts would put your disk's timestamps in git.

Each lock entry also carries a `spec`: a hash of the parts of its `data.toml` entry that decide what is downloaded, chiefly `ref`, `select` and `exclude`. `lock::spec` makes it, and `Locked::drift` compares it. If nothing about an entry drifted, it's kept as it is and no server is asked. That one comparison is why a clone's sync needs no network to know what to fetch.

## One sync, start to finish

Take a fresh clone: `data.toml` and `data.lock` in place, no `data/`, an empty cache.

```text
$ fetchloom sync
Downloading 3 files · 16.6 KiB
 Downloaded 3 files · 16.6 KiB in 89 ms
    Placing 3 files
     Placed data/iris · 3 files linked to the cache
    Ignored data/iris in git with data/iris/.gitignore, which also hides files you put there
     Synced 1 dataset into data
```

With `-v` a last line counts the work: `3 requests · 16.6 KiB down · 3 files written to the cache · 3 hardlinks`, and the time. Here is the path behind those lines.

```text
data.toml   data.lock   .fetchloom/state   (and the data folder)
     \          |            /
      v         v           v
   survey ---- settled? ---- yes: stop, "nothing to do"
      |
   relock: keep what still matches, resolve what drifted
      |
   plan: where every file goes, clashes refused
      |
   write data.lock, only if it changed
      |
   prepare: put every needed byte in the cache
      |
   apply: place files, record .fetchloom/state
```

**1. Arguments and settings.** `cli::run` parses the arguments (`src/cli/args.rs`), reads every setting once into `Settings`, and builds the `Context`: output, the stop signal, the network. A run reads its settings as it starts and never again, so it can't change its mind halfway. `dispatch` sends `sync` to `project::sync` in `src/cli/project.rs`.

**2. Find and hold.** `find` walks up from the current folder to a `data.toml` (`Project::find`), staying inside the git repository, since a `data.toml` above it belongs to another history. `hold` then takes `.fetchloom/lock`, so two fetchloom runs can't change one project at once. A second run waits and says so.

**3. Survey.** `sync_all` calls `surveyed`, which reads the data folder and `.fetchloom/state` into a `Survey` (`src/cli/sync/disk.rs`). Then `settle` asks `arrange::untouched` whether anything needs doing. It says there's nothing to do only if `data.toml` and `data.lock` are what the last complete sync left, and every placed file still has the size and time recorded for it. That is the second `fetchloom sync` in a project: a `stat` per file and a line saying "nothing to do". (`sync_held` has an even earlier shortcut, `settled_plain`, which skips parsing `data.toml` when its text matches.)

**4. Relock.** `Loop::relock` brings `data.lock` in line with `data.toml`. `Loop::sorted` splits the entries: those whose `Locked::drift` says nothing changed are kept untouched, the rest are resolved again. Resolving is `source::Reference::resolve_within`, which dispatches on the kind of reference (`src/source/hf.rs`, `figshare.rs` and the rest) and returns a `Listing`: files, sizes, the hashes the source states. A source that states no hash for a file makes relock download it to learn one. In a clone every entry is kept, so this step asks nobody anything.

**5. Plan.** `plan::from_cache` lists every file the lock places and where. Names are compared the way a case-insensitive disk would, so a lock that places on Linux places on Windows too. A clash stops the run here, before anything is written, so `data.lock` never pins files that no sync could place.

**6. Write the lock.** `Loop::write_lock` renders `data.lock` and writes it only when it differs from the old one. Any long file lists kept beside the lock go first, so the lock never names a list that isn't there yet. In our clone nothing changed, so nothing is written.

**7. Prepare.** `Loop::prepare` makes the cache hold every byte placing needs. It changes nothing in the project, so a failure here leaves your files as they were. First `missing_after_fill` looks for the bytes without the network: the data folder, other tools' caches that `src/reuse.rs` reads (Hugging Face's and kagglehub's), then mirrors. Whatever is still missing goes to `download_prepared`, and from there `fetch::prepared` in `src/cli/fetch.rs`. It runs the downloads a few at once, grouped by host so one slow host doesn't hold back another.

**8. One download.** `Net::download` (`src/net/download.rs`) is the cache's front door:

- `in_cache` returns at once if the cache already holds the SHA-256.
- Otherwise `claim_and_download` takes the file's claim in the cache. A claim is a lock on a half-written download in `partial/`, so two runs never fetch one file at once. The second waits, then finds it in the cache.
- `Net::transfer` does the fetching. It resumes what an earlier run left, retries what may still succeed, and writes into a `PartialWriter` (`src/cache/partial.rs`), which hashes every byte as it arrives and saves its progress about once a second. A killed run loses about a second of work.
- `PartialWriter::finish` seals the file read-only and publishes it under its hash, as `objects/60/0ac44f…`.
- `verify` compares the size and SHA-256 with the pin. A mismatch is an `integrity.mismatch` error and the file is never placed. The bytes sit in the cache under their own true hash, which is harmless: a name that matches its contents.

Hashing as the bytes arrive costs no second pass over the file, and it means nothing is believed because of where it came from: a mirror, another tool's cache and the original server answer to the same check.

**9. Apply.** `Loop::apply` hands the `Placing` that prepare readied to `Placing::apply` (`src/cli/sync/arrange.rs`). Each file already has an `Action`, chosen by `decide` from the lock and the survey: keep it, place it, replace it, or leave it where it is because you edited it. Unwanted files go first, so a file that moved never collides with its own old copy. Then `put_all` (`src/cli/sync/arrange/put.rs`) calls `Placer::place_all` (`src/place.rs`), which tries a reflink, then a hardlink, then a copy. A reflink shares the file's blocks until one side changes, a hardlink is a second name for the same file, and a copy holds its own bytes. `Placer` remembers which of these the disk refused, so the second file doesn't ask again. Last, `record` writes the state: each placed file's size and time, which step 3 reads next time.

**10. Finish.** `register` lists the project in the cache, so `cache gc` knows which files it still needs. Back in `project::sync`, the closing line, `Synced 1 dataset into data`, is printed, and `finish` (see below) prints the report and counters.

## Rules that hold everywhere

- **Cache objects are named by their SHA-256 and are read-only.** Nothing is published under a hash its bytes don't have.
- **The project changes last.** Resolving and downloading touch only the cache. `prepare` finishes before `apply` starts, and `plan` runs before `data.lock` is written.
- **A file is the pinned one only if it hashes to the pin.** Network bytes are hashed as they arrive. Mirror and reuse bytes are hashed before the cache keeps them. After that the cache is trusted by name, and `sync --verify` hashes everything again. `src/reuse.rs` only reads other tools' files, never links to them.
- **Reading is cheap, writing is deliberate.** A settled project costs a `stat` per file. Writes are ordered so a run cut short leaves something the next run can read: lists before the lock, state written ahead of removals.
- **A stop keeps work.** The first Ctrl-C asks every task to wind down and keep what it has (`src/stop.rs`); partial downloads resume.
- **`data.toml` is untrusted input.** Anyone can send you a project, so nothing in one is believed until it is checked. [Security](security.md) lists what is checked.

## Output and errors

`src/output.rs` splits the two streams: stdout carries the answer and nothing else, stderr carries the story. That's why `fetchloom path iris` can sit inside `$(...)` while progress bars still draw, and why `--json` prints one document and nothing around it.

Failures are `Error` values with a `Kind` (`src/error.rs`). A kind has a stable name, such as `network.unreachable`, and an exit code, so a script can branch on either. People get the message and a `help:` line; `--json` gets the same fields. `finish` in `src/cli.rs` prints the answer or the error, then the work counters, and returns the exit code.

## Where next

[Cache and placement](cache-and-placement.md) goes into steps 8 and 9. [Network](network.md) covers retries, resume and splitting. [Sources](sources.md) shows how to add a site. [Decisions](decisions.md) records why things are the way they are.
