# Use Hugging Face and Kaggle data for machine learning

This page takes a training project from a dataset name to pinned data on disk, including gated datasets that need a sign-in and data you already downloaded with another tool.

## What you have and what you want

You train models on datasets from Hugging Face or Kaggle. Some are gated, some are large, and you may already have a copy in `~/.cache/huggingface`. You want every run, and every teammate, to train on the same files, without downloading twice.

## Add public data

A public dataset needs no account. Kaggle names look like `kaggle:owner/name`:

```text
$ fetchloom add kaggle:uciml/iris --dry-run
   Resolved kaggle:uciml/iris@2 · Iris Species · 2 files · 15.0 KiB · license CC0: Public Domain
      Would pin iris-species, new in data.lock: kaggle:uciml/iris@2 · Iris Species · 2 files · 15.0 KiB
…
         Ok dry run, nothing was changed
```

`@2` is Kaggle's version, and `data.lock` pins it, so a later version doesn't change your data. Hugging Face pins a commit the same way. Drop `--dry-run` to download. [Start a project](start-a-project.md) shows how to find a name with `search`.

## Sign in for gated data

A gated dataset asks you to accept its terms on the site, in a browser, and then to prove who you are. Until you do, fetchloom says exactly that and exits 40:

```text
$ fetchloom add hf:datasets/ILSVRC/imagenet-1k
error: hf:datasets/ILSVRC/imagenet-1k requires permission to download its files
  huggingface.co says: Access to dataset ILSVRC/imagenet-1k is restricted. You must have access to it and be authenticated to access it. Please log in.
  help: request access and accept the terms at https://huggingface.co/datasets/ILSVRC/imagenet-1k while signed in, then sign in here with `fetchloom auth login hf`
```

Accept the terms on the page the help names. Then sign in:

```sh
fetchloom auth login hf
```

It asks for your key and asks before saving it. The key goes where `hf auth login` puts it, so both tools share it, and it never enters `data.toml` or `data.lock`. `fetchloom auth` lists where each key comes from. Kaggle is the same, with `auth login kaggle`; its competitions also need their rules accepted in a browser. A job that can't be asked gets its key from `HF_TOKEN`, or the data site's own variable. [Auth](../commands/auth.md) has the rest.

## Reuse what you already downloaded

If `huggingface_hub` or `kagglehub` already fetched the files, fetchloom reads their caches, read-only, and copies a file into its own cache only if it hashes to the pin. Nothing there is moved, deleted or linked:

```text
$ fetchloom sync
     Copied 3 files · 16.6 KiB from the hugging face cache into the cache
  hint: the hugging face cache at ~/.cache/huggingface/hub keeps its own copy of these 16.6 KiB; `hf cache rm dataset/scikit-learn/iris` frees it there if nothing else needs it
```

The hint is yours to follow or ignore; fetchloom never touches the other tool's cache. To search other folders as well, `fetchloom settings set reuse <folder>`.

## Take only what you need

Many datasets hold more than a model reads. `--select "*.csv"` keeps matching files and `--exclude` leaves some out. For sharded data, `--no-extract` keeps a `.tar` packed, as WebDataset loaders read it. A download over `ask_above` (10 GiB by default) asks first, or fails with exit 1 where nobody can answer; `--yes` approves it. [Add data](../guides/add-data.md) shows each.

## Check it worked

```text
$ fetchloom list
iris  hf:datasets/scikit-learn/iris  3 files · 16.6 KiB  data/iris  cc0-1.0
```

Commit `data.toml` and `data.lock`. A teammate who clones and runs `fetchloom sync` gets the same commit, each file checked. In training code, `fetchloom.path("iris")` finds the folder ([Python, R and notebooks](python-r-notebooks.md)).

## If something goes wrong

**The key is refused.** The message names where it came from, and says whether to set a current key or unset the variable:

```text
$ HF_TOKEN=bad fetchloom add hf:datasets/ILSVRC/imagenet-1k
error: huggingface.co refused the key in HF_TOKEN for hf:datasets/ILSVRC/imagenet-1k
  help: the key may be old or wrong: set HF_TOKEN to a current key from https://huggingface.co/settings/tokens, or unset HF_TOKEN to use the key `fetchloom auth login hf` saves
```

**The name is wrong, or private.** `kaggle has no dataset c/titanic, or it is private` exits 10. Check the name, or sign in with an account that can read it.

**Signed in, still refused.** The terms weren't accepted on the site. A key alone isn't enough.

## Where next

[Private cloud storage](../guides/private-cloud-storage.md) covers S3 and Google Drive keys, and what fetchloom sends where. [Sources](../reference/sources.md) lists every kind of reference. [Lab cluster](lab-cluster.md) shares the cache among a team.
