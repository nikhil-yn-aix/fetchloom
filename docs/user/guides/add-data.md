# Add data

This page shows the ways to put data into a project: links, data sites, files on your machine, a chosen part of a dataset and archives.

## A link, a DOI or an id

Give `add` whatever you have. These four are alternatives, not steps, and the id and the DOI name the same Zenodo record:

```sh
fetchloom add https://huggingface.co/datasets/scikit-learn/iris   # a dataset's page
fetchloom add zenodo:3608990                                      # an id on a data site
fetchloom add doi:10.5281/zenodo.3608990                          # a DOI
fetchloom add https://archive.ics.uci.edu/static/public/53/iris.zip   # a plain link
```

A data site is a place that holds research data and that fetchloom knows how to list: Hugging Face, Zenodo, Kaggle, GEO and many more. For one of those, fetchloom asks the site what the dataset holds and pins each file at that exact version. A plain link is a bare file, so fetchloom downloads it once to learn its SHA-256. [Sources](../reference/sources.md) shows how to write each kind.

The dataset takes its name from its one file, or else from the title the site gives it, or else from the link: `kaggle:uciml/iris` becomes `iris-species`, after its title. `--as <name>` picks another, which is also the name of its folder in `data/`. `--dry-run` shows what would happen and leaves the project unchanged. The one exception is a sign-in it may offer, which saves a key only if you agree:

```text
$ fetchloom add zenodo:3608990 --dry-run
  Resolving zenodo:3608990
      Would start a project in ~/study
   Resolved zenodo:3608990 · DatasetIris · 1 file · 4.1 KiB · license cc-by-4.0
      Would pin iris, new in data.lock: zenodo:3608990 · DatasetIris · 1 file · 4.1 KiB
      Would fetch iris/iris.csv · 4.1 KiB
      Would place data/iris · 1 file
      Would add iris to data.toml, its files in data/iris
         Ok dry run, nothing was changed
```

Plain words work too. `fetchloom add iris` searches the big sites and, at a terminal, lets you pick one. A script gets no picker. If several datasets match, it exits 10 with `reference.ambiguous` and lists the matches in the text or `--json` output. If none match, it exits 10 with `reference.unresolved`. `fetchloom search iris` prints each match as an id you can pass to `add`.

## Files on your machine

A path is read, never sent anywhere:

```text
$ fetchloom add ../flowers
   Imported flowers · 2 files · 25 B, copied into the cache; ../flowers stays where it is
      Added flowers, its files are in data/flowers
```

The files go into the cache and are pinned by their bytes. The lock has no link for them, since there is none. A teammate who clones the project can only get them from you, through a [mirror](teams.md#mirrors) or a copy of the files, so a published link or DOI is better when one exists. A folder already inside the project, such as `data/processed`, stays where it is as an output: your own files, which fetchloom records in place.

## Part of a dataset

Many datasets hold more than you need. `--select` keeps only files that match, and `--exclude` leaves some out. Both repeat, and they match the whole path the site lists, before anything downloads:

```text
$ fetchloom add geo:GSE60450 --select "matrix/*" --dry-run
  Resolving geo:GSE60450
      Would start a project in ~/study
   Resolved geo:GSE60450 · 1 of 6 files
      Would pin gse60450, new in data.lock: geo:GSE60450 · 1 file · size unknown
      Would fetch gse60450/matrix/GSE60450_series_matrix.txt.gz · size unknown
      Would place data/gse60450 · 1 file
      Would add gse60450 to data.toml, its files in data/gse60450
         Ok dry run, nothing was changed
```

Without `--dry-run`, `data.toml` records the choice, so every clone follows it:

```toml
[datasets.gse60450]
ref = "geo:GSE60450"
select = ["matrix/*"]
```

`*` and `?` stop at `/`, so `*train*` matches only files at the top of the dataset and `**/*train*` matches them in every folder. Quote patterns so your shell leaves them alone. A `--select` that matches nothing is an error, so a typo can't give you an empty dataset.

Changed your mind later? Deleting a file from `data/` doesn't last, since `data.lock` still pins it and the next sync puts it back. [`fetchloom exclude`](../commands/exclude.md) leaves it out for good, with a line in `data.toml` that every clone follows. The example is in the next section, where there's a dataset to try it on.

## Archives

An archive is a zip, tar, 7z or rar fetched as one file. fetchloom unpacks zip, tar (also `.tar.gz`, `.tar.xz`, `.tar.zst`, `.tar.bz2`) and 7z, and pins both the archive and the files inside:

```text
$ fetchloom add https://archive.ics.uci.edu/static/public/53/iris.zip --as uci
Downloading uci/iris.zip · 3.7 KiB
 Downloaded 1 file · 3.7 KiB in 411 ms
   Unpacked uci/iris.zip · 4 files · 11.9 KiB in 16 ms
      Added uci, its files are in data/uci
```

When an archive is the whole dataset and its files share one top folder, that folder is dropped, so `data/uci/iris.data` is where you'd hope. A `.rar` stays packed, and a warning says which program unpacks it. `--no-extract` keeps any archive packed, as `extract = false` in `data.toml` does; that's right for WebDataset shards, which loaders read as tar files. `--select` and `--exclude` match the files a site lists, so they see the archive, not what's in it. The `fetchloom exclude` command can name a file inside one. With the `uci` dataset just added:

```text
$ fetchloom exclude data/uci/bezdekIris.data
   Excluded 1 file of iris.zip in data.toml
    Removed 1 file from data/ that no dataset needs
```

It wrote a `members` table under the dataset in `data.toml`, which is how to choose files inside an archive.

fetchloom refuses an archive that would write outside its folder, holds a link or a device, or unpacks past the limits in [environment](../reference/environment.md). A refused archive can still be kept packed.

## Where next

[Sources](../reference/sources.md) lists every kind of reference. [Private cloud storage](private-cloud-storage.md) covers data behind a login. [Teams](teams.md) covers sharing a project. [Start a project](../workflows/start-a-project.md) and [quick download](../workflows/quick-download.md) show it in a full run.
