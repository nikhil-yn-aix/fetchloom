# Reproduce a paper

This page takes you from a paper's repository to its data on your disk, byte for byte, and says what to do when the data has moved.

## What you have and what you want

You have a repository the authors shared. It holds `data.toml` and `data.lock`, and fetchloom is [installed](../start/install.md). You want the exact files they used, and a way to see that you got them.

## Clone and look

```text
$ git clone https://github.com/lab/paper && cd paper
$ fetchloom list
iris  hf:datasets/scikit-learn/iris  3 files · 16.6 KiB  data/iris  cc0-1.0
$ fetchloom status
      Found 3 differences from data.lock
      Would download 3 files · 16.6 KiB
…
```

`list` and `status` read only the two files, so they ask no server. The data folder is empty, as it should be: `data/` isn't in git. `status` says what a sync would do.

## Fetch it

```text
$ fetchloom sync
 Downloaded 3 files · 16.6 KiB in 96 ms
     Placed data/iris · 3 files linked to the cache
    Ignored data/iris in git with data/iris/.gitignore, which also hides files you put there
     Synced 1 dataset into data
```

Every download is hashed as it arrives and checked against the lock, and a file that doesn't match is never placed. The files are in `data/iris`, where the paper's code most likely expects them.

## Point your code at it

If the code reads `data/iris/Iris.csv`, run it from the project folder. If you write your own, ask for the path rather than typing it:

```text
$ fetchloom path iris/Iris.csv
/home/you/paper/data/iris/Iris.csv
```

[Python, R and notebooks](python-r-notebooks.md) shows the same call from code. For tab completion of commands and dataset names, `fetchloom completions zsh > ~/.zfunc/_fetchloom` writes the zsh script; [completions](../commands/completions.md) has the other shells.

## Check it worked

```text
$ fetchloom export | sha256sum -c
data/iris/Iris.csv: OK
data/iris/README.md: OK
data/iris/database.sqlite: OK
$ fetchloom status
         Ok everything matches data.lock by size and time
```

`export` prints the lock's fingerprints in the format `sha256sum` reads, and that tool has never heard of fetchloom, so it's a second opinion. `status --verify` hashes every placed file too, if you don't trust sizes and times.

## If something goes wrong

**The host serves different bytes.** A site changed a file after the authors pinned it. fetchloom refuses the file and exits 30:

```text
$ fetchloom sync
error: labels/labels.csv is not the file data.lock records
  expected 17 bytes, got 26
  help: to keep the pinned bytes, someone who has them runs `fetchloom push --to <folder>`, then you run this command again with `--mirror <folder>`. if the new bytes are intended, run `fetchloom lock --upgrade labels`
```

Don't run `lock --upgrade`. It would pin different data from the paper's. Write to the authors: whoever has the bytes runs `push --to <folder>` (they may need `--yes`, as [keep data reachable](keep-data-reachable.md) shows), and you run again with `--mirror`:

```text
$ fetchloom sync --mirror /mnt/lab/fetchloom
     Copied 1 file · 17 B from /mnt/lab/fetchloom
     Synced 1 dataset into data
```

**No project found.** `error: there is no data.toml in this folder or any folder above it` exits 50. You're outside the clone. `cd` in, or name it with `-C paper`.

**You edited a data file.** Sync keeps your edit and says so; [how it works](../concepts/how-it-works.md#sync-keeps-your-edits) explains how to keep or discard it.

## Where next

[Keep data reachable](keep-data-reachable.md) is the same story from the authors' side. [First project](../start/first-project.md) builds one from nothing.
