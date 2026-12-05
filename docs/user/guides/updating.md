# Updating

This page shows how to move a dataset forward on purpose, see what changed, and keep your project's data trustworthy while you do.

A locked project doesn't change unless you ask. `fetchloom sync` never looks for newer data; it makes the folder match `data.lock`. That's the point, and it means updating is a step you take, in four parts: ask, upgrade, review, place.

## Ask: audit

`fetchloom audit` asks each data site whether your pinned files are still there and whether the dataset has moved on. It downloads no files; it asks for each file's first byte, and asks the sites what they list. When a site changes a file under its link, it says which:

```text
$ fetchloom audit
 Not served labels · 1 of 1 file
            labels/labels.csv · changed: 127.0.0.1 serves 17 B where data.lock pins 13 B
      Found 1 of 1 file in data.lock that no mirror or source serves
  hint: `fetchloom push` from a machine whose cache holds them keeps a copy on a mirror, or `fetchloom lock --upgrade labels` pins what the source serves now
```

On its own `audit` exits 0 whatever it finds. `--check` makes it exit 1 for a file served nowhere, or for a newer version or a changed title, license or access. A weekly CI job running `fetchloom audit --check` is a cheap early warning. Offline, it can't ask anyone.

## Upgrade with lock

`fetchloom lock --upgrade <name>` asks the data site again and records what it serves today. Without `--upgrade`, a dataset keeps the version `data.lock` has, even if `data.toml` names none. If the `ref` names a version, such as `dandi:000027@0.210831.2033`, that version stays.

```text
$ fetchloom lock --upgrade labels
Downloading labels/labels.csv · 17 B · under 10 s left
 Downloaded 1 file · 17 B in 7 ms
     Locked labels · 1 file in data.lock
   Upgraded labels · http://127.0.0.1:8765/labels.csv · 1 file changed
     Locked data.toml into data.lock
```

The link here was a plain one, so fetchloom downloaded the file to learn its SHA-256. A data site that lists hashes needs no download. `lock` writes `data.lock` and leaves your data folder alone. That's why it's safe to run before you've decided.

## Review: diff and status

`data.lock` differs from the one in git, and `fetchloom diff` says how, down to each file and its size:

```text
$ fetchloom diff
         Ok 1 dataset differs between HEAD and the project folder
labels changed: 1 file changed
M  labels/labels.csv  13 B → 17 B
```

Look at that before you commit. A dataset that gained 40 files or shrank by a gigabyte should be a decision, not a surprise. `fetchloom diff main` compares your branch with `main`, and `fetchloom diff HEAD~1 HEAD` shows what the last commit changed.

## Place: sync

The data folder still holds the old file, and `status` knows:

```text
$ fetchloom status
   Outdated data/labels/labels.csv
      Found 1 difference from data.lock
  hint: `fetchloom sync` places missing or updated files and reports any conflicts it keeps
$ fetchloom sync
    Placing 1 file
     Placed data/labels · 1 file linked to the cache
     Synced 1 dataset into data
```

Commit `data.lock`, and your teammates get the same update with their next `sync`.

## Other changes you make

- **Edit `data.toml`** to add a `select` or change a `ref`: run `fetchloom sync`, or `fetchloom lock` to record the change without placing anything. Only the datasets you touched are looked up again.
- **Don't delete `data.lock` to start over.** Without it, sync resolves every dataset again and may pin newer data than your files hold. It warns first with `lock.repinned`, and `git checkout data.lock` brings the old pins back ([troubleshooting](../troubleshooting.md#datalock-was-missing-and-sync-warned)). To take newer data on purpose, use `lock --upgrade <name>`.
- **Check the lock in CI** with `fetchloom lock --check`. It changes nothing and fails with exit 1 when `data.lock` doesn't match `data.toml`.
- **Keep the old bytes** if you decide not to upgrade. A fresh machine can't get them from a site that changed the file, so someone who still has them runs `fetchloom push --to <folder>`, and the rest sync with `--mirror <folder>`. [Teams](teams.md#mirrors) shows how.

`fetchloom status --verify` hashes every placed file, instead of trusting sizes and times.

## Where next

[Teams](teams.md) covers review and merges. [Scripts and CI](scripts-and-ci.md) runs `audit --check` and `lock --check` in a pipeline. [How it works](../concepts/how-it-works.md) explains why `data.lock` exists. [Update a dataset](../workflows/update-a-dataset.md) walks the whole path once.
