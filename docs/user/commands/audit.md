# audit

`audit` asks each data site and mirror whether the files `data.lock` lists are still served, and whether the dataset has changed since you pinned it.

Use it when a project has sat for a while, or in CI on a fresh clone. It sends one small request per file and one or two per dataset, and it changes nothing. To check your own files on disk, use [status](status.md), which asks no server.

```text
$ fetchloom audit
     Served iris · 3 files
         Ok all 3 files in data.lock are still served at their pinned sizes, and their sources list each dataset as data.lock pins it
```

With `--check`, audit fails when it finds a problem. Its rows on stdout name each one, and the error says once what sort it is and what to do. In `--json`, the error lists each one too. The error kind says what sort it is:

- A file no site serves, or a dataset its site no longer lists, exits 1 with `data.not_ready`.
- A newer version, or a changed title, license or access, exits 1 with `source.changed`.
- When audit can't tell, because a site couldn't be reached, a key was refused or part of a file list is missing, it fails with that error instead.

Scripts should branch on the kind, not assume 1.

## Gotchas

- Served means the site answers for that file at the pinned size. A site that states no checksum is checked by size alone, so audit can't show that the bytes are the same. A site that gives no size still counts as serving the file; the `--json` result counts those as `no_size`.
- A newer version isn't an error until you ask for `--check`. Nothing is repinned either way: `fetchloom lock --upgrade <name>` does that, once you've read what changed.
- A file imported from your machine, or an output, has no site to ask. It shows as not served, with the reason in the `--json` result, unless a mirror holds it. Then the mirror serves it.
- Offline, audit can't answer. It fails with `offline.missing`.
- With `mirrors_only` on, audit can still ask the mirrors for files, but not the data sites whether a dataset changed. `--check` fails with `network.refused`; run it on a machine where `mirrors_only` is off.

## Where next

[Updating](../guides/updating.md) walks through audit, lock and diff in order. [lock](lock.md) pins the newer data. [Exit codes](../reference/exit-codes.md) says what to do about `data.not_ready` and `source.changed`.
