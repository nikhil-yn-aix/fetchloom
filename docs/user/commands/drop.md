# drop

`drop` frees a dataset's space on this machine and keeps it in `data.lock`, so the project still knows exactly which bytes it means.

Use it on a crowded disk or a cluster quota, for data you'll want again. If the project is done with the dataset, use [remove](remove.md). For what each command leaves behind, see [drop, remove and gc](cache.md#drop-remove-or-gc).

First, drop asks the mirrors and data sites, dataset by dataset, whether every file can be fetched again. A folder mirror counts, and so does a data site that states each file's checksum. Then it deletes the unchanged files from `data/` and from the cache:

```text
$ fetchloom drop iris --mirror ../mirror
    Dropped iris · freed 16.6 KiB: 3 files from data/ and 3 files from the cache
$ fetchloom status
    Dropped iris · freed on this machine; `fetchloom sync iris` brings it back
```

`fetchloom sync iris` brings it back, and so does `fetchloom path iris`. A plain `fetchloom sync` leaves dropped datasets alone. `--dry-run` asks where each file is found and deletes nothing.

## Gotchas

- Drop refuses when it can't be sure of getting the files back. A site that states only sizes isn't proof, since equal sizes don't mean equal bytes:

    ```text
    error: iris stays on this machine, since 3 of its files were checked elsewhere by size alone, which does not show the bytes are the same
    ```

    This happens right after `add` too. How recently you added the data doesn't matter: drop deletes this machine's only checked copy, so it wants proof that a mirror or the data site will hand back the same bytes, and a size alone isn't that proof.

    The error's help names two ways out. [push](push.md) a checked copy to a folder mirror and drop with `--mirror <folder>`, or pass `--yes` to drop it anyway on the sizes.
- With several datasets, the ones that pass are dropped even when another is refused, so a nonzero exit can still mean some were freed. `status` shows which.
- A web or S3 mirror counts only with `--yes`.
- Imported files have no data site to come back from, so a mirror has to hold them.
- Files you edited stay in `data/`. In an output, a folder of your own files, only the cache's copy goes.

## Where next

[Cache](cache.md) compares drop, remove and gc. [Clusters](../guides/clusters.md) covers quotas. [push](push.md) makes the mirror that lets drop go ahead.
