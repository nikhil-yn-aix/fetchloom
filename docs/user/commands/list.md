# list

`list` shows the datasets in a project, with their data site, size and folder, or the files of one dataset.

Use it to see what a project holds, or to check a name before `path` or `sync`. It reads `data.toml`, `data.lock` and what the cache recorded of each archive, and it asks no server. To see whether files on disk match, use [status](status.md).

```text
$ fetchloom list
flowers  local                          1 file · 4 B        flowers
iris     hf:datasets/scikit-learn/iris  3 files · 16.6 KiB  data/iris   cc0-1.0
iris2    hf:datasets/scikit-learn/iris  1 file · 5.0 KiB    data/iris2  cc0-1.0
```

The columns are the name, the reference, the files and size that `data.lock` pins, the folder, and the license when the data site gave one. Name a dataset to see its files:

```text
$ fetchloom list iris
Iris.csv          5.0 KiB
README.md         1.6 KiB
database.sqlite  10.0 KiB
```

## Gotchas

- Sizes are the pinned ones. A dataset can be listed and still be missing from the disk, so `list` isn't a check.
- A dataset `drop` freed shows `dropped here` in place of its folder. One pinned by `add --no-sync` says it isn't downloaded. One whose file list `data.lock.d` lacks says it is waiting for it.
- `local` is a dataset imported from files on this machine, or an output.
- With `--json`, each file also carries its SHA-256 and link. Fields are in [JSON output](../reference/json-output.md).

## Where next

[path](path.md) turns a name into a folder. [status](status.md) compares the folder with the pins. [files](../reference/files.md) describes the fields behind these columns.
