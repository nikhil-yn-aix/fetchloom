# First project

This page makes a small project, adds one dataset to it, reads the data from Python, and then takes it all back out. You need fetchloom installed; the [install page](install.md) shows how.

## Add a dataset

A project is a folder. Make one and add the iris measurements, a small classic on Hugging Face:

```text
$ mkdir iris-study
$ cd iris-study
$ fetchloom add https://huggingface.co/datasets/scikit-learn/iris
   Resolved hf:datasets/scikit-learn/iris@0bda0ce · 3 of 4 files · 16.6 KiB · license cc0-1.0
 Downloaded 3 files · 16.6 KiB in 82 ms
    Started a project in ~/iris-study
      Added iris, its files are in data/iris
  hint: scripts can find it with `fetchloom path iris`
```

On a terminal, progress bars come and go while it works. They're left out here.

Read it top to bottom. fetchloom found the dataset at one exact commit, `0bda0ce`. It kept 3 of the 4 files; the fourth is `.gitattributes`, git's own bookkeeping, not data. It downloaded the three and put them in `data/iris`.

## See what it wrote

```sh
ls -A
```

```text
.fetchloom
data
data.lock
data.toml
```

```sh
cat data.toml
```

```toml
[datasets.iris]
ref = "hf:datasets/scikit-learn/iris"
```

`data.toml` is your wish list, and it's short on purpose: a name and where the data lives. `data.lock` is what fetchloom saw when it looked: the commit, and for every file its size and SHA-256. A SHA-256 is a fingerprint of a file's bytes. Same bytes, same fingerprint; change one bit and it's a different one. The lock is the receipt of exactly which files you used. If you know a lockfile from `uv` or `npm`, it's that, for data.

You don't have to trust the lock. Ask for its fingerprints and check them with a tool that has never heard of fetchloom:

```text
$ fetchloom export | sha256sum -c
data/iris/Iris.csv: OK
data/iris/README.md: OK
data/iris/database.sqlite: OK
```

## Use it from code

Ask fetchloom where the dataset is, rather than writing a path into your script. Save this as `look.py`; the helper comes from `pip install fetchloom`:

```python
import csv

import fetchloom

folder = fetchloom.path("iris")
with open(folder / "Iris.csv", newline="") as f:
    rows = list(csv.DictReader(f))
print(len(rows), "rows, the first is", rows[0]["Species"])
```

```text
$ python3 look.py
150 rows, the first is Iris-setosa
```

`"iris"` is the name `add` gave the dataset, which its `Added` line shows. If you got here by picking a match from `fetchloom add iris`, your dataset may have another name, such as `iris-species` for the Kaggle iris, and other files. Use the name your `Added` line shows, or choose one yourself when you add: `fetchloom add kaggle:uciml/iris --as iris`.

`fetchloom.path` returns a `pathlib.Path`, and it runs a sync first if the files aren't there. Run it with the Python that has the helper installed: `python3` on Linux and macOS, `python` on Windows or inside an activated environment. In any other language, `fetchloom path iris` prints the same folder.

## Lose the data, get it back

Delete the data folder (in PowerShell, `Remove-Item -Recurse -Force data`). fetchloom notices, and `sync` puts back exactly what the lock names:

```text
$ rm -rf data
$ fetchloom status
    Missing data/iris/Iris.csv
    Missing data/iris/README.md
    Missing data/iris/database.sqlite
      Found 3 differences from data.lock
  hint: `fetchloom sync` places missing or updated files and reports any conflicts it keeps
$ fetchloom sync
    Placing 3 files
     Placed data/iris · 3 files linked to the cache · the folder was missing
  hint: if you moved data/ to keep the data elsewhere, set data_dir in data.toml to its new place
     Synced 1 dataset into data
```

Nothing was downloaded. The cache, one shared folder of every file fetchloom has fetched, still held the bytes, so sync linked them into place.

A teammate who clones your project gets the same result. Commit `data.toml` and `data.lock`, leave `data/` out (fetchloom writes a `.gitignore` for it), and they run `fetchloom sync` and get the same bytes, checked against the lock. Their cache is empty, so that sync downloads first.

On most disks the three files aren't copies. They share their bytes with the cache's copy, so a second project that uses iris costs no more space. [Cache and placement](../concepts/cache-and-placement.md) says how, and why placed files are read-only.

## Undo it

```text
$ fetchloom remove iris
    Removed iris from data.toml and data.lock
    Removed 3 files from data/ that no remaining dataset needs
```

The project is empty again. The cache keeps its copy in case another project wants it; [cache](../commands/cache.md) shows how to free it.

## Where next

[How it works](../concepts/how-it-works.md) explains why `data.toml`, `data.lock` and sync are separate. [Add data](../guides/add-data.md) covers other kinds of links. [Commands](../commands/README.md) lists everything fetchloom does. [Workflows](../workflows/README.md) has a full path for each kind of user.
