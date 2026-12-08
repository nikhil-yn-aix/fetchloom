# Free disk space

This page frees space on a full disk in the right order: see where the bytes are, drop what you can get back, remove what you're done with, and clear the cache.

## What you have and what you want

You have a disk or a quota that's nearly full, and projects whose data you won't touch for a while. You want space back without losing the data for good, and a plain way to tell which command did what.

## See where the space is

```text
$ fetchloom cache
      Cache ~/.cache/fetchloom · 3 files · 16.6 KiB in files, 24.0 KiB on disk
     Needed 16.6 KiB by 1 project · all of it is linked outside the cache too, so deleting it would free nothing
         Ok every cached file is needed by a project
```

"Linked outside the cache" means a project's files share their bytes with the cache, so deleting the cache's copy frees nothing while the project keeps its own. To free space you have to take the data out of both.

## Three commands, three meanings

Use `drop` for data you'll want again, `remove` for a dataset you're done with, and `cache gc` for what no project needs. [Cache](../commands/cache.md#drop-remove-or-gc) has the table of what each frees and keeps.

## Drop data you can get back

`drop` frees a dataset's files here and keeps it in `data.lock`. It first asks the mirrors and sites whether every file can come back, and refuses if it can't be sure:

```text
$ fetchloom drop iris
error: iris stays on this machine, since 3 of its files were checked elsewhere by size alone, which does not show the bytes are the same
  iris/Iris.csv · 5.0 KiB, served at that size alone
…
  help: `fetchloom push iris --verify --to <folder>` keeps a checked copy on a folder mirror, replacing a damaged one, then `fetchloom drop iris --mirror <folder>` frees it; or `fetchloom drop iris --yes` frees it on the sizes alone
```

Equal sizes don't mean equal bytes. Follow the help: put a checked copy on a mirror, then drop with it:

```text
$ fetchloom push iris --verify --to /mnt/lab/fetchloom
     Pushed 3 files · 16.6 KiB to /mnt/lab/fetchloom
$ fetchloom drop iris --mirror /mnt/lab/fetchloom --dry-run
      Would drop iris · free 16.6 KiB: 3 files from data/ and 3 files from the cache
$ fetchloom drop iris --mirror /mnt/lab/fetchloom
    Dropped iris · freed 16.6 KiB: 3 files from data/ and 3 files from the cache
```

`status` then says `Dropped iris · freed on this machine`. When you want it again, `fetchloom sync iris` brings it back, and so does `fetchloom path iris`.

## Remove what you're done with

`remove` takes a dataset out of `data.toml` and `data.lock`, and deletes the files placed for it:

```text
$ fetchloom remove iris
    Removed iris from data.toml and data.lock
    Removed 3 files from data/ that no remaining dataset needs
```

The cache keeps its copy, in case another project wants it. [Remove](../commands/remove.md) says more.

## Clear the cache

```text
$ fetchloom cache gc --dry-run
         Ok nothing to free yet; dry run, nothing was changed
  hint: 16.6 KiB no project needs is kept for a day in case you want it back; `fetchloom cache gc --now` frees it now
$ fetchloom cache gc --now
    Removed 3 files · 16.6 KiB from the cache
    Cleaned the cache; no project needs any of its files
```

`gc` frees only what no registered project needs (each sync registers its project), and waits a day by default. `--now` skips the wait. A project whose `data.toml` is gone stops being registered, and its files become free.

## Unfinished downloads

A download that stopped partway, from Ctrl-C, a dropped connection or a full disk, keeps what arrived in the cache's `partial` folder, so the next run goes on from there. Those bytes take space too, and `fetchloom cache` shows them:

```text
$ fetchloom cache
      Cache ~/.cache/fetchloom · 0 files · 0 B in files, 0 B on disk
 Unfinished 1 download · 10.3 MiB, which a later run continues where the server allows
         Ok the cache has no data files
  hint: `fetchloom cache gc --now` also frees unfinished downloads no fetchloom is running; those start over next time
$ fetchloom cache gc --now
    Removed 2 leftover items · 10.3 MiB of unfinished downloads and temporary files
    Cleaned the cache; no project needs any of its files
```

Free them when you won't finish those downloads. A freed download starts over next time, so if you want to finish one on a full disk, free other space first. A download a running fetchloom is working on stays.

## Check it worked

```text
$ fetchloom cache
         Ok the cache has no data files
```

Before you rely on cached files, `fetchloom cache verify` hashes them all again and says `Verified 3 files · 16.6 KiB, every one is intact`. A changed file exits 30.

## If something goes wrong

**Drop refuses.** Push a checked copy to a mirror, as above, or pass `--yes` to accept sizes alone. A web or S3 mirror counts only with `--yes`.

**You dropped more than you meant.** The lock still names it. `fetchloom sync <name>` fetches it again, from a mirror or its site.

**Edited files.** `drop` and `remove` keep files you changed in `data/`. Save what you need, then delete them.

**Many small files, not bytes, are the limit.** On a cluster with a file-count quota, [clusters](../guides/clusters.md#quotas-and-many-small-files) shows how to keep archives packed.

## Where next

[Lab cluster](lab-cluster.md) keeps one shared cache so a team frees space once. [Environment](../reference/environment.md) has `cache_budget`, which makes a sync ask before it passes a size.
