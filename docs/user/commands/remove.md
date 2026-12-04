# remove

`remove` takes a dataset out of the project: its entry goes from `data.toml` and `data.lock`, and the files fetchloom placed for it go from the data folder.

Use it when the project is done with the data. To free space but keep the dataset pinned, use [drop](drop.md). To lose only some files, use [exclude](exclude.md). The cache keeps its copy until [cache gc](cache.md#gc), in case another project wants it.

```text
$ fetchloom remove iris
    Removed iris from data.toml and data.lock
    Removed 3 files from data/ that no remaining dataset needs
```

Name several datasets to remove them together, and add `--dry-run` to see the plan first.

## Gotchas

- It deletes only unchanged files that are fetchloom's. Files it doesn't track stay, and so do files you edited. A file you put in a dataset's folder that holds a pinned file's bytes counts as fetchloom's: `sync` adopts it, and `remove` deletes it if unchanged, with a warning that it was already there. `remove --dry-run` shows what goes.
- A dataset imported from your machine is removed only after a yes. Once `data/<name>` and the cache's copy are gone, no data site can give the files back. The run asks, and `--yes` answers for scripts:

    ```text
    hint: without --dry-run, the removal asks first: flowers was imported from files, and no source can give them back once data/flowers and the cache's copy are gone. remove it anyway? [y/N]
    ```

- For an output, a folder of your own files inside the project, remove stops tracking it and leaves the files. It loses only the `.gitignore` fetchloom made there.
- Comments inside the removed table in `data.toml` go with it.
- Remove works on names in `data.toml`. A path or a link isn't a name.

## Where next

[Cache](cache.md) compares remove, drop and gc. [First project](../start/first-project.md) ends with a remove. [add](add.md) puts a dataset back.
