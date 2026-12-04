# status

`status` lists the files that are missing, edited or extra, by comparing the data folder with `data.lock`. It reads three things on this machine and asks no server.

Use it before you trust the data, or after something went wrong. To find out whether the data sites still serve the files, use [audit](audit.md). To fix what it reports, use [sync](sync.md).

```text
$ fetchloom status
     Edited data/iris/README.md
      Extra data/iris/notes.txt
      Found 2 differences from data.lock
  hint: save any changes you need, then use `fetchloom sync --force` to replace edited or conflicting files at paths in data.lock
```

When all is well it says `Ok everything matches data.lock by size and time`. The word at the start of a line tells you the kind of difference: `Missing` is a pinned file that isn't there, `Edited` is one fetchloom placed whose bytes changed, `Extra` is a file no dataset places, `Unlocked` is a dataset `data.lock` doesn't pin as `data.toml` asks, and `Damaged` is a file linked to a cache copy that changed.

By default it compares size and time, which is fast. `--verify` hashes every placed file, so a change that kept its size and time shows too.

## Gotchas

- It exits 0 even with differences, since it's a report. In scripts, `status --check` exits 1 with `data.not_ready` while the data isn't ready, and names up to 20 files. `--json` keeps the full lists in `result`.

    ```text
    error: the data is not ready to use
      data/iris/README.md changed since fetchloom placed it: save what you need, then `fetchloom sync --force` replaces it
    ```

- `Extra` files in a dataset's folder are yours to keep. Git won't see them, since fetchloom's `.gitignore` hides the folder. Keep your own files outside it.
- A dataset that `drop` freed is reported as dropped, which is no difference.
- On a terminal it shows 20 rows of each kind. `--json` lists them all.

## Where next

[Updating](../guides/updating.md) puts status beside lock, diff and audit. [Scripts and CI](../guides/scripts-and-ci.md) shows `--check`. [JSON output](../reference/json-output.md) lists each status array.
