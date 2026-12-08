# lock

`lock` writes `data.lock` from `data.toml` without touching the data folder, so you can pin, upgrade or check before any file moves.

Use it after you edit `data.toml` by hand, to take newer data on purpose, or to mend a git merge. `add` and `sync` lock as part of their work, so day to day you rarely type it. To place files, use [sync](sync.md).

In CI, `--check` changes nothing and fails when `data.lock` no longer matches `data.toml`:

```text
$ fetchloom lock --check
error: data.lock is out of date with data.toml
  wine is not in data.lock yet
  help: run `fetchloom lock` and commit data.lock
```

It exits 1 with kind `lock.outdated`. When the two agree it says `Ok data.lock matches data.toml`.

## Newer data

A dataset keeps the version `data.lock` records, even when its data site has a newer one. `fetchloom lock --upgrade iris` asks again and records the newest. Use [audit](audit.md) to read what changed first. A version named in `data.toml`, such as `kaggle:uciml/iris@2`, is kept.

## After a merge

When two branches pinned the same dataset differently, git leaves `data.lock` in conflict. `fetchloom lock` merges both sides without downloading. If both changed one dataset, it stops and names it. Choose with `--ours <name>` or `--theirs <name>`, as git names the sides.

## Gotchas

- Without `--upgrade`, a dataset whose `ref`, `select` or `exclude` didn't change isn't asked about again. Changing any of those makes lock ask its data site again.
- It may add files to the cache.
- `--dry-run` may still ask a data site what a link holds.

## Where next

[Updating](../guides/updating.md) puts lock, diff and audit in order. [Teams](../guides/teams.md) covers merge conflicts. [files](../reference/files.md) describes `data.lock`.
