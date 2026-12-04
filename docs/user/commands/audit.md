# audit

`audit` asks each data site and mirror whether the files `data.lock` lists are still served, and whether the dataset has changed since you pinned it.

Use it when a project has sat for a while, or in CI on a fresh clone. It sends one small request per file and one or two per dataset, and it changes nothing. To check your own files on disk, use [status](status.md) instead. It asks no server.

```text
$ fetchloom audit
     Served iris · 3 files
         Ok all 3 files in data.lock are still served at their pinned sizes, and their sources list each dataset as data.lock pins it
```

With `--check`, it fails when a data site no longer serves a file, lists a newer version, or changed the title, license or access of a dataset. Each problem is named. A lost or unlisted file exits 1 with kind `data.not_ready`. A newer version or changed title, license or access exits 1 with kind `source.changed`.

## Gotchas

- Served means the site answers for that file at the pinned size. A site that states no checksum is checked by size alone, so audit can't show that the bytes are the same.
- A newer version isn't an error until you ask for `--check`. Nothing is repinned either way: `fetchloom lock --upgrade <name>` does that, once you've read what changed.
- A file imported from your machine, or an output, has no site to ask. It shows as not served, with the reason in the `--json` result.
- Offline, audit can't answer. It fails with `offline.missing`.

## Where next

[Updating](../guides/updating.md) walks through audit, lock and diff in order. [lock](lock.md) pins the newer data. [Exit codes](../reference/exit-codes.md) says what to do about `data.not_ready` and `source.changed`.
