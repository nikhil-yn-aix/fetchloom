# add

`add` puts a dataset in your project: it writes the entry in `data.toml`, pins every file in `data.lock`, and downloads the files into the data folder.

Use it the first time a project needs a dataset. You can give it a link, a DOI, an id such as `zenodo:3608990`, a folder on your machine, or words to search for. For data you only want once, with no project, use [get](get.md). To bring back data a clone already lists, use [sync](sync.md).

`--dry-run` shows the plan first. It leaves the project as it is, but still asks the data site what the link holds:

```text
$ fetchloom add hf:datasets/scikit-learn/iris --as flat --select "*.csv" --dry-run
  Resolving hf:datasets/scikit-learn/iris
      Would start a project in /home/you/study
   Resolved hf:datasets/scikit-learn/iris@0bda0ce · 1 of 4 files · 5.0 KiB · license cc0-1.0
      Would pin flat, new in data.lock: hf:datasets/scikit-learn/iris@0bda0ce · 1 file · 5.0 KiB
      Would fetch flat/Iris.csv · 5.0 KiB
      Would place data/flat · 1 file
      Would add flat to data.toml, its files in data/flat
         Ok dry run, nothing was changed
```

If the data site refuses access and you're at a terminal, `add` offers to sign you in. It saves the key only if you agree.

`--select` and `--exclude` choose files by pattern. They are written into `data.toml`, so the choice travels with the project.

## Gotchas

- Words, as in `fetchloom add iris`, open a picker at a terminal. Scripts and `--yes` never get one, since `--yes` won't choose a dataset for you. Give a script the exact reference that [search](search.md) prints.
- A folder outside the project is copied into the cache, and its files are placed in `data/`. A folder inside the project, such as `data/processed`, stays where it is. fetchloom records it as an output, a folder of your own files.
- Importing files records them with `ref = "local"`. No data site can give them back, so keep the originals, or [push](push.md) them to a mirror.
- `--no-sync` pins without downloading, but only when the site states a size and checksum for every file. Hugging Face states them for large files only, so it often refuses.
- Where a link may go and what each kind needs: [sources](../reference/sources.md).

## Where next

[Add data](../guides/add-data.md) covers links, picking files and archives. [sync](sync.md) fills a clone's data folder. [files](../reference/files.md) shows what `add` writes.
