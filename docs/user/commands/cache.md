# cache

`cache` shows the shared folder where fetchloom keeps every file it has fetched, frees what no project needs, and checks that the files are intact.

Run it bare to see where the cache is and how much is needed:

```text
$ fetchloom cache
      Cache ~/.cache/fetchloom · 3 files · 16.6 KiB in files, 24.0 KiB on disk
    Used by ~/iris-study
     Needed 16.6 KiB by 1 project · all of it is linked outside the cache too, so deleting it would free nothing
         Ok every cached file is needed by a project
```

Your data folder usually shares bytes with the cache by link, so two copies cost one. [Cache and placement](../concepts/cache-and-placement.md) explains how.

## Drop, remove or gc?

Each frees something different and keeps something different. gc keeps what the `data.lock` of any registered project lists, where a registered project is one the cache knows about.

| | Files in `data/` | Cache copy | `data.toml` and `data.lock` |
|---|---|---|---|
| [drop](drop.md) | Freed | Freed, unless another dataset or project needs it | Kept; `sync <name>` brings it back |
| [remove](remove.md) | Deleted, if unchanged | Kept until gc | Entry deleted |
| `cache gc` | Untouched | Freed if no registered project needs it | Untouched |

Use `drop` when you'll want the dataset again. Use `remove` when the project is done with it, then `cache gc` to free the cache. Edited files in `data/` survive `drop` and `remove`.

## gc

`fetchloom cache gc` frees cached files no project needs, once they're a day old. The day keeps today's `get` around, since no project lists it. `cache gc --now` skips the wait. After a `remove`, bare `cache` reports the files as unneeded, and `--now` frees them:

```text
$ fetchloom cache gc --now
    Removed 3 files · 16.6 KiB from the cache
    Cleaned the cache; no project needs any of its files
```

A project whose `data.toml` is gone stops being registered, so its files become free. `--dry-run` shows what would go.

## verify

`fetchloom cache verify` hashes every cached file again. A file whose bytes changed is reported and exits 30 with `integrity.mismatch`. One that came from a data site or mirror is downloaded again the next time it is needed. An imported file has no source to ask, so it comes back only from a folder mirror, or by adding the folder again. If fetchloom can't mark a changed file, it names it and the file isn't repaired until you fix its permissions and verify again. Where a project's file was linked to the changed copy, `fetchloom sync` puts the pinned bytes back and keeps the changed ones as `<file>.changed`.

## Where next

[Cache and placement](../concepts/cache-and-placement.md) says why one drive matters. [Clusters](../guides/clusters.md) covers shared caches and quotas. [Environment](../reference/environment.md) has `FETCHLOOM_CACHE` and `cache_budget`. [Free disk space](../workflows/free-space.md) puts `drop`, `remove` and `cache gc` in order.
