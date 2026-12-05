# Start a project

This page takes you from a topic and no link to a committed project: find the data, add it, leave out what you don't need and share it through git.

## What you have and what you want

You know what you're studying, such as iris measurements, but not where the data lives. You want a project whose data any teammate can fetch exactly as you have it.

## Find the data

```text
$ fetchloom search iris --limit 2
kaggle:uciml/iris	Iris Species	3.6 KiB
hf:datasets/scikit-learn/iris	scikit-learn/iris	18.1 KiB
…
```

`search` asks Hugging Face, Kaggle, Zenodo, GEO and OpenNeuro, and `--limit` caps how many each returns. Each line starts with a reference you can pass to `add`. It downloads nothing and needs no project.

## Add it

Make a folder for the project and add the reference you chose:

```text
$ mkdir iris-study && cd iris-study && git init
$ fetchloom add hf:datasets/scikit-learn/iris
   Resolved hf:datasets/scikit-learn/iris@0bda0ce · 3 of 4 files · 16.6 KiB · license cc0-1.0
 Downloaded 3 files · 16.6 KiB in 87 ms
    Started a project in ~/iris-study
    Ignored data/iris in git with data/iris/.gitignore, which also hides files you put there
      Added iris, its files are in data/iris
  hint: scripts can find it with `fetchloom path iris`
```

Add `--dry-run` first if you want to see the plan and the size. To take part of a big dataset, `--select "*.csv"` keeps only matching files, and [add data](../guides/add-data.md) shows the patterns.

## Leave out a file you don't want

Say your analysis only reads the CSV, so `database.sqlite` is dead weight. Leave it out for good:

```text
$ fetchloom exclude data/iris/database.sqlite
   Excluded 1 file of iris in data.toml and data.lock
    Removed 1 file from data/ that no dataset needs
$ cat data.toml
[datasets.iris]
ref = "hf:datasets/scikit-learn/iris"
exclude = ["database.sqlite"]
```

Deleting the file by hand wouldn't last, since the lock still pins it and the next sync would put it back. `exclude` writes the pattern into `data.toml`, so every clone leaves it out too.

## Commit

```text
$ git add data.toml data.lock
$ git commit -m "add iris"
```

Commit those two files, plus `data.lock.d` if it appears. Leave `data/` out. Each dataset's folder carries its own `.gitignore`, so `git status` stays quiet about it.

## Check it worked

```text
$ fetchloom list
iris  hf:datasets/scikit-learn/iris  2 files · 6.6 KiB  data/iris  cc0-1.0
```

The lock pins two files. A teammate who clones gets those two and nothing else; [reproduce a paper](reproduce-a-paper.md) is their side.

## If something goes wrong

**Plain words don't choose for you.** Where nobody can answer a question, `fetchloom add iris` lists the matches and exits 10 with `reference.ambiguous`. At a terminal you get a picker instead. Either way, give `add` the full reference of the match you want.

**Nothing matches.** `reference.unresolved`, also exit 10. Try other words, or a link or DOI: [sources](../reference/sources.md) shows how to write each.

**The pattern matches nothing.** A `--select` that matches no file is an error, so a typo can't leave you with an empty dataset.

## Where next

[Add data](../guides/add-data.md) covers links, your own files and archives. [Quick download](quick-download.md) is for data you don't need to keep. [Teams](../guides/teams.md) covers merge conflicts in the lock.
