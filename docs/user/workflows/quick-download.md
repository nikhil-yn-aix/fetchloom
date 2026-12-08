# Download one file or dataset, no project

This page shows how to fetch a file or a whole dataset once, into a folder you choose, with no `data.toml`, and how to be sure it's the file you meant.

## What you have and what you want

You have a link, a DOI or an id, and no project. You want the data in a folder or as one named file, today, and maybe a check that the bytes are right. If the data belongs to a project, [add](start-a-project.md) pins it instead.

## One file with a name you choose

```text
$ fetchloom get https://huggingface.co/datasets/scikit-learn/iris/resolve/main/Iris.csv -o iris.csv
      Saved iris.csv
/home/you/iris.csv
```

The last line is the file's path, printed on stdout, the output a script reads. `-o` needs a link that gives one file.

## A dataset, or some of it

```text
$ fetchloom get hf:datasets/scikit-learn/iris --select "*.csv" -d iris
   Resolved hf:datasets/scikit-learn/iris@0bda0ce · 1 of 4 files · 5.0 KiB · license cc0-1.0
    Fetched Iris.csv into iris · linked to the cache
/home/you/iris
```

`-d` names the folder. Without it, fetchloom makes one named after the download. `--dry-run` shows what would happen first. An archive is unpacked into the folder:

```text
$ fetchloom get https://archive.ics.uci.edu/static/public/53/iris.zip -d uci
   Unpacked iris.zip · 4 files · 11.9 KiB in 4 ms
    Fetched 4 files into uci · linked to the cache
```

`--no-extract` keeps it packed. With `-o`, an archive is saved as it came.

## Check the bytes

If the file's owner publishes a SHA-256, give it with `--sha256`. fetchloom checks the file before it saves it under your name:

```text
$ fetchloom get https://huggingface.co/datasets/scikit-learn/iris/resolve/main/Iris.csv -o iris.csv --sha256 600ac44f23c2e6e0ae37daac8ceb2baba4df963efa580eb31b3b576b28e34c55
      Saved iris.csv
```

Without a published hash, `sha256sum iris.csv` still gives you one to write down.

## From words

`get` also takes search words, as one quoted argument on its own, but never picks for you. Without a terminal it lists matches and exits 10:

```text
$ fetchloom get "fashion mnist"
      Found 12 datasets for "fashion mnist"; add one by its id:
            hf:datasets/zalando-datasets/fashion_mnist        zalando-datasets/fashion_mnist                          34.4 MiB   20k downloads
…
error: "fashion mnist" is not a link or an id, and fetchloom will not guess which dataset you mean
  help: run it again with one of these, such as `fetchloom get hf:datasets/zalando-datasets/fashion_mnist`
```

Run it again with the id you want. [Start a project](start-a-project.md) shows `search`.

## Check it worked

Run `ls iris.csv` and open the file in your usual tool. With `--json`, `result.files` lists each file's path, size and SHA-256:

```text
$ fetchloom --json get hf:datasets/scikit-learn/iris --select "*.csv" -d out | jq -c '.result.files[0] | {path, size}'
{"path":"Iris.csv","size":5107}
```

## If something goes wrong

**The hash is wrong.** `--sha256` stops with exit 30 and prints both, and nothing is saved under your name:

```text
error: Iris.csv does not match --sha256
  expected 0000000000000000000000000000000000000000000000000000000000000000
  got      600ac44f23c2e6e0ae37daac8ceb2baba4df963efa580eb31b3b576b28e34c55
  help: check the hash given to --sha256, or ask the file's owner which bytes are right
```

**A file is already there.** If a file with different bytes already has the `-o` name, fetchloom keeps it; add `--force` to replace it. A file with the same bytes is left as it is.

**You want it kept.** Downloads pass through the cache, but nothing pins them, and `cache gc` may free them later. Make a project and `fetchloom add` the same link.

## Where next

[get](../commands/get.md) lists the options. [Python, R and notebooks](python-r-notebooks.md) has `fetchloom.get`. [Sources](../reference/sources.md) shows every kind of reference.
