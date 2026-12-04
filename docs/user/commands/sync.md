# sync

`sync` makes the data folder match `data.lock`: it downloads what the cache lacks and places what the folder lacks.

Use it in a fresh clone, after a `git pull` that changed `data.lock`, or after you lose the data folder. To add a dataset, use [add](add.md). To rewrite `data.lock` without moving files, use [lock](lock.md).

```text
$ fetchloom sync
         Ok all pinned files are in place by size and time, nothing to do
```

When something is missing, it fetches, then links the cached files into place. If `data.lock` is behind `data.toml`, it updates it first, unless you add `--locked`, which fails instead. That's the flag for CI. Name datasets, as `fetchloom sync iris`, to touch only those.

Say you edited a placed file. Sync keeps your edit and says so:

```text
$ fetchloom sync
warning: data/iris/README.md has changed, so it stays
  help: keep your version as a file or dataset of your own, or set copy = true for iris in data.toml to edit its files in place; `fetchloom sync --force` discards your edit
     Synced 3 datasets into data, 1 file left unchanged; see the warnings above
```

## Gotchas

- Keeping an edit isn't a failure, and the exit code is 0. In scripts, add `--strict` to fail with `data.not_ready` when something is kept.
- `--force` replaces edited files and files fetchloom didn't place, naming each. In an output, it also deletes the files `data.lock` doesn't list there, but never one git tracks.
- By default sync trusts size and time. `--verify` hashes every placed file and each cached file it places, and puts back whatever changed in secret.
- A dropped dataset stays dropped until you name it: `fetchloom sync iris`.
- Placed files are usually links to the cache. Editing one in place would edit the cache's copy, so they're read-only. Set `copy = true` on the dataset to get writable copies.
- With `--offline`, sync uses only what's on this machine.

## Where next

[Cache and placement](../concepts/cache-and-placement.md) explains links and copies. [Poor connections](../guides/poor-connections.md) covers resume and retries. [How it works](../concepts/how-it-works.md) says why sync and lock are separate.
