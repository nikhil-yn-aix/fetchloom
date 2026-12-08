# cache

`cache` shows the shared folder where fetchloom keeps every file it has fetched, frees what no project needs, and checks that the files are intact.

Run `fetchloom cache` on its own to see where the cache is and how much of it your projects need:

```text
$ fetchloom cache
      Cache ~/.cache/fetchloom · 3 files · 16.6 KiB in files, 24.0 KiB on disk
    Used by ~/iris-study
     Needed 16.6 KiB by 1 project · all of it is linked outside the cache too, so deleting it would free nothing
         Ok every cached file is needed by a project
```

Your data folder usually shares bytes with the cache by link, so two copies cost one. [Cache and placement](../concepts/cache-and-placement.md) explains how.

`Used by` lists every project registered with the cache, and `Needed` counts those that need some of its files. After a `remove` they can differ, as in `Needed 45.8 KiB by 2 of 3 projects`. A `Copies` line counts files in projects that are copies of cached files rather than links, and says why when it can tell, as when Linux kept a teammate from linking files you downloaded into a [shared cache](../guides/teams.md#links-or-copies). In a cache a group shares, `cache` also warns with `cache.unshared` about a folder the group can't write to, and names its owner.

## Drop, remove or gc?

Each frees something different and keeps something different. gc keeps every file that a registered project's `data.lock` lists. A registered project is one on the cache's list of projects.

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

`fetchloom cache verify` hashes every cached file again. A file whose bytes changed is reported and exits 30 with `integrity.mismatch`. One that came from a data site or mirror is downloaded again the next time it is needed. An imported file has no source to ask, so it comes back only from a folder mirror, or by adding the folder again. If fetchloom can't record that a changed file needs repair, it names the file, which stays unrepaired until you fix its permissions and verify again. Where a project's file was linked to the changed copy, `fetchloom sync` puts the pinned bytes back and keeps the changed ones as `<file>.changed`.

## Where next

[Cache and placement](../concepts/cache-and-placement.md) says why one drive matters. [Clusters](../guides/clusters.md) covers shared caches and quotas. [Environment](../reference/environment.md) has `FETCHLOOM_CACHE` and `cache_budget`. [Free disk space](../workflows/free-space.md) puts `drop`, `remove` and `cache gc` in order.
