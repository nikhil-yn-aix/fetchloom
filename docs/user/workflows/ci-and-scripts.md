# Run fetchloom in CI and scripts

This page sets up a CI job that fetches exactly the pinned data, fails when the data isn't ready, and warns early when a host drops a file.

## What you have and what you want

You have a project with `data.toml` and `data.lock` committed, and a pipeline that nobody watches. You want the job to use the same bytes as your laptop, to fail loudly and with a name when the data is wrong, and to keep the cache between runs.

## Check the lock first

`lock --check` reads two files, asks no server and changes nothing. It's the cheapest gate:

```text
$ fetchloom lock --check
         Ok data.lock matches data.toml
```

If someone edited `data.toml` and forgot to commit `data.lock`, it fails with exit 1:

```text
$ fetchloom lock --check
error: data.lock is out of date with data.toml
  wine is not in data.lock yet
  help: run `fetchloom lock` and commit data.lock
```

## Fetch the pinned data

```text
$ fetchloom sync --locked --strict --yes
 Downloaded 3 files · 16.6 KiB in 81 ms
     Placed data/iris · 3 files linked to the cache
    Ignored data/iris in git with data/iris/.gitignore, which also hides files you put there
     Synced 1 dataset into data
```

Each flag turns a quiet case into a failure. `--locked` refuses to change `data.lock`, so a stale lock fails instead of quietly pinning newer data. `--strict` fails if an edited file was kept. `--yes` approves a large download, which a script can't be asked about. Add `--verify` to hash every placed file when you want proof, not trust.

## Read the result as data

With `--json`, stdout is one document, whatever happens. Check `status`, then branch on the error's `kind`, not its message:

```text
$ fetchloom --json sync --locked | jq -c '{status, kind: .errors[0].kind}'
{"status":"error","kind":"lock.outdated"}
```

Exit codes group kinds: 1 for "not ready", 2 for a usage mistake, 10 for a wrong reference, 20 for network trouble, 30 for a hash mismatch, 40 for a login, 50 for a local problem. Only 20 is worth retrying. [Exit codes](../reference/exit-codes.md) says what to do about each.

## On GitHub Actions

The action installs fetchloom, runs `sync --locked --yes`, and keeps the cache keyed on `data.lock`:

```yaml
steps:
  - uses: actions/checkout@v7
  - uses: nikhil-yn-aix/fetchloom@v0.1.1
    with:
      version: 0.1.1
  - run: fetchloom status --check
  - run: pytest
```

Its `cache-hit` output is `true` when a cache saved under the same `data.lock` came back. In a public repository the default `cache: auto` keeps a cache only where that gives nothing away, because anyone who opens a pull request can read it. A private dataset's key goes in the job's secrets, under the site's own variable, such as `HF_TOKEN`. On another CI system, cache the folder `FETCHLOOM_CACHE` names, keyed on `data.lock`, and run the same `sync` line.

## Warn early about vanishing data

A weekly job on a schedule asks each source whether the pinned files are still served:

```yaml
- run: fetchloom audit --check
```

It exits 1 for a file served nowhere, or for a newer version or changed license. [Keep data reachable](keep-data-reachable.md) is what to do about it.

## Check it worked

After the sync, `fetchloom export | sha256sum -c` is a second opinion that every file matches the lock. `status --check` fails with exit 1 if anything is missing, edited or outdated:

```text
$ fetchloom status --check
     Edited data/iris/README.md
error: the data is not ready to use
  data/iris/README.md changed since fetchloom placed it: save what you need, then `fetchloom sync --force` replaces it
  help: each line says what makes it ready
```

## If something goes wrong

**A question nobody can answer.** Where there's no terminal, with `--json`, or where `CI` is set, a download over `ask_above` fails instead of asking:

```text
$ CI=true fetchloom sync --locked
error: downloading 3 files needs 16.6 KiB, and fetchloom cannot ask you here
  help: fetchloom asks before a download over 1.0 KiB, its ask_above setting: add --yes to download it without being asked
```

That run had `ask_above` set to 1 KiB to show the message. Add `--yes` only when you approve the download.

**`lock.outdated`.** Run `fetchloom lock` on a machine, commit `data.lock`, and push.

**`integrity.mismatch`, exit 30.** The host serves different bytes from the pinned ones. Never retry this, and never upgrade from CI. [Reproduce a paper](reproduce-a-paper.md) shows the repair.

**`network.unreachable`, exit 20.** Retry the job later, or name a mirror with `--mirror` or the action's `mirrors` input.

## Where next

[Scripts and CI](../guides/scripts-and-ci.md) has PowerShell, the action's every input and the cache rules. [JSON output](../reference/json-output.md) defines each field. [Coding agents](coding-agents.md) uses the same contract.
