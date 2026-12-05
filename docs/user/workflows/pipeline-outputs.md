# Pin what your own pipeline writes

This page shows how to record a folder your own code produces, such as cleaned data, so it has a fingerprint like any dataset, and how to share it with a teammate.

## What you have and what you want

You have a pipeline that reads a pinned dataset and writes `data/processed`. You want to know when its output changes, to say exactly which output a result used, and to hand that output to someone who can't rerun the pipeline.

## Record the folder

An output is a folder of your own files, inside the project. Run the pipeline once, then add the folder:

```text
$ fetchloom add data/processed
   Imported processed · 1 file · 2.3 KiB, copied into the cache; data/processed stays where it is
    Ignored data/processed in git with data/processed/.gitignore, which also hides files you put there
      Added processed, its files are in data/processed
  hint: scripts can find it with `fetchloom path processed`
```

fetchloom pins the files by their bytes and leaves them where they are. Its entry in `data.toml` says so:

```toml
[datasets.processed]
ref = "local"
at = "data/processed"
```

`local` means no data site is behind it. The folder gets a `.gitignore`, like any dataset's folder, so its files stay out of git while `data.toml` and `data.lock` go in.

## Notice when it changes

Rerun the pipeline with different code, and `status` sees that the output no longer matches the pin:

```text
$ fetchloom status
     Edited data/processed/species.csv
      Found 1 difference from data.lock
  hint: data/processed changed since processed was pinned, 1 edited file: `fetchloom add ./data/processed --as processed` pins what it holds now, or `fetchloom sync --force processed` makes it hold just the files processed pins
```

Both choices are yours. `sync --force processed` throws the changed output away and restores the pinned one. If the changed output is what you meant, pin it. Run from a script, with nobody to ask, `add` needs `--yes`:

```text
$ fetchloom add ./data/processed --as processed --yes
       Read processed · 1 file · 2.3 KiB, copied into the cache; ./data/processed stays where it is
     Pinned processed · 1 edited file
$ fetchloom diff
processed changed: 1 file changed
M  processed/species.csv  2.3 KiB → 2.3 KiB
```

`diff` compares with the last commit, so a review shows the output changed, file by file, with sizes.

## Share it

The files aren't in git, and no site has them, so a clone has only the pins:

```text
$ fetchloom sync
     Synced 2 datasets into data · processed waits for its files
warning: the files processed pins are in no cache or mirror here
  help: push them from a machine that has them with `fetchloom push --to <mirror>` and add that mirror here with `fetchloom settings set mirrors <mirror>`, or run your pipeline here, then `fetchloom add ./data/processed --as processed`
```

The `iris` dataset was placed, and `processed` waits. Put the output on a mirror, and the teammate reads from it:

```text
$ fetchloom push --to /mnt/lab/fetchloom --yes
     Pushed 4 files · 18.9 KiB to /mnt/lab/fetchloom
         Ok every file iris and processed need is on the mirror
$ fetchloom sync --mirror /mnt/lab/fetchloom
     Placed data/processed · 1 file copied, 2.3 KiB
     Synced 2 datasets into data
```

`push` asks for `--yes` here, since fetchloom cannot tell who may read an output: `error: fetchloom cannot tell who may read processed, an output of this project, so pushing it needs a yes`. Pass it only if everyone who can read the mirror may have the data.

## Check it worked

```text
$ fetchloom list
iris       hf:datasets/scikit-learn/iris  3 files · 16.6 KiB  data/iris       cc0-1.0
processed  local                          1 file · 2.3 KiB    data/processed
```

`status` says everything matches, and your code reads `fetchloom.path("processed")`, as for any dataset.

## If something goes wrong

**The output is rewritten on every run.** That's the intended use, and `status` will say `Edited` after each. For files that change every run, a build tool fits better than a pin; see [how it works](../concepts/how-it-works.md#when-not-to-use-fetchloom).

**`add` refuses with "holds other files".** The folder has files the pin doesn't, or the reverse. The error names them and the two ways out, as above.

**`drop` frees only the cache's copy.** For an output, the files in your folder stay; [drop](../commands/drop.md) says more.

## Where next

[Add data](../guides/add-data.md#files-on-your-machine) covers local folders. [Files](../reference/files.md) describes the `local` and `at` fields. [Keep data reachable](keep-data-reachable.md) is how to archive the mirror.
