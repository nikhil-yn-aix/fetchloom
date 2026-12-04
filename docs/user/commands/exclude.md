# exclude

`exclude` leaves files out of their dataset for good, such as a corrupt image or a bad sample, by writing a pattern for each into `data.toml`.

Use it after you find a file you never want. You name the file in the data folder, and fetchloom finds its dataset. To leave files out while adding, use `add --exclude`. To bring one back, delete its pattern from `data.toml` and run [sync](sync.md).

```text
$ fetchloom exclude data/iris/README.md --dry-run
      Would exclude 1 file of iris in data.toml and data.lock
      Would remove 1 file from data/ that no dataset needs
         Ok dry run, nothing was changed
$ fetchloom exclude data/iris/README.md
   Excluded 1 file of iris in data.toml and data.lock
    Removed 1 file from data/ that no dataset needs
$ cat data.toml
[datasets.iris]
ref = "hf:datasets/scikit-learn/iris"
exclude = ["README.md"]
```

A folder works too: `exclude data/pets/images/blurry` leaves out everything in it. The file may be deleted already.

## Gotchas

- The paths are relative to where you run it, and must be inside the data folder.
- It writes a pattern per file. A file the data site lists also leaves `data.lock`, so a teammate's `sync` never downloads it.
- A file inside an archive can't be matched by the dataset's `exclude`, which sees the archive as one file. fetchloom writes a `members` table for that archive instead, and the archive is still downloaded whole.
- It deletes the unchanged files it names from `data/`. An edited file is left for you to remove.
- The cache keeps its copy until [gc](cache.md#gc).

## Where next

[Add data](../guides/add-data.md) covers choosing and excluding files. [files](../reference/files.md) shows the `exclude` and `members` keys. [remove](remove.md) takes out a whole dataset.
