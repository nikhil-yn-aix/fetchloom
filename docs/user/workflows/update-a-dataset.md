# Update a dataset to a later version

This page moves one dataset forward on purpose: see that it changed, take the change, read exactly what's different, place it, and go back if you decide against it.

## What you have and what you want

You have a locked project, and a dataset whose host has changed it. A locked project never changes unless you ask, which is the point. You want to take the change deliberately, review it like code, and keep the old bytes if you decide against it.

Here the dataset is `labels`, a plain link on a local test server, so the change is quick to make. A data site that states hashes works the same way.

## Ask whether anything changed

```text
$ fetchloom audit
 Not served labels · 1 of 1 file
            labels/labels.csv · changed: 127.0.0.1 serves 32 B where data.lock pins 17 B
      Found 1 of 1 file in data.lock that no mirror or source serves
  hint: `fetchloom push` from a machine whose cache holds them keeps a copy on a mirror, or `fetchloom lock --upgrade labels` pins what the source serves now
```

`audit` downloads no files. It asks each source, and exits 0 on its own. Add `--check` to make a changed file exit 1. For a site that has a newer version, it says that too.

## Take it

```text
$ fetchloom lock --upgrade labels
 Downloaded 1 file · 32 B in 6 ms
   Upgraded labels · http://127.0.0.1:8802/labels.csv · 1 file changed
     Locked data.toml into data.lock
```

`lock` writes only `data.lock`. Your data folder still holds the old file. Without `--upgrade`, a dataset keeps the version it has, even if the host has moved on. A version named in `data.toml`, such as `dandi:000027@0.210831.2033`, stays.

## Read what changed

```text
$ fetchloom diff
labels changed: 1 file changed
M  labels/labels.csv  17 B → 32 B
         Ok 1 dataset differs between HEAD and the project folder
```

Put this in the pull request. A dataset that gained 40 files or shrank by a gigabyte should be a decision, not a surprise. `fetchloom diff main` compares your branch with `main`, and `fetchloom diff HEAD~1 HEAD` shows what the last commit changed.

## Place it

`status` knows the folder is behind the lock:

```text
$ fetchloom status
      Found 1 difference from data.lock
   Outdated data/labels/labels.csv
$ fetchloom sync
     Placed data/labels · 1 file linked to the cache
     Synced 1 dataset into data
```

Commit `data.lock`. Teammates get the change with their next `sync`.

## Check it worked

```text
$ fetchloom status
         Ok everything matches data.lock by size and time
$ fetchloom lock --check
         Ok data.lock matches data.toml
```

## Go back

If the review says no, the lock is a file in git like any other. Restore it, and `sync` puts the old bytes back from the cache:

```text
$ git checkout data.lock
$ fetchloom sync
     Placed data/labels · 1 file linked to the cache
     Synced 1 dataset into data
```

That works because the cache still holds the old bytes. A fresh machine can't get them from a host that changed the file. If you decide not to upgrade, someone who still has them runs `fetchloom push --to <folder>`, and the rest sync with `--mirror <folder>`. [Keep data reachable](keep-data-reachable.md) shows this.

## If something goes wrong

**You deleted `data.lock` to start over.** Don't. Sync resolves every dataset again and may pin newer data than your files hold. It warns with `lock.repinned` first, and `git checkout data.lock` brings the old pins back.

**You edited `data.toml`.** To add a `select` or change a `ref`, run `fetchloom sync`, or `fetchloom lock` to record the change without placing files. Only the datasets you touched are looked up again.

**A merge conflict in the lock.** `fetchloom lock` merges both sides without downloading; [teams](../guides/teams.md#merge-conflicts) shows it.

## Where next

[Updating](../guides/updating.md) is the reference version of this path. [lock](../commands/lock.md), [diff](../commands/diff.md) and [audit](../commands/audit.md) have the details. [CI and scripts](ci-and-scripts.md) runs `audit --check` weekly.
